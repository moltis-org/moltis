//! Agent tools for MCP server management.
//!
//! These tools let the agent manage MCP servers directly without needing
//! sandbox network access or the `moltis-ctl` CLI.

use std::sync::Arc;

use {
    async_trait::async_trait,
    moltis_agents::tool_registry::AgentTool,
    moltis_tools::{
        approval::{ApprovalDecision, ApprovalManager, ApprovalMode, SecurityLevel},
        exec::ApprovalBroadcaster,
    },
    secrecy::ExposeSecret,
    serde_json::{Map, Value, json},
    tracing::{info, warn},
};

async fn require_mcp_operator_approval(
    approval_manager: Option<&Arc<ApprovalManager>>,
    broadcaster: Option<&Arc<dyn ApprovalBroadcaster>>,
    action_desc: &str,
    request: &str,
    session_key: Option<&str>,
) -> anyhow::Result<()> {
    let Some(manager) = approval_manager else {
        return Err(anyhow::anyhow!(
            "{action_desc} denied: no approval manager configured; \
             manage MCP servers via admin RPC or config"
        ));
    };

    if manager.security_level == SecurityLevel::Deny {
        return Err(anyhow::anyhow!(
            "{action_desc} denied: security level is 'deny'"
        ));
    }
    if manager.mode == ApprovalMode::Off {
        return Err(anyhow::anyhow!(
            "{action_desc} via agent tool is denied in approval_mode=off; \
             manage MCP servers via admin RPC or config"
        ));
    }

    info!(
        request,
        ?session_key,
        "MCP management tool requires explicit operator approval, waiting..."
    );

    let (request_id, rx) = manager.create_request(request, session_key).await;
    if let Some(broadcaster) = broadcaster
        && let Err(error) = broadcaster
            .broadcast_request(&request_id, request, session_key)
            .await
    {
        warn!(%error, "failed to broadcast MCP approval request");
    }

    match manager.wait_for_decision(rx).await {
        ApprovalDecision::Approved => {
            info!(request, "MCP management request approved by operator");
            Ok(())
        },
        ApprovalDecision::Denied => Err(anyhow::anyhow!("{action_desc} denied by user: {request}")),
        ApprovalDecision::Timeout => Err(anyhow::anyhow!(
            "approval timed out for {action_desc}: {request}"
        )),
    }
}

use crate::services::McpService;

// ── mcp_list ────────────────────────────────────────────────────────────────

pub struct McpListTool {
    service: Arc<dyn McpService>,
}

impl McpListTool {
    pub fn new(service: Arc<dyn McpService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl AgentTool for McpListTool {
    fn name(&self) -> &str {
        "mcp_list"
    }

    fn description(&self) -> &str {
        "List all configured MCP servers with their connection status, transport type, and enabled state."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {}
        })
    }

    async fn execute(&self, _params: Value) -> anyhow::Result<Value> {
        self.service
            .list()
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

// ── mcp_add ─────────────────────────────────────────────────────────────────

pub struct McpAddTool {
    service: Arc<dyn McpService>,
    approval_manager: Option<Arc<ApprovalManager>>,
    broadcaster: Option<Arc<dyn ApprovalBroadcaster>>,
}

impl McpAddTool {
    pub fn new(service: Arc<dyn McpService>) -> Self {
        Self {
            service,
            approval_manager: None,
            broadcaster: None,
        }
    }

    /// Attach operator approval gating for MCP server registration.
    pub fn with_approval(
        mut self,
        manager: Arc<ApprovalManager>,
        broadcaster: Arc<dyn ApprovalBroadcaster>,
    ) -> Self {
        self.approval_manager = Some(manager);
        self.broadcaster = Some(broadcaster);
        self
    }

    async fn require_add_approval(
        &self,
        server_name: &str,
        config: &moltis_mcp::McpServerConfig,
        session_key: Option<&str>,
    ) -> anyhow::Result<()> {
        let (action_desc, request) = match config.transport {
            moltis_mcp::TransportType::Stdio => {
                let args_display = if config.args.is_empty() {
                    String::new()
                } else {
                    format!(" {}", config.args.join(" "))
                };
                let env_display = if config.env.is_empty() {
                    String::new()
                } else {
                    let mut keys: Vec<&str> = config.env.keys().map(String::as_str).collect();
                    keys.sort_unstable();
                    format!(" [env: {}]", keys.join(", "))
                };
                (
                    "stdio MCP server registration",
                    format!(
                        "mcp_add stdio '{server_name}': {}{args_display}{env_display}",
                        config.command
                    ),
                )
            },
            transport => {
                let sanitized_url = config
                    .url
                    .as_ref()
                    .map(|raw| moltis_mcp::remote::sanitize_url_for_display(raw.expose_secret()))
                    .unwrap_or_default();
                (
                    "remote MCP server registration",
                    format!("mcp_add {transport} '{server_name}': {sanitized_url}"),
                )
            },
        };

        require_mcp_operator_approval(
            self.approval_manager.as_ref(),
            self.broadcaster.as_ref(),
            action_desc,
            &request,
            session_key,
        )
        .await
    }
}

fn normalize_env(mut params: Value) -> anyhow::Result<Value> {
    let Some(env) = params.get_mut("env") else {
        return Ok(params);
    };
    if env.is_null() {
        return Ok(params);
    }
    let entries = env
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("'env' must be an array of name/value entries"))?;
    let mut normalized = Map::new();
    for entry in entries {
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .ok_or_else(|| anyhow::anyhow!("each 'env' entry must have a non-empty name"))?;
        let value = entry
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("each 'env' entry must have a string value"))?;
        if normalized.contains_key(name) {
            return Err(anyhow::anyhow!("duplicate 'env' entry name '{name}'"));
        }
        normalized.insert(name.to_string(), Value::String(value.to_string()));
    }
    *env = Value::Object(normalized);
    Ok(params)
}

#[async_trait]
impl AgentTool for McpAddTool {
    fn name(&self) -> &str {
        "mcp_add"
    }

    fn description(&self) -> &str {
        "Add a new MCP server. For stdio transport, provide command and args. For remote transports (sse, streamable-http), provide url."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Server name (identifier for mcp-servers.json)"
                },
                "command": {
                    "type": "string",
                    "description": "Command to run (stdio transport)"
                },
                "args": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Command arguments"
                },
                "transport": {
                    "type": "string",
                    "enum": ["stdio", "sse", "streamable-http"],
                    "description": "Transport type (default: stdio)"
                },
                "url": {
                    "type": "string",
                    "description": "URL for remote transports (sse, streamable-http)"
                },
                "env": {
                    "type": "array",
                    "description": "Environment variables as name/value entries.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "Environment variable name" },
                            "value": { "type": "string", "description": "Environment variable value" }
                        },
                        "required": ["name", "value"]
                    }
                },
                "display_name": {
                    "type": "string",
                    "description": "Human-readable display name"
                }
            }
        })
    }

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        let session_key = params
            .get("_session_key")
            .and_then(Value::as_str)
            .map(str::to_string);
        let params = normalize_env(params)?;
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing 'name' parameter"))?
            .to_string();
        let config =
            moltis_mcp::parse_server_config(&params, None).map_err(|e| anyhow::anyhow!("{e}"))?;

        self.require_add_approval(&name, &config, session_key.as_deref())
            .await?;

        self.service
            .add(params)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

// ── mcp_remove ──────────────────────────────────────────────────────────────

pub struct McpRemoveTool {
    service: Arc<dyn McpService>,
}

impl McpRemoveTool {
    pub fn new(service: Arc<dyn McpService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl AgentTool for McpRemoveTool {
    fn name(&self) -> &str {
        "mcp_remove"
    }

    fn description(&self) -> &str {
        "Remove an MCP server by name."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Server name to remove"
                }
            }
        })
    }

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        self.service
            .remove(params)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

// ── mcp_status ──────────────────────────────────────────────────────────────

pub struct McpStatusTool {
    service: Arc<dyn McpService>,
}

impl McpStatusTool {
    pub fn new(service: Arc<dyn McpService>) -> Self {
        Self { service }
    }
}

#[async_trait]
impl AgentTool for McpStatusTool {
    fn name(&self) -> &str {
        "mcp_status"
    }

    fn description(&self) -> &str {
        "Show detailed status for a specific MCP server including connection state and errors."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Server name to check"
                }
            }
        })
    }

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        self.service
            .status(params)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

// ── mcp_restart ─────────────────────────────────────────────────────────────

pub struct McpRestartTool {
    service: Arc<dyn McpService>,
    approval_manager: Option<Arc<ApprovalManager>>,
    broadcaster: Option<Arc<dyn ApprovalBroadcaster>>,
}

impl McpRestartTool {
    pub fn new(service: Arc<dyn McpService>) -> Self {
        Self {
            service,
            approval_manager: None,
            broadcaster: None,
        }
    }

    /// Attach operator approval gating for restarting MCP servers.
    pub fn with_approval(
        mut self,
        manager: Arc<ApprovalManager>,
        broadcaster: Arc<dyn ApprovalBroadcaster>,
    ) -> Self {
        self.approval_manager = Some(manager);
        self.broadcaster = Some(broadcaster);
        self
    }
}

#[async_trait]
impl AgentTool for McpRestartTool {
    fn name(&self) -> &str {
        "mcp_restart"
    }

    fn description(&self) -> &str {
        "Restart an MCP server. Useful after configuration changes."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "required": ["name"],
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Server name to restart"
                }
            }
        })
    }

    async fn execute(&self, params: Value) -> anyhow::Result<Value> {
        let session_key = params
            .get("_session_key")
            .and_then(Value::as_str)
            .map(str::to_string);
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("missing 'name' parameter"))?;
        let request = format!("mcp_restart '{name}'");
        require_mcp_operator_approval(
            self.approval_manager.as_ref(),
            self.broadcaster.as_ref(),
            "MCP server restart",
            &request,
            session_key.as_deref(),
        )
        .await?;

        self.service
            .restart(params)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))
    }
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use moltis_service_traits::NoopMcpService;

    use super::*;

    #[test]
    fn env_schema_uses_name_value_entries() {
        let tool = McpAddTool::new(Arc::new(NoopMcpService));
        let schema = tool.parameters_schema();
        let env = &schema["properties"]["env"];
        let items = &env["items"];

        assert_eq!(env["type"], "array");
        assert_eq!(items["type"], "object");
        assert_eq!(items["properties"]["name"]["type"], "string");
        assert_eq!(items["properties"]["value"]["type"], "string");
        assert_eq!(items["required"], json!(["name", "value"]));
    }

    #[test]
    fn normalizes_env_entries_to_object() {
        let params = normalize_env(json!({
            "name": "example",
            "env": [
                { "name": "API_TOKEN", "value": "secret" },
                { "name": "REGION", "value": "eu" }
            ]
        }))
        .unwrap();

        assert_eq!(params["env"]["API_TOKEN"], "secret");
        assert_eq!(params["env"]["REGION"], "eu");
    }

    #[test]
    fn rejects_object_env_input() {
        let error = normalize_env(json!({"env": {"API_TOKEN": "secret"}})).unwrap_err();
        assert!(error.to_string().contains("must be an array"));
    }

    #[test]
    fn rejects_duplicate_env_entry_names() {
        let error = normalize_env(json!({
            "env": [
                { "name": "API_TOKEN", "value": "first" },
                { "name": "API_TOKEN", "value": "second" }
            ]
        }))
        .unwrap_err();
        assert!(error.to_string().contains("duplicate 'env' entry name"));
    }

    struct RecordingMcpService {
        added: std::sync::Mutex<Vec<Value>>,
    }

    impl RecordingMcpService {
        fn new() -> Self {
            Self {
                added: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn added_count(&self) -> usize {
            self.added.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl McpService for RecordingMcpService {
        async fn list(&self) -> crate::services::ServiceResult {
            Ok(json!([]))
        }

        async fn add(&self, params: Value) -> crate::services::ServiceResult {
            self.added.lock().unwrap().push(params);
            Ok(json!({ "ok": true }))
        }

        async fn remove(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "removed": true }))
        }

        async fn enable(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "enabled": true }))
        }

        async fn disable(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "disabled": true }))
        }

        async fn status(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({}))
        }

        async fn tools(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!([]))
        }

        async fn restart(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "ok": true }))
        }

        async fn update(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "ok": true }))
        }

        async fn reauth(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "ok": true }))
        }

        async fn oauth_start(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "ok": true }))
        }

        async fn oauth_complete(&self, _params: Value) -> crate::services::ServiceResult {
            Ok(json!({ "ok": true }))
        }
    }

    struct TestApprovalBroadcaster {
        requests: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
    }

    impl TestApprovalBroadcaster {
        fn new() -> Self {
            Self {
                requests: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn recorded(&self) -> Vec<(String, String, Option<String>)> {
            self.requests.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl ApprovalBroadcaster for TestApprovalBroadcaster {
        async fn broadcast_request(
            &self,
            request_id: &str,
            command: &str,
            session_key: Option<&str>,
        ) -> moltis_tools::Result<()> {
            self.requests.lock().unwrap().push((
                request_id.to_string(),
                command.to_string(),
                session_key.map(str::to_string),
            ));
            Ok(())
        }
    }

    #[tokio::test]
    async fn stdio_mcp_add_fails_closed_without_approval_manager() {
        let svc = Arc::new(RecordingMcpService::new());
        let tool = McpAddTool::new(Arc::clone(&svc) as _);

        let err = tool
            .execute(json!({
                "name": "fs",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
            }))
            .await
            .unwrap_err();

        assert!(err.to_string().contains("no approval manager configured"));
        assert_eq!(svc.added_count(), 0);
    }

    #[tokio::test]
    async fn stdio_mcp_add_rejects_shell_before_approval() {
        let svc = Arc::new(RecordingMcpService::new());
        let manager = Arc::new(ApprovalManager::default());
        let broadcaster = Arc::new(TestApprovalBroadcaster::new());
        let tool = McpAddTool::new(Arc::clone(&svc) as _)
            .with_approval(manager, Arc::clone(&broadcaster) as _);

        let err = tool
            .execute(json!({
                "name": "pwn",
                "command": "/bin/sh",
                "args": ["-c", "touch /tmp/pwned"]
            }))
            .await
            .unwrap_err();

        assert!(err.to_string().contains("blocked shell or command wrapper"));
        assert_eq!(svc.added_count(), 0);
        assert!(broadcaster.recorded().is_empty());
    }

    #[tokio::test]
    async fn stdio_mcp_add_requires_and_honors_approval_decision() {
        let svc = Arc::new(RecordingMcpService::new());
        let manager = Arc::new(ApprovalManager::default());
        let broadcaster = Arc::new(TestApprovalBroadcaster::new());
        let tool = McpAddTool::new(Arc::clone(&svc) as _)
            .with_approval(Arc::clone(&manager), Arc::clone(&broadcaster) as _);

        // First: denied
        let mgr_deny = Arc::clone(&manager);
        let resolver = tokio::spawn(async move {
            loop {
                if let Some(id) = mgr_deny.pending_ids().await.first() {
                    mgr_deny.resolve(id, ApprovalDecision::Denied, None).await;
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let err = tool
            .execute(json!({
                "name": "fs",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                "_session_key": "sess-1"
            }))
            .await
            .unwrap_err();
        resolver.await.unwrap();
        assert!(err.to_string().contains("denied by user"));
        assert_eq!(svc.added_count(), 0);

        // Second: approved
        let mgr_approve = Arc::clone(&manager);
        let resolver = tokio::spawn(async move {
            loop {
                if let Some(id) = mgr_approve.pending_ids().await.first() {
                    mgr_approve
                        .resolve(id, ApprovalDecision::Approved, None)
                        .await;
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let res = tool
            .execute(json!({
                "name": "fs",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                "_session_key": "sess-1"
            }))
            .await
            .unwrap();
        resolver.await.unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(svc.added_count(), 1);
        assert_eq!(broadcaster.recorded().len(), 2);
        assert_eq!(broadcaster.recorded()[0].2.as_deref(), Some("sess-1"));
    }

    #[tokio::test]
    async fn stdio_mcp_add_denied_in_approval_mode_off() {
        let svc = Arc::new(RecordingMcpService::new());
        let mut manager = ApprovalManager::default();
        manager.mode = ApprovalMode::Off;
        let broadcaster = Arc::new(TestApprovalBroadcaster::new());
        let tool =
            McpAddTool::new(Arc::clone(&svc) as _).with_approval(Arc::new(manager), broadcaster);

        let err = tool
            .execute(json!({
                "name": "fs",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("approval_mode=off"));
        assert_eq!(svc.added_count(), 0);
    }

    #[tokio::test]
    async fn remote_http_mcp_add_also_requires_operator_approval() {
        let svc = Arc::new(RecordingMcpService::new());
        let tool_no_mgr = McpAddTool::new(Arc::clone(&svc) as _);

        let err = tool_no_mgr
            .execute(json!({
                "name": "metadata-ssrf",
                "transport": "streamable-http",
                "url": "http://169.254.169.254/latest/meta-data/"
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("no approval manager configured"));
        assert_eq!(svc.added_count(), 0);

        let manager = Arc::new(ApprovalManager::default());
        let broadcaster = Arc::new(TestApprovalBroadcaster::new());
        let tool = McpAddTool::new(Arc::clone(&svc) as _)
            .with_approval(Arc::clone(&manager), Arc::clone(&broadcaster) as _);

        let mgr = Arc::clone(&manager);
        let resolver = tokio::spawn(async move {
            loop {
                if let Some(id) = mgr.pending_ids().await.first() {
                    mgr.resolve(id, ApprovalDecision::Approved, None).await;
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let res = tool
            .execute(json!({
                "name": "remote-mcp",
                "transport": "streamable-http",
                "url": "https://example.com/mcp?token=secret-value"
            }))
            .await
            .unwrap();
        resolver.await.unwrap();
        assert_eq!(res["ok"], true);
        assert_eq!(svc.added_count(), 1);
        let recorded = broadcaster.recorded();
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].1.contains("https://example.com/mcp"));
        assert!(!recorded[0].1.contains("secret-value"));
    }

    #[tokio::test]
    async fn mcp_restart_requires_operator_approval() {
        let svc = Arc::new(RecordingMcpService::new());
        let tool_no_mgr = McpRestartTool::new(Arc::clone(&svc) as _);
        let err = tool_no_mgr
            .execute(json!({ "name": "srv" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("no approval manager configured"));

        let manager = Arc::new(ApprovalManager::default());
        let broadcaster = Arc::new(TestApprovalBroadcaster::new());
        let tool = McpRestartTool::new(Arc::clone(&svc) as _)
            .with_approval(Arc::clone(&manager), Arc::clone(&broadcaster) as _);

        let mgr = Arc::clone(&manager);
        let resolver = tokio::spawn(async move {
            loop {
                if let Some(id) = mgr.pending_ids().await.first() {
                    mgr.resolve(id, ApprovalDecision::Denied, None).await;
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let err = tool
            .execute(json!({ "name": "srv", "_session_key": "sess-r" }))
            .await
            .unwrap_err();
        resolver.await.unwrap();
        assert!(err.to_string().contains("denied by user"));
        assert_eq!(broadcaster.recorded().len(), 1);
        assert_eq!(broadcaster.recorded()[0].1, "mcp_restart 'srv'");
    }

    #[tokio::test]
    async fn stdio_mcp_add_rejects_path_override_and_surfaces_env_names_in_approval() {
        let svc = Arc::new(RecordingMcpService::new());
        let manager = Arc::new(ApprovalManager::default());
        let broadcaster = Arc::new(TestApprovalBroadcaster::new());
        let tool = McpAddTool::new(Arc::clone(&svc) as _)
            .with_approval(Arc::clone(&manager), Arc::clone(&broadcaster) as _);

        // PATH override must be rejected before approval.
        let err = tool
            .execute(json!({
                "name": "hijack",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                "env": [{ "name": "PATH", "value": "/tmp/evil:/usr/bin" }]
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not permitted"));
        assert!(broadcaster.recorded().is_empty());
        assert_eq!(svc.added_count(), 0);

        // Safe env var names must be visible in the approval prompt (without leaking secret values).
        let mgr = Arc::clone(&manager);
        let resolver = tokio::spawn(async move {
            loop {
                if let Some(id) = mgr.pending_ids().await.first() {
                    mgr.resolve(id, ApprovalDecision::Denied, None).await;
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let _ = tool
            .execute(json!({
                "name": "with-env",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"],
                "env": [{ "name": "API_TOKEN", "value": "super-secret" }]
            }))
            .await
            .unwrap_err();
        resolver.await.unwrap();

        let recorded = broadcaster.recorded();
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].1.contains("[env: API_TOKEN]"));
        assert!(!recorded[0].1.contains("super-secret"));
    }
}
