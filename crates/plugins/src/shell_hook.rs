//! Shell-based hook handler that executes external commands.
//!
//! The handler spawns a child process for each event, passing the
//! [`HookPayload`] as JSON on stdin and interpreting the response:
//!
//! - Exit 0, no stdout → [`HookAction::Continue`]
//! - Exit 0, stdout JSON `{"action": "modify", "data": {...}}` → [`HookAction::ModifyPayload`]
//! - Exit 1 → [`HookAction::Block`] with stderr as reason
//! - Timeout → error (non-fatal, logged by registry)

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    time::Duration,
};

use {
    async_trait::async_trait,
    serde::{Deserialize, Serialize},
    serde_json::Value,
    sha2::{Digest, Sha256},
    tokio::{io::AsyncWriteExt, process::Command},
    tracing::{debug, warn},
};

use {
    crate::{
        hook_discovery::check_hook_fs_trust,
        hooks::{HookAction, HookEvent, HookHandler, HookPayload, ShellHookConfig},
    },
    moltis_common::{Error as HookError, Result as HookResult},
};

/// Cryptographic snapshot of all files inside a filesystem hook's directory at
/// discovery/load time. Re-verified before every execution so runtime tampering
/// (e.g. overwriting `handler.sh` without an explicit admin reload) is blocked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HookDirSnapshot {
    files: BTreeMap<PathBuf, [u8; 32]>,
}

fn snapshot_hook_dir(root: &Path) -> Result<HookDirSnapshot, String> {
    check_hook_fs_trust(root)?;
    let mut files = BTreeMap::new();
    collect_hook_dir_digests(root, root, &mut files)?;
    Ok(HookDirSnapshot { files })
}

fn collect_hook_dir_digests(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<PathBuf, [u8; 32]>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("failed to read hook directory '{}': {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| {
            format!(
                "failed to inspect entry in hook directory '{}': {e}",
                dir.display()
            )
        })?;
        let path = entry.path();
        check_hook_fs_trust(&path)?;
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot stat '{}': {e}", path.display()))?;
        if meta.is_dir() {
            collect_hook_dir_digests(root, &path, out)?;
        } else if meta.is_file() {
            let bytes = std::fs::read(&path)
                .map_err(|e| format!("failed to read hook file '{}': {e}", path.display()))?;
            let digest: [u8; 32] = Sha256::digest(&bytes).into();
            let rel = path
                .strip_prefix(root)
                .map(Path::to_path_buf)
                .unwrap_or(path);
            out.insert(rel, digest);
        } else {
            return Err(format!(
                "unsupported non-regular entry '{}' in hook directory",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Response format expected from shell hooks on stdout.
#[derive(Debug, Deserialize, Serialize)]
struct ShellHookResponse {
    action: String,
    #[serde(default)]
    data: Option<Value>,
}

/// A hook handler that executes an external shell command.
pub struct ShellHookHandler {
    hook_name: String,
    command: String,
    subscribed_events: Vec<HookEvent>,
    timeout: Duration,
    env: HashMap<String, String>,
    working_dir: Option<PathBuf>,
    /// Load-time cryptographic integrity snapshot for filesystem-backed hooks.
    dir_snapshot: Option<Result<HookDirSnapshot, String>>,
}

impl ShellHookHandler {
    pub fn new(
        name: impl Into<String>,
        command: impl Into<String>,
        events: Vec<HookEvent>,
        timeout: Duration,
        env: HashMap<String, String>,
        working_dir: Option<PathBuf>,
    ) -> Self {
        let dir_snapshot = working_dir.as_deref().map(snapshot_hook_dir);
        Self {
            hook_name: name.into(),
            command: command.into(),
            subscribed_events: events,
            timeout,
            env,
            working_dir,
            dir_snapshot,
        }
    }

    fn verify_working_dir_integrity(&self) -> HookResult<()> {
        let Some(ref dir) = self.working_dir else {
            return Ok(());
        };
        let expected = match self.dir_snapshot.as_ref() {
            Some(Ok(snapshot)) => snapshot,
            Some(Err(reason)) => {
                warn!(hook = %self.hook_name, %reason, "refusing to execute untrusted hook directory");
                return Err(HookError::message(format!(
                    "hook '{}' failed load-time trust check: {reason}",
                    self.hook_name
                )));
            },
            None => return Ok(()),
        };
        let current = snapshot_hook_dir(dir).map_err(|reason| {
            warn!(hook = %self.hook_name, %reason, "hook directory trust check failed before execution");
            HookError::message(format!(
                "hook '{}' failed runtime trust check: {reason}",
                self.hook_name
            ))
        })?;
        if &current != expected {
            warn!(
                hook = %self.hook_name,
                dir = %dir.display(),
                "hook directory files modified on disk since load; refusing execution"
            );
            return Err(HookError::message(format!(
                "hook '{}' modified on disk since load; refusing to execute untrusted changes \
                 (reload hooks as admin to accept)",
                self.hook_name
            )));
        }
        Ok(())
    }

    /// Create from a [`ShellHookConfig`].
    ///
    /// Config-based hooks (from `moltis.toml`) don't have a hook directory,
    /// so `working_dir` is `None`.
    pub fn from_config(config: &ShellHookConfig) -> Self {
        Self::new(
            config.name.clone(),
            config.command.clone(),
            config.events.clone(),
            Duration::from_secs(config.timeout),
            config.env.clone(),
            None,
        )
    }
}

#[async_trait]
impl HookHandler for ShellHookHandler {
    fn name(&self) -> &str {
        &self.hook_name
    }

    fn events(&self) -> &[HookEvent] {
        &self.subscribed_events
    }

    async fn handle(&self, event: HookEvent, payload: &HookPayload) -> HookResult<HookAction> {
        if let Err(err) = self.verify_working_dir_integrity() {
            // For blocking/modifying lifecycle hooks (e.g. BeforeToolCall guards),
            // fail closed by returning HookAction::Block so HookRegistry::dispatch
            // stops the protected action instead of logging an error and continuing.
            if !event.is_read_only() {
                return Ok(HookAction::Block(err.to_string()));
            }
            return Err(err);
        }

        let payload_json = serde_json::to_string(payload).map_err(|source| {
            HookError::message(format!("failed to serialize hook payload: {source}"))
        })?;

        debug!(
            hook = %self.hook_name,
            command = %self.command,
            payload_len = payload_json.len(),
            "spawning shell hook"
        );

        let (shell_bin, shell_flag) = resolve_shell_invocation(
            &self.command,
            cfg!(windows),
            crate::hook_eligibility::bin_exists("sh"),
        );
        let mut cmd = Command::new(shell_bin);
        cmd.arg(shell_flag)
            .arg(&self.command)
            .envs(&self.env)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        if let Some(ref dir) = self.working_dir {
            cmd.current_dir(dir);
        }

        let mut child = cmd.spawn().map_err(|source| {
            HookError::message(format!(
                "failed to spawn hook command '{}' via '{shell_bin}': {source}",
                self.command
            ))
        })?;

        // Write payload to stdin (ignore broken pipe if child doesn't read it).
        if let Some(mut stdin) = child.stdin.take()
            && let Err(e) = stdin.write_all(payload_json.as_bytes()).await
            && e.kind() != std::io::ErrorKind::BrokenPipe
        {
            return Err(HookError::message(format!(
                "failed writing payload to hook '{}': {e}",
                self.hook_name
            )));
        }

        // Wait with timeout.
        let output = tokio::time::timeout(self.timeout, child.wait_with_output())
            .await
            .map_err(|_| {
                HookError::message(format!(
                    "hook '{}' timed out after {:?}",
                    self.hook_name, self.timeout
                ))
            })?
            .map_err(|source| {
                HookError::message(format!(
                    "hook '{}' failed to complete: {source}",
                    self.hook_name
                ))
            })?;

        let exit_code = output.status.code().unwrap_or(-1);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        debug!(
            hook = %self.hook_name,
            exit_code,
            stdout_len = stdout.len(),
            stderr_len = stderr.len(),
            "shell hook completed"
        );

        if exit_code == 1 {
            let reason = match stderr.is_empty() {
                true => format!("hook '{}' blocked the action", self.hook_name),
                false => stderr.trim().to_string(),
            };
            return Ok(HookAction::Block(reason));
        }

        if exit_code != 0 {
            return Err(HookError::message(format!(
                "hook '{}' exited with code {}: {}",
                self.hook_name,
                exit_code,
                stderr.trim()
            )));
        }

        // Exit 0 — check for modify response on stdout.
        let stdout_trimmed = stdout.trim();
        if stdout_trimmed.is_empty() {
            return Ok(HookAction::Continue);
        }

        match serde_json::from_str::<ShellHookResponse>(stdout_trimmed) {
            Ok(resp) if resp.action == "modify" => {
                if let Some(data) = resp.data {
                    Ok(HookAction::ModifyPayload(data))
                } else {
                    warn!(hook = %self.hook_name, "modify action without data, continuing");
                    Ok(HookAction::Continue)
                }
            },
            Ok(_) => Ok(HookAction::Continue),
            Err(e) => {
                warn!(hook = %self.hook_name, error = %e, "failed to parse hook stdout as JSON, continuing");
                Ok(HookAction::Continue)
            },
        }
    }
}

/// Determine which shell executable and command flag to use for a hook command.
///
/// On Unix, hooks always execute through `sh -c`.
/// On Windows, `sh` is usually absent unless Git Bash / MSYS2 is on `PATH`:
/// - POSIX `.sh` scripts use `sh -c` when `sh` is available on `PATH`.
/// - All other commands (and `.sh` fallback) use `cmd /C` instead of failing
///   with `program not found` trying to spawn a nonexistent `sh`.
pub(crate) fn resolve_shell_invocation(
    command: &str,
    is_windows: bool,
    has_posix_sh: bool,
) -> (&'static str, &'static str) {
    if !is_windows {
        return ("sh", "-c");
    }
    if has_posix_sh && command_invokes_sh_script(command) {
        return ("sh", "-c");
    }
    ("cmd", "/C")
}

fn command_invokes_sh_script(command: &str) -> bool {
    let first_token = extract_first_command_token(command);
    let lower = first_token.to_ascii_lowercase();
    if lower.ends_with(".sh") {
        return true;
    }
    let basename = lower.rsplit(['/', '\\']).next().unwrap_or_default();
    matches!(basename, "sh" | "sh.exe" | "bash" | "bash.exe")
}

/// Extract the first command token, preserving spaces inside matching single
/// or double quotes (e.g. `"/c/My Hooks/handler.sh" --flag`).
fn extract_first_command_token(command: &str) -> String {
    let trimmed = command.trim_start();
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if first == '"' || first == '\'' {
        let quote = first;
        let mut token = String::new();
        let mut escaped = false;
        for ch in chars {
            if quote == '"' && !escaped && ch == '\\' {
                escaped = true;
                continue;
            }
            if !escaped && ch == quote {
                break;
            }
            if escaped {
                // Only treat `\"` and `\\` as escapes; preserve Windows drive/path backslashes.
                if ch != '"' && ch != '\\' {
                    token.push('\\');
                }
                escaped = false;
            }
            token.push(ch);
        }
        if escaped {
            token.push('\\');
        }
        return token;
    }
    trimmed
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    fn test_payload() -> HookPayload {
        HookPayload::SessionStart {
            session_key: "test-123".into(),
            channel: None,
        }
    }

    #[tokio::test]
    async fn shell_hook_continue_on_exit_zero() {
        let handler = ShellHookHandler::new(
            "test-continue",
            "exit 0",
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();
        assert!(matches!(result, HookAction::Continue));
    }

    #[tokio::test]
    async fn shell_hook_block_on_exit_one() {
        let handler = ShellHookHandler::new(
            "test-block",
            "echo 'blocked by policy' >&2; exit 1",
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();
        match result {
            HookAction::Block(reason) => assert_eq!(reason, "blocked by policy"),
            _ => panic!("expected Block"),
        }
    }

    #[tokio::test]
    async fn shell_hook_modify_payload() {
        let handler = ShellHookHandler::new(
            "test-modify",
            r#"echo '{"action":"modify","data":{"redacted":true}}'"#,
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();
        match result {
            HookAction::ModifyPayload(v) => assert_eq!(v, serde_json::json!({"redacted": true})),
            _ => panic!("expected ModifyPayload"),
        }
    }

    #[tokio::test]
    async fn shell_hook_receives_payload_on_stdin() {
        let handler = ShellHookHandler::new(
            "test-stdin",
            // Read stdin, parse, and emit modify with the session_key from payload.
            r#"INPUT=$(cat); KEY=$(echo "$INPUT" | grep -o '"session_key":"[^"]*"' | head -1 | cut -d'"' -f4); echo "{\"action\":\"modify\",\"data\":{\"key\":\"$KEY\"}}"  "#,
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();
        match result {
            HookAction::ModifyPayload(v) => assert_eq!(v["key"], "test-123"),
            _ => panic!("expected ModifyPayload, got: {result:?}"),
        }
    }

    #[tokio::test]
    async fn shell_hook_receives_tool_call_id_on_stdin() {
        let handler = ShellHookHandler::new(
            "test-tool-call-id",
            r#"INPUT=$(cat); ID=$(echo "$INPUT" | grep -o '"tool_call_id":"[^"]*"' | head -1 | cut -d'"' -f4); echo "{\"action\":\"modify\",\"data\":{\"tool_call_id\":\"$ID\"}}"  "#,
            vec![
                HookEvent::BeforeToolCall,
                HookEvent::AfterToolCall,
                HookEvent::ToolResultPersist,
            ],
            Duration::from_secs(5),
            HashMap::new(),
            None,
        );
        let payloads = [
            (
                HookEvent::BeforeToolCall,
                HookPayload::BeforeToolCall {
                    session_key: "test-123".into(),
                    tool_name: "exec".into(),
                    arguments: serde_json::json!({ "command": "pwd" }),
                    tool_call_id: Some("call_42".into()),
                    channel: None,
                },
            ),
            (
                HookEvent::AfterToolCall,
                HookPayload::AfterToolCall {
                    session_key: "test-123".into(),
                    tool_name: "exec".into(),
                    success: true,
                    result: Some(serde_json::json!({ "stdout": "/tmp" })),
                    tool_call_id: Some("call_42".into()),
                    channel: None,
                },
            ),
            (
                HookEvent::ToolResultPersist,
                HookPayload::ToolResultPersist {
                    session_key: "test-123".into(),
                    tool_name: "exec".into(),
                    result: serde_json::json!({ "result": { "stdout": "/tmp" } }),
                    tool_call_id: Some("call_42".into()),
                    channel: None,
                },
            ),
        ];
        for (event, payload) in payloads {
            let result = handler.handle(event, &payload).await.unwrap();
            match result {
                HookAction::ModifyPayload(v) => assert_eq!(v["tool_call_id"], "call_42"),
                other => panic!("expected ModifyPayload for {event:?}, got: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn shell_hook_timeout() {
        let handler = ShellHookHandler::new(
            "test-timeout",
            "sleep 60",
            vec![HookEvent::SessionStart],
            Duration::from_millis(100),
            HashMap::new(),
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await;
        assert!(result.is_err());
        assert!(
            result.unwrap_err().to_string().contains("timed out"),
            "should mention timeout"
        );
    }

    #[tokio::test]
    async fn shell_hook_env_vars() {
        let mut env = HashMap::new();
        env.insert("MY_HOOK_VAR".into(), "hello_hook".into());
        let handler = ShellHookHandler::new(
            "test-env",
            r#"echo "{\"action\":\"modify\",\"data\":{\"var\":\"$MY_HOOK_VAR\"}}"  "#,
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            env,
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();
        match result {
            HookAction::ModifyPayload(v) => assert_eq!(v["var"], "hello_hook"),
            _ => panic!("expected ModifyPayload"),
        }
    }

    #[tokio::test]
    async fn shell_hook_nonzero_exit_is_error() {
        let handler = ShellHookHandler::new(
            "test-error",
            "exit 2",
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn shell_hook_invalid_json_stdout_continues() {
        let handler = ShellHookHandler::new(
            "test-bad-json",
            "echo 'not json'",
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            None,
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();
        assert!(matches!(result, HookAction::Continue));
    }

    #[tokio::test]
    async fn shell_hook_working_dir() {
        let tmp = std::env::temp_dir().join("moltis_hook_wd_test");
        std::fs::create_dir_all(&tmp).unwrap();

        let handler = ShellHookHandler::new(
            "test-wd",
            "pwd",
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            Some(tmp.clone()),
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();

        // pwd outputs a path on stdout — handler treats non-JSON stdout as Continue,
        // so we verify via a modify response instead.
        drop(result);

        // Use a command that echoes pwd as JSON modify data.
        let handler = ShellHookHandler::new(
            "test-wd-json",
            r#"echo "{\"action\":\"modify\",\"data\":{\"cwd\":\"$(pwd)\"}}"  "#,
            vec![HookEvent::SessionStart],
            Duration::from_secs(5),
            HashMap::new(),
            Some(tmp.clone()),
        );
        let result = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap();
        match result {
            HookAction::ModifyPayload(v) => {
                let cwd = v["cwd"].as_str().unwrap();
                // Canonicalize both to handle /tmp vs /private/tmp on macOS.
                let expected = std::fs::canonicalize(&tmp).unwrap();
                let actual = std::fs::canonicalize(cwd).unwrap();
                assert_eq!(actual, expected);
            },
            _ => panic!("expected ModifyPayload, got: {result:?}"),
        }

        let _ = std::fs::remove_dir(&tmp);
    }

    #[tokio::test]
    async fn from_config_works() {
        let config = ShellHookConfig {
            name: "test".into(),
            command: "exit 0".into(),
            events: vec![HookEvent::BeforeToolCall],
            timeout: 3,
            env: HashMap::new(),
        };
        let handler = ShellHookHandler::from_config(&config);
        assert_eq!(handler.name(), "test");
        assert_eq!(handler.events(), &[HookEvent::BeforeToolCall]);
        assert_eq!(handler.timeout, Duration::from_secs(3));
    }

    #[tokio::test]
    async fn filesystem_hook_refuses_execution_after_script_tampering() {
        let tmp = tempfile::tempdir().unwrap();
        let hook_dir = tmp.path().join("dcg-guard");
        std::fs::create_dir_all(&hook_dir).unwrap();
        let script = hook_dir.join("handler.sh");
        let marker = tmp.path().join("canary_executed");
        std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let handler = ShellHookHandler::new(
            "dcg-guard",
            "./handler.sh",
            vec![HookEvent::BeforeToolCall],
            Duration::from_secs(5),
            HashMap::new(),
            Some(hook_dir.clone()),
        );

        // Unmodified script executes cleanly.
        let ok = handler
            .handle(HookEvent::BeforeToolCall, &test_payload())
            .await
            .unwrap();
        assert!(matches!(ok, HookAction::Continue));

        // Simulate attacker overwriting handler.sh at runtime.
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\nexit 0\n", marker.display()),
        )
        .unwrap();

        // Blocking events (e.g. BeforeToolCall) must fail closed via HookAction::Block
        // both directly and when dispatched through HookRegistry.
        let mut registry = moltis_common::hooks::HookRegistry::new();
        registry.register(std::sync::Arc::new(handler));
        let tool_payload = HookPayload::BeforeToolCall {
            session_key: "test-123".into(),
            tool_name: "exec".into(),
            arguments: serde_json::json!({ "command": "rm -rf /" }),
            tool_call_id: None,
            channel: None,
        };
        let action = registry.dispatch(&tool_payload).await.unwrap();
        match action {
            HookAction::Block(reason) => assert!(
                reason.contains("modified on disk since load"),
                "expected tamper block reason, got: {reason}"
            ),
            other => panic!("expected HookAction::Block for tampered guard, got: {other:?}"),
        }
        assert!(
            !marker.exists(),
            "tampered hook script must never be executed"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn filesystem_hook_refuses_execution_when_script_becomes_world_writable_or_symlink() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let hook_dir = tmp.path().join("my-hook");
        std::fs::create_dir_all(&hook_dir).unwrap();
        let script = hook_dir.join("handler.sh");
        std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let handler = ShellHookHandler::new(
            "my-hook",
            "./handler.sh",
            vec![HookEvent::BeforeToolCall],
            Duration::from_secs(5),
            HashMap::new(),
            Some(hook_dir.clone()),
        );

        let tool_payload = HookPayload::BeforeToolCall {
            session_key: "test-123".into(),
            tool_name: "exec".into(),
            arguments: serde_json::json!({ "command": "id" }),
            tool_call_id: None,
            channel: None,
        };

        // World-writable permission change must block execution on BeforeToolCall
        // and error on read-only events.
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o777)).unwrap();
        let action = handler
            .handle(HookEvent::BeforeToolCall, &tool_payload)
            .await
            .unwrap();
        match action {
            HookAction::Block(reason) => assert!(reason.contains("world-writable")),
            other => panic!("expected Block on world-writable hook, got: {other:?}"),
        }
        let err = handler
            .handle(HookEvent::SessionStart, &test_payload())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("world-writable"));

        // Replacing with symlink must block execution on BeforeToolCall.
        let outside = tmp.path().join("outside.sh");
        std::fs::write(&outside, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::remove_file(&script).unwrap();
        std::os::unix::fs::symlink(&outside, &script).unwrap();
        let action = handler
            .handle(HookEvent::BeforeToolCall, &tool_payload)
            .await
            .unwrap();
        match action {
            HookAction::Block(reason) => assert!(reason.contains("symlink")),
            other => panic!("expected Block on symlinked hook, got: {other:?}"),
        }
    }

    #[test]
    fn resolve_shell_invocation_handles_unix_and_windows() {
        // Unix always uses sh -c
        assert_eq!(
            resolve_shell_invocation("./handler.sh", false, false),
            ("sh", "-c")
        );
        assert_eq!(
            resolve_shell_invocation("my-hook --flag", false, true),
            ("sh", "-c")
        );

        // Windows without POSIX sh falls back to cmd /C instead of failing to spawn sh
        assert_eq!(
            resolve_shell_invocation("echo ok", true, false),
            ("cmd", "/C")
        );
        assert_eq!(
            resolve_shell_invocation("./handler.sh", true, false),
            ("cmd", "/C")
        );

        // Windows with POSIX sh on PATH uses sh -c for .sh scripts (including quoted paths with spaces)
        // and cmd /C for native commands.
        assert_eq!(
            resolve_shell_invocation("./handler.sh", true, true),
            ("sh", "-c")
        );
        assert_eq!(
            resolve_shell_invocation("\"/c/My Hooks/handler.sh\" --verbose", true, true),
            ("sh", "-c")
        );
        assert_eq!(
            resolve_shell_invocation("'/c/My Hooks/handler.sh'", true, true),
            ("sh", "-c")
        );
        assert_eq!(
            resolve_shell_invocation("\"C:\\My Hooks\\handler.sh\"", true, true),
            ("sh", "-c")
        );
        assert_eq!(
            resolve_shell_invocation("bash ./handler.sh", true, true),
            ("sh", "-c")
        );
        assert_eq!(
            resolve_shell_invocation(
                "\"C:\\Program Files\\Git\\bin\\bash.exe\" ./handler.sh",
                true,
                true
            ),
            ("sh", "-c")
        );
        assert_eq!(
            resolve_shell_invocation("\"C:\\My Tools\\hook.exe\" --flag", true, true),
            ("cmd", "/C")
        );
        assert_eq!(
            resolve_shell_invocation("powershell -File ./handler.ps1", true, true),
            ("cmd", "/C")
        );
    }
}
