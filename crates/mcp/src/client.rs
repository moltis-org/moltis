//! MCP client: manages the protocol handshake and tool interactions with a single MCP server.

use std::{collections::HashMap, sync::Arc, time::Duration};

use {
    secrecy::Secret,
    tokio::sync::RwLock,
    tracing::{debug, info, warn},
};

#[cfg(feature = "metrics")]
use std::time::Instant;

#[cfg(feature = "metrics")]
use moltis_metrics::{counter, gauge, histogram, labels, mcp as mcp_metrics};

use crate::{
    auth::SharedAuthProvider,
    error::{Context, Error, Result},
    legacy_sse_transport::LegacySseTransport,
    remote::ResolvedRemoteConfig,
    sse_transport::SseTransport,
    traits::{McpClientTrait, McpTransport},
    transport::{StdioLaunchOptions, StdioTransport},
    types::{
        ClientCapabilities, ClientInfo, InitializeParams, InitializeResult, JsonRpcResponse,
        McpToolDef, McpTransportError, SUPPORTED_PROTOCOL_VERSIONS, ToolsCallParams,
        ToolsCallResult, ToolsListResult,
    },
};

/// State of an MCP client connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpClientState {
    /// Transport spawned, not yet initialized.
    Connected,
    /// `initialize` completed, `initialized` notification sent.
    Ready,
    /// OAuth authentication in progress (waiting for browser).
    Authenticating,
    /// Server process exited or was shut down.
    Closed,
}

/// Per-client streamable HTTP session recovery state guarded by a single `RwLock`.
#[derive(Default)]
struct SessionRecoveryState {
    generation: u64,
    /// Generation whose recovery attempt failed (or was interrupted),
    /// preventing concurrent waiters on the same generation from retrying
    /// redundantly and signaling `is_alive()` that a manager restart is needed.
    failed_generation: Option<u64>,
}

/// An MCP client connected to a single server via stdio or remote HTTP/SSE.
pub struct McpClient {
    server_name: String,
    transport: Arc<dyn McpTransport>,
    state: McpClientState,
    server_info: RwLock<Option<InitializeResult>>,
    tools: Vec<McpToolDef>,
    session_recovery: RwLock<SessionRecoveryState>,
}

impl McpClient {
    fn new_connected(server_name: &str, transport: Arc<dyn McpTransport>) -> Self {
        Self {
            server_name: server_name.into(),
            transport,
            state: McpClientState::Connected,
            server_info: RwLock::new(None),
            tools: Vec::new(),
            session_recovery: RwLock::new(SessionRecoveryState::default()),
        }
    }

    /// Return the negotiated MCP protocol version if initialization succeeded.
    pub async fn negotiated_protocol_version(&self) -> Option<String> {
        self.server_info
            .read()
            .await
            .as_ref()
            .map(|info| info.protocol_version.clone())
    }

    /// Spawn the server process and perform the MCP handshake (initialize + initialized).
    pub async fn connect(
        server_name: &str,
        command: &str,
        args: &[String],
        env: &HashMap<String, Secret<String>>,
        request_timeout: Duration,
    ) -> Result<Self> {
        Self::connect_with_options(
            server_name,
            command,
            args,
            env,
            request_timeout,
            &StdioLaunchOptions::default(),
        )
        .await
    }

    pub async fn connect_with_options(
        server_name: &str,
        command: &str,
        args: &[String],
        env: &HashMap<String, Secret<String>>,
        request_timeout: Duration,
        options: &StdioLaunchOptions,
    ) -> Result<Self> {
        info!(server = %server_name, command = %command, arg_count = args.len(), "connecting to MCP server");
        let transport =
            StdioTransport::spawn_with_options(command, args, env, request_timeout, options)
                .await?;

        let mut client = Self::new_connected(server_name, transport);

        if let Err(e) = client.initialize().await {
            warn!(server = %server_name, "MCP initialize handshake failed");
            return Err(e);
        }

        // Track MCP server connection
        #[cfg(feature = "metrics")]
        {
            counter!(mcp_metrics::SERVER_CONNECTIONS_TOTAL, labels::SERVER => server_name.to_string())
                .increment(1);
            gauge!(mcp_metrics::SERVERS_CONNECTED).increment(1.0);
        }

        Ok(client)
    }

    /// Connect to a remote MCP server over HTTP/SSE or Streamable HTTP.
    pub async fn connect_sse(
        server_name: &str,
        remote: &ResolvedRemoteConfig,
        request_timeout: Duration,
    ) -> Result<Self> {
        info!(
            server = %server_name,
            url = %remote.display_url(),
            "connecting to remote MCP server"
        );
        let transport = SseTransport::new_with_remote(remote.clone(), request_timeout)?;

        let mut client = Self::new_connected(server_name, transport);

        if let Err(e) = client.initialize().await {
            warn!(server = %server_name, "remote MCP initialize handshake failed");
            return Err(e);
        }
        Ok(client)
    }

    /// Connect to a remote MCP server using the legacy SSE transport.
    ///
    /// The legacy SSE protocol first GETs the SSE endpoint to discover the
    /// message URL (with sessionId), then POSTs JSON-RPC messages to it.
    pub async fn connect_legacy_sse(
        server_name: &str,
        remote: &ResolvedRemoteConfig,
        request_timeout: Duration,
    ) -> Result<Self> {
        info!(
            server = %server_name,
            url = %remote.display_url(),
            "connecting to MCP server via legacy SSE"
        );
        let transport = LegacySseTransport::new_with_remote(remote.clone(), request_timeout)?;

        let mut client = Self::new_connected(server_name, transport);

        if let Err(e) = client.initialize().await {
            warn!(server = %server_name, "legacy SSE MCP initialize handshake failed");
            return Err(e);
        }

        #[cfg(feature = "metrics")]
        {
            counter!(mcp_metrics::SERVER_CONNECTIONS_TOTAL, labels::SERVER => server_name.to_string())
                .increment(1);
            gauge!(mcp_metrics::SERVERS_CONNECTED).increment(1.0);
        }

        Ok(client)
    }

    /// Connect to a remote MCP server using the legacy SSE transport with an OAuth auth provider.
    pub async fn connect_legacy_sse_with_auth(
        server_name: &str,
        remote: &ResolvedRemoteConfig,
        auth: SharedAuthProvider,
        request_timeout: Duration,
    ) -> Result<Self> {
        info!(
            server = %server_name,
            url = %remote.display_url(),
            "connecting to MCP server via legacy SSE (with auth)"
        );
        let transport =
            LegacySseTransport::with_auth_remote(remote.clone(), auth, request_timeout)?;

        let mut client = Self::new_connected(server_name, transport);

        if let Err(e) = client.initialize().await {
            warn!(server = %server_name, "legacy SSE (auth) MCP initialize handshake failed");
            return Err(e);
        }

        #[cfg(feature = "metrics")]
        {
            counter!(mcp_metrics::SERVER_CONNECTIONS_TOTAL, labels::SERVER => server_name.to_string())
                .increment(1);
            gauge!(mcp_metrics::SERVERS_CONNECTED).increment(1.0);
        }

        Ok(client)
    }

    /// Connect to a remote MCP server over HTTP/SSE or Streamable HTTP with an OAuth auth provider.
    pub async fn connect_sse_with_auth(
        server_name: &str,
        remote: &ResolvedRemoteConfig,
        auth: SharedAuthProvider,
        request_timeout: Duration,
    ) -> Result<Self> {
        info!(
            server = %server_name,
            url = %remote.display_url(),
            "connecting to remote MCP server (with auth)"
        );
        let transport = SseTransport::with_auth_remote(remote.clone(), auth, request_timeout)?;

        let mut client = Self::new_connected(server_name, transport);

        if let Err(e) = client.initialize().await {
            warn!(server = %server_name, "MCP SSE (auth) initialize handshake failed");
            return Err(e);
        }

        #[cfg(feature = "metrics")]
        {
            counter!(mcp_metrics::SERVER_CONNECTIONS_TOTAL, labels::SERVER => server_name.to_string())
                .increment(1);
            gauge!(mcp_metrics::SERVERS_CONNECTED).increment(1.0);
        }

        Ok(client)
    }

    fn is_unsupported_protocol_version_error(err: &Error) -> bool {
        let detail = match err {
            Error::Transport(McpTransportError::HttpError { status: 400, body }) => body.as_str(),
            Error::Transport(McpTransportError::JsonRpcError {
                code: -32602 | -32600,
                message,
                ..
            }) => message.as_str(),
            _ => return false,
        };
        let lower = detail.to_ascii_lowercase();
        lower.contains("protocol version") || lower.contains("protocolversion")
    }

    async fn initialize(&mut self) -> Result<()> {
        let result = self.initialize_transport().await?;
        *self.server_info.write().await = Some(result);

        // Send `initialized` notification to complete handshake.
        self.transport
            .notify("notifications/initialized", None)
            .await?;
        self.state = McpClientState::Ready;

        Ok(())
    }

    async fn initialize_transport(&self) -> Result<InitializeResult> {
        // Clear any previously negotiated version before starting a fresh
        // handshake so `initialize` does not send a stale `MCP-Protocol-Version`
        // header before negotiation completes.
        self.transport.set_protocol_version(None).await;

        let mut last_err = None;
        for (idx, &version) in SUPPORTED_PROTOCOL_VERSIONS.iter().enumerate() {
            let params = InitializeParams {
                protocol_version: version.into(),
                capabilities: ClientCapabilities::default(),
                client_info: ClientInfo {
                    name: "moltis".into(),
                    version: moltis_config::VERSION.into(),
                },
            };

            match self
                .transport
                .request("initialize", Some(serde_json::to_value(&params)?))
                .await
            {
                Ok(resp) => {
                    let result: InitializeResult = serde_json::from_value(
                        resp.result.context("MCP initialize returned no result")?,
                    )
                    .context("failed to parse MCP initialize result")?;

                    let negotiated = result.protocol_version.trim();
                    let effective_version = if negotiated.is_empty() {
                        warn!(
                            server = %self.server_name,
                            offered = %version,
                            "MCP server returned empty protocolVersion; using offered version"
                        );
                        version.to_string()
                    } else {
                        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&negotiated) {
                            warn!(
                                server = %self.server_name,
                                offered = %version,
                                negotiated = %negotiated,
                                "MCP server negotiated unrecognized protocol version; proceeding with server version"
                            );
                        }
                        negotiated.to_string()
                    };

                    self.transport
                        .set_protocol_version(Some(effective_version.clone()))
                        .await;

                    info!(
                        server = %self.server_name,
                        offered_protocol_version = %version,
                        protocol_version = %effective_version,
                        "MCP server initialized"
                    );

                    return Ok(result);
                },
                // Preserve 401 so the manager can trigger the OAuth re-auth flow.
                Err(e @ Error::Transport(McpTransportError::Unauthorized { .. })) => {
                    return Err(e);
                },
                Err(e)
                    if idx + 1 < SUPPORTED_PROTOCOL_VERSIONS.len()
                        && Self::is_unsupported_protocol_version_error(&e) =>
                {
                    debug!(
                        server = %self.server_name,
                        rejected_version = %version,
                        next_version = %SUPPORTED_PROTOCOL_VERSIONS[idx + 1],
                        error = %e,
                        "MCP server rejected offered protocol version; retrying with older version"
                    );
                    last_err = Some(e);
                },
                Err(e) => {
                    return Err(Error::message(format!(
                        "MCP initialize request failed: {e}"
                    )));
                },
            }
        }

        match last_err {
            Some(e) => Err(Error::message(format!(
                "MCP initialize request failed: {e}"
            ))),
            None => Err(Error::message(
                "MCP initialize request failed: no protocol versions configured",
            )),
        }
    }

    async fn request_with_session_recovery(
        &self,
        method: &str,
        params: Option<serde_json::Value>,
    ) -> Result<JsonRpcResponse> {
        let (generation, result) = {
            let state = self.session_recovery.read().await;
            let generation = state.generation;
            let result = self.transport.request(method, params.clone()).await;
            (generation, result)
        };

        match result {
            Err(Error::Transport(McpTransportError::SessionLost)) => {
                self.recover_session(generation).await?;
                let (retry_generation, retry_result) = {
                    let state = self.session_recovery.read().await;
                    let retry_generation = state.generation;
                    let retry_result = self.transport.request(method, params).await;
                    (retry_generation, retry_result)
                };
                if matches!(
                    retry_result,
                    Err(Error::Transport(McpTransportError::SessionLost))
                ) {
                    let mut state = self.session_recovery.write().await;
                    if state.generation == retry_generation {
                        state.failed_generation = Some(retry_generation);
                    }
                }
                retry_result
            },
            result => result,
        }
    }

    async fn recover_session(&self, generation: u64) -> Result<()> {
        let mut state = self.session_recovery.write().await;
        if state.generation != generation {
            return Ok(());
        }
        if state.failed_generation == Some(generation) {
            // Another task already attempted recovery for this generation. Do
            // not report success or retry indefinitely; surface the typed loss.
            return Err(McpTransportError::SessionLost.into());
        }

        info!(
            server = %self.server_name,
            generation,
            "MCP session lost; re-initializing streamable HTTP session"
        );

        // Record the attempt before awaiting so an error or cancellation
        // marks this generation failed and prevents duplicate re-init storms.
        state.failed_generation = Some(generation);

        let result = self.initialize_transport().await?;
        self.transport
            .notify("notifications/initialized", None)
            .await?;
        *self.server_info.write().await = Some(result);

        state.generation = generation.wrapping_add(1);
        state.failed_generation = None;

        info!(
            server = %self.server_name,
            generation = state.generation,
            "MCP session re-initialized"
        );

        Ok(())
    }

    fn ensure_ready(&self) -> Result<()> {
        if self.state != McpClientState::Ready {
            return Err(Error::message(format!(
                "MCP client for '{}' is not ready (state: {:?})",
                self.server_name, self.state
            )));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl McpClientTrait for McpClient {
    fn server_name(&self) -> &str {
        &self.server_name
    }

    fn state(&self) -> McpClientState {
        self.state
    }

    fn tools(&self) -> &[McpToolDef] {
        &self.tools
    }

    async fn list_tools(&mut self) -> Result<&[McpToolDef]> {
        self.ensure_ready()?;

        let resp = self
            .request_with_session_recovery("tools/list", None)
            .await?;
        let mut result: ToolsListResult =
            serde_json::from_value(resp.result.context("tools/list returned no result")?)?;
        result
            .tools
            .sort_by(|left, right| left.name.cmp(&right.name));

        debug!(
            server = %self.server_name,
            count = result.tools.len(),
            "fetched MCP tools"
        );

        self.tools = result.tools;
        Ok(&self.tools)
    }

    async fn call_tool(&self, name: &str, arguments: serde_json::Value) -> Result<ToolsCallResult> {
        self.ensure_ready()?;

        #[cfg(feature = "metrics")]
        let start = Instant::now();

        let params = ToolsCallParams {
            name: name.into(),
            arguments,
        };

        let result = self
            .request_with_session_recovery("tools/call", Some(serde_json::to_value(&params)?))
            .await;

        match result {
            Ok(resp) => {
                let result: ToolsCallResult =
                    serde_json::from_value(resp.result.context("tools/call returned no result")?)?;

                #[cfg(feature = "metrics")]
                {
                    let duration = start.elapsed().as_secs_f64();

                    counter!(
                        mcp_metrics::TOOL_CALLS_TOTAL,
                        labels::SERVER => self.server_name.clone(),
                        labels::TOOL => name.to_string()
                    )
                    .increment(1);

                    histogram!(
                        mcp_metrics::TOOL_CALL_DURATION_SECONDS,
                        labels::SERVER => self.server_name.clone(),
                        labels::TOOL => name.to_string()
                    )
                    .record(duration);
                }

                Ok(result)
            },
            Err(e) => {
                #[cfg(feature = "metrics")]
                {
                    counter!(
                        mcp_metrics::TOOL_CALL_ERRORS_TOTAL,
                        labels::SERVER => self.server_name.clone(),
                        labels::TOOL => name.to_string()
                    )
                    .increment(1);
                }
                Err(e)
            },
        }
    }

    async fn is_alive(&self) -> bool {
        if let Ok(state) = self.session_recovery.try_read()
            && state.failed_generation.is_some()
        {
            return false;
        }
        self.transport.is_alive().await
    }

    async fn shutdown(&mut self) {
        self.state = McpClientState::Closed;
        self.transport.kill().await;

        // Decrement connected servers gauge
        #[cfg(feature = "metrics")]
        {
            gauge!(mcp_metrics::SERVERS_CONNECTED).decrement(1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use {
        async_trait::async_trait,
        serde_json::{Value, json},
    };

    use {
        super::*,
        crate::{
            error::Result,
            registry::{McpServerConfig, TransportType},
            traits::McpTransport,
            types::{JsonRpcResponse, PROTOCOL_VERSION},
        },
    };

    struct StubTransport {
        result: Value,
    }

    struct SessionRecoveryTransport {
        initialize_calls: AtomicUsize,
        tool_calls: AtomicUsize,
        initial_losses: AtomicUsize,
        session_ready: AtomicBool,
        recovery_succeeds: bool,
        notify_fails: AtomicBool,
        initial_loss_barrier: tokio::sync::Barrier,
    }

    impl SessionRecoveryTransport {
        fn new(recovery_barrier: usize, recovery_succeeds: bool) -> Self {
            Self {
                initialize_calls: AtomicUsize::new(0),
                tool_calls: AtomicUsize::new(0),
                initial_losses: AtomicUsize::new(0),
                session_ready: AtomicBool::new(false),
                recovery_succeeds,
                notify_fails: AtomicBool::new(false),
                initial_loss_barrier: tokio::sync::Barrier::new(recovery_barrier),
            }
        }

        fn fail_recovery_notification(&self) {
            self.notify_fails.store(true, Ordering::SeqCst);
        }

        fn response(result: Value) -> JsonRpcResponse {
            JsonRpcResponse {
                jsonrpc: "2.0".into(),
                id: json!(1),
                result: Some(result),
                error: None,
            }
        }
    }

    #[async_trait]
    impl McpTransport for SessionRecoveryTransport {
        async fn request(&self, method: &str, _params: Option<Value>) -> Result<JsonRpcResponse> {
            match method {
                "initialize" => {
                    self.initialize_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(Self::response(json!({
                        "protocolVersion": PROTOCOL_VERSION,
                        "capabilities": {},
                        "serverInfo": {"name": "test"}
                    })))
                },
                "tools/call" => {
                    self.tool_calls.fetch_add(1, Ordering::SeqCst);
                    if !self.session_ready.load(Ordering::SeqCst) {
                        let loss = self.initial_losses.fetch_add(1, Ordering::SeqCst);
                        if loss < 2 {
                            self.initial_loss_barrier.wait().await;
                        }
                        Err(McpTransportError::SessionLost.into())
                    } else {
                        Ok(Self::response(json!({
                            "content": [],
                            "isError": false
                        })))
                    }
                },
                _ => Ok(Self::response(json!({}))),
            }
        }

        async fn notify(&self, method: &str, _params: Option<Value>) -> Result<()> {
            if method == "notifications/initialized" {
                if self.notify_fails.load(Ordering::SeqCst) {
                    return Err(McpTransportError::SessionLost.into());
                }
                self.session_ready
                    .store(self.recovery_succeeds, Ordering::SeqCst);
            }
            Ok(())
        }

        async fn is_alive(&self) -> bool {
            true
        }

        async fn kill(&self) {}
    }

    fn session_recovery_client(transport: Arc<SessionRecoveryTransport>) -> McpClient {
        McpClient {
            server_name: "test".into(),
            transport,
            state: McpClientState::Ready,
            server_info: RwLock::new(None),
            tools: Vec::new(),
            session_recovery: RwLock::new(SessionRecoveryState::default()),
        }
    }

    fn remote_config(url: &str) -> ResolvedRemoteConfig {
        ResolvedRemoteConfig::from_server_config(
            &McpServerConfig {
                transport: TransportType::StreamableHttp,
                url: Some(Secret::new(url.to_string())),
                ..Default::default()
            },
            &HashMap::new(),
        )
        .unwrap()
    }

    #[async_trait]
    impl McpTransport for StubTransport {
        async fn request(&self, _method: &str, _params: Option<Value>) -> Result<JsonRpcResponse> {
            Ok(JsonRpcResponse {
                jsonrpc: "2.0".into(),
                id: json!(1),
                result: Some(self.result.clone()),
                error: None,
            })
        }

        async fn notify(&self, _method: &str, _params: Option<Value>) -> Result<()> {
            Ok(())
        }

        async fn is_alive(&self) -> bool {
            true
        }

        async fn kill(&self) {}
    }

    #[test]
    fn test_client_state_debug() {
        assert_eq!(format!("{:?}", McpClientState::Connected), "Connected");
        assert_eq!(format!("{:?}", McpClientState::Ready), "Ready");
        assert_eq!(
            format!("{:?}", McpClientState::Authenticating),
            "Authenticating"
        );
        assert_eq!(format!("{:?}", McpClientState::Closed), "Closed");
    }

    #[tokio::test]
    async fn test_list_tools_sorts_by_name() {
        let transport = Arc::new(StubTransport {
            result: json!({
                "tools": [
                    {"name": "zeta", "description": "Z", "inputSchema": {"type": "object"}},
                    {"name": "alpha", "description": "A", "inputSchema": {"type": "object"}},
                    {"name": "mu", "description": "M", "inputSchema": {"type": "object"}}
                ]
            }),
        });
        let mut client = McpClient {
            server_name: "test".into(),
            transport,
            state: McpClientState::Ready,
            server_info: RwLock::new(None),
            tools: Vec::new(),
            session_recovery: RwLock::new(SessionRecoveryState::default()),
        };

        let tools = client.list_tools().await.unwrap();
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "mu", "zeta"]);
    }

    #[tokio::test]
    async fn test_connect_sse_negotiates_modern_protocol_version_and_sets_header() {
        let mut server = mockito::Server::new_async().await;

        let init = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", mockito::Matcher::Missing)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL_VERSION
                }
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_header("mcp-session-id", "sess-modern")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "protocolVersion": PROTOCOL_VERSION,
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": "basecamp", "version": "1.0" }
                    }
                })
                .to_string(),
            )
            .create_async()
            .await;

        let initialized = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", PROTOCOL_VERSION)
            .match_header("mcp-session-id", "sess-modern")
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "notifications/initialized"
            })))
            .with_status(202)
            .create_async()
            .await;

        let list_tools = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", PROTOCOL_VERSION)
            .match_header("mcp-session-id", "sess-modern")
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "tools/list"
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "result": {
                        "tools": [
                            { "name": "ping", "inputSchema": { "type": "object" } }
                        ]
                    }
                })
                .to_string(),
            )
            .create_async()
            .await;

        let remote = remote_config(&format!("{}/mcp", server.url()));
        let mut client = McpClient::connect_sse("basecamp", &remote, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            client.negotiated_protocol_version().await.as_deref(),
            Some(PROTOCOL_VERSION)
        );
        let tools = client.list_tools().await.unwrap();
        assert_eq!(tools.len(), 1);

        init.assert_async().await;
        initialized.assert_async().await;
        list_tools.assert_async().await;
    }

    #[tokio::test]
    async fn test_connect_sse_negotiates_down_to_older_protocol_version() {
        let mut server = mockito::Server::new_async().await;

        let init = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", mockito::Matcher::Missing)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL_VERSION
                }
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_header("mcp-session-id", "sess-legacy")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {},
                        "serverInfo": { "name": "legacy-server" }
                    }
                })
                .to_string(),
            )
            .create_async()
            .await;

        let initialized = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", "2024-11-05")
            .match_header("mcp-session-id", "sess-legacy")
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "notifications/initialized"
            })))
            .with_status(202)
            .create_async()
            .await;

        let call = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", "2024-11-05")
            .match_header("mcp-session-id", "sess-legacy")
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "tools/call"
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "result": {
                        "content": [{ "type": "text", "text": "pong" }],
                        "isError": false
                    }
                })
                .to_string(),
            )
            .create_async()
            .await;

        let remote = remote_config(&format!("{}/mcp", server.url()));
        let client = McpClient::connect_sse("legacy", &remote, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            client.negotiated_protocol_version().await.as_deref(),
            Some("2024-11-05")
        );
        let res = client.call_tool("ping", json!({})).await.unwrap();
        assert!(!res.is_error);

        init.assert_async().await;
        initialized.assert_async().await;
        call.assert_async().await;
    }

    #[tokio::test]
    async fn test_connect_sse_falls_back_when_server_rejects_latest_protocol_version() {
        let mut server = mockito::Server::new_async().await;

        let reject_latest = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", mockito::Matcher::Missing)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "initialize",
                "params": {
                    "protocolVersion": PROTOCOL_VERSION
                }
            })))
            .with_status(400)
            .with_body("Bad Request: Unsupported protocol version (supported versions: 2025-06-18)")
            .create_async()
            .await;

        let accept_fallback = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", mockito::Matcher::Missing)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18"
                }
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_header("mcp-session-id", "sess-2025-06-18")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "result": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": {},
                        "serverInfo": { "name": "strict-server" }
                    }
                })
                .to_string(),
            )
            .create_async()
            .await;

        let initialized = server
            .mock("POST", "/mcp")
            .match_header("mcp-protocol-version", "2025-06-18")
            .match_header("mcp-session-id", "sess-2025-06-18")
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "notifications/initialized"
            })))
            .with_status(202)
            .create_async()
            .await;

        let remote = remote_config(&format!("{}/mcp", server.url()));
        let client = McpClient::connect_sse("strict", &remote, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            client.negotiated_protocol_version().await.as_deref(),
            Some("2025-06-18")
        );

        reject_latest.assert_async().await;
        accept_fallback.assert_async().await;
        initialized.assert_async().await;
    }

    #[tokio::test]
    async fn test_connect_sse_does_not_fallback_on_unauthorized() {
        let mut server = mockito::Server::new_async().await;

        let unauth = server
            .mock("POST", "/mcp")
            .with_status(401)
            .with_header("www-authenticate", "Bearer")
            .expect(1)
            .create_async()
            .await;

        let remote = remote_config(&format!("{}/mcp", server.url()));
        let err = McpClient::connect_sse("oauth-server", &remote, Duration::from_secs(5))
            .await
            .err()
            .expect("401 should fail initialize");
        assert!(matches!(
            err,
            Error::Transport(McpTransportError::Unauthorized { .. })
        ));
        unauth.assert_async().await;
    }

    #[tokio::test]
    async fn test_connect_sse_recovers_expired_session_and_renegotiates_protocol() {
        let mut server = mockito::Server::new_async().await;

        let init_1 = server
            .mock("POST", "/mcp")
            .match_header("mcp-session-id", mockito::Matcher::Missing)
            .match_header("mcp-protocol-version", mockito::Matcher::Missing)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "initialize"
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_header("mcp-session-id", "sess-1")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "protocolVersion": PROTOCOL_VERSION,
                        "capabilities": {},
                        "serverInfo": { "name": "remote" }
                    }
                })
                .to_string(),
            )
            .expect(1)
            .create_async()
            .await;

        let initialized_1 = server
            .mock("POST", "/mcp")
            .match_header("mcp-session-id", "sess-1")
            .match_header("mcp-protocol-version", PROTOCOL_VERSION)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "notifications/initialized"
            })))
            .with_status(202)
            .expect(1)
            .create_async()
            .await;

        let expired_call = server
            .mock("POST", "/mcp")
            .match_header("mcp-session-id", "sess-1")
            .match_header("mcp-protocol-version", PROTOCOL_VERSION)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "tools/call"
            })))
            .with_status(404)
            .with_body("Session not found")
            .expect(1)
            .create_async()
            .await;

        let init_2 = server
            .mock("POST", "/mcp")
            .match_header("mcp-session-id", mockito::Matcher::Missing)
            .match_header("mcp-protocol-version", mockito::Matcher::Missing)
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "initialize"
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_header("mcp-session-id", "sess-2")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "result": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": {},
                        "serverInfo": { "name": "remote" }
                    }
                })
                .to_string(),
            )
            .expect(1)
            .create_async()
            .await;

        let initialized_2 = server
            .mock("POST", "/mcp")
            .match_header("mcp-session-id", "sess-2")
            .match_header("mcp-protocol-version", "2025-06-18")
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "notifications/initialized"
            })))
            .with_status(202)
            .expect(1)
            .create_async()
            .await;

        let recovered_call = server
            .mock("POST", "/mcp")
            .match_header("mcp-session-id", "sess-2")
            .match_header("mcp-protocol-version", "2025-06-18")
            .match_body(mockito::Matcher::PartialJson(json!({
                "method": "tools/call"
            })))
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                json!({
                    "jsonrpc": "2.0",
                    "id": 4,
                    "result": {
                        "content": [{ "type": "text", "text": "recovered" }],
                        "isError": false
                    }
                })
                .to_string(),
            )
            .expect(1)
            .create_async()
            .await;

        let remote = remote_config(&format!("{}/mcp", server.url()));
        let client = McpClient::connect_sse("remote", &remote, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            client.negotiated_protocol_version().await.as_deref(),
            Some(PROTOCOL_VERSION)
        );

        let result = client
            .call_tool("echo", json!({"msg": "hi"}))
            .await
            .unwrap();
        assert!(!result.is_error);
        assert_eq!(
            client.negotiated_protocol_version().await.as_deref(),
            Some("2025-06-18")
        );
        assert!(client.is_alive().await);

        init_1.assert_async().await;
        initialized_1.assert_async().await;
        expired_call.assert_async().await;
        init_2.assert_async().await;
        initialized_2.assert_async().await;
        recovered_call.assert_async().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_concurrent_session_loss_reinitializes_once() {
        let transport = Arc::new(SessionRecoveryTransport::new(2, true));
        let client = Arc::new(RwLock::new(session_recovery_client(Arc::clone(&transport))));

        let first = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.read().await.call_tool("first", json!({})).await })
        };
        let second = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.read().await.call_tool("second", json!({})).await })
        };

        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();

        assert_eq!(transport.initialize_calls.load(Ordering::SeqCst), 1);
        assert_eq!(transport.tool_calls.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn test_session_recovery_failure_is_attempted_once() {
        let transport = Arc::new(SessionRecoveryTransport::new(1, false));
        let client = session_recovery_client(Arc::clone(&transport));

        let result = client.call_tool("test", json!({})).await;

        assert!(matches!(
            result,
            Err(Error::Transport(McpTransportError::SessionLost))
        ));
        assert_eq!(transport.initialize_calls.load(Ordering::SeqCst), 1);
        assert_eq!(transport.tool_calls.load(Ordering::SeqCst), 2);
        // Repeated SessionLost after recovery must mark the client unhealthy
        // so the health monitor restarts the server instead of leaving it wedged.
        assert!(!client.is_alive().await);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn test_concurrent_session_recovery_failure_is_deduplicated() {
        let transport = Arc::new(SessionRecoveryTransport::new(2, false));
        transport.fail_recovery_notification();
        let client = Arc::new(RwLock::new(session_recovery_client(Arc::clone(&transport))));

        let first = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.read().await.call_tool("first", json!({})).await })
        };
        let second = {
            let client = Arc::clone(&client);
            tokio::spawn(async move { client.read().await.call_tool("second", json!({})).await })
        };

        let first = first.await.expect("first task");
        let second = second.await.expect("second task");
        assert!(matches!(
            first,
            Err(Error::Transport(McpTransportError::SessionLost))
        ));
        assert!(matches!(
            second,
            Err(Error::Transport(McpTransportError::SessionLost))
        ));
        assert_eq!(transport.initialize_calls.load(Ordering::SeqCst), 1);
        assert_eq!(transport.tool_calls.load(Ordering::SeqCst), 2);
        assert!(!client.read().await.is_alive().await);
    }

    #[tokio::test]
    async fn test_session_recovery_notification_failure_is_bounded_per_generation() {
        let transport = Arc::new(SessionRecoveryTransport::new(1, true));
        transport.fail_recovery_notification();
        let client = session_recovery_client(Arc::clone(&transport));

        let first = client.call_tool("test", json!({})).await;
        let second = client.call_tool("test-again", json!({})).await;

        assert!(matches!(
            first,
            Err(Error::Transport(McpTransportError::SessionLost))
        ));
        assert!(matches!(
            second,
            Err(Error::Transport(McpTransportError::SessionLost))
        ));
        assert_eq!(transport.initialize_calls.load(Ordering::SeqCst), 1);
        assert_eq!(transport.tool_calls.load(Ordering::SeqCst), 2);
        assert!(!client.is_alive().await);
    }

    #[tokio::test]
    async fn test_session_recovery_state_is_isolated_per_client() {
        let first_transport = Arc::new(SessionRecoveryTransport::new(1, true));
        let second_transport = Arc::new(SessionRecoveryTransport::new(1, true));
        let first = session_recovery_client(Arc::clone(&first_transport));
        let second = session_recovery_client(Arc::clone(&second_transport));

        let (first_result, second_result) = tokio::join!(
            first.call_tool("first", json!({})),
            second.call_tool("second", json!({})),
        );

        first_result.unwrap();
        second_result.unwrap();
        assert_eq!(first_transport.initialize_calls.load(Ordering::SeqCst), 1);
        assert_eq!(second_transport.initialize_calls.load(Ordering::SeqCst), 1);
    }
}
