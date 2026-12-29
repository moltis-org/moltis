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
    moonkit_agents::{Adapter, Binary, Layout, Libc, Npm, Package, Recipe, Target},
    tokio::{io::AsyncRead, process::Command},
};

use crate::manage::{
    catalog::AgentId,
    error::{ManageError, ManageResult},
    lines::{MAX_LINE_BYTES, for_each_bounded_line},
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
ARCH="$(uname -m)"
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

fn npm_install(packages: &[Package]) -> String {
    let pins = packages
        .iter()
        .map(|p| format!("{}@{}", p.name, p.version))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "npm {} --prefix \"$HOME/.local\" {pins}\n",
        Npm::INSTALL_ARGS.join(" ")
    )
}

// The shell may run on a different host. Bind each target's URL, digest and
// extraction command together before handing the script to the runner.
fn native_install(binary: Binary, label: &str) -> Option<String> {
    let program = binary.program();
    let progress = if binary == Binary::Uv {
        "  echo \"MOLTIS_STEP:Installing uv…\"\n"
    } else {
        ""
    };
    let mut script = format!(
        r#"if ! command -v {program} >/dev/null 2>&1; then
{progress}  TMP="$(mktemp)"
  trap 'rm -f "$TMP"' EXIT
  case "$OS/$ARCH" in
"#
    );
    for os in ["Linux", "Darwin"] {
        for (arch, alias) in [("x86_64", "amd64"), ("arm64", "aarch64")] {
            let target = Target::from_uname(os, arch, Libc::Glibc)?;
            let download = binary.download(target)?;
            let extract = match download.layout {
                Layout::Executable => {
                    format!(r#"install -m 0755 "$TMP" "$HOME/.local/bin/{program}""#)
                },
                Layout::TarMember(member) => {
                    format!(r#"tar -xzf "$TMP" -C "$HOME/.local/bin" {member}"#)
                },
                Layout::ZipMember(member) => format!(
                    r#"unzip -o -j "$TMP" {member} -d "$HOME/.local/bin" >/dev/null
      chmod 0755 "$HOME/.local/bin/{program}""#
                ),
                Layout::TarBin => {
                    r#"tar -xzf "$TMP" -C "$HOME/.local/bin" --strip-components=1"#.to_owned()
                },
                _ => return None,
            };
            script.push_str(&format!(
                r#"    {os}/{arch}|{os}/{alias})
      fetch_verified "{}" "{}" "$TMP"
      {extract}
      ;;
"#,
                download.url, download.sha256
            ));
        }
    }
    script.push_str(&format!(
        r#"    *) echo "No pinned {label} binary is available for $OS/$ARCH." >&2; exit 1 ;;
  esac
  rm -f "$TMP"
  trap - EXIT
fi
"#
    ));
    Some(script)
}

/// Self-contained POSIX shell script using only Moltis recipes.
#[must_use]
pub fn unix_install_script(agent: AgentId) -> Option<String> {
    let recipe = agent.entry()?.unix_recipe()?;
    let mut script = PREAMBLE.to_owned();
    let step = |name: &str| format!("echo \"{STEP_PREFIX}Installing {name}…\"\n");
    match recipe {
        Recipe::Npm {
            npm: Npm::Local,
            packages,
        } => {
            script.push_str(&ensure_npm());
            script.push_str(&step(match agent {
                AgentId::Copilot => "GitHub Copilot CLI",
                AgentId::Gemini => "Gemini CLI",
                _ => agent.display_name(),
            }));
            script.push_str(&npm_install(packages));
        },
        Recipe::Native { binary, adapter } => {
            if adapter.is_some() {
                script.push_str(&ensure_npm());
            }
            script.push_str(&step(if binary == Binary::Claude {
                "Claude CLI"
            } else {
                agent.display_name()
            }));
            script.push_str(&native_install(binary, agent.display_name())?);
            match adapter {
                Some(Adapter::Required(package)) => {
                    script.push_str(&step(&format!("{} ACP adapter", agent.display_name())));
                    script.push_str(&npm_install(&[package]));
                },
                None => {},
                _ => return None,
            }
        },
        Recipe::UvTool { python, package } => {
            script.push_str(&step(agent.display_name()));
            script.push_str(&native_install(Binary::Uv, "uv")?);
            script.push_str(&format!(
                "uv tool install --python {python} '{}=={}'\n",
                package.name, package.version
            ));
        },
        _ => return None,
    }
    Some(script)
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
    for_each_bounded_line(stream, MAX_LINE_BYTES, |buf| {
        let line = strip_ansi(&String::from_utf8_lossy(buf));
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        if let Some(step) = line.strip_prefix(STEP_PREFIX) {
            if let Some(on_step) = &on_step {
                on_step(truncate_detail(step.trim().to_owned()));
            }
            return;
        }
        *last_line.lock().unwrap_or_else(PoisonError::into_inner) =
            truncate_detail(line.to_owned());
    })
    .await;
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)]
mod tests {
    use {
        crate::manage::{
            AgentId, ManageError,
            install::{
                NPM_MISSING_MESSAGE, PREAMBLE, install_agent, run_bounded, unix_install_script,
            },
        },
        std::{
            process::Stdio,
            sync::{Arc, Mutex},
            time::{Duration, Instant},
        },
        tokio::process::Command,
    };

    #[test]
    fn moltis_scripts_preserve_releases_and_parse_as_posix_shell() {
        for (agent, pins, downloads) in [
            (AgentId::Claude, "claude-code-releases/2.1.332/", 4),
            (
                AgentId::Codex,
                "@openai/codex@0.174.0 @agentclientprotocol/codex-acp@2.13.0",
                0,
            ),
            (AgentId::Gemini, "@google/gemini-cli@0.72.0", 0),
            (AgentId::Copilot, "@github/copilot@1.0.121", 0),
            (
                AgentId::Pi,
                "@mariozechner/pi-coding-agent@0.73.1 pi-acp@0.0.35",
                0,
            ),
            (AgentId::Opencode, "v2.4.5/opencode-", 4),
            (AgentId::Kimi, "uv/releases/download/0.13.13/", 4),
        ] {
            let script = unix_install_script(agent).unwrap();
            assert!(script.contains(pins));
            assert_eq!(script.matches("fetch_verified \"").count(), downloads);
            assert!(
                std::process::Command::new("/bin/sh")
                    .args(["-n", "-c", &script])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let claude = unix_install_script(AgentId::Claude).unwrap();
        assert!(claude.ends_with("@agentclientprotocol/claude-agent-acp@0.115.0\n"));
        assert!(
            unix_install_script(AgentId::Kimi)
                .unwrap()
                .ends_with("uv tool install --python 3.12 'kimi-cli==1.52.0'\n")
        );
        assert!(unix_install_script(AgentId::Antigravity).is_none());
    }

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
                let pinned = sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit());
                assert!(pinned, "{agent}: unverified download {line}");
            }
        }
    }

    #[test]
    fn checksum_gate_refuses_changed_bytes_before_installation() {
        use sha2::{Digest, Sha256};
        let home = tempfile::tempdir().unwrap();
        let artifact = home.path().join("artifact");
        let digest = format!("{:x}", Sha256::digest(b"original"));
        let check = || {
            std::process::Command::new("/bin/sh")
                .env("HOME", home.path())
                .current_dir(home.path())
                .args([
                    "-c",
                    &format!("{PREAMBLE}sha_check {digest} artifact\nprintf verified"),
                ])
                .output()
                .unwrap()
        };
        std::fs::write(&artifact, b"original").unwrap();
        let accepted = check();
        assert!(accepted.status.success());
        assert_eq!(accepted.stdout, b"verified");
        std::fs::write(&artifact, b"changed").unwrap();
        let refused = check();
        assert!(!refused.status.success());
        assert!(refused.stdout.is_empty());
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
