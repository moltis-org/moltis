//! Headless sign-in: spawns an agent's login CLI, extracts allowlisted
//! sign-in URLs and device codes from its output, forwards a pasted code to
//! its stdin, and reports completion.

use std::{
    ffi::OsString,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use {
    moltis_common::process_tree::OwnedProcessTree,
    secrecy::{ExposeSecret, SecretString},
    tokio::{
        io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
        process::{ChildStdin, Command},
        sync::{mpsc, oneshot},
    },
};

use crate::manage::{
    catalog::{AgentId, LoginSpec},
    credentials::CredentialFingerprint,
    error::{ManageError, ManageResult},
    output::{extract_device_code, extract_url_for_agent, strip_ansi},
    types::truncate_detail,
};

/// Progress reported by a running login CLI.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoginEvent {
    Progress {
        url: Option<String>,
        user_code: Option<String>,
        instructions: String,
        expects_code: bool,
    },
    Succeeded,
    Failed(String),
}

/// Inputs for [`spawn_login`].
pub struct LoginOptions {
    pub agent: AgentId,
    pub spec: LoginSpec,
    /// Resolved absolute path of `spec.program`.
    pub program: PathBuf,
    pub home: Option<PathBuf>,
    pub search_path: OsString,
    /// Hard cap on how long the CLI may wait for the user.
    pub ttl: Duration,
    /// How often credential files are checked for a completed sign-in.
    pub poll_interval: Duration,
}

/// Handle to a running login CLI. Dropping it kills the process tree.
pub struct LoginProcess {
    input: LoginInput,
    _cancel: oneshot::Sender<()>,
}

impl LoginProcess {
    /// Cloneable handle to the CLI's stdin.
    #[must_use]
    pub fn input(&self) -> LoginInput {
        self.input.clone()
    }
}

/// Writes pasted codes to a login CLI's stdin.
#[derive(Clone)]
pub struct LoginInput(Arc<tokio::sync::Mutex<Option<ChildStdin>>>);

impl LoginInput {
    /// Writes a pasted code to the CLI's stdin followed by a newline.
    pub async fn send_code(&self, code: &SecretString) -> ManageResult<()> {
        let mut guard = self.0.lock().await;
        let stdin = guard.as_mut().ok_or(ManageError::NoStdin)?;
        let mut line = code.expose_secret().trim().as_bytes().to_vec();
        line.push(b'\n');
        let result = async {
            stdin.write_all(&line).await?;
            stdin.flush().await
        }
        .await;
        line.fill(0);
        result.map_err(ManageError::SendInput)
    }
}

/// Quotes `value` for a POSIX shell.
#[must_use]
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Builds the login command. On Linux the CLI runs under `script` so tools
/// that check `isatty` still print their interactive sign-in prompts.
fn build_command(program: &PathBuf, args: &[&str]) -> Command {
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/usr/bin/script").exists() {
        let mut quoted = shell_quote(&program.to_string_lossy());
        for arg in args {
            quoted.push(' ');
            quoted.push_str(&shell_quote(arg));
        }
        let mut cmd = Command::new("/usr/bin/script");
        cmd.args(["-qefc", &quoted, "/dev/null"]);
        return cmd;
    }
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd
}

/// Spawns the login CLI described by `opts`, streaming [`LoginEvent`]s.
pub fn spawn_login(
    opts: LoginOptions,
    events: mpsc::UnboundedSender<LoginEvent>,
) -> ManageResult<LoginProcess> {
    let mut cmd = build_command(&opts.program, opts.spec.args);
    if let Some(home) = &opts.home {
        cmd.current_dir(home);
    }
    cmd.env("PATH", &opts.search_path)
        .env("NO_BROWSER", "true")
        .env("BROWSER", "echo")
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut tree = OwnedProcessTree::spawn(cmd).map_err(|source| ManageError::Spawn {
        program: opts.spec.program.to_owned(),
        source,
    })?;
    let stdin = Arc::new(tokio::sync::Mutex::new(tree.take_stdin()));
    let (cancel_tx, cancel_rx) = oneshot::channel();
    let shared = Arc::new(Mutex::new(Extracted::new(opts.spec.expects_code)));
    let mut readers = Vec::new();
    if let Some(stdout) = tree.take_stdout() {
        readers.push(tokio::spawn(read_login_output(
            opts.agent,
            stdout,
            Arc::clone(&shared),
            events.clone(),
        )));
    }
    if let Some(stderr) = tree.take_stderr() {
        readers.push(tokio::spawn(read_login_output(
            opts.agent,
            stderr,
            Arc::clone(&shared),
            events.clone(),
        )));
    }
    tokio::spawn(drive(
        tree,
        readers,
        cancel_rx,
        opts,
        shared,
        Arc::clone(&stdin),
        events,
    ));
    Ok(LoginProcess {
        input: LoginInput(stdin),
        _cancel: cancel_tx,
    })
}

#[allow(clippy::too_many_arguments)]
async fn drive(
    mut tree: OwnedProcessTree,
    readers: Vec<tokio::task::JoinHandle<()>>,
    mut cancel_rx: oneshot::Receiver<()>,
    opts: LoginOptions,
    shared: Arc<Mutex<Extracted>>,
    stdin: Arc<tokio::sync::Mutex<Option<ChildStdin>>>,
    events: mpsc::UnboundedSender<LoginEvent>,
) {
    let agent = opts.agent;
    let home = opts.home.clone();
    let fingerprint = move || {
        let home = home.clone();
        tokio::task::spawn_blocking(move || {
            CredentialFingerprint::capture(agent, home.as_deref(), &|name: &str| {
                std::env::var(name).ok()
            })
        })
    };
    let before = fingerprint().await.ok();
    let deadline = tokio::time::sleep(opts.ttl);
    tokio::pin!(deadline);
    let mut poll = tokio::time::interval(opts.poll_interval);
    poll.tick().await;

    let status = loop {
        tokio::select! {
            status = tree.wait() => break status,
            _ = &mut cancel_rx => {
                let _ = tree.kill().await;
                abort_all(&readers);
                return;
            },
            () = &mut deadline => {
                let _ = tree.kill().await;
                abort_all(&readers);
                let _ = events.send(LoginEvent::Failed("Sign-in timed out. Start it again.".to_owned()));
                return;
            },
            _ = poll.tick() => {
                let now = fingerprint().await.ok();
                if credentials_appeared(before.as_ref(), now.as_ref()) {
                    let _ = tree.kill().await;
                    abort_all(&readers);
                    let _ = events.send(LoginEvent::Succeeded);
                    return;
                }
            },
        }
    };
    *stdin.lock().await = None;
    // Give readers a moment to flush the CLI's final lines.
    for reader in readers {
        let _ = tokio::time::timeout(Duration::from_secs(2), reader).await;
    }
    let _ = tree.kill().await;
    let event = match status {
        Ok(exit) if exit.success() => LoginEvent::Succeeded,
        Ok(exit) => {
            let last = shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .last_line
                .clone();
            let last = sanitize_failure_line(&last);
            LoginEvent::Failed(if last.is_empty() {
                format!("Sign-in exited with status {}", exit.code().unwrap_or(-1))
            } else {
                last
            })
        },
        Err(error) => LoginEvent::Failed(error.to_string()),
    };
    let _ = events.send(event);
}

/// Removes URLs and device-code-like tokens from a CLI output line before it
/// is shown as a failure message, so links and codes never leak into it.
fn sanitize_failure_line(line: &str) -> String {
    let words: Vec<&str> = line
        .split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            if lower.contains("://") || extract_device_code(word).is_some() {
                "[redacted]"
            } else {
                word
            }
        })
        .collect();
    truncate_detail(words.join(" "))
}

fn credentials_appeared(
    before: Option<&CredentialFingerprint>,
    now: Option<&CredentialFingerprint>,
) -> bool {
    match (before, now) {
        (Some(before), Some(now)) => before != now && now.has_credentials(),
        _ => false,
    }
}

fn abort_all(readers: &[tokio::task::JoinHandle<()>]) {
    for reader in readers {
        reader.abort();
    }
}

struct Extracted {
    url: Option<String>,
    user_code: Option<String>,
    expects_code: bool,
    last_line: String,
}

impl Extracted {
    fn new(expects_code: bool) -> Self {
        Self {
            url: None,
            user_code: None,
            expects_code,
            last_line: String::new(),
        }
    }

    /// Folds one cleaned output line in; returns a progress event on change.
    fn observe(&mut self, agent: AgentId, line: &str) -> Option<LoginEvent> {
        self.last_line = truncate_detail(line.to_owned());
        let mut changed = false;
        if let Some(url) = extract_url_for_agent(agent, line)
            && self.url.as_deref() != Some(url.as_str())
        {
            self.url = Some(url);
            changed = true;
        }
        if let Some(code) = extract_device_code(line)
            && self.user_code.as_deref() != Some(code.as_str())
        {
            self.user_code = Some(code);
            changed = true;
        }
        let lower = line.to_ascii_lowercase();
        if !self.expects_code && lower.contains("paste") && lower.contains("code") {
            self.expects_code = true;
            changed = true;
        }
        if !changed {
            return None;
        }
        // Instructions are fixed text: the code lives only in `user_code`,
        // the link only in `url`, and raw CLI output is never forwarded.
        let instructions = match (&self.url, &self.user_code) {
            (Some(_), Some(_)) => {
                "Open the sign-in link and enter the code shown. Sign-in finishes automatically."
            },
            (Some(_), None) if self.expects_code => {
                "Open the sign-in link, finish signing in, then paste the code shown."
            },
            (Some(_), None) => "Open the sign-in link to finish signing in.",
            (None, Some(_)) => "Enter the code shown on the sign-in page.",
            (None, None) if self.expects_code => "Paste the authorization code when you have it.",
            (None, None) => "Waiting for the sign-in prompt…",
        };
        Some(LoginEvent::Progress {
            url: self.url.clone(),
            user_code: self.user_code.clone(),
            instructions: instructions.to_owned(),
            expects_code: self.expects_code,
        })
    }
}

async fn read_login_output<R: AsyncRead + Unpin>(
    agent: AgentId,
    stream: R,
    shared: Arc<Mutex<Extracted>>,
    events: mpsc::UnboundedSender<LoginEvent>,
) {
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {},
        }
        let raw = String::from_utf8_lossy(&buf);
        for segment in raw.split('\r') {
            let clean = strip_ansi(segment);
            let clean = clean.trim();
            if clean.is_empty() {
                continue;
            }
            let event = shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observe(agent, clean);
            if let Some(event) = event {
                let _ = events.send(event);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn observe_extracts_allowlisted_url_and_device_code() {
        let mut state = Extracted::new(false);
        assert_eq!(state.observe(AgentId::Codex, "Welcome"), None);
        assert_eq!(
            state.observe(AgentId::Codex, "Open https://evil.example/device"),
            None
        );
        let event = state
            .observe(AgentId::Codex, "Open https://auth.openai.com/codex/device")
            .unwrap();
        assert!(
            matches!(event, LoginEvent::Progress { ref url, .. } if url.as_deref() == Some("https://auth.openai.com/codex/device"))
        );
        let event = state
            .observe(AgentId::Codex, "Enter this one-time code: ABCD-1234")
            .unwrap();
        match event {
            LoginEvent::Progress {
                user_code,
                instructions,
                expects_code,
                ..
            } => {
                assert_eq!(user_code.as_deref(), Some("ABCD-1234"));
                assert!(!instructions.contains("ABCD-1234"));
                assert!(!instructions.contains("https://"));
                assert!(!expects_code);
            },
            other => panic!("unexpected {other:?}"),
        }
        // Repeated output does not re-emit.
        assert_eq!(
            state.observe(AgentId::Codex, "Enter this one-time code: ABCD-1234"),
            None
        );
    }

    #[test]
    fn instructions_never_echo_raw_output_codes_or_urls() {
        let mut state = Extracted::new(false);
        let event = state
            .observe(AgentId::Copilot, "Your code is WDJB-MJHT")
            .unwrap();
        match event {
            LoginEvent::Progress {
                instructions,
                user_code,
                ..
            } => {
                assert_eq!(user_code.as_deref(), Some("WDJB-MJHT"));
                assert!(!instructions.contains("WDJB-MJHT"));
                assert!(!instructions.contains("Your code"));
            },
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn failure_messages_drop_urls_and_codes() {
        let line = "Expired code ABCD-1234 for https://github.com/login/device, retry";
        let clean = sanitize_failure_line(line);
        assert!(!clean.contains("ABCD-1234"));
        assert!(!clean.contains("github.com"));
        assert!(clean.contains("Expired code"));
    }

    #[test]
    fn observe_detects_paste_prompts() {
        let mut state = Extracted::new(false);
        state.observe(AgentId::Claude, "https://claude.ai/oauth/authorize?x=1");
        let event = state
            .observe(AgentId::Claude, "Paste code here if prompted >")
            .unwrap();
        assert!(matches!(event, LoginEvent::Progress {
            expects_code: true,
            ..
        }));
    }

    #[test]
    fn credentials_appeared_requires_change_and_presence() {
        let home = tempfile::tempdir().unwrap();
        let env = |_: &str| None;
        let empty = CredentialFingerprint::capture(AgentId::Gemini, Some(home.path()), &env);
        assert!(!credentials_appeared(Some(&empty), Some(&empty)));
        std::fs::create_dir_all(home.path().join(".gemini")).unwrap();
        std::fs::write(home.path().join(".gemini/oauth_creds.json"), "{}").unwrap();
        let now = CredentialFingerprint::capture(AgentId::Gemini, Some(home.path()), &env);
        assert!(credentials_appeared(Some(&empty), Some(&now)));
        assert!(!credentials_appeared(None, Some(&now)));
    }

    #[cfg(unix)]
    fn fake_login(dir: &std::path::Path, body: &str) -> LoginOptions {
        use std::os::unix::fs::PermissionsExt;
        let program = dir.join("fake-login");
        std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        LoginOptions {
            agent: AgentId::Claude,
            spec: LoginSpec {
                program: "fake-login",
                args: &[],
                expects_code: true,
            },
            program,
            home: Some(dir.to_path_buf()),
            search_path: OsString::from("/usr/bin:/bin"),
            ttl: Duration::from_secs(20),
            poll_interval: Duration::from_secs(60),
        }
    }

    #[cfg(unix)]
    async fn next_terminal(rx: &mut mpsc::UnboundedReceiver<LoginEvent>) -> LoginEvent {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(15), rx.recv())
                .await
                .unwrap()
                .unwrap();
            if !matches!(event, LoginEvent::Progress { .. }) {
                return event;
            }
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pasted_code_reaches_cli_stdin_and_success_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("got");
        let opts = fake_login(
            dir.path(),
            &format!(
                "echo 'Visit https://claude.ai/oauth/authorize?state=1'\necho 'Paste code here:'\nread code\nprintf '%s' \"$code\" > '{}'",
                out.display()
            ),
        );
        let (tx, mut rx) = mpsc::unbounded_channel();
        let process = spawn_login(opts, tx).unwrap();
        let first = tokio::time::timeout(Duration::from_secs(15), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(first, LoginEvent::Progress { url: Some(_), .. }));
        process
            .input()
            .send_code(&SecretString::new("  the-code#state  ".into()))
            .await
            .unwrap();
        assert_eq!(next_terminal(&mut rx).await, LoginEvent::Succeeded);
        assert_eq!(std::fs::read_to_string(out).unwrap(), "the-code#state");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failing_cli_reports_last_line() {
        let dir = tempfile::tempdir().unwrap();
        let opts = fake_login(dir.path(), "echo 'Invalid code' >&2\nexit 2");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let _process = spawn_login(opts, tx).unwrap();
        assert_eq!(
            next_terminal(&mut rx).await,
            LoginEvent::Failed("Invalid code".into())
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ttl_kills_hung_cli() {
        let dir = tempfile::tempdir().unwrap();
        let mut opts = fake_login(dir.path(), "sleep 30");
        opts.ttl = Duration::from_millis(300);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let _process = spawn_login(opts, tx).unwrap();
        assert!(
            matches!(next_terminal(&mut rx).await, LoginEvent::Failed(m) if m.contains("timed out"))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_handle_cancels_silently() {
        let dir = tempfile::tempdir().unwrap();
        let opts = fake_login(dir.path(), "sleep 30");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let process = spawn_login(opts, tx).unwrap();
        drop(process);
        let closed = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .unwrap();
        assert_eq!(closed, None);
    }
}
