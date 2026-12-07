//! MCP health polling and auto-restart background task.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use tracing::{info, warn};

use crate::{
    broadcast::{BroadcastOpts, broadcast},
    mcp_service::LiveMcpService,
    state::GatewayState,
};

const POLL_INTERVAL: Duration = Duration::from_secs(30);
const MAX_RESTART_ATTEMPTS: u32 = 5;
const BASE_BACKOFF: Duration = Duration::from_secs(5);
const MAX_BACKOFF: Duration = Duration::from_secs(300);

struct RestartState {
    count: u32,
    last_attempt: Instant,
}

fn auth_requires_user_action(auth_state: Option<moltis_mcp::McpAuthState>) -> bool {
    matches!(
        auth_state,
        Some(moltis_mcp::McpAuthState::AwaitingBrowser | moltis_mcp::McpAuthState::Failed)
    )
}

fn restartable(state: &str, enabled: bool, auth_requires_user_action: bool) -> bool {
    enabled && state == "dead" && !auth_requires_user_action
}

fn restart_budget_available(count: u32) -> bool {
    count < MAX_RESTART_ATTEMPTS
}

fn restart_backoff(count: u32) -> Duration {
    std::cmp::min(BASE_BACKOFF * 2u32.saturating_pow(count), MAX_BACKOFF)
}

/// Run one health-check poll cycle. Returns `Some(statuses)` when status
/// changed or a server restarted so callers can broadcast an updated snapshot.
async fn poll_health_once(
    mcp: &LiveMcpService,
    prev_states: &mut HashMap<String, String>,
    restart_states: &mut HashMap<String, RestartState>,
) -> Option<Vec<moltis_mcp::manager::ServerStatus>> {
    let mut statuses = mcp.manager().status_all().await;

    let mut changed = false;
    let mut restarted_any = false;
    for s in &statuses {
        let prev = prev_states.get(&s.name).map(String::as_str);
        if prev != Some(&s.state) {
            changed = true;
        }

        // Auto-restart dead servers, including servers whose initial startup
        // failed. OAuth states that require user action cannot be fixed by
        // retrying and must not consume the retry budget.
        let requires_user_action = auth_requires_user_action(s.auth_state);
        if restartable(&s.state, s.enabled, requires_user_action) {
            let rs = restart_states
                .entry(s.name.clone())
                .or_insert(RestartState {
                    count: 0,
                    last_attempt: Instant::now() - MAX_BACKOFF,
                });

            if restart_budget_available(rs.count) {
                let backoff = restart_backoff(rs.count);
                if rs.last_attempt.elapsed() >= backoff {
                    info!(
                        server = %s.name,
                        attempt = rs.count + 1,
                        "auto-restarting dead MCP server"
                    );
                    rs.count += 1;
                    rs.last_attempt = Instant::now();

                    match mcp.manager().restart_server(&s.name).await {
                        Ok(()) => {
                            mcp.sync_tools_if_ready().await;
                            restart_states.remove(&s.name);
                            restarted_any = true;
                            changed = true;
                            info!(server = %s.name, "MCP server auto-restarted");
                        },
                        Err(e) => {
                            warn!(
                                server = %s.name,
                                error = %e,
                                "MCP auto-restart failed"
                            );
                        },
                    }
                }
            } else if rs.count == MAX_RESTART_ATTEMPTS {
                warn!(
                    server = %s.name,
                    "MCP server exceeded max restart attempts, giving up"
                );
                rs.count += 1; // prevent repeating this warning
            }
        }

        // Reset restart counter when a server is running or explicitly stopped.
        if s.state == "running" || s.state == "stopped" {
            restart_states.remove(&s.name);
        }
    }

    if restarted_any {
        statuses = mcp.manager().status_all().await;
    }

    for s in &statuses {
        if s.state == "running" || s.state == "stopped" {
            restart_states.remove(&s.name);
        }
        prev_states.insert(s.name.clone(), s.state.clone());
    }

    // Remove entries for servers no longer in the registry.
    prev_states.retain(|name, _| statuses.iter().any(|s| &s.name == name));
    restart_states.retain(|name, _| statuses.iter().any(|s| &s.name == name));

    if changed {
        Some(statuses)
    } else {
        None
    }
}

/// Run the health monitor loop. Checks all MCP servers periodically,
/// broadcasts status changes, and auto-restarts dead servers with backoff.
pub async fn run_health_monitor(state: Arc<GatewayState>, mcp: Arc<LiveMcpService>) {
    let mut prev_states: HashMap<String, String> = HashMap::new();
    let mut restart_states: HashMap<String, RestartState> = HashMap::new();

    loop {
        tokio::time::sleep(POLL_INTERVAL).await;

        if let Some(statuses) = poll_health_once(&mcp, &mut prev_states, &mut restart_states).await
        {
            let payload = serde_json::to_value(&statuses).unwrap_or_default();
            broadcast(&state, "mcp.status", payload, BroadcastOpts::default()).await;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    async fn spawn_toggleable_mcp_server(
        ready: Arc<AtomicBool>,
        hits: Arc<AtomicUsize>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let ready = Arc::clone(&ready);
                let hits = Arc::clone(&hits);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    hits.fetch_add(1, Ordering::SeqCst);

                    if !ready.load(Ordering::SeqCst) {
                        let resp = "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 11\r\nConnection: close\r\n\r\nstarting up";
                        let _ = stream.write_all(resp.as_bytes()).await;
                        return;
                    }

                    if req.starts_with("GET ") {
                        let resp =
                            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
                        let _ = stream.write_all(resp.as_bytes()).await;
                        return;
                    }

                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
                    let json: serde_json::Value =
                        serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
                    let method = json.get("method").and_then(|v| v.as_str()).unwrap_or("");
                    let id = json.get("id").cloned().unwrap_or(serde_json::json!(1));

                    let (status, payload) = match method {
                        "initialize" => (
                            "200 OK",
                            serde_json::json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "protocolVersion": moltis_mcp::types::PROTOCOL_VERSION,
                                    "capabilities": { "tools": {} },
                                    "serverInfo": { "name": "remote-delayed" }
                                }
                            })
                            .to_string(),
                        ),
                        "notifications/initialized" => ("202 Accepted", String::new()),
                        "tools/list" => (
                            "200 OK",
                            serde_json::json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "tools": [
                                        {
                                            "name": "hello",
                                            "description": "Say hello",
                                            "inputSchema": { "type": "object" }
                                        }
                                    ]
                                }
                            })
                            .to_string(),
                        ),
                        _ => (
                            "200 OK",
                            serde_json::json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {}
                            })
                            .to_string(),
                        ),
                    };

                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://{addr}/mcp"), handle)
    }

    #[test]
    fn test_backoff_calculation() {
        // Verify backoff growth: 5, 10, 20, 40, 80 (capped at 300)
        for i in 0..MAX_RESTART_ATTEMPTS {
            let backoff = restart_backoff(i);
            assert!(backoff >= BASE_BACKOFF);
            assert!(backoff <= MAX_BACKOFF);
        }
    }

    #[test]
    fn test_max_backoff_cap() {
        let backoff = restart_backoff(10);
        assert_eq!(backoff, MAX_BACKOFF);
    }

    #[test]
    fn test_startup_failure_is_restartable() {
        assert!(restartable("dead", true, false));
    }

    #[test]
    fn test_stopped_server_is_not_restartable() {
        assert!(!restartable("stopped", true, false));
    }

    #[test]
    fn test_oauth_failure_is_not_restartable() {
        assert!(!restartable("dead", true, true));
    }

    #[test]
    fn test_auth_states_requiring_user_action_are_not_auto_retried() {
        assert!(auth_requires_user_action(Some(
            moltis_mcp::McpAuthState::AwaitingBrowser
        )));
        assert!(auth_requires_user_action(Some(
            moltis_mcp::McpAuthState::Failed
        )));
        assert!(!auth_requires_user_action(Some(
            moltis_mcp::McpAuthState::Authenticated
        )));
        assert!(!auth_requires_user_action(None));
    }

    #[test]
    fn test_restart_limit() {
        assert!(restart_budget_available(MAX_RESTART_ATTEMPTS - 1));
        assert!(!restart_budget_available(MAX_RESTART_ATTEMPTS));
    }

    #[test]
    fn test_restart_backoff_schedule() {
        assert_eq!(restart_backoff(0), Duration::from_secs(5));
        assert_eq!(restart_backoff(1), Duration::from_secs(10));
        assert_eq!(restart_backoff(2), Duration::from_secs(20));
        assert_eq!(restart_backoff(3), Duration::from_secs(40));
        assert_eq!(restart_backoff(4), Duration::from_secs(80));
    }

    #[tokio::test]
    async fn test_poll_health_once_retries_failed_startup_and_recovers_remote_server() {
        let ready = Arc::new(AtomicBool::new(false));
        let hits = Arc::new(AtomicUsize::new(0));
        let (url, server_handle) =
            spawn_toggleable_mcp_server(Arc::clone(&ready), Arc::clone(&hits)).await;

        let mut registry = moltis_mcp::McpRegistry::new();
        registry
            .servers
            .insert("delayed".into(), moltis_mcp::McpServerConfig {
                transport: moltis_mcp::TransportType::StreamableHttp,
                url: Some(secrecy::Secret::new(url)),
                enabled: true,
                ..Default::default()
            });
        let manager = Arc::new(moltis_mcp::McpManager::new(registry));
        let mcp = LiveMcpService::new(Arc::clone(&manager), HashMap::new(), None);

        // Initial startup fails while the remote server is still booting.
        assert!(manager.start_enabled().await.is_empty());
        assert_eq!(manager.status("delayed").await.unwrap().state, "dead");

        // Remote server finishes booting before the next health poll.
        ready.store(true, Ordering::SeqCst);

        let mut prev_states = HashMap::new();
        let mut restart_states = HashMap::new();
        let updated = poll_health_once(&mcp, &mut prev_states, &mut restart_states)
            .await
            .expect("status snapshot should be broadcast after recovery");

        let status = updated.iter().find(|s| s.name == "delayed").unwrap();
        assert_eq!(status.state, "running");
        assert_eq!(status.tool_count, 1);
        assert_eq!(
            prev_states.get("delayed").map(String::as_str),
            Some("running")
        );
        assert!(!restart_states.contains_key("delayed"));

        server_handle.abort();
    }

    #[tokio::test]
    async fn test_poll_health_once_skips_oauth_failed_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let server_handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                hits_clone.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let resp = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let mut registry = moltis_mcp::McpRegistry::new();
        registry
            .servers
            .insert("oauth-remote".into(), moltis_mcp::McpServerConfig {
                transport: moltis_mcp::TransportType::StreamableHttp,
                url: Some(secrecy::Secret::new(format!("http://{addr}/mcp"))),
                enabled: true,
                oauth: Some(moltis_mcp::McpOAuthConfig {
                    client_id: "test-client".into(),
                    client_secret: None,
                    auth_url: "https://auth.example.com/authorize".into(),
                    token_url: "https://auth.example.com/token".into(),
                    scopes: vec![],
                }),
                ..Default::default()
            });
        let manager = Arc::new(moltis_mcp::McpManager::new(registry));
        let mcp = LiveMcpService::new(Arc::clone(&manager), HashMap::new(), None);

        assert!(manager.start_enabled().await.is_empty());
        let initial_hits = hits.load(Ordering::SeqCst);
        let status = manager.status("oauth-remote").await.unwrap();
        assert_eq!(status.state, "dead");
        assert_eq!(status.auth_state, Some(moltis_mcp::McpAuthState::Failed));

        let mut prev_states = HashMap::new();
        let mut restart_states = HashMap::new();
        let _ = poll_health_once(&mcp, &mut prev_states, &mut restart_states).await;

        assert_eq!(
            hits.load(Ordering::SeqCst),
            initial_hits,
            "OAuth-failed server must not be auto-retried by health monitor"
        );
        assert!(!restart_states.contains_key("oauth-remote"));

        server_handle.abort();
    }

    #[tokio::test]
    async fn test_poll_health_once_stops_after_max_restart_attempts() {
        let mut registry = moltis_mcp::McpRegistry::new();
        registry
            .servers
            .insert("broken".into(), moltis_mcp::McpServerConfig {
                command: "moltis-issue-1271-missing-command".into(),
                enabled: true,
                ..Default::default()
            });
        let manager = Arc::new(moltis_mcp::McpManager::new(registry));
        let mcp = LiveMcpService::new(Arc::clone(&manager), HashMap::new(), None);

        assert!(manager.start_enabled().await.is_empty());

        let mut prev_states = HashMap::new();
        let mut restart_states: HashMap<String, RestartState> = HashMap::new();
        for expected in 1..=MAX_RESTART_ATTEMPTS {
            if let Some(rs) = restart_states.get_mut("broken") {
                rs.last_attempt = Instant::now() - MAX_BACKOFF;
            }
            let _ = poll_health_once(&mcp, &mut prev_states, &mut restart_states).await;
            assert_eq!(restart_states["broken"].count, expected);
        }

        // Next poll hits the max-attempts warning branch and stops retrying.
        restart_states.get_mut("broken").unwrap().last_attempt = Instant::now() - MAX_BACKOFF;
        let _ = poll_health_once(&mcp, &mut prev_states, &mut restart_states).await;
        assert_eq!(restart_states["broken"].count, MAX_RESTART_ATTEMPTS + 1);
    }
}
