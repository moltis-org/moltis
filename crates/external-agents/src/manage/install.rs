//! Pinned install recipes and a bounded async runner.
//!
//! Every native binary download is verified against a pinned SHA-256 digest
//! and every npm package is pinned and installed with `--ignore-scripts`. No
//! remote install script is ever piped into a shell. Agents install into
//! `$HOME/.local` without `sudo`.

use std::{
    ffi::OsStr,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use {
    moltis_common::process_tree::OwnedProcessTree,
    tokio::{
        io::{AsyncBufReadExt, AsyncRead, BufReader},
        process::Command,
    },
};

use crate::manage::{
    catalog::AgentId,
    error::{ManageError, ManageResult},
    output::strip_ansi,
    types::truncate_detail,
};

/// Hard wall-clock cap for one install job.
pub const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

/// Prefix install scripts print to report structured step progress.
const STEP_PREFIX: &str = "MOLTIS_STEP:";

/// Message shown when an npm-backed agent is installed on a host without npm.
pub const NPM_MISSING_MESSAGE: &str = "Node.js (npm) is required on the gateway host to install this agent. Install Node.js 20+ (for example `apt-get install nodejs npm`) and retry.";

const PREAMBLE: &str = r#"set -eu
export PATH="$HOME/.local/bin:$HOME/.opencode/bin:$HOME/.npm-global/bin:$HOME/.volta/bin:$HOME/.bun/bin:$HOME/.local/share/mise/shims:$HOME/.asdf/shims:/opt/homebrew/bin:/usr/local/bin:$PATH"
mkdir -p "$HOME/.local/bin"
OS="$(uname -s)"
case "$(uname -m)" in
  x86_64|amd64) ARCH="x64" ;;
  aarch64|arm64) ARCH="arm64" ;;
  *) ARCH="" ;;
esac
sha_check() {
  if command -v sha256sum >/dev/null 2>&1; then
    printf '%s  %s\n' "$1" "$2" | sha256sum -c - >/dev/null 2>&1
  elif command -v shasum >/dev/null 2>&1; then
    printf '%s  %s\n' "$1" "$2" | shasum -a 256 -c - >/dev/null 2>&1
  else
    echo "sha256sum or shasum is required to verify downloads." >&2
    return 1
  fi
}
fetch_verified() {
  if ! command -v curl >/dev/null 2>&1; then
    echo "curl is required on the gateway host to install this agent." >&2
    return 1
  fi
  curl -fsSL "$1" -o "$3" || { echo "Download failed: $1" >&2; return 1; }
  sha_check "$2" "$3" || { echo "Checksum mismatch for $1" >&2; return 1; }
}
"#;

fn ensure_npm() -> String {
    format!(
        "if ! command -v npm >/dev/null 2>&1; then\n  echo \"{NPM_MISSING_MESSAGE}\" >&2\n  exit 1\nfi\n"
    )
}

const CLAUDE_BODY: &str = r#"echo "MOLTIS_STEP:Installing Claude CLI…"
if ! command -v claude >/dev/null 2>&1; then
  CLAUDE_PLAT=""
  CLAUDE_SHA=""
  if [ "$OS" = "Linux" ] && [ "$ARCH" = "x64" ]; then
    CLAUDE_PLAT="linux-x64"
    CLAUDE_SHA="a2df1f41bb00250992926420d0063f89b127cb81abdd284dbefb80c50ff1d026"
  elif [ "$OS" = "Linux" ] && [ "$ARCH" = "arm64" ]; then
    CLAUDE_PLAT="linux-arm64"
    CLAUDE_SHA="50c305fcb8912851ce774429131d94ed6f84edbe3d8d0ed7a59dade5d893acc0"
  elif [ "$OS" = "Darwin" ] && [ "$ARCH" = "arm64" ]; then
    CLAUDE_PLAT="darwin-arm64"
    CLAUDE_SHA="5b8214f8f082f3187420b27b4063b9b4f4d9412cd66ea436d6d1966ad582700f"
  elif [ "$OS" = "Darwin" ] && [ "$ARCH" = "x64" ]; then
    CLAUDE_PLAT="darwin-x64"
    CLAUDE_SHA="3ceb285194091d45b150561ac5d58ab5a58cddcdc6d086f883039a652c037cfa"
  else
    echo "No pinned Claude binary is available for ${OS}/${ARCH:-unknown}." >&2
    exit 1
  fi
  TMP="$(mktemp)"
  trap 'rm -f "$TMP"' EXIT
  fetch_verified "https://downloads.claude.ai/claude-code-releases/2.1.332/${CLAUDE_PLAT}/claude" "$CLAUDE_SHA" "$TMP"
  install -m 0755 "$TMP" "$HOME/.local/bin/claude"
  rm -f "$TMP"
  trap - EXIT
fi
echo "MOLTIS_STEP:Installing Claude ACP adapter…"
npm install --ignore-scripts -g --prefix "$HOME/.local" @agentclientprotocol/claude-agent-acp@0.115.0
"#;

const CODEX_BODY: &str = r#"echo "MOLTIS_STEP:Installing Codex…"
npm install --ignore-scripts -g --prefix "$HOME/.local" @openai/codex@0.174.0 @agentclientprotocol/codex-acp@2.13.0
"#;

const COPILOT_BODY: &str = r#"echo "MOLTIS_STEP:Installing GitHub Copilot CLI…"
npm install --ignore-scripts -g --prefix "$HOME/.local" @github/copilot@1.0.121
"#;

const GEMINI_BODY: &str = r#"echo "MOLTIS_STEP:Installing Gemini CLI…"
npm install --ignore-scripts -g --prefix "$HOME/.local" @google/gemini-cli@0.72.0
"#;

const PI_BODY: &str = r#"echo "MOLTIS_STEP:Installing Pi…"
npm install --ignore-scripts -g --prefix "$HOME/.local" @mariozechner/pi-coding-agent@0.73.1 pi-acp@0.0.35
"#;

const OPENCODE_BODY: &str = r#"echo "MOLTIS_STEP:Installing OpenCode…"
if ! command -v opencode >/dev/null 2>&1; then
  TMP="$(mktemp)"
  trap 'rm -f "$TMP"' EXIT
  if [ "$OS" = "Linux" ] && [ "$ARCH" = "x64" ]; then
    fetch_verified "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-x64.tar.gz" "51a439e5522d4dd05c2ac8e97cf3cfddeffdc3d4116f644acb901741d940fdff" "$TMP"
    tar -xzf "$TMP" -C "$HOME/.local/bin" opencode
  elif [ "$OS" = "Linux" ] && [ "$ARCH" = "arm64" ]; then
    fetch_verified "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-linux-arm64.tar.gz" "d9728b00903624972871c9c19d5c66a1851f8499d532c93666acf5a465454a5e" "$TMP"
    tar -xzf "$TMP" -C "$HOME/.local/bin" opencode
  elif [ "$OS" = "Darwin" ] && [ "$ARCH" = "arm64" ]; then
    fetch_verified "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-arm64.zip" "97077ee772f5ec5f6a5ab9c8365b1022c3fe83368f4aec83d38eb544dfb3400e" "$TMP"
    unzip -o -j "$TMP" opencode -d "$HOME/.local/bin" >/dev/null
    chmod 0755 "$HOME/.local/bin/opencode"
  elif [ "$OS" = "Darwin" ] && [ "$ARCH" = "x64" ]; then
    fetch_verified "https://github.com/anomalyco/opencode/releases/download/v2.4.5/opencode-darwin-x64.zip" "22dd67fc7d02acae1e9d0a3241fc39212aad43357bfee97bd2344f8da2bf1c86" "$TMP"
    unzip -o -j "$TMP" opencode -d "$HOME/.local/bin" >/dev/null
    chmod 0755 "$HOME/.local/bin/opencode"
  else
    echo "No pinned OpenCode binary is available for ${OS}/${ARCH:-unknown}." >&2
    exit 1
  fi
  rm -f "$TMP"
  trap - EXIT
fi
"#;

const KIMI_BODY: &str = r#"echo "MOLTIS_STEP:Installing Kimi CLI…"
if ! command -v uv >/dev/null 2>&1; then
  UV_TRIPLE=""
  UV_SHA=""
  if [ "$OS" = "Linux" ] && [ "$ARCH" = "x64" ]; then
    UV_TRIPLE="x86_64-unknown-linux-gnu"
    UV_SHA="f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9"
  elif [ "$OS" = "Linux" ] && [ "$ARCH" = "arm64" ]; then
    UV_TRIPLE="aarch64-unknown-linux-gnu"
    UV_SHA="0fde2c32458c8679c6abfd391a99a3c313527d777859ac2331aa9882bff0aa9e"
  elif [ "$OS" = "Darwin" ] && [ "$ARCH" = "arm64" ]; then
    UV_TRIPLE="aarch64-apple-darwin"
    UV_SHA="9e859ab62a9ad9a37ad8f33bb6982fd1529f1d6cd166355b77eb30fec703a5e5"
  elif [ "$OS" = "Darwin" ] && [ "$ARCH" = "x64" ]; then
    UV_TRIPLE="x86_64-apple-darwin"
    UV_SHA="3d03adbdd9f943190a6cc21042396d084f5389a2f2fdeea947616ed8f39d90f5"
  else
    echo "No pinned uv binary is available for ${OS}/${ARCH:-unknown}." >&2
    exit 1
  fi
  echo "MOLTIS_STEP:Installing uv…"
  TMP="$(mktemp)"
  trap 'rm -f "$TMP"' EXIT
  fetch_verified "https://github.com/astral-sh/uv/releases/download/0.13.13/uv-${UV_TRIPLE}.tar.gz" "$UV_SHA" "$TMP"
  tar -xzf "$TMP" -C "$HOME/.local/bin" --strip-components=1
  rm -f "$TMP"
  trap - EXIT
fi
uv tool install --python 3.12 'kimi-cli==1.52.0'
"#;

/// Self-contained POSIX shell script that installs `agent`, or `None` when
/// the agent has no pinned recipe.
#[must_use]
pub fn unix_install_script(agent: AgentId) -> Option<String> {
    let (needs_npm, body) = match agent {
        AgentId::Claude => (true, CLAUDE_BODY),
        AgentId::Codex => (true, CODEX_BODY),
        AgentId::Copilot => (true, COPILOT_BODY),
        AgentId::Gemini => (true, GEMINI_BODY),
        AgentId::Pi => (true, PI_BODY),
        AgentId::Opencode => (false, OPENCODE_BODY),
        AgentId::Kimi => (false, KIMI_BODY),
        AgentId::Antigravity
        | AgentId::Muse
        | AgentId::Augment
        | AgentId::Kiro
        | AgentId::Openclaw
        | AgentId::Openhands
        | AgentId::MinimaxCode
        | AgentId::Stakpak
        | AgentId::FastAgent => return None,
    };
    let npm_check = if needs_npm {
        ensure_npm()
    } else {
        String::new()
    };
    Some(format!("{PREAMBLE}{npm_check}{body}"))
}

/// Installs `agent` on this host, reporting step labels through `on_step`.
pub async fn install_agent(
    agent: AgentId,
    home: Option<&Path>,
    search_path: &OsStr,
    timeout: Duration,
    on_step: impl Fn(String) + Send + Sync + 'static,
) -> ManageResult<()> {
    if !agent.installable() {
        return Err(ManageError::CannotInstall(agent.display_name()));
    }
    let script =
        unix_install_script(agent).ok_or(ManageError::CannotInstall(agent.display_name()))?;
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c").arg(script);
    if let Some(home) = home {
        cmd.env("HOME", home).current_dir(home);
    }
    cmd.env("PATH", search_path)
        .env("NO_COLOR", "1")
        .env("npm_config_update_notifier", "false")
        .env("npm_config_fund", "false");
    on_step(format!("Installing {}…", agent.display_name()));
    run_bounded(cmd, agent.as_str(), timeout, on_step).await
}

/// Runs `cmd` in its own process group with a hard wall-clock timeout. On
/// timeout the whole process tree is killed and readers are abandoned.
pub(crate) async fn run_bounded(
    mut cmd: Command,
    label: &str,
    timeout: Duration,
    on_step: impl Fn(String) + Send + Sync + 'static,
) -> ManageResult<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut tree = OwnedProcessTree::spawn(cmd).map_err(|source| ManageError::Spawn {
        program: label.to_owned(),
        source,
    })?;
    let last_line = Arc::new(Mutex::new(String::new()));
    let on_step = Arc::new(on_step);
    let mut readers = Vec::new();
    if let Some(stdout) = tree.take_stdout() {
        readers.push(tokio::spawn(read_output(
            stdout,
            Arc::clone(&last_line),
            Some(Arc::clone(&on_step)),
        )));
    }
    if let Some(stderr) = tree.take_stderr() {
        readers.push(tokio::spawn(read_output::<_, fn(String)>(
            stderr,
            Arc::clone(&last_line),
            None,
        )));
    }

    let run = async {
        let status = tree.wait().await;
        // Keep the deadline active while draining output, so a grandchild
        // holding a pipe open cannot stall the install slot.
        for reader in &mut readers {
            let _ = reader.await;
        }
        status
    };
    let status = match tokio::time::timeout(timeout, run).await {
        Ok(status) => status.map_err(|source| ManageError::Spawn {
            program: label.to_owned(),
            source,
        })?,
        Err(_) => {
            let _ = tree.kill().await;
            for reader in &readers {
                reader.abort();
            }
            return Err(ManageError::InstallTimedOut(timeout.as_secs()));
        },
    };
    if status.success() {
        return Ok(());
    }
    let detail = last_line
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    Err(ManageError::InstallFailed(if detail.is_empty() {
        format!("exited with status {}", status.code().unwrap_or(-1))
    } else {
        detail
    }))
}

async fn read_output<R, F>(stream: R, last_line: Arc<Mutex<String>>, on_step: Option<Arc<F>>)
where
    R: AsyncRead + Unpin,
    F: Fn(String) + Send + Sync + ?Sized,
{
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {},
        }
        let line = strip_ansi(&String::from_utf8_lossy(&buf));
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(step) = line.strip_prefix(STEP_PREFIX) {
            if let Some(on_step) = &on_step {
                on_step(truncate_detail(step.trim().to_owned()));
            }
            continue;
        }
        *last_line.lock().unwrap_or_else(PoisonError::into_inner) =
            truncate_detail(line.to_owned());
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c").arg(script);
        cmd
    }

    #[test]
    fn scripts_are_pinned_and_never_pipe_remote_content_to_a_shell() {
        for agent in AgentId::ALL {
            let Some(script) = unix_install_script(*agent) else {
                assert!(!agent.installable(), "{agent} installable without recipe");
                continue;
            };
            assert!(agent.installable());
            for line in script.lines() {
                let pipes = line.replace("||", "");
                let piped_to_shell = pipes.split('|').skip(1).any(|segment| {
                    matches!(
                        segment.split_whitespace().next(),
                        Some("sh" | "bash" | "zsh" | "dash")
                    )
                });
                assert!(!piped_to_shell, "{agent}: {line}");
                if line.contains("curl ") {
                    assert!(!pipes.contains('|'), "{agent}: curl output piped: {line}");
                }
            }
            assert!(!script.contains("sudo"), "{agent}");
            for line in script.lines().filter(|l| l.contains("npm install")) {
                assert!(line.contains("--ignore-scripts"), "{agent}: {line}");
                for pkg in line
                    .split_whitespace()
                    .filter(|w| w.starts_with('@') || w.starts_with("pi-acp"))
                {
                    assert!(pkg[1..].contains('@'), "{agent}: unpinned {pkg}");
                }
            }
            for line in script
                .lines()
                .filter(|l| l.trim_start().starts_with("fetch_verified \""))
            {
                let sha = line.split('"').nth(3).unwrap_or_default();
                let pinned = (sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()))
                    || (sha.starts_with('$') && sha.ends_with("_SHA"));
                assert!(pinned, "{agent}: unverified download {line}");
            }
        }
    }

    #[test]
    fn npm_agents_fail_clearly_without_npm() {
        let script = unix_install_script(AgentId::Codex).unwrap();
        assert!(script.contains(NPM_MISSING_MESSAGE));
        let script = unix_install_script(AgentId::Opencode).unwrap();
        assert!(!script.contains(NPM_MISSING_MESSAGE));
    }

    #[tokio::test]
    async fn reports_steps_and_succeeds() {
        let steps = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&steps);
        run_bounded(
            sh("echo MOLTIS_STEP:one; echo noise; echo MOLTIS_STEP:two"),
            "test",
            Duration::from_secs(10),
            move |s| sink.lock().unwrap().push(s),
        )
        .await
        .unwrap();
        assert_eq!(*steps.lock().unwrap(), ["one", "two"]);
    }

    #[tokio::test]
    async fn failure_reports_last_output_line() {
        let error = run_bounded(
            sh("echo first >&2; echo 'npm missing' >&2; exit 3"),
            "test",
            Duration::from_secs(10),
            |_| {},
        )
        .await
        .unwrap_err();
        assert_eq!(error.to_string(), "installation failed: npm missing");
    }

    #[tokio::test]
    async fn real_script_without_npm_fails_with_clear_message() {
        let home = tempfile::tempdir().unwrap();
        let path = std::ffi::OsString::from("/usr/bin:/bin");
        // The script also searches user and system package directories; skip
        // on hosts where npm lives there, so the test never installs for real.
        let effective = crate::manage::paths::search_path(Some(&path), Some(home.path()));
        if crate::manage::paths::find_program("npm", &effective).is_some() {
            return;
        }
        let error = install_agent(
            AgentId::Copilot,
            Some(home.path()),
            &path,
            Duration::from_secs(20),
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("Node.js (npm) is required"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn timeout_kills_the_whole_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("pid");
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
        let started = Instant::now();
        let error = run_bounded(sh(&script), "test", Duration::from_millis(300), |_| {})
            .await
            .unwrap_err();
        assert!(matches!(error, ManageError::InstallTimedOut(_)));
        assert!(started.elapsed() < Duration::from_secs(5));

        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let pid = pid.trim();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let alive = std::process::Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success();
            if !alive {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "grandchild {pid} survived timeout"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}
