use std::sync::Arc;

#[cfg(feature = "metrics")]
use std::time::Instant;

use {
    async_trait::async_trait,
    serde::{Deserialize, Serialize},
    tracing::{debug, info, warn},
};

#[cfg(feature = "metrics")]
use moltis_metrics::{counter, histogram, labels, tools as tools_metrics};

use moltis_agents::tool_registry::AgentTool;

use crate::{
    approval::{ApprovalAction, ApprovalDecision, ApprovalManager},
    exec::{ApprovalBroadcaster, ExecOpts},
    sandbox::{Sandbox, SandboxId, SandboxRouter},
};

/// Regex pattern for valid tmux session names: only `[a-zA-Z0-9_-]`.
fn is_valid_session_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Generate a short unique session name.
fn generate_session_name() -> String {
    let id = uuid::Uuid::new_v4();
    // Use first 8 hex chars for brevity.
    format!("proc-{}", &id.simple().to_string()[..8])
}

/// Actions supported by the process tool.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum ProcessAction {
    /// Start a command in a new tmux session.
    Start {
        command: String,
        #[serde(default)]
        session_name: Option<String>,
    },
    /// Capture current visible terminal output.
    Poll { session_name: String },
    /// Send keystrokes to a session (e.g. `q`, `Enter`, `C-c`).
    SendKeys { session_name: String, keys: String },
    /// Paste text into a session via tmux buffer.
    Paste { session_name: String, text: String },
    /// Kill a tmux session.
    Kill { session_name: String },
    /// List active tmux sessions.
    List,
}

/// Result returned from a process tool action.
#[derive(Debug, Clone, Serialize)]
struct ProcessResult {
    /// Whether the action succeeded.
    success: bool,
    /// The tmux session name (for start/poll/send_keys/paste/kill).
    #[serde(skip_serializing_if = "Option::is_none")]
    session_name: Option<String>,
    /// Captured terminal output (for poll) or command output.
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    /// Error message if the action failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl ProcessResult {
    fn ok(session_name: Option<String>, output: Option<String>) -> Self {
        Self {
            success: true,
            session_name,
            output,
            error: None,
        }
    }

    fn err(msg: impl Into<String>) -> Self {
        Self {
            success: false,
            session_name: None,
            output: None,
            error: Some(msg.into()),
        }
    }
}

enum ExecutionTarget {
    IsolatedSandbox {
        id: SandboxId,
        backend: Arc<dyn Sandbox>,
        image: String,
    },
    HostViaBackend {
        id: SandboxId,
        backend: Arc<dyn Sandbox>,
        image: String,
    },
    HostDirect,
}

impl ExecutionTarget {
    fn runs_on_host(&self) -> bool {
        !matches!(self, Self::IsolatedSandbox { .. })
    }
}

/// Tool for managing interactive/TUI processes via tmux inside the sandbox.
///
/// The LLM can start long-running or interactive programs (htop, vim, etc.)
/// in named tmux sessions, poll their output, send keystrokes, paste text,
/// and kill them.
#[derive(Default)]
pub struct ProcessTool {
    sandbox_router: Option<Arc<SandboxRouter>>,
    approval_manager: Option<Arc<ApprovalManager>>,
    broadcaster: Option<Arc<dyn ApprovalBroadcaster>>,
    fs_deny_policy: Option<Arc<crate::exec::ExecFsDenyPolicy>>,
}

impl ProcessTool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach a sandbox router for per-session dynamic sandbox resolution.
    pub fn with_sandbox_router(mut self, router: Arc<SandboxRouter>) -> Self {
        self.sandbox_router = Some(router);
        self
    }

    /// Attach approval gating for non-sandboxed (host) tmux execution.
    pub fn with_approval(
        mut self,
        manager: Arc<ApprovalManager>,
        broadcaster: Arc<dyn ApprovalBroadcaster>,
    ) -> Self {
        self.approval_manager = Some(manager);
        self.broadcaster = Some(broadcaster);
        self
    }

    /// Attach an argv-based path deny policy (`[tools.exec].fs_deny_paths`) for
    /// container-less host tmux execution.
    pub fn with_fs_deny_policy(mut self, policy: Arc<crate::exec::ExecFsDenyPolicy>) -> Self {
        self.fs_deny_policy = Some(policy);
        self
    }

    fn check_host_fs_policy(
        &self,
        target: &ExecutionTarget,
        inner_command: Option<&str>,
    ) -> anyhow::Result<()> {
        if target.runs_on_host()
            && self
                .sandbox_router
                .as_ref()
                .is_some_and(|r| !r.config().fs_allow_paths.is_empty())
        {
            return Err(anyhow::anyhow!(
                "host tmux process tool is disabled when tools.exec.sandbox.fs_allow_paths is \
                 configured because tmux delegates execution to a persistent server daemon \
                 outside per-command Landlock confinement; use the exec tool or a container \
                 sandbox instead"
            ));
        }
        let (Some(policy), Some(cmd)) = (&self.fs_deny_policy, inner_command) else {
            return Ok(());
        };
        let child_home = match target {
            ExecutionTarget::HostViaBackend { backend, .. }
                if backend.backend_name() == "restricted-host" =>
            {
                Some(std::path::PathBuf::from("/tmp"))
            },
            _ => moltis_config::home_dir(),
        };
        policy.check_with_home(cmd, None, child_home.as_deref())?;
        Ok(())
    }

    async fn resolve_target(&self, session_key: &str) -> ExecutionTarget {
        if let Some(ref router) = self.sandbox_router
            && router.is_sandboxed(session_key).await
        {
            let id = router.sandbox_id_for(session_key);
            let backend = router.resolve_backend(session_key).await;
            let image = router
                .resolve_image_for_backend_nowait(session_key, None, backend.backend_name())
                .await;
            if backend.provides_fs_isolation() {
                return ExecutionTarget::IsolatedSandbox { id, backend, image };
            }
            return ExecutionTarget::HostViaBackend { id, backend, image };
        }
        ExecutionTarget::HostDirect
    }

    /// Gate unsandboxed/host execution through the approval manager.
    ///
    /// Fails closed when no approval manager is attached so non-container
    /// sessions can never spawn host commands without approval.
    async fn require_host_approval(
        &self,
        approval_command: &str,
        inner_command: Option<&str>,
        session_key: &str,
    ) -> anyhow::Result<()> {
        let Some(manager) = &self.approval_manager else {
            return Err(anyhow::anyhow!(
                "host process execution denied: no approval manager configured; \
                 enable sandbox or configure exec approval"
            ));
        };

        let inner_needs = if let Some(inner) = inner_command {
            manager.check_command(inner).await? == ApprovalAction::NeedsApproval
        } else {
            false
        };
        let outer_needs =
            manager.check_command(approval_command).await? == ApprovalAction::NeedsApproval;

        if !inner_needs && !outer_needs {
            return Ok(());
        }

        info!(
            command_bytes = approval_command.len(),
            session_key, "host process command needs approval, waiting..."
        );
        let (request_id, receiver) = manager
            .create_request(approval_command, Some(session_key))
            .await;
        if let Some(broadcaster) = &self.broadcaster
            && let Err(error) = broadcaster
                .broadcast_request(&request_id, approval_command, Some(session_key))
                .await
        {
            warn!(%error, "failed to broadcast process approval request");
        }

        match manager.wait_for_decision(receiver).await {
            ApprovalDecision::Approved => {
                info!(
                    command_bytes = approval_command.len(),
                    "host process command approved"
                );
                Ok(())
            },
            ApprovalDecision::Denied => Err(anyhow::anyhow!(
                "process command denied by user: {approval_command}"
            )),
            ApprovalDecision::Timeout => Err(anyhow::anyhow!(
                "approval timed out for process command: {approval_command}"
            )),
        }
    }

    /// Run a tmux command against the resolved execution target.
    async fn run_tmux_with_target(
        &self,
        target: &ExecutionTarget,
        tmux_args: &str,
        timeout_secs: u64,
    ) -> anyhow::Result<crate::exec::ExecResult> {
        self.check_host_fs_policy(target, None)?;
        let command = format!("tmux {tmux_args}");
        let working_dir = if target.runs_on_host() {
            let dir = moltis_config::home_dir().unwrap_or_else(moltis_config::data_dir);
            dir.is_dir().then_some(dir)
        } else {
            Some(std::path::PathBuf::from("/home/sandbox"))
        };
        let opts = ExecOpts {
            timeout: std::time::Duration::from_secs(timeout_secs),
            working_dir,
            ..Default::default()
        };

        match target {
            ExecutionTarget::IsolatedSandbox { id, backend, image } => {
                backend.ensure_ready(id, Some(image)).await?;
                if !backend.provides_fs_isolation() {
                    return Err(anyhow::anyhow!(
                        "sandbox backend changed isolation mode during preparation; retry the command"
                    ));
                }
                Ok(backend.exec(id, &command, &opts).await?)
            },
            ExecutionTarget::HostViaBackend { id, backend, image } => {
                backend.ensure_ready(id, Some(image)).await?;
                Ok(backend.exec(id, &command, &opts).await?)
            },
            ExecutionTarget::HostDirect => Ok(crate::exec::exec_command(&command, &opts).await?),
        }
    }

    /// Resolve the sandbox ID for a session key (for logging).
    fn sandbox_id_for(&self, session_key: &str) -> Option<SandboxId> {
        self.sandbox_router
            .as_ref()
            .map(|r| r.sandbox_id_for(session_key))
    }

    async fn handle_start(
        &self,
        session_key: &str,
        command: &str,
        session_name: Option<&str>,
    ) -> ProcessResult {
        // Treat empty strings as "not provided" — LLMs often send "" instead of omitting.
        let name = match session_name.filter(|n| !n.is_empty()) {
            Some(n) => {
                if !is_valid_session_name(n) {
                    return ProcessResult::err(
                        "invalid session_name: only [a-zA-Z0-9_-] allowed, max 64 chars",
                    );
                }
                n.to_string()
            },
            None => generate_session_name(),
        };

        // Escape single quotes in the command for safe shell embedding.
        let escaped_command = command.replace('\'', "'\\''");
        let tmux_cmd = format!("new-session -d -s '{name}' -x 200 -y 50 '{escaped_command}'");

        let target = self.resolve_target(session_key).await;
        if target.runs_on_host() {
            if let Err(e) = self.check_host_fs_policy(&target, Some(command)) {
                return ProcessResult::err(format!("failed to start tmux session: {e}"));
            }
            let approval_cmd = format!("tmux {tmux_cmd}");
            if let Err(e) = self
                .require_host_approval(&approval_cmd, Some(command), session_key)
                .await
            {
                return ProcessResult::err(format!("failed to start tmux session: {e}"));
            }
        }

        match self.run_tmux_with_target(&target, &tmux_cmd, 10).await {
            Ok(result) if result.exit_code == 0 => {
                info!(session_name = %name, command, "tmux session started");
                ProcessResult::ok(Some(name), Some("session started".into()))
            },
            Ok(result) => {
                let err_output = if !result.stderr.is_empty() {
                    result.stderr
                } else {
                    result.stdout
                };
                warn!(session_name = %name, %err_output, "tmux start failed");
                ProcessResult::err(format!("tmux start failed: {err_output}"))
            },
            Err(e) => ProcessResult::err(format!("failed to start tmux session: {e}")),
        }
    }

    async fn handle_poll(&self, session_key: &str, session_name: &str) -> ProcessResult {
        if !is_valid_session_name(session_name) {
            return ProcessResult::err(
                "invalid session_name: only [a-zA-Z0-9_-] allowed, max 64 chars",
            );
        }

        let tmux_cmd = format!("capture-pane -t '{session_name}' -p");
        let target = self.resolve_target(session_key).await;
        if target.runs_on_host() {
            let approval_cmd = format!("tmux {tmux_cmd}");
            if let Err(e) = self
                .require_host_approval(&approval_cmd, None, session_key)
                .await
            {
                return ProcessResult::err(format!("failed to poll session: {e}"));
            }
        }

        match self.run_tmux_with_target(&target, &tmux_cmd, 10).await {
            Ok(result) if result.exit_code == 0 => {
                ProcessResult::ok(Some(session_name.into()), Some(result.stdout))
            },
            Ok(result) => {
                let err = if !result.stderr.is_empty() {
                    result.stderr
                } else {
                    result.stdout
                };
                ProcessResult::err(format!("poll failed: {err}"))
            },
            Err(e) => ProcessResult::err(format!("failed to poll session: {e}")),
        }
    }

    async fn handle_send_keys(
        &self,
        session_key: &str,
        session_name: &str,
        keys: &str,
    ) -> ProcessResult {
        if !is_valid_session_name(session_name) {
            return ProcessResult::err(
                "invalid session_name: only [a-zA-Z0-9_-] allowed, max 64 chars",
            );
        }

        // tmux send-keys accepts key names like Enter, C-c, etc.
        // Escape single quotes in key strings.
        let escaped_keys = keys.replace('\'', "'\\''");
        let tmux_cmd = format!("send-keys -t '{session_name}' '{escaped_keys}'");
        let target = self.resolve_target(session_key).await;
        if target.runs_on_host() {
            if let Err(e) = self.check_host_fs_policy(&target, Some(keys)) {
                return ProcessResult::err(format!("failed to send keys: {e}"));
            }
            let approval_cmd = format!("tmux {tmux_cmd}");
            if let Err(e) = self
                .require_host_approval(&approval_cmd, Some(keys), session_key)
                .await
            {
                return ProcessResult::err(format!("failed to send keys: {e}"));
            }
        }

        match self.run_tmux_with_target(&target, &tmux_cmd, 10).await {
            Ok(result) if result.exit_code == 0 => {
                debug!(session_name, keys, "keys sent");
                ProcessResult::ok(Some(session_name.into()), Some("keys sent".into()))
            },
            Ok(result) => {
                let err = if !result.stderr.is_empty() {
                    result.stderr
                } else {
                    result.stdout
                };
                ProcessResult::err(format!("send_keys failed: {err}"))
            },
            Err(e) => ProcessResult::err(format!("failed to send keys: {e}")),
        }
    }

    async fn handle_paste(
        &self,
        session_key: &str,
        session_name: &str,
        text: &str,
    ) -> ProcessResult {
        if !is_valid_session_name(session_name) {
            return ProcessResult::err(
                "invalid session_name: only [a-zA-Z0-9_-] allowed, max 64 chars",
            );
        }

        // Use tmux set-buffer + paste-buffer to avoid shell interpolation.
        let escaped_text = text.replace('\'', "'\\''");
        let set_cmd = format!("set-buffer '{escaped_text}'");
        let paste_cmd = format!("paste-buffer -t '{session_name}'");

        let target = self.resolve_target(session_key).await;
        if target.runs_on_host() {
            if let Err(e) = self.check_host_fs_policy(&target, Some(text)) {
                return ProcessResult::err(format!("failed to paste: {e}"));
            }
            let approval_cmd = format!("tmux {set_cmd} && tmux {paste_cmd}");
            if let Err(e) = self
                .require_host_approval(&approval_cmd, Some(text), session_key)
                .await
            {
                return ProcessResult::err(format!("failed to paste: {e}"));
            }
        }

        match self.run_tmux_with_target(&target, &set_cmd, 10).await {
            Ok(result) if result.exit_code == 0 => {
                // Now paste the buffer into the target session.
                match self.run_tmux_with_target(&target, &paste_cmd, 10).await {
                    Ok(r) if r.exit_code == 0 => {
                        debug!(session_name, "text pasted");
                        ProcessResult::ok(Some(session_name.into()), Some("text pasted".into()))
                    },
                    Ok(r) => {
                        let err = if !r.stderr.is_empty() {
                            r.stderr
                        } else {
                            r.stdout
                        };
                        ProcessResult::err(format!("paste-buffer failed: {err}"))
                    },
                    Err(e) => ProcessResult::err(format!("failed to paste: {e}")),
                }
            },
            Ok(result) => {
                let err = if !result.stderr.is_empty() {
                    result.stderr
                } else {
                    result.stdout
                };
                ProcessResult::err(format!("set-buffer failed: {err}"))
            },
            Err(e) => ProcessResult::err(format!("failed to set buffer: {e}")),
        }
    }

    async fn handle_kill(&self, session_key: &str, session_name: &str) -> ProcessResult {
        if !is_valid_session_name(session_name) {
            return ProcessResult::err(
                "invalid session_name: only [a-zA-Z0-9_-] allowed, max 64 chars",
            );
        }

        let tmux_cmd = format!("kill-session -t '{session_name}'");
        let target = self.resolve_target(session_key).await;
        if target.runs_on_host() {
            let approval_cmd = format!("tmux {tmux_cmd}");
            if let Err(e) = self
                .require_host_approval(&approval_cmd, None, session_key)
                .await
            {
                return ProcessResult::err(format!("failed to kill session: {e}"));
            }
        }

        match self.run_tmux_with_target(&target, &tmux_cmd, 10).await {
            Ok(result) if result.exit_code == 0 => {
                info!(session_name, "tmux session killed");
                ProcessResult::ok(Some(session_name.into()), Some("session killed".into()))
            },
            Ok(result) => {
                let err = if !result.stderr.is_empty() {
                    result.stderr
                } else {
                    result.stdout
                };
                ProcessResult::err(format!("kill failed: {err}"))
            },
            Err(e) => ProcessResult::err(format!("failed to kill session: {e}")),
        }
    }

    async fn handle_list(&self, session_key: &str) -> ProcessResult {
        let target = self.resolve_target(session_key).await;
        if target.runs_on_host()
            && let Err(e) = self
                .require_host_approval("tmux list-sessions", None, session_key)
                .await
        {
            return ProcessResult::err(format!("failed to list sessions: {e}"));
        }

        match self
            .run_tmux_with_target(&target, "list-sessions", 10)
            .await
        {
            Ok(result) if result.exit_code == 0 => ProcessResult::ok(None, Some(result.stdout)),
            Ok(result) => {
                // "no server running" is normal when there are no sessions.
                let output = if !result.stderr.is_empty() {
                    &result.stderr
                } else {
                    &result.stdout
                };
                if output.contains("no server running") || output.contains("no sessions") {
                    ProcessResult::ok(None, Some("no active sessions".into()))
                } else {
                    ProcessResult::err(format!("list failed: {output}"))
                }
            },
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("no server running") {
                    ProcessResult::ok(None, Some("no active sessions".into()))
                } else {
                    ProcessResult::err(format!("failed to list sessions: {e}"))
                }
            },
        }
    }
}

#[async_trait]
impl AgentTool for ProcessTool {
    fn name(&self) -> &str {
        "process"
    }

    fn description(&self) -> &str {
        "Manage interactive terminal processes (TUI apps, REPLs, long-running commands) \
         via tmux sessions in the sandbox. Actions: start, poll, send_keys, paste, kill, list."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["start", "poll", "send_keys", "paste", "kill", "list"],
                    "description": "The action to perform"
                },
                "command": {
                    "type": "string",
                    "description": "The command to run (for 'start' action)"
                },
                "session_name": {
                    "type": "string",
                    "description": "Tmux session name. Auto-generated if omitted for 'start'. Required for poll/send_keys/paste/kill."
                },
                "keys": {
                    "type": "string",
                    "description": "Keystrokes to send (for 'send_keys'). Examples: 'q', 'Enter', 'C-c', 'Up'"
                },
                "text": {
                    "type": "string",
                    "description": "Text to paste into the session (for 'paste' action)"
                }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        #[cfg(feature = "metrics")]
        let start = Instant::now();

        let session_key = params
            .get("_session_key")
            .and_then(|v| v.as_str())
            .unwrap_or("main");

        let action: ProcessAction = match serde_json::from_value(params.clone()) {
            Ok(a) => a,
            Err(e) => {
                let result = ProcessResult::err(format!("invalid parameters: {e}"));
                return Ok(serde_json::to_value(&result)?);
            },
        };

        let action_label = match &action {
            ProcessAction::Start { .. } => "start",
            ProcessAction::Poll { .. } => "poll",
            ProcessAction::SendKeys { .. } => "send_keys",
            ProcessAction::Paste { .. } => "paste",
            ProcessAction::Kill { .. } => "kill",
            ProcessAction::List => "list",
        };

        debug!(
            action = action_label,
            sandbox_id = ?self.sandbox_id_for(session_key),
            "process tool invoked"
        );

        let result = match action {
            ProcessAction::Start {
                command,
                session_name,
            } => {
                self.handle_start(session_key, &command, session_name.as_deref())
                    .await
            },
            ProcessAction::Poll { session_name } => {
                self.handle_poll(session_key, &session_name).await
            },
            ProcessAction::SendKeys { session_name, keys } => {
                self.handle_send_keys(session_key, &session_name, &keys)
                    .await
            },
            ProcessAction::Paste { session_name, text } => {
                self.handle_paste(session_key, &session_name, &text).await
            },
            ProcessAction::Kill { session_name } => {
                self.handle_kill(session_key, &session_name).await
            },
            ProcessAction::List => self.handle_list(session_key).await,
        };

        info!(
            action = action_label,
            success = result.success,
            "process tool completed"
        );

        #[cfg(feature = "metrics")]
        {
            let duration = start.elapsed().as_secs_f64();
            counter!(
                tools_metrics::EXECUTIONS_TOTAL,
                labels::TOOL => "process".to_string(),
                labels::SUCCESS => result.success.to_string()
            )
            .increment(1);

            histogram!(
                tools_metrics::EXECUTION_DURATION_SECONDS,
                labels::TOOL => "process".to_string()
            )
            .record(duration);

            if !result.success {
                counter!(
                    tools_metrics::EXECUTION_ERRORS_TOTAL,
                    labels::TOOL => "process".to_string()
                )
                .increment(1);
            }
        }

        Ok(serde_json::to_value(&result)?)
    }
}

#[cfg(test)]
#[path = "process_tests.rs"]
mod tests;
