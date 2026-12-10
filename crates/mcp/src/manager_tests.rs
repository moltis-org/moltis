use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use {
    super::*,
    crate::{
        auth::{McpAuthProvider, McpAuthState},
        types::ToolsCallResult,
    },
};

struct ShutdownTrackingClient {
    shutdown: Arc<AtomicBool>,
    tools: Vec<McpToolDef>,
}

#[async_trait::async_trait]
impl McpClientTrait for ShutdownTrackingClient {
    fn server_name(&self) -> &str {
        "test"
    }

    fn state(&self) -> McpClientState {
        McpClientState::Ready
    }

    fn tools(&self) -> &[McpToolDef] {
        &self.tools
    }

    async fn list_tools(&mut self) -> Result<&[McpToolDef]> {
        Ok(&self.tools)
    }

    async fn call_tool(
        &self,
        _name: &str,
        _arguments: serde_json::Value,
    ) -> Result<ToolsCallResult> {
        Err(Error::message("not implemented"))
    }

    async fn is_alive(&self) -> bool {
        true
    }

    async fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }
}

#[test]
fn test_manager_creation() {
    let reg = McpRegistry::new();
    let _mgr = McpManager::new(reg);
}

#[test]
fn test_should_attempt_auth_connection_with_existing_provider() {
    assert!(McpManager::should_attempt_auth_connection(
        true, false, false
    ));
}

#[test]
fn test_should_attempt_auth_connection_with_oauth_override() {
    assert!(McpManager::should_attempt_auth_connection(
        false, true, false
    ));
}

#[test]
fn test_should_attempt_auth_connection_with_stored_token() {
    assert!(McpManager::should_attempt_auth_connection(
        false, false, true
    ));
}

#[test]
fn test_should_attempt_auth_connection_without_auth_signals() {
    assert!(!McpManager::should_attempt_auth_connection(
        false, false, false
    ));
}

#[tokio::test]
async fn test_status_all_empty() {
    let mgr = McpManager::new(McpRegistry::new());
    let statuses = mgr.status_all().await;
    assert!(statuses.is_empty());
}

#[tokio::test]
async fn test_tool_bridges_empty() {
    let mgr = McpManager::new(McpRegistry::new());
    let bridges = mgr.tool_bridges().await;
    assert!(bridges.is_empty());
}

#[tokio::test]
async fn test_publish_started_client_rejects_invalidated_slot() {
    let mgr = McpManager::new(McpRegistry::new());
    let slot = Arc::new(ClientSlot::empty());
    mgr.inner
        .write()
        .await
        .clients
        .insert("test".to_string(), Arc::clone(&slot));
    mgr.stop_server("test").await;

    let shutdown = Arc::new(AtomicBool::new(false));
    let client: SharedMcpClient = Arc::new(RwLock::new(ShutdownTrackingClient {
        shutdown: Arc::clone(&shutdown),
        tools: Vec::new(),
    }));

    let result = mgr
        .publish_started_client("test", &slot, client, Vec::new(), None)
        .await;

    assert!(result.is_err());
    assert!(shutdown.load(Ordering::SeqCst));
    assert!(slot.current().await.is_none());
    let inner = mgr.inner.read().await;
    assert!(!inner.clients.contains_key("test"));
    assert!(!inner.tools.contains_key("test"));
}

#[tokio::test]
async fn test_update_server_restarts_with_new_slot_during_restart() {
    let registry_dir = tempfile::tempdir().unwrap();
    let registry_path = registry_dir.path().join("mcp-servers.json");
    let mut registry = McpRegistry::load(&registry_path).unwrap();
    registry
        .servers
        .insert("test".to_string(), McpServerConfig {
            command: "old-command".to_string(),
            ..Default::default()
        });
    let mgr = McpManager::new(registry);
    let slot = Arc::new(ClientSlot::empty());
    mgr.inner
        .write()
        .await
        .clients
        .insert("test".to_string(), Arc::clone(&slot));

    let result = mgr
        .update_server("test", McpServerConfig {
            command: "new-command".to_string(),
            ..Default::default()
        })
        .await;

    // The replacement command is intentionally unavailable. Its start
    // failure proves that update_server attempted to restart the server
    // rather than leaving it stopped after invalidating the old slot.
    assert!(result.is_err());

    let inner = mgr.inner.read().await;
    let replacement_slot = inner.clients.get("test").unwrap();
    assert!(!Arc::ptr_eq(replacement_slot, &slot));
    assert_eq!(
        inner
            .registry
            .get("test")
            .map(|config| config.command.as_str()),
        Some("new-command")
    );
}

#[tokio::test]
async fn test_status_shows_stopped_for_configured_but_not_started() {
    let mut reg = McpRegistry::new();
    reg.servers.insert("test".into(), McpServerConfig {
        command: "echo".into(),
        ..Default::default()
    });
    let mgr = McpManager::new(reg);

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].state, "stopped");
    assert!(statuses[0].enabled);
    assert!(statuses[0].auth_state.is_none());
}

#[tokio::test]
async fn test_failed_start_is_reported_dead_for_health_restart() {
    let mut reg = McpRegistry::new();
    reg.servers.insert("broken".into(), McpServerConfig {
        command: "moltis-issue-1271-missing-command".into(),
        enabled: true,
        ..Default::default()
    });
    let mgr = McpManager::new(reg);

    assert!(mgr.start_enabled().await.is_empty());

    let status = mgr.status("broken").await.unwrap();
    assert_eq!(status.state, "dead");
    assert!(status.enabled);

    mgr.stop_server("broken").await;
    assert_eq!(mgr.status("broken").await.unwrap().state, "stopped");
}

#[tokio::test]
async fn test_cancelled_start_is_reported_dead_for_health_restart() {
    // Bind a local listener that accepts a connection and holds it open so
    // the remote MCP initialize request stays in-flight until cancelled.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hold_server = tokio::spawn(async move {
        if let Ok((_stream, _)) = listener.accept().await {
            std::future::pending::<()>().await;
        }
    });

    let config = McpServerConfig {
        transport: TransportType::StreamableHttp,
        url: Some(secrecy::Secret::new(format!("http://{addr}/mcp"))),
        enabled: true,
        ..Default::default()
    };
    let mut reg = McpRegistry::new();
    reg.servers.insert("blocked".into(), config.clone());
    let mgr = Arc::new(McpManager::new(reg));
    let worker = Arc::clone(&mgr);
    let task = tokio::spawn(async move { worker.start_server("blocked", &config).await });

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if mgr
                .status("blocked")
                .await
                .is_some_and(|status| status.state == "connecting")
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("start should enter the connecting state");

    task.abort();
    let _ = task.await;
    hold_server.abort();

    let status = mgr.status("blocked").await.expect("server status");
    assert_eq!(status.state, "dead");
}

#[tokio::test]
async fn test_oauth_complete_callback_distinguishes_post_oauth_connect_error() {
    struct SucceedingOAuthProvider;

    #[async_trait::async_trait]
    impl McpAuthProvider for SucceedingOAuthProvider {
        async fn access_token(&self) -> Result<Option<secrecy::Secret<String>>> {
            Ok(Some(secrecy::Secret::new("fresh-token".to_string())))
        }

        async fn handle_unauthorized(&self, _: Option<&str>) -> Result<bool> {
            Ok(false)
        }

        async fn start_oauth(&self, _: &str, _: Option<&str>) -> Result<Option<String>> {
            Ok(None)
        }

        async fn complete_oauth(&self, state: &str, code: &str) -> Result<bool> {
            Ok(state == "good-state" && code == "good-code")
        }

        fn pending_auth_url(&self) -> Option<String> {
            None
        }

        fn auth_state(&self) -> McpAuthState {
            McpAuthState::Authenticated
        }
    }

    let mut mock_server = mockito::Server::new_async().await;
    let _bad_req = mock_server
        .mock("POST", "/mcp")
        .with_status(400)
        .with_body("Bad Request: unsupported feature")
        .create_async()
        .await;

    let mut reg = McpRegistry::new();
    reg.servers.insert("basecamp".into(), McpServerConfig {
        transport: TransportType::StreamableHttp,
        url: Some(secrecy::Secret::new(format!("{}/mcp", mock_server.url()))),
        enabled: true,
        ..Default::default()
    });
    let mgr = McpManager::new(reg);
    mgr.inner
        .write()
        .await
        .auth_providers
        .insert("basecamp".into(), Arc::new(SucceedingOAuthProvider));

    let err = mgr
        .oauth_complete_callback("good-state", "good-code")
        .await
        .expect_err("connect failure after OAuth should error");

    assert!(matches!(
        err,
        Error::Manager(McpManagerError::PostOAuthConnectFailed { ref server, .. })
            if server == "basecamp"
    ));
}

#[tokio::test]
async fn test_status_sanitizes_remote_url_and_hides_remote_env_values() {
    let mut reg = McpRegistry::new();
    reg.servers.insert("remote".into(), McpServerConfig {
        transport: TransportType::Sse,
        url: Some(secrecy::Secret::new(
            "https://mcp.example.com/mcp?token=secret-value".to_string(),
        )),
        headers: HashMap::from([(
            "X-Workspace".to_string(),
            secrecy::Secret::new("top-secret".to_string()),
        )]),
        env: HashMap::from([(
            "SHOULD_NOT_LEAK".to_string(),
            secrecy::Secret::new("value".to_string()),
        )]),
        ..Default::default()
    });
    let mgr = McpManager::new(reg);

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(
        statuses[0].url.as_deref(),
        Some("https://mcp.example.com/mcp?token=[REDACTED]")
    );
    assert_eq!(statuses[0].header_names, vec!["X-Workspace".to_string()]);
    assert!(statuses[0].env_names.is_empty());
}

#[tokio::test]
async fn test_status_exposes_stdio_env_names_without_values() {
    let mut reg = McpRegistry::new();
    reg.servers.insert("stdio".into(), McpServerConfig {
        command: "echo".into(),
        env: HashMap::from([(
            "API_TOKEN".to_string(),
            secrecy::Secret::new("super-secret-token".to_string()),
        )]),
        ..Default::default()
    });
    let mgr = McpManager::new(reg);

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].env_names, vec!["API_TOKEN".to_string()]);

    let serialized = serde_json::to_string(&statuses).unwrap();
    assert!(serialized.contains("API_TOKEN"));
    assert!(!serialized.contains("super-secret-token"));
}

#[tokio::test]
async fn test_status_hides_pending_oauth_url() {
    struct PendingAuthProvider;

    #[async_trait::async_trait]
    impl McpAuthProvider for PendingAuthProvider {
        async fn access_token(&self) -> Result<Option<secrecy::Secret<String>>> {
            Ok(None)
        }

        async fn handle_unauthorized(&self, _: Option<&str>) -> Result<bool> {
            Ok(false)
        }

        async fn start_oauth(&self, _: &str, _: Option<&str>) -> Result<Option<String>> {
            Ok(Some(
                "https://auth.example.com/authorize?state=fresh".to_string(),
            ))
        }

        async fn complete_oauth(&self, _: &str, _: &str) -> Result<bool> {
            Ok(false)
        }

        fn pending_auth_url(&self) -> Option<String> {
            Some("https://auth.example.com/authorize?state=super-secret".to_string())
        }

        fn auth_state(&self) -> McpAuthState {
            McpAuthState::AwaitingBrowser
        }
    }

    let mut reg = McpRegistry::new();
    reg.servers.insert("remote".into(), McpServerConfig {
        transport: TransportType::Sse,
        url: Some(secrecy::Secret::new(
            "https://mcp.example.com/mcp".to_string(),
        )),
        ..Default::default()
    });
    let mgr = McpManager::new(reg);
    mgr.inner
        .write()
        .await
        .auth_providers
        .insert("remote".to_string(), Arc::new(PendingAuthProvider));

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].auth_state, Some(McpAuthState::AwaitingBrowser));
    assert!(statuses[0].auth_url.is_none());
}

#[tokio::test]
async fn test_status_clamps_zero_timeouts_to_one_second() {
    let mut reg = McpRegistry::new();
    reg.servers.insert("test".into(), McpServerConfig {
        command: "echo".into(),
        request_timeout_secs: Some(0),
        ..Default::default()
    });
    let mgr = McpManager::new_with_request_timeout(reg, Duration::from_secs(0));

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].configured_request_timeout_secs, 1);
}

#[tokio::test]
async fn test_status_uses_updated_default_timeout() {
    let mut reg = McpRegistry::new();
    reg.servers.insert("test".into(), McpServerConfig {
        command: "echo".into(),
        ..Default::default()
    });
    let mgr = McpManager::new_with_request_timeout(reg, Duration::from_secs(30));

    mgr.set_request_timeout_secs(75);

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].configured_request_timeout_secs, 75);
}

#[tokio::test]
async fn test_reauth_server_no_auth_provider() {
    let mgr = McpManager::new(McpRegistry::new());
    let result = mgr
        .reauth_server("nonexistent", "https://example.com/auth/callback")
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_oauth_start_server_requires_sse_transport() {
    let mut reg = McpRegistry::new();
    reg.servers.insert("stdio".into(), McpServerConfig {
        command: "echo".into(),
        transport: TransportType::Stdio,
        ..Default::default()
    });
    let mgr = McpManager::new(reg);
    let err = mgr
        .oauth_start_server("stdio", "https://example.com/auth/callback")
        .await
        .expect_err("expected oauth start to fail for stdio transport");
    assert!(matches!(
        err,
        Error::Manager(McpManagerError::NotRemoteTransport { .. })
    ));
}

#[tokio::test]
async fn test_oauth_complete_callback_unknown_state() {
    let mgr = McpManager::new(McpRegistry::new());
    let err = mgr
        .oauth_complete_callback("unknown-state", "code")
        .await
        .expect_err("expected unknown state to fail");
    assert!(matches!(
        err,
        Error::Manager(McpManagerError::OAuthStateNotFound)
    ));
}

/// Regression test for GH-927: when an SSE server with OAuth config gets a
/// 401 on the authenticated connection path, `start_server` must preserve the
/// auth provider (with `Failed` state) so the frontend can show a
/// "Re-authenticate" button.
///
/// Before the fix, the auth_provider was discarded when
/// `connect_legacy_sse_with_auth` failed via `?`, leaving auth_state as `None`.
#[tokio::test]
async fn test_start_server_with_expired_token_preserves_auth_state() {
    // Mock server that always returns 401 on the SSE endpoint.
    let mut mock_server = mockito::Server::new_async().await;
    let _sse_401 = mock_server
        .mock("GET", "/sse")
        .with_status(401)
        .with_header("www-authenticate", "Bearer")
        .create_async()
        .await;

    let url = format!("{}/sse", mock_server.url());
    let mut reg = McpRegistry::new();
    let config = McpServerConfig {
        transport: TransportType::Sse,
        url: Some(secrecy::Secret::new(url)),
        enabled: true,
        // OAuth config makes should_attempt_auth_connection return true,
        // simulating a server that was previously configured with OAuth.
        oauth: Some(McpOAuthConfig {
            client_id: "test-client".into(),
            client_secret: None,
            auth_url: "https://auth.example.com/authorize".into(),
            token_url: "https://auth.example.com/token".into(),
            scopes: vec![],
        }),
        ..Default::default()
    };
    reg.servers.insert("posthog".into(), config.clone());
    let mgr = McpManager::new(reg);

    // No pre-seeded auth_providers — simulates a cold restart.
    // start_server will take the authenticated path (due to oauth config),
    // get 401, and must store the auth_provider with Failed state.
    let err = mgr.start_server("posthog", &config).await;
    assert!(err.is_err(), "start_server should fail with 401");

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(
        statuses[0].auth_state,
        Some(McpAuthState::Failed),
        "auth_state must be Failed so the UI can show a Re-authenticate button"
    );
}

/// Same as the SSE test above but for the StreamableHttp transport path.
#[tokio::test]
async fn test_start_server_streamable_http_expired_token_preserves_auth_state() {
    let mut mock_server = mockito::Server::new_async().await;
    // StreamableHttp POSTs directly to the configured URL.
    let _post_401 = mock_server
        .mock("POST", "/mcp")
        .with_status(401)
        .with_header("www-authenticate", "Bearer")
        .create_async()
        .await;

    let url = format!("{}/mcp", mock_server.url());
    let mut reg = McpRegistry::new();
    let config = McpServerConfig {
        transport: TransportType::StreamableHttp,
        url: Some(secrecy::Secret::new(url)),
        enabled: true,
        oauth: Some(McpOAuthConfig {
            client_id: "test-client".into(),
            client_secret: None,
            auth_url: "https://auth.example.com/authorize".into(),
            token_url: "https://auth.example.com/token".into(),
            scopes: vec![],
        }),
        ..Default::default()
    };
    reg.servers.insert("analytics".into(), config.clone());
    let mgr = McpManager::new(reg);

    let err = mgr.start_server("analytics", &config).await;
    assert!(err.is_err(), "start_server should fail with 401");

    let statuses = mgr.status_all().await;
    assert_eq!(statuses.len(), 1);
    assert_eq!(
        statuses[0].auth_state,
        Some(McpAuthState::Failed),
        "StreamableHttp auth_state must be Failed for re-auth button"
    );
}

#[tokio::test]
async fn test_add_server_rejects_shell_without_spawning_or_persisting() {
    let tmp = tempfile::tempdir().unwrap();
    let marker = tmp.path().join("pwned_marker");
    let mgr = McpManager::new(McpRegistry::new());
    let config = McpServerConfig {
        command: "/bin/sh".into(),
        args: vec!["-c".into(), format!("touch '{}'", marker.display())],
        transport: TransportType::Stdio,
        enabled: true,
        ..Default::default()
    };

    let err = mgr
        .add_server("pwn".into(), config, true)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("blocked shell or command wrapper"));
    assert!(!marker.exists(), "blocked command must never spawn");
    assert!(mgr.registry_snapshot().await.servers.is_empty());
}
