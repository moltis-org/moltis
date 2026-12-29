//! Route command execution to a remote node or SSH target.
//!
//! When `tools.exec.host = "node"`, the gateway parses commands into process arguments and forwards them to a
//! connected headless node via `node.invoke`. When `tools.exec.host = "ssh"`,
//! it forwards commands through the system `ssh` client using a configured
//! target alias or `user@host`.

use std::{
    collections::HashMap,
    io::Write,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use {
    async_trait::async_trait,
    secrecy::ExposeSecret,
    tokio::{io::AsyncReadExt, process::Command},
    tracing::warn,
};

use crate::{
    auth::{CredentialStore, SshAuthMode, SshResolvedTarget},
    state::GatewayState,
};

use {
    moltis_protocol::{SystemExecReply, SystemExecRequest, filter_remote_env},
    moltis_tools::nodes::{NodeInfo, NodeInfoProvider, NodeProviderInfo},
};

pub use moltis_protocol::SYSTEM_EXEC_COMMAND;

/// Result of a remote command execution on a node.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct NodeExecResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// SSH node ID prefix.
pub const SSH_ID_PREFIX: &str = "ssh:";

/// SSH target ID prefix.
pub const SSH_TARGET_ID_PREFIX: &str = "ssh:target:";

pub fn ssh_node_id(target: &str) -> String {
    format!("{SSH_ID_PREFIX}{target}")
}

pub fn ssh_stored_node_id(id: i64) -> String {
    format!("{SSH_TARGET_ID_PREFIX}{id}")
}

pub fn ssh_target_matches(node_ref: &str, target: &str) -> bool {
    node_ref == "ssh" || node_ref == target || node_ref.strip_prefix(SSH_ID_PREFIX) == Some(target)
}

pub fn filter_env(env: &HashMap<String, String>) -> HashMap<String, String> {
    filter_remote_env(env)
}

/// Detect unquoted shell control syntax (pipes, logical chains, command
/// separators, redirects, or backgrounding) in a command intended for direct
/// structured execution on a paired remote node.
///
/// Characters inside single quotes, double quotes, or preceded by an unquoted
/// backslash escape are treated as literal arguments and ignored.
fn detect_unquoted_shell_operator(command: &str) -> Option<&'static str> {
    let bytes = command.as_bytes();
    let mut i = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut token_start = 0;
    let mut token_has_quotes = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }

        // Unquoted context.
        if i == token_start
            && let Some(op) = leading_unquoted_redirect(&command[i..])
        {
            return Some(op);
        }
        match b {
            b'\\' => {
                token_has_quotes = true;
                i += if i + 1 < bytes.len() {
                    2
                } else {
                    1
                };
                continue;
            },
            b'\'' => {
                in_single = true;
                token_has_quotes = true;
                i += 1;
                continue;
            },
            b'"' => {
                in_double = true;
                token_has_quotes = true;
                i += 1;
                continue;
            },
            b if b.is_ascii_whitespace() => {
                if let Some(op) = check_unquoted_token(&command[token_start..i], token_has_quotes) {
                    return Some(op);
                }
                i += 1;
                token_start = i;
                token_has_quotes = false;
                continue;
            },
            b'&' if i + 1 < bytes.len() && bytes[i + 1] == b'&' => return Some("&&"),
            b'|' if i + 1 < bytes.len() && bytes[i + 1] == b'|' => return Some("||"),
            b'|' => return Some("|"),
            b'>' if i + 1 < bytes.len() && bytes[i + 1] == b'>' => return Some(">>"),
            b'>' => return Some(">"),
            b'<' if i + 2 < bytes.len() && bytes[i + 1] == b'<' && bytes[i + 2] == b'<' => {
                return Some("<<<");
            },
            b'<' if i + 1 < bytes.len() && bytes[i + 1] == b'<' => return Some("<<"),
            b'<' => return Some("<"),
            b';' => {
                // Reject standalone `;` or trailing `;` (e.g. `ls; pwd`), while
                // allowing mid-word `;` like `--format=%H;%s`.
                let at_token_end = i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace();
                if at_token_end {
                    return Some(";");
                }
            },
            _ => {},
        }
        i += 1;
    }

    if !in_single && !in_double {
        return check_unquoted_token(&command[token_start..], token_has_quotes);
    }
    None
}

fn leading_unquoted_redirect(rest: &str) -> Option<&'static str> {
    [
        "2>&1", "1>&2", "&>>", "&>", "2>>", "2>", "1>>", "1>", "<<<", "<<", "<", ">>", ">",
    ]
    .into_iter()
    .find(|&op| rest.starts_with(op))
}

fn check_unquoted_token(token: &str, has_quotes_or_escapes: bool) -> Option<&'static str> {
    if token.is_empty() || has_quotes_or_escapes {
        return None;
    }
    match token {
        "&&" => Some("&&"),
        "||" => Some("||"),
        "|" => Some("|"),
        ";" => Some(";"),
        "&" => Some("&"),
        _ => None,
    }
}

fn parse_remote_command(command: &str) -> anyhow::Result<(String, Vec<String>)> {
    if let Some(op) = detect_unquoted_shell_operator(command) {
        anyhow::bail!(
            "paired node execution does not use a shell; unquoted shell operator '{op}' is not \
             supported (run a single allowlisted program directly, use 'working_dir' instead of \
             'cd', or quote literal arguments)"
        );
    }
    let words = shell_words::split(command)?;
    let (program, args) = words
        .split_first()
        .ok_or_else(|| anyhow::anyhow!("node command must not be empty"))?;
    if program == "cd" {
        anyhow::bail!(
            "paired node execution does not use a shell; 'cd' is a shell builtin — pass \
             'working_dir' instead"
        );
    }
    Ok((program.clone(), args.to_vec()))
}

pub(crate) fn ssh_node_info(target: &str) -> NodeInfo {
    NodeInfo {
        node_id: ssh_node_id(target),
        display_name: Some(format!("SSH: {target}")),
        platform: "ssh".to_string(),
        capabilities: vec!["system.run".to_string()],
        commands: vec!["system.run".to_string()],
        remote_ip: None,
        mem_total: None,
        mem_available: None,
        cpu_count: None,
        cpu_usage: None,
        uptime_secs: None,
        services: vec!["ssh".to_string()],
        telemetry_stale: false,
        disk_total: None,
        disk_available: None,
        runtimes: Vec::new(),
        providers: Vec::new(),
    }
}

fn ssh_target_node_info(target: &SshResolvedTarget) -> NodeInfo {
    let auth_service = match target.auth_mode {
        SshAuthMode::System => "ssh-system",
        SshAuthMode::Managed => "ssh-managed",
    };
    NodeInfo {
        node_id: ssh_stored_node_id(target.id),
        display_name: Some(format!("SSH: {}", target.label)),
        platform: "ssh".to_string(),
        capabilities: vec!["system.run".to_string()],
        commands: vec!["system.run".to_string()],
        remote_ip: None,
        mem_total: None,
        mem_available: None,
        cpu_count: None,
        cpu_usage: None,
        uptime_secs: None,
        services: vec!["ssh".to_string(), auth_service.to_string()],
        telemetry_stale: false,
        disk_total: None,
        disk_available: None,
        runtimes: Vec::new(),
        providers: Vec::new(),
    }
}

/// Forward a command to a connected node as a structured process invocation.
///
/// Uses `node.invoke` internally with `system.exec.v1` as the command.
/// Returns the stdout/stderr/exit_code from the remote execution.
pub async fn exec_on_node(
    state: &Arc<GatewayState>,
    node_id: &str,
    command: &str,
    timeout_secs: u64,
    cwd: Option<&str>,
    env: Option<&HashMap<String, String>>,
) -> anyhow::Result<NodeExecResult> {
    let (program, args) = parse_remote_command(command)?;
    let request =
        SystemExecRequest::for_host(program, args, cwd, env, Duration::from_secs(timeout_secs));

    // Look up node connection.
    let conn_id = {
        let inner = state.inner.read().await;
        let node = inner
            .nodes
            .get(node_id)
            .ok_or_else(|| anyhow::anyhow!("node '{node_id}' not connected"))?;
        if !node
            .commands
            .iter()
            .any(|command| command == SYSTEM_EXEC_COMMAND)
        {
            anyhow::bail!("node '{node_id}' does not support secure structured execution");
        }
        node.conn_id.clone()
    };

    // Build and send the invoke request.
    let invoke_id = uuid::Uuid::new_v4().to_string();
    let invoke_event = moltis_protocol::EventFrame::new(
        "node.invoke.request",
        serde_json::json!({
            "invokeId": invoke_id,
            "command": SYSTEM_EXEC_COMMAND,
            "args": request,
        }),
        state.next_seq(),
    );
    let event_json = serde_json::to_string(&invoke_event)?;

    // Register before sending so an immediate node response cannot win the race.
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut inner = state.inner.write().await;
        inner
            .pending_invokes
            .insert(invoke_id.clone(), crate::state::PendingInvoke {
                request_id: invoke_id.clone(),
                expected_conn_id: Some(conn_id.clone()),
                sender: tx,
                created_at: std::time::Instant::now(),
            });
    }

    let sent = {
        let registry = state.client_registry.read().await;
        registry
            .clients
            .get(&conn_id)
            .is_some_and(|node_client| node_client.send(&event_json))
    };
    if !sent {
        state.inner.write().await.pending_invokes.remove(&invoke_id);
        anyhow::bail!("failed to send invoke to node");
    }

    let timeout = Duration::from_secs(timeout_secs.max(5).saturating_add(2));
    let result = match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => {
            anyhow::bail!("node invoke cancelled");
        },
        Err(_) => {
            state.inner.write().await.pending_invokes.remove(&invoke_id);
            anyhow::bail!("node invoke timeout after {timeout_secs}s");
        },
    };

    // Parse the result.
    parse_exec_result(&result)
}

async fn exec_over_ssh(
    target: &str,
    port: Option<u16>,
    identity_file: Option<&Path>,
    known_host: Option<&str>,
    command: &str,
    timeout_secs: u64,
    cwd: Option<&str>,
    env: Option<&HashMap<String, String>>,
    max_output_bytes: usize,
) -> anyhow::Result<NodeExecResult> {
    let known_hosts_file = if let Some(known_host) = known_host {
        let mut file = tempfile::NamedTempFile::new()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(known_host.as_bytes())?;
        file.write_all(b"\n")?;
        file.flush()?;
        Some(file)
    } else {
        None
    };
    let mut ssh = Command::new("ssh");
    ssh.arg("-T")
        .arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg(format!("ConnectTimeout={}", timeout_secs.clamp(5, 30)));
    if let Some(known_hosts_file) = known_hosts_file.as_ref() {
        ssh.arg("-o").arg("StrictHostKeyChecking=yes");
        ssh.arg("-o").arg(format!(
            "UserKnownHostsFile={}",
            ssh_config_quote_path(known_hosts_file.path())
        ));
        ssh.arg("-o").arg("GlobalKnownHostsFile=/dev/null");
    }
    if let Some(identity_file) = identity_file {
        ssh.arg("-o").arg("IdentitiesOnly=yes");
        ssh.arg("-i").arg(identity_file);
    }
    if let Some(port) = port {
        ssh.arg("-p").arg(port.to_string());
    }
    let remote_command = format!(
        "sh -lc {}",
        shell_single_quote(&build_remote_shell_script(command, cwd, env))
    );
    for arg in ssh_destination_args(target, remote_command) {
        ssh.arg(arg);
    }
    ssh.stdout(std::process::Stdio::piped());
    ssh.stderr(std::process::Stdio::piped());
    ssh.stdin(std::process::Stdio::null());

    let mut child = ssh.spawn()?;
    let stdout_task = child.stdout.take().map(spawn_pipe_reader);
    let stderr_task = child.stderr.take().map(spawn_pipe_reader);
    let status =
        match tokio::time::timeout(Duration::from_secs(timeout_secs.max(5)), child.wait()).await {
            Ok(result) => result?,
            Err(_) => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                let _ = read_pipe_task(stdout_task).await;
                let _ = read_pipe_task(stderr_task).await;
                anyhow::bail!("ssh execution timed out after {timeout_secs}s");
            },
        };

    let stdout = read_pipe_task(stdout_task).await?;
    let stderr = read_pipe_task(stderr_task).await?;
    let mut stdout = String::from_utf8_lossy(&stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&stderr).into_owned();
    truncate_output_for_display(&mut stdout, max_output_bytes);
    truncate_output_for_display(&mut stderr, max_output_bytes);

    Ok(NodeExecResult {
        stdout,
        stderr,
        exit_code: status.code().unwrap_or(-1),
    })
}

fn spawn_pipe_reader<R>(mut reader: R) -> tokio::task::JoinHandle<std::io::Result<Vec<u8>>>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(bytes)
    })
}

async fn read_pipe_task(
    task: Option<tokio::task::JoinHandle<std::io::Result<Vec<u8>>>>,
) -> anyhow::Result<Vec<u8>> {
    match task {
        Some(task) => Ok(task.await??),
        None => Ok(Vec::new()),
    }
}

fn write_temp_ssh_private_key(
    private_key: &secrecy::Secret<String>,
) -> anyhow::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(private_key.expose_secret().as_bytes())?;
    file.flush()?;
    Ok(file)
}

pub async fn exec_resolved_ssh_target(
    credential_store: &CredentialStore,
    target: &SshResolvedTarget,
    command: &str,
    timeout_secs: u64,
    cwd: Option<&str>,
    env: Option<&HashMap<String, String>>,
    max_output_bytes: usize,
) -> anyhow::Result<NodeExecResult> {
    match target.auth_mode {
        SshAuthMode::System => {
            exec_over_ssh(
                &target.target,
                target.port,
                None,
                target.known_host.as_deref(),
                command,
                timeout_secs,
                cwd,
                env,
                max_output_bytes,
            )
            .await
        },
        SshAuthMode::Managed => {
            let key_id = target
                .key_id
                .ok_or_else(|| anyhow::anyhow!("managed ssh target has no key configured"))?;
            let private_key = credential_store
                .get_ssh_private_key(key_id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("ssh key {key_id} not found"))?;
            let temp_key = write_temp_ssh_private_key(&private_key)?;
            exec_over_ssh(
                &target.target,
                target.port,
                Some(temp_key.path()),
                target.known_host.as_deref(),
                command,
                timeout_secs,
                cwd,
                env,
                max_output_bytes,
            )
            .await
        },
    }
}

/// Query a node for its available LLM providers via `system.providers`.
pub async fn query_node_providers(
    state: &Arc<GatewayState>,
    node_id: &str,
) -> anyhow::Result<Vec<crate::nodes::NodeProviderEntry>> {
    // Find the node's conn_id.
    let conn_id = {
        let inner = state.inner.read().await;
        let node = inner
            .nodes
            .get(node_id)
            .ok_or_else(|| anyhow::anyhow!("node '{node_id}' not connected"))?;
        node.conn_id.clone()
    };

    let invoke_id = uuid::Uuid::new_v4().to_string();
    let invoke_event = moltis_protocol::EventFrame::new(
        "node.invoke.request",
        serde_json::json!({
            "invokeId": invoke_id,
            "command": "system.providers",
            "args": {},
        }),
        state.next_seq(),
    );
    let event_json = serde_json::to_string(&invoke_event)?;

    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut inner = state.inner.write().await;
        inner
            .pending_invokes
            .insert(invoke_id.clone(), crate::state::PendingInvoke {
                request_id: invoke_id.clone(),
                expected_conn_id: Some(conn_id.clone()),
                sender: tx,
                created_at: std::time::Instant::now(),
            });
    }

    let sent = {
        let registry = state.client_registry.read().await;
        registry
            .clients
            .get(&conn_id)
            .is_some_and(|node_client| node_client.send(&event_json))
    };
    if !sent {
        state.inner.write().await.pending_invokes.remove(&invoke_id);
        anyhow::bail!("failed to send providers invoke to node");
    }

    let result = match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => anyhow::bail!("providers invoke cancelled"),
        Err(_) => {
            state.inner.write().await.pending_invokes.remove(&invoke_id);
            anyhow::bail!("providers invoke timeout");
        },
    };

    // Parse the result.
    let providers_arr = result
        .get("providers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let entries = providers_arr
        .into_iter()
        .filter_map(|p| {
            let provider = p.get("provider")?.as_str()?.to_string();
            let models = p
                .get("models")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|m| m.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            Some(crate::nodes::NodeProviderEntry { provider, models })
        })
        .collect();

    Ok(entries)
}

/// Resolve a node identifier (id or display name) to a node_id.
pub async fn resolve_node_id(state: &Arc<GatewayState>, node_ref: &str) -> Option<String> {
    let inner = state.inner.read().await;

    // Try direct id match first.
    if inner.nodes.get(node_ref).is_some() {
        return Some(node_ref.to_string());
    }

    // Try display name match (case-insensitive).
    let lower = node_ref.to_lowercase();
    for node in inner.nodes.list() {
        if let Some(name) = &node.display_name
            && name.to_lowercase() == lower
        {
            return Some(node.node_id.clone());
        }
    }

    None
}

fn truncate_output_for_display(output: &mut String, max_output_bytes: usize) {
    if output.len() <= max_output_bytes {
        return;
    }
    output.truncate(output.floor_char_boundary(max_output_bytes));
    output.push_str("\n... [output truncated]");
}

fn build_remote_shell_script(
    command: &str,
    cwd: Option<&str>,
    env: Option<&HashMap<String, String>>,
) -> String {
    let mut parts = Vec::new();

    if let Some(cwd) = cwd {
        parts.push(format!("cd {}", shell_single_quote(cwd)));
    }

    if let Some(env) = env {
        let filtered = filter_env(env);
        let mut keys: Vec<&String> = filtered.keys().collect();
        keys.sort();
        for key in keys {
            if let Some(value) = filtered.get(key) {
                parts.push(format!("export {}={}", key, shell_single_quote(value)));
            }
        }
    }

    parts.push(command.to_string());
    parts.join(" && ")
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

fn ssh_destination_args(target: &str, remote_command: String) -> [String; 3] {
    ["--".to_string(), target.to_string(), remote_command]
}

fn ssh_config_quote_path(path: &Path) -> String {
    let value = path.to_string_lossy();
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn parse_exec_result(value: &serde_json::Value) -> anyhow::Result<NodeExecResult> {
    match SystemExecReply::from_gateway_result(value) {
        SystemExecReply::Completed {
            stdout,
            stderr,
            exit_code,
        } => Ok(NodeExecResult {
            stdout,
            stderr,
            exit_code,
        }),
        SystemExecReply::Error { error } => anyhow::bail!("node exec error: {error}"),
    }
}

/// Bridge that implements [`moltis_tools::exec::NodeExecProvider`] by
/// delegating to [`exec_on_node`] / [`resolve_node_id`] with a shared
/// `GatewayState`.
pub struct GatewayNodeExecProvider {
    state: Arc<GatewayState>,
    node_count: Arc<AtomicUsize>,
    ssh_target_count: Arc<AtomicUsize>,
    legacy_ssh_target: Option<String>,
    max_output_bytes: usize,
}

impl GatewayNodeExecProvider {
    /// Create with the shared node counter from `GatewayState` so that
    /// `has_connected_nodes()` reflects the real connection state.
    pub fn new(
        state: Arc<GatewayState>,
        node_count: Arc<AtomicUsize>,
        ssh_target_count: Arc<AtomicUsize>,
        legacy_ssh_target: Option<String>,
        max_output_bytes: usize,
    ) -> Self {
        Self {
            state,
            node_count,
            ssh_target_count,
            legacy_ssh_target,
            max_output_bytes,
        }
    }
}

#[async_trait]
impl moltis_tools::exec::NodeExecProvider for GatewayNodeExecProvider {
    async fn exec_on_node(
        &self,
        node_id: &str,
        command: &str,
        timeout_secs: u64,
        cwd: Option<&str>,
        env: Option<&HashMap<String, String>>,
    ) -> anyhow::Result<moltis_tools::exec::ExecResult> {
        if node_id.starts_with(SSH_ID_PREFIX) {
            if let Some(store) = self.state.credential_store.as_ref()
                && let Some(target) = store.resolve_ssh_target(node_id).await?
            {
                let result = exec_resolved_ssh_target(
                    store,
                    &target,
                    command,
                    timeout_secs,
                    cwd,
                    env,
                    self.max_output_bytes,
                )
                .await?;
                return Ok(moltis_tools::exec::ExecResult {
                    stdout: result.stdout,
                    stderr: result.stderr,
                    exit_code: result.exit_code,
                });
            }

            if let Some(target) = node_id.strip_prefix(SSH_ID_PREFIX) {
                let result = exec_over_ssh(
                    target,
                    None,
                    None,
                    None,
                    command,
                    timeout_secs,
                    cwd,
                    env,
                    self.max_output_bytes,
                )
                .await?;
                return Ok(moltis_tools::exec::ExecResult {
                    stdout: result.stdout,
                    stderr: result.stderr,
                    exit_code: result.exit_code,
                });
            }
        }

        let result = exec_on_node(&self.state, node_id, command, timeout_secs, cwd, env).await?;
        Ok(moltis_tools::exec::ExecResult {
            stdout: result.stdout,
            stderr: result.stderr,
            exit_code: result.exit_code,
        })
    }

    async fn resolve_node_id(&self, node_ref: &str) -> Option<String> {
        if let Some(store) = self.state.credential_store.as_ref() {
            match store.resolve_ssh_target(node_ref).await {
                Ok(Some(target)) => return Some(target.node_id),
                Ok(None) => {},
                Err(error) => warn!(%error, node_ref, "failed to resolve managed ssh target"),
            }
        }

        if let Some(target) = &self.legacy_ssh_target
            && ssh_target_matches(node_ref, target)
        {
            return Some(ssh_node_id(target));
        }

        resolve_node_id(&self.state, node_ref).await
    }

    fn has_connected_nodes(&self) -> bool {
        self.node_count.load(Ordering::Relaxed) > 0
            || self.ssh_target_count.load(Ordering::Relaxed) > 0
            || self.legacy_ssh_target.is_some()
    }

    async fn default_node_ref(&self) -> Option<String> {
        if let Some(store) = self.state.credential_store.as_ref() {
            match store.get_default_ssh_target().await {
                Ok(Some(target)) => return Some(target.node_id),
                Ok(None) => {},
                Err(error) => warn!(%error, "failed to load default ssh target"),
            }
        }

        self.legacy_ssh_target
            .as_ref()
            .map(|target| ssh_node_id(target))
    }
}

// ── Node info provider ──────────────────────────────────────────────────────

/// Convert a `NodeSession` into a serializable `NodeInfo`.
fn node_to_info(n: &crate::nodes::NodeSession) -> NodeInfo {
    NodeInfo {
        node_id: n.node_id.clone(),
        display_name: n.display_name.clone(),
        platform: n.platform.clone(),
        capabilities: n.capabilities.clone(),
        commands: n.commands.clone(),
        remote_ip: n.remote_ip.clone(),
        mem_total: n.mem_total,
        mem_available: n.mem_available,
        cpu_count: n.cpu_count,
        cpu_usage: n.cpu_usage,
        uptime_secs: n.uptime_secs,
        services: n.services.clone(),
        telemetry_stale: n
            .last_telemetry
            .is_some_and(|t| t.elapsed() > Duration::from_secs(120)),
        disk_total: n.disk_total,
        disk_available: n.disk_available,
        runtimes: n.runtimes.clone(),
        providers: n
            .providers
            .iter()
            .map(|p| NodeProviderInfo {
                provider: p.provider.clone(),
                models: p.models.clone(),
            })
            .collect(),
    }
}

/// Bridge that implements [`NodeInfoProvider`] by
/// reading from the `NodeRegistry` and session metadata in `GatewayState`.
pub struct GatewayNodeInfoProvider {
    state: Arc<GatewayState>,
    legacy_ssh_target: Option<String>,
}

impl GatewayNodeInfoProvider {
    pub fn new(state: Arc<GatewayState>, legacy_ssh_target: Option<String>) -> Self {
        Self {
            state,
            legacy_ssh_target,
        }
    }
}

#[async_trait]
impl NodeInfoProvider for GatewayNodeInfoProvider {
    async fn list_nodes(&self) -> Vec<NodeInfo> {
        let inner = self.state.inner.read().await;
        let mut nodes: Vec<_> = inner.nodes.list().iter().map(|n| node_to_info(n)).collect();
        drop(inner);

        if let Some(store) = self.state.credential_store.as_ref() {
            match store.list_ssh_targets().await {
                Ok(targets) => {
                    for target in targets {
                        nodes.push(ssh_target_node_info(&SshResolvedTarget {
                            id: target.id,
                            node_id: ssh_stored_node_id(target.id),
                            label: target.label,
                            target: target.target,
                            port: target.port,
                            known_host: target.known_host,
                            auth_mode: target.auth_mode,
                            key_id: target.key_id,
                            key_name: target.key_name,
                        }));
                    }
                },
                Err(error) => warn!(%error, "failed to list managed ssh targets"),
            }
        }

        if let Some(target) = &self.legacy_ssh_target
            && !nodes.iter().any(|node| node.node_id == ssh_node_id(target))
        {
            nodes.push(ssh_node_info(target));
        }
        nodes
    }

    async fn describe_node(&self, node_ref: &str) -> Option<NodeInfo> {
        if let Some(store) = self.state.credential_store.as_ref() {
            match store.resolve_ssh_target(node_ref).await {
                Ok(Some(target)) => return Some(ssh_target_node_info(&target)),
                Ok(None) => {},
                Err(error) => warn!(%error, node_ref, "failed to describe managed ssh target"),
            }
        }

        if let Some(target) = &self.legacy_ssh_target
            && ssh_target_matches(node_ref, target)
        {
            return Some(ssh_node_info(target));
        }
        let resolved = resolve_node_id(&self.state, node_ref).await?;
        let inner = self.state.inner.read().await;
        inner.nodes.get(&resolved).map(node_to_info)
    }

    async fn set_session_node(
        &self,
        session_key: &str,
        node_ref: Option<&str>,
    ) -> anyhow::Result<Option<String>> {
        let resolved = match node_ref {
            Some(r) => {
                if let Some(store) = self.state.credential_store.as_ref()
                    && let Some(target) = store.resolve_ssh_target(r).await?
                {
                    Some(target.node_id)
                } else if self
                    .legacy_ssh_target
                    .as_deref()
                    .is_some_and(|target| ssh_target_matches(r, target))
                {
                    self.legacy_ssh_target
                        .as_ref()
                        .map(|target| ssh_node_id(target))
                } else {
                    let id = resolve_node_id(&self.state, r)
                        .await
                        .ok_or_else(|| anyhow::anyhow!("node '{r}' not found or not connected"))?;
                    Some(id)
                }
            },
            None => None,
        };

        let meta = self
            .state
            .services
            .session_metadata
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session metadata not available"))?;

        meta.upsert(session_key, None).await?;
        meta.set_node_id(session_key, resolved.as_deref()).await?;

        Ok(resolved)
    }

    async fn resolve_node_id(&self, node_ref: &str) -> Option<String> {
        if let Some(store) = self.state.credential_store.as_ref() {
            match store.resolve_ssh_target(node_ref).await {
                Ok(Some(target)) => return Some(target.node_id),
                Ok(None) => {},
                Err(error) => warn!(%error, node_ref, "failed to resolve managed ssh target"),
            }
        }

        if let Some(target) = &self.legacy_ssh_target
            && ssh_target_matches(node_ref, target)
        {
            return Some(ssh_node_id(target));
        }
        resolve_node_id(&self.state, node_ref).await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use {
        crate::node_exec::{
            build_remote_shell_script, filter_env, parse_exec_result, parse_remote_command,
            ssh_config_quote_path, ssh_destination_args, ssh_node_info, ssh_target_matches,
        },
        std::{collections::HashMap, path::Path},
    };

    #[test]
    fn parse_old_node_fallbacks_and_worker_refusals() {
        let old = serde_json::json!({"stdout":"ok","error":"ignored","exitCode":4294967295_i64});
        let result = parse_exec_result(&old).unwrap();
        assert_eq!(
            (
                result.stdout.as_str(),
                result.stderr.as_str(),
                result.exit_code
            ),
            ("ok", "", -1)
        );
        let raw = serde_json::json!(["legacy"]);
        assert_eq!(parse_exec_result(&raw).unwrap().stdout, raw.to_string());
        let refusal = moltis_protocol::SystemExecReply::Error {
            error: "denied".into(),
        };
        let error = parse_exec_result(&serde_json::to_value(refusal).unwrap()).unwrap_err();
        assert_eq!(error.to_string(), "node exec error: denied");
    }

    #[test]
    fn filter_env_safe_only() {
        let mut env = HashMap::new();
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert("LANG".into(), "en_US.UTF-8".into());
        env.insert("LC_ALL".into(), "en_US.UTF-8".into());
        env.insert("LC_$(id)".into(), "en_US.UTF-8".into());
        env.insert("DYLD_INSERT_LIBRARIES".into(), "/evil.dylib".into());
        env.insert("LD_PRELOAD".into(), "/evil.so".into());
        env.insert("NODE_OPTIONS".into(), "--inspect".into());
        env.insert("OPENAI_API_KEY".into(), "sk-secret".into());
        env.insert("MOLTIS_AUTH_TOKEN".into(), "token".into());
        env.insert("CUSTOM_VAR".into(), "value".into());

        let filtered = filter_env(&env);
        assert!(filtered.contains_key("TERM"));
        assert!(filtered.contains_key("LANG"));
        assert!(filtered.contains_key("LC_ALL"));
        assert!(!filtered.contains_key("LC_$(id)"));
        assert!(!filtered.contains_key("DYLD_INSERT_LIBRARIES"));
        assert!(!filtered.contains_key("LD_PRELOAD"));
        assert!(!filtered.contains_key("NODE_OPTIONS"));
        assert!(!filtered.contains_key("OPENAI_API_KEY"));
        assert!(!filtered.contains_key("MOLTIS_AUTH_TOKEN"));
        assert!(!filtered.contains_key("CUSTOM_VAR"));
    }

    #[test]
    fn remote_command_parser_preserves_metacharacters_as_arguments() {
        let (program, args) =
            parse_remote_command("printf '%s' 'a; $(id) && touch nope | cat > out *'").unwrap();

        assert_eq!(program, "printf");
        assert_eq!(args, ["%s", "a; $(id) && touch nope | cat > out *"]);
    }

    #[test]
    fn remote_command_parser_allows_quoted_and_escaped_operators_and_urls() {
        let (program, args) =
            parse_remote_command(r#"find . -name '*.rs' -exec echo {} \;"#).unwrap();
        assert_eq!(program, "find");
        assert_eq!(args, [".", "-name", "*.rs", "-exec", "echo", "{}", ";"]);

        let (program, args) = parse_remote_command("curl https://example.com/?a=1&b=2").unwrap();
        assert_eq!(program, "curl");
        assert_eq!(args, ["https://example.com/?a=1&b=2"]);

        let (program, args) = parse_remote_command("git log --format=%H;%s").unwrap();
        assert_eq!(program, "git");
        assert_eq!(args, ["log", "--format=%H;%s"]);

        let (program, args) = parse_remote_command(r#"printf "%s" "a && b | c > d""#).unwrap();
        assert_eq!(program, "printf");
        assert_eq!(args, ["%s", "a && b | c > d"]);

        let (program, args) = parse_remote_command(r"printf %s a\>b").unwrap();
        assert_eq!(program, "printf");
        assert_eq!(args, ["%s", "a>b"]);
    }

    #[test]
    fn remote_command_parser_rejects_unquoted_shell_syntax_and_cd() {
        for (cmd, expected_fragment) in [
            ("cd repo && git status | head", "&&"),
            ("git status && git diff", "&&"),
            ("test -f foo || echo missing", "||"),
            ("git status | head", "|"),
            ("git status|head", "|"),
            ("ls; pwd", ";"),
            ("ls ; pwd", ";"),
            ("echo hi > /tmp/out", ">"),
            ("echo hi>/tmp/out", ">"),
            ("echo hi >\"/tmp/out\"", ">"),
            ("echo hi >> /tmp/out", ">>"),
            ("echo hi>>/tmp/out", ">>"),
            ("cat < /tmp/in", "<"),
            ("cat</tmp/in", "<"),
            ("git status 2>&1", "2>&1"),
            ("sleep 5 &", "&"),
            ("cd repo", "working_dir"),
        ] {
            let err = parse_remote_command(cmd).unwrap_err();
            let msg = err.to_string();
            assert!(
                msg.contains("does not use a shell"),
                "error for `{cmd}` should explain no shell is used, got: {msg}"
            );
            assert!(
                msg.contains(expected_fragment),
                "error for `{cmd}` should mention `{expected_fragment}`, got: {msg}"
            );
        }
    }

    #[test]
    fn remote_command_parser_rejects_empty_or_unbalanced_input() {
        assert!(parse_remote_command("  ").is_err());
        assert!(parse_remote_command("printf 'unterminated").is_err());
    }

    #[test]
    fn parse_structured_result() {
        let value = serde_json::json!({
            "stdout": "hello\n",
            "stderr": "",
            "exitCode": 0,
        });
        let result = parse_exec_result(&value).unwrap();
        assert_eq!(result.stdout, "hello\n");
        assert_eq!(result.stderr, "");
        assert_eq!(result.exit_code, 0);
    }

    #[test]
    fn ssh_target_matching_accepts_aliases() {
        assert!(ssh_target_matches("ssh", "deploy@box"));
        assert!(ssh_target_matches("deploy@box", "deploy@box"));
        assert!(ssh_target_matches("ssh:deploy@box", "deploy@box"));
        assert!(!ssh_target_matches("other", "deploy@box"));
    }

    #[test]
    fn ssh_node_info_uses_canonical_id() {
        let info = ssh_node_info("deploy@box");
        assert_eq!(info.node_id, "ssh:deploy@box");
        assert_eq!(info.display_name.as_deref(), Some("SSH: deploy@box"));
        assert_eq!(info.platform, "ssh");
        assert_eq!(info.capabilities, vec!["system.run".to_string()]);
        assert_eq!(info.services, vec!["ssh".to_string()]);
    }

    #[test]
    fn parse_error_result() {
        let value = serde_json::json!({
            "error": "command not found",
        });
        let result = parse_exec_result(&value);
        assert!(result.is_err());
    }

    #[test]
    fn build_remote_shell_script_quotes_cwd_and_env() {
        let mut env = HashMap::new();
        env.insert("LANG".into(), "en_US.UTF-8".into());
        env.insert("LC_$(id)".into(), "boom".into());
        env.insert("OPENAI_API_KEY".into(), "secret".into());

        let script = build_remote_shell_script("printf '%s' hi", Some("/tmp/it's"), Some(&env));
        assert!(script.contains("cd '/tmp/it'\"'\"'s'"));
        assert!(script.contains("export LANG='en_US.UTF-8'"));
        assert!(!script.contains("LC_$(id)"));
        assert!(!script.contains("OPENAI_API_KEY"));
        assert!(script.ends_with("printf '%s' hi"));

        // SSH targets execute via sh -lc and preserve compound/piped shell syntax.
        let compound = build_remote_shell_script("cd repo && git status | head", None, None);
        assert_eq!(compound, "cd repo && git status | head");
    }

    #[test]
    fn ssh_destination_args_insert_end_of_options_separator() {
        let args = ssh_destination_args("deploy@example.com", "sh -lc 'true'".to_string());
        assert_eq!(args, [
            "--".to_string(),
            "deploy@example.com".to_string(),
            "sh -lc 'true'".to_string()
        ]);
    }

    #[test]
    fn ssh_config_quote_path_wraps_and_escapes() {
        let path = Path::new("/tmp/ssh known_hosts\"file");
        assert_eq!(
            ssh_config_quote_path(path),
            "\"/tmp/ssh known_hosts\\\"file\""
        );
    }
}
