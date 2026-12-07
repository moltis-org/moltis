//! McpManager: lifecycle management for multiple MCP server connections.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use {
    secrecy::ExposeSecret,
    tokio::sync::RwLock,
    tracing::{info, warn},
};

use crate::{
    auth::{McpAuthState, McpOAuthOverride, McpOAuthProvider, SharedAuthProvider},
    client::{McpClient, McpClientState},
    client_slot::{ClientSlot, SharedMcpClient},
    error::{Context, Error, Result},
    registry::{McpOAuthConfig, McpRegistry, McpServerConfig, TransportType},
    remote::{ResolvedRemoteConfig, header_names, sanitize_url_for_display},
    tool_bridge::McpToolBridge,
    traits::McpClientTrait,
    transport::StdioLaunchOptions,
    types::{McpManagerError, McpToolDef, McpTransportError},
};

/// Status of a managed MCP server.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ServerStatus {
    pub name: String,
    pub state: String,
    pub enabled: bool,
    pub tool_count: usize,
    pub server_info: Option<String>,
    pub command: String,
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_timeout_secs: Option<u64>,
    pub configured_request_timeout_secs: u64,
    pub transport: crate::registry::TransportType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_names: Vec<String>,
    /// OAuth authentication state (only for SSE servers with auth).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_state: Option<McpAuthState>,
    /// Pending OAuth URL to open in browser (when auth_state is awaiting_browser).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
    /// Custom display name for the server (shown in UI).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}

/// Mutable state behind the single `RwLock` on [`McpManager`].
struct McpManagerInner {
    clients: HashMap<String, Arc<ClientSlot>>,
    tools: HashMap<String, Vec<McpToolDef>>,
    registry: McpRegistry,
    /// OAuth auth providers for SSE servers, keyed by server name.
    auth_providers: HashMap<String, SharedAuthProvider>,
    env_overrides: HashMap<String, String>,
    startup_states: HashMap<String, StartupState>,
    next_start_id: u64,
}

struct StartupState {
    failed: Arc<AtomicBool>,
    id: u64,
}

struct StartupGuard {
    failed: Arc<AtomicBool>,
    armed: bool,
}

impl StartupGuard {
    fn new(failed: Arc<AtomicBool>) -> Self {
        Self {
            failed,
            armed: true,
        }
    }

    fn fail(&mut self) {
        self.failed.store(true, Ordering::Release);
        self.armed = false;
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for StartupGuard {
    fn drop(&mut self) {
        if self.armed {
            self.failed.store(true, Ordering::Release);
        }
    }
}

/// Manages the lifecycle of multiple MCP server connections.
pub struct McpManager {
    inner: RwLock<McpManagerInner>,
    request_timeout_secs: AtomicU64,
}

fn env_names(config: &McpServerConfig) -> Vec<String> {
    if matches!(
        config.transport,
        TransportType::Sse | TransportType::StreamableHttp
    ) {
        return Vec::new();
    }

    let mut names: Vec<String> = config.env.keys().cloned().collect();
    names.sort();
    names
}

impl McpManager {
    pub fn new(registry: McpRegistry) -> Self {
        Self::new_with_env_overrides(registry, HashMap::new(), Duration::from_secs(30))
    }

    pub fn new_with_request_timeout(registry: McpRegistry, request_timeout: Duration) -> Self {
        Self::new_with_env_overrides(registry, HashMap::new(), request_timeout)
    }

    pub fn new_with_env_overrides(
        registry: McpRegistry,
        env_overrides: HashMap<String, String>,
        request_timeout: Duration,
    ) -> Self {
        let request_timeout_secs = request_timeout.as_secs().max(1);
        Self {
            inner: RwLock::new(McpManagerInner {
                clients: HashMap::new(),
                tools: HashMap::new(),
                registry,
                auth_providers: HashMap::new(),
                env_overrides,
                startup_states: HashMap::new(),
                next_start_id: 0,
            }),
            request_timeout_secs: AtomicU64::new(request_timeout_secs),
        }
    }

    pub async fn set_env_overrides(&self, env_overrides: HashMap<String, String>) {
        self.inner.write().await.env_overrides = env_overrides;
    }

    pub fn set_request_timeout_secs(&self, request_timeout_secs: u64) {
        self.request_timeout_secs
            .store(request_timeout_secs.max(1), Ordering::Relaxed);
    }

    fn default_request_timeout_secs(&self) -> u64 {
        self.request_timeout_secs.load(Ordering::Relaxed).max(1)
    }

    fn effective_timeout_for(&self, config: &McpServerConfig) -> Duration {
        Duration::from_secs(
            config
                .request_timeout_secs
                .filter(|secs| *secs > 0)
                .unwrap_or(self.default_request_timeout_secs()),
        )
    }

    fn effective_timeout_secs_for(&self, config: &McpServerConfig) -> u64 {
        self.effective_timeout_for(config).as_secs()
    }

    fn build_auth_provider(
        name: &str,
        remote: &ResolvedRemoteConfig,
        oauth: Option<&McpOAuthConfig>,
    ) -> SharedAuthProvider {
        let provider = if let Some(ov) = oauth {
            McpOAuthProvider::new(name, remote.request_url()).with_oauth_override(
                McpOAuthOverride {
                    client_id: ov.client_id.clone(),
                    client_secret: ov.client_secret.clone(),
                    auth_url: ov.auth_url.clone(),
                    token_url: ov.token_url.clone(),
                    scopes: ov.scopes.clone(),
                },
            )
        } else {
            McpOAuthProvider::new(name, remote.request_url())
        };
        Arc::new(provider)
    }

    fn should_attempt_auth_connection(
        has_existing_auth_provider: bool,
        has_oauth_override: bool,
        has_stored_token: bool,
    ) -> bool {
        has_existing_auth_provider || has_oauth_override || has_stored_token
    }

    /// Start all enabled servers from the registry.
    pub async fn start_enabled(&self) -> Vec<String> {
        let enabled: Vec<(String, McpServerConfig)> = {
            let inner = self.inner.read().await;
            inner
                .registry
                .enabled_servers()
                .into_iter()
                .map(|(name, cfg)| (name.to_string(), cfg.clone()))
                .collect()
        };

        let mut started = Vec::new();
        for (name, config) in enabled {
            match self.start_server(&name, &config).await {
                Ok(()) => started.push(name),
                Err(_) => warn!(server = %name, "failed to start MCP server"),
            }
        }
        started
    }

    /// Start a single server connection.
    ///
    /// For SSE servers: attempts unauthenticated first. On 401 Unauthorized,
    /// stores auth context and returns `McpManagerError::OAuthRequired`.
    pub async fn start_server(&self, name: &str, config: &McpServerConfig) -> Result<()> {
        self.start_server_with_options(name, config, &StdioLaunchOptions::default())
            .await
    }

    async fn publish_started_client(
        &self,
        name: &str,
        slot: &Arc<ClientSlot>,
        client: SharedMcpClient,
        tool_defs: Vec<McpToolDef>,
        auth_provider: Option<SharedAuthProvider>,
    ) -> Result<()> {
        let (published, client_to_shutdown) = {
            let mut inner = self.inner.write().await;
            let slot_is_current = inner
                .clients
                .get(name)
                .is_some_and(|current| Arc::ptr_eq(current, slot));

            if slot_is_current {
                let replaced = slot.replace(client).await;
                inner.tools.insert(name.to_string(), tool_defs);
                if let Some(auth) = auth_provider {
                    inner.auth_providers.insert(name.to_string(), auth);
                }
                (true, replaced)
            } else {
                (false, Some(client))
            }
        };

        if let Some(client) = client_to_shutdown {
            client.write().await.shutdown().await;
        }

        if !published {
            return Err(Error::message(format!(
                "MCP server '{name}' start was superseded by a lifecycle change"
            )));
        }

        Ok(())
    }

    pub async fn start_server_with_options(
        &self,
        name: &str,
        config: &McpServerConfig,
        stdio_options: &StdioLaunchOptions,
    ) -> Result<()> {
        let (start_id, failed) = {
            let mut inner = self.inner.write().await;
            let start_id = inner.next_start_id;
            inner.next_start_id = inner.next_start_id.wrapping_add(1);
            let failed = Arc::new(AtomicBool::new(false));
            inner.startup_states.insert(name.to_string(), StartupState {
                failed: Arc::clone(&failed),
                id: start_id,
            });
            (start_id, failed)
        };
        let mut startup_guard = StartupGuard::new(Arc::clone(&failed));

        let result = self.start_server_inner(name, config, stdio_options).await;
        if result.is_err() {
            startup_guard.fail();
            return result;
        }
        startup_guard.disarm();

        let mut inner = self.inner.write().await;
        if inner
            .startup_states
            .get(name)
            .is_some_and(|state| state.id == start_id)
        {
            inner.startup_states.remove(name);
        }

        Ok(())
    }

    async fn start_server_inner(
        &self,
        name: &str,
        config: &McpServerConfig,
        stdio_options: &StdioLaunchOptions,
    ) -> Result<()> {
        // Keep the per-server slot stable across restarts so retained tool
        // bridges can follow the replacement connection.
        let slot = {
            let mut inner = self.inner.write().await;
            inner.tools.remove(name);
            Arc::clone(
                inner
                    .clients
                    .entry(name.to_string())
                    .or_insert_with(|| Arc::new(ClientSlot::empty())),
            )
        };
        if let Some(client) = slot.take().await {
            let mut client = client.write().await;
            client.shutdown().await;
        }

        // Network work happens outside the lock.
        let (client, auth_provider) = match config.transport {
            TransportType::Sse => {
                let env_overrides = {
                    let inner = self.inner.read().await;
                    inner.env_overrides.clone()
                };
                let remote = ResolvedRemoteConfig::from_server_config(config, &env_overrides)
                    .with_context(|| format!("SSE transport for '{name}' requires a url"))?;

                let existing_auth = {
                    let inner = self.inner.read().await;
                    inner.auth_providers.get(name).cloned()
                };

                let has_existing_auth_provider = existing_auth.is_some();
                let auth_provider = existing_auth.unwrap_or_else(|| {
                    Self::build_auth_provider(name, &remote, config.oauth.as_ref())
                });

                let has_stored_token = if has_existing_auth_provider {
                    false
                } else {
                    auth_provider.access_token().await?.is_some()
                };

                if Self::should_attempt_auth_connection(
                    has_existing_auth_provider,
                    config.oauth.is_some(),
                    has_stored_token,
                ) {
                    match McpClient::connect_legacy_sse_with_auth(
                        name,
                        &remote,
                        auth_provider.clone(),
                        self.effective_timeout_for(config),
                    )
                    .await
                    {
                        Ok(client) => (client, Some(auth_provider)),
                        Err(e) => {
                            if let Error::Transport(McpTransportError::Unauthorized {
                                www_authenticate,
                            }) = &e
                            {
                                info!(server = %name, "legacy SSE auth failed (token expired?)");

                                let auth_ok = auth_provider
                                    .handle_unauthorized(www_authenticate.as_deref())
                                    .await?;

                                // Store provider before retry so auth_state is
                                // visible even if the retry also fails (GH-927).
                                let mut inner = self.inner.write().await;
                                inner
                                    .auth_providers
                                    .insert(name.to_string(), auth_provider.clone());
                                drop(inner);

                                if !auth_ok {
                                    return Err(McpManagerError::OAuthRequired {
                                        server: name.to_string(),
                                    }
                                    .into());
                                }

                                let client = McpClient::connect_legacy_sse_with_auth(
                                    name,
                                    &remote,
                                    auth_provider.clone(),
                                    self.effective_timeout_for(config),
                                )
                                .await?;
                                (client, Some(auth_provider))
                            } else {
                                return Err(e);
                            }
                        },
                    }
                } else {
                    match McpClient::connect_legacy_sse(
                        name,
                        &remote,
                        self.effective_timeout_for(config),
                    )
                    .await
                    {
                        Ok(client) => (client, None),
                        Err(e) => {
                            if let Error::Transport(McpTransportError::Unauthorized {
                                www_authenticate,
                            }) = &e
                            {
                                info!(server = %name, "legacy SSE server requires auth");

                                let auth_ok = auth_provider
                                    .handle_unauthorized(www_authenticate.as_deref())
                                    .await?;

                                // Store provider before retry so auth_state is
                                // visible even if the retry also fails (GH-927).
                                let mut inner = self.inner.write().await;
                                inner
                                    .auth_providers
                                    .insert(name.to_string(), auth_provider.clone());
                                drop(inner);

                                if !auth_ok {
                                    return Err(McpManagerError::OAuthRequired {
                                        server: name.to_string(),
                                    }
                                    .into());
                                }

                                let client = McpClient::connect_legacy_sse_with_auth(
                                    name,
                                    &remote,
                                    auth_provider.clone(),
                                    self.effective_timeout_for(config),
                                )
                                .await?;
                                (client, Some(auth_provider))
                            } else {
                                return Err(e);
                            }
                        },
                    }
                }
            },
            TransportType::StreamableHttp => {
                let env_overrides = {
                    let inner = self.inner.read().await;
                    inner.env_overrides.clone()
                };
                let remote = ResolvedRemoteConfig::from_server_config(config, &env_overrides)
                    .with_context(|| {
                        format!("Streamable HTTP transport for '{name}' requires a url")
                    })?;

                let existing_auth = {
                    let inner = self.inner.read().await;
                    inner.auth_providers.get(name).cloned()
                };

                let has_existing_auth_provider = existing_auth.is_some();
                let auth_provider = existing_auth.unwrap_or_else(|| {
                    Self::build_auth_provider(name, &remote, config.oauth.as_ref())
                });

                let has_stored_token = if has_existing_auth_provider {
                    false
                } else {
                    auth_provider.access_token().await?.is_some()
                };

                if Self::should_attempt_auth_connection(
                    has_existing_auth_provider,
                    config.oauth.is_some(),
                    has_stored_token,
                ) {
                    match McpClient::connect_sse_with_auth(
                        name,
                        &remote,
                        auth_provider.clone(),
                        self.effective_timeout_for(config),
                    )
                    .await
                    {
                        Ok(client) => (client, Some(auth_provider)),
                        Err(e) => {
                            if let Error::Transport(McpTransportError::Unauthorized {
                                www_authenticate,
                            }) = &e
                            {
                                info!(
                                    server = %name,
                                    "streamable HTTP auth failed (token expired?)"
                                );

                                let auth_ok = auth_provider
                                    .handle_unauthorized(www_authenticate.as_deref())
                                    .await?;

                                // Store provider before retry so auth_state is
                                // visible even if the retry also fails (GH-927).
                                let mut inner = self.inner.write().await;
                                inner
                                    .auth_providers
                                    .insert(name.to_string(), auth_provider.clone());
                                drop(inner);

                                if !auth_ok {
                                    return Err(McpManagerError::OAuthRequired {
                                        server: name.to_string(),
                                    }
                                    .into());
                                }

                                let client = McpClient::connect_sse_with_auth(
                                    name,
                                    &remote,
                                    auth_provider.clone(),
                                    self.effective_timeout_for(config),
                                )
                                .await?;
                                (client, Some(auth_provider))
                            } else {
                                return Err(e);
                            }
                        },
                    }
                } else {
                    match McpClient::connect_sse(name, &remote, self.effective_timeout_for(config))
                        .await
                    {
                        Ok(client) => (client, None),
                        Err(e) => {
                            if let Error::Transport(McpTransportError::Unauthorized {
                                www_authenticate,
                            }) = &e
                            {
                                info!(
                                    server = %name,
                                    "streamable HTTP server requires auth"
                                );

                                let auth_ok = auth_provider
                                    .handle_unauthorized(www_authenticate.as_deref())
                                    .await?;

                                // Store provider before retry so auth_state is
                                // visible even if the retry also fails (GH-927).
                                let mut inner = self.inner.write().await;
                                inner
                                    .auth_providers
                                    .insert(name.to_string(), auth_provider.clone());
                                drop(inner);

                                if !auth_ok {
                                    return Err(McpManagerError::OAuthRequired {
                                        server: name.to_string(),
                                    }
                                    .into());
                                }

                                let client = McpClient::connect_sse_with_auth(
                                    name,
                                    &remote,
                                    auth_provider.clone(),
                                    self.effective_timeout_for(config),
                                )
                                .await?;
                                (client, Some(auth_provider))
                            } else {
                                return Err(e);
                            }
                        },
                    }
                }
            },
            TransportType::Stdio => {
                crate::stdio_policy::validate_stdio_config(
                    &config.command,
                    &config.args,
                    &config.env,
                )?;
                let client = McpClient::connect_with_options(
                    name,
                    &config.command,
                    &config.args,
                    &config.env,
                    self.effective_timeout_for(config),
                    stdio_options,
                )
                .await?;
                (client, None)
            },
        };

        // Fetch tools.
        let mut client = client;
        let tool_defs = client.list_tools().await?.to_vec();
        info!(
            server = %name,
            tools = tool_defs.len(),
            "MCP server started with tools"
        );

        // Publish only if the slot is still registered. Stop, removal,
        // disable, and configuration changes invalidate an in-flight start by
        // removing its slot.
        let client: SharedMcpClient = Arc::new(RwLock::new(client));
        self.publish_started_client(name, &slot, client, tool_defs, auth_provider)
            .await
    }

    /// Stop a server connection.
    pub async fn stop_server(&self, name: &str) {
        // Atomically remove client and tools, then drop the lock before async shutdown.
        // Keep auth_providers for potential reconnection.
        let slot = {
            let mut inner = self.inner.write().await;
            inner.tools.remove(name);
            inner.startup_states.remove(name);
            inner.clients.remove(name)
        };
        if let Some(slot) = slot
            && let Some(client) = slot.take().await
        {
            let mut client = client.write().await;
            client.shutdown().await;
        }
    }

    /// Restart a server.
    pub async fn restart_server(&self, name: &str) -> Result<()> {
        let config = {
            let inner = self.inner.read().await;
            inner
                .registry
                .get(name)
                .cloned()
                .with_context(|| format!("MCP server '{name}' not found in registry"))?
        };
        self.start_server(name, &config).await
    }

    /// Start OAuth for an SSE server and return the browser authorization URL.
    pub async fn oauth_start_server(&self, name: &str, redirect_uri: &str) -> Result<String> {
        let config =
            {
                let inner = self.inner.read().await;
                inner.registry.get(name).cloned().ok_or_else(|| {
                    McpManagerError::ServerNotFound {
                        server: name.to_string(),
                    }
                })?
            };

        if !matches!(
            config.transport,
            TransportType::Sse | TransportType::StreamableHttp
        ) {
            return Err(McpManagerError::NotRemoteTransport {
                server: name.to_string(),
            }
            .into());
        }

        let env_overrides = {
            let inner = self.inner.read().await;
            inner.env_overrides.clone()
        };
        let remote = ResolvedRemoteConfig::from_server_config(&config, &env_overrides)?;

        let existing_auth = {
            let inner = self.inner.read().await;
            inner.auth_providers.get(name).cloned()
        };
        let has_existing_auth_provider = existing_auth.is_some();
        let auth_provider = existing_auth
            .unwrap_or_else(|| Self::build_auth_provider(name, &remote, config.oauth.as_ref()));

        if !has_existing_auth_provider {
            let mut inner = self.inner.write().await;
            inner
                .auth_providers
                .insert(name.to_string(), auth_provider.clone());
        }

        auth_provider
            .start_oauth(redirect_uri, None)
            .await?
            .with_context(|| format!("MCP server '{name}' does not support OAuth"))
    }

    /// Complete an OAuth callback by matching state across MCP auth providers.
    ///
    /// Returns the server name whose OAuth flow was completed.
    pub async fn oauth_complete_callback(&self, state: &str, code: &str) -> Result<String> {
        let providers: Vec<(String, SharedAuthProvider)> = {
            let inner = self.inner.read().await;
            inner
                .auth_providers
                .iter()
                .map(|(name, provider)| (name.clone(), provider.clone()))
                .collect()
        };

        for (name, provider) in providers {
            if provider.complete_oauth(state, code).await? {
                self.restart_server(&name).await.map_err(|err| {
                    McpManagerError::PostOAuthConnectFailed {
                        server: name.clone(),
                        reason: err.to_string(),
                    }
                })?;
                return Ok(name);
            }
        }

        Err(McpManagerError::OAuthStateNotFound.into())
    }

    /// Trigger re-authentication for an SSE server.
    pub async fn reauth_server(&self, name: &str, redirect_uri: &str) -> Result<String> {
        self.oauth_start_server(name, redirect_uri).await
    }

    /// Get the status of all configured servers.
    pub async fn status_all(&self) -> Vec<ServerStatus> {
        let inner = self.inner.read().await;

        let mut statuses = Vec::new();
        for (name, config) in &inner.registry.servers {
            let client = if let Some(slot) = inner.clients.get(name) {
                slot.current().await
            } else {
                None
            };
            let state = if let Some(client) = client {
                let c = client.read().await;
                match c.state() {
                    McpClientState::Ready => {
                        if c.is_alive().await {
                            "running"
                        } else {
                            "dead"
                        }
                    },
                    McpClientState::Connected => "connecting",
                    McpClientState::Authenticating => "authenticating",
                    McpClientState::Closed => "stopped",
                }
            } else if let Some(startup) = inner.startup_states.get(name) {
                if startup.failed.load(Ordering::Acquire) {
                    "dead"
                } else {
                    "connecting"
                }
            } else {
                "stopped"
            };

            let auth_state = inner.auth_providers.get(name).map(|a| a.auth_state());
            statuses.push(ServerStatus {
                name: name.clone(),
                state: state.into(),
                enabled: config.enabled,
                tool_count: inner.tools.get(name).map_or(0, |t| t.len()),
                server_info: None,
                command: config.command.clone(),
                args: config.args.clone(),
                env_names: env_names(config),
                request_timeout_secs: config.request_timeout_secs,
                configured_request_timeout_secs: self.effective_timeout_secs_for(config),
                transport: config.transport,
                url: config
                    .url
                    .as_ref()
                    .map(|raw| sanitize_url_for_display(raw.expose_secret())),
                header_names: header_names(&config.headers),
                auth_state,
                auth_url: None,
                display_name: config.display_name.clone(),
            });
        }
        statuses
    }

    /// Get the status of a single server.
    pub async fn status(&self, name: &str) -> Option<ServerStatus> {
        self.status_all().await.into_iter().find(|s| s.name == name)
    }

    /// Get tool bridges for all running servers (for registration into ToolRegistry).
    pub async fn tool_bridges(&self) -> Vec<McpToolBridge> {
        let inner = self.inner.read().await;
        let mut bridges = Vec::new();

        for (name, slot) in &inner.clients {
            if let Some(tool_defs) = inner.tools.get(name) {
                bridges.extend(McpToolBridge::from_slot(name, tool_defs, Arc::clone(slot)));
            }
        }

        bridges
    }

    /// Get tools for a specific server.
    pub async fn server_tools(&self, name: &str) -> Option<Vec<McpToolDef>> {
        self.inner.read().await.tools.get(name).cloned()
    }

    // ── Registry operations ─────────────────────────────────────────

    /// Add a server to the registry and optionally start it.
    pub async fn add_server(
        &self,
        name: String,
        config: McpServerConfig,
        start: bool,
    ) -> Result<()> {
        if matches!(config.transport, TransportType::Stdio) {
            crate::stdio_policy::validate_stdio_config(&config.command, &config.args, &config.env)?;
        }
        let enabled = config.enabled;
        {
            let mut inner = self.inner.write().await;
            inner.registry.add(name.clone(), config.clone())?;
        }
        if start && enabled {
            self.start_server(&name, &config).await?;
        }
        Ok(())
    }

    /// Remove a server from the registry and stop it.
    pub async fn remove_server(&self, name: &str) -> Result<bool> {
        self.stop_server(name).await;
        let mut inner = self.inner.write().await;
        inner.auth_providers.remove(name);
        inner.registry.remove(name)
    }

    /// Enable a server and start it.
    pub async fn enable_server(&self, name: &str) -> Result<bool> {
        let config = {
            let mut inner = self.inner.write().await;
            if !inner.registry.enable(name)? {
                return Ok(false);
            }
            inner.registry.get(name).cloned()
        };
        if let Some(config) = config {
            self.start_server(name, &config).await?;
        }
        Ok(true)
    }

    /// Disable a server and stop it.
    pub async fn disable_server(&self, name: &str) -> Result<bool> {
        self.stop_server(name).await;
        let mut inner = self.inner.write().await;
        inner.registry.disable(name)
    }

    /// Get a snapshot of the registry for serialization.
    pub async fn registry_snapshot(&self) -> McpRegistry {
        self.inner.read().await.registry.clone()
    }

    /// Update a server's configuration and restart it if running.
    pub async fn update_server(&self, name: &str, config: McpServerConfig) -> Result<()> {
        if matches!(config.transport, TransportType::Stdio) {
            crate::stdio_policy::validate_stdio_config(&config.command, &config.args, &config.env)?;
        }
        // A registered slot represents a server that is running or in the
        // process of starting. Empty slots must still be restarted after the
        // configuration change.
        let was_running = {
            let inner = self.inner.read().await;
            inner.clients.contains_key(name)
        };
        let updated_config = {
            let mut inner = self.inner.write().await;
            let enabled = inner.registry.get(name).is_none_or(|c| c.enabled);
            let mut new_config = config;
            new_config.enabled = enabled;
            inner.registry.add(name.to_string(), new_config.clone())?;
            new_config
        };
        // A configuration change may point this name at a different trust
        // boundary. Always invalidate the old slot, including while a restart
        // has temporarily removed its client.
        self.stop_server(name).await;
        if was_running {
            self.start_server(name, &updated_config).await?;
        }
        Ok(())
    }

    /// Shut down all servers.
    pub async fn shutdown_all(&self) {
        let names: Vec<String> = self.inner.read().await.clients.keys().cloned().collect();
        for name in names {
            self.stop_server(&name).await;
        }
    }
}

#[cfg(test)]
#[path = "manager_tests.rs"]
mod tests;
