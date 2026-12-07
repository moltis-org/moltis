//! GraphQL HTTP handlers for the gateway.
//!
//! These handlers bridge `AppState` to the `moltis-graphql` schema, providing
//! GraphiQL on GET `/graphql`, query/mutation execution on POST `/graphql`,
//! and WebSocket subscriptions on GET `/graphql`.

use std::{net::SocketAddr, sync::Arc};

use {
    async_graphql::http::{GraphiQLPlugin, GraphiQLSource},
    async_trait::async_trait,
    axum::{
        Extension, Json,
        extract::{ConnectInfo, FromRequestParts, Request, State, WebSocketUpgrade},
        http::{HeaderMap, StatusCode, header},
        response::{Html, IntoResponse, Response},
    },
    serde_json::Value,
};

use moltis_gateway::{
    auth::{AuthIdentity, AuthMethod},
    services::{ChatService, ServiceResult},
    state::GatewayState,
};

use crate::{
    auth_middleware,
    server::{AppState, is_same_origin, websocket_origin_host},
};

/// `SystemInfoService` implementation backed by the gateway's live state.
///
/// Covers methods that read gateway-internal data (connections, nodes, hooks,
/// heartbeat) rather than delegating to a domain service crate.
pub struct GatewaySystemInfoService {
    pub state: Arc<GatewayState>,
}

/// GraphQL chat shim that resolves the live chat service at call time.
///
/// GraphQL schema construction happens before the late-bound chat service is
/// attached. Resolving through `GatewayState::chat()` keeps GraphQL aligned
/// with RPC/WebSocket behavior after the override is installed.
pub struct GraphqlChatServiceProxy {
    pub state: Arc<GatewayState>,
}

#[async_trait]
impl ChatService for GraphqlChatServiceProxy {
    async fn send(&self, params: Value) -> ServiceResult {
        self.state.chat().send(params).await
    }

    async fn send_sync(&self, params: Value) -> ServiceResult {
        self.state.chat().send_sync(params).await
    }

    async fn abort(&self, params: Value) -> ServiceResult {
        self.state.chat().abort(params).await
    }

    async fn cancel_queued(&self, params: Value) -> ServiceResult {
        self.state.chat().cancel_queued(params).await
    }

    async fn history(&self, params: Value) -> ServiceResult {
        self.state.chat().history(params).await
    }

    async fn inject(&self, params: Value) -> ServiceResult {
        self.state.chat().inject(params).await
    }

    async fn clear(&self, params: Value) -> ServiceResult {
        self.state.chat().clear(params).await
    }

    async fn compact(&self, params: Value) -> ServiceResult {
        self.state.chat().compact(params).await
    }

    async fn context(&self, params: Value) -> ServiceResult {
        self.state.chat().context(params).await
    }

    async fn raw_prompt(&self, params: Value) -> ServiceResult {
        self.state.chat().raw_prompt(params).await
    }

    async fn full_context(&self, params: Value) -> ServiceResult {
        self.state.chat().full_context(params).await
    }

    async fn active(&self, params: Value) -> ServiceResult {
        self.state.chat().active(params).await
    }

    async fn active_session_keys(&self) -> Vec<String> {
        self.state.chat().active_session_keys().await
    }

    async fn active_thinking_text(&self, session_key: &str) -> Option<String> {
        self.state.chat().active_thinking_text(session_key).await
    }

    async fn active_voice_pending(&self, session_key: &str) -> bool {
        self.state.chat().active_voice_pending(session_key).await
    }

    async fn peek(&self, params: Value) -> ServiceResult {
        self.state.chat().peek(params).await
    }
}

pub fn build_graphql_schema(state: Arc<GatewayState>) -> moltis_graphql::MoltisSchema {
    let system_info = Arc::new(GatewaySystemInfoService {
        state: Arc::clone(&state),
    });
    let chat = Arc::new(GraphqlChatServiceProxy {
        state: Arc::clone(&state),
    });
    let services = state.services.to_services_with_chat(system_info, chat);
    moltis_graphql::build_schema(services, state.broadcaster.graphql_broadcast.clone())
}

#[async_trait::async_trait]
impl moltis_service_traits::SystemInfoService for GatewaySystemInfoService {
    async fn health(&self) -> ServiceResult {
        let count = self.state.client_count().await;
        Ok(serde_json::json!({
            "ok": true,
            "connections": count,
        }))
    }

    async fn status(&self) -> ServiceResult {
        let client_count = self.state.client_count().await;
        Ok(serde_json::json!({
            "hostname": self.state.hostname,
            "version": self.state.version,
            "connections": client_count,
            "uptimeMs": self.state.uptime_ms(),
        }))
    }

    async fn system_presence(&self) -> ServiceResult {
        let clients: Vec<_> = {
            let registry = self.state.client_registry.read().await;
            registry
                .clients
                .values()
                .map(|c| {
                    serde_json::json!({
                        "connId": c.conn_id,
                        "role": c.role(),
                        "connectedAt": c.connected_at.elapsed().as_secs(),
                    })
                })
                .collect()
        };
        let inner = self.state.inner.read().await;
        let nodes: Vec<_> = inner
            .nodes
            .list()
            .iter()
            .map(|n| {
                serde_json::json!({
                    "nodeId": n.node_id,
                    "connId": n.conn_id,
                    "displayName": n.display_name,
                    "platform": n.platform,
                    "version": n.version,
                })
            })
            .collect();
        Ok(serde_json::json!({ "clients": clients, "nodes": nodes }))
    }

    async fn node_list(&self) -> ServiceResult {
        let inner = self.state.inner.read().await;
        let nodes: Vec<_> = inner
            .nodes
            .list()
            .iter()
            .map(|n| {
                serde_json::json!({
                    "nodeId": n.node_id,
                    "connId": n.conn_id,
                    "displayName": n.display_name,
                    "platform": n.platform,
                    "version": n.version,
                })
            })
            .collect();
        Ok(serde_json::json!(nodes))
    }

    async fn node_describe(&self, params: Value) -> ServiceResult {
        let node_id = params
            .get("nodeId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "missing nodeId".to_string())?;
        let inner = self.state.inner.read().await;
        let node = inner
            .nodes
            .get(node_id)
            .ok_or_else(|| "node not found".to_string())?;
        Ok(serde_json::json!({
            "nodeId": node.node_id,
            "displayName": node.display_name,
            "platform": node.platform,
            "version": node.version,
            "capabilities": node.capabilities,
            "commands": node.commands,
            "permissions": node.permissions,
            "pathEnv": node.path_env,
            "remoteIp": node.remote_ip,
            "connectedAt": node.connected_at.elapsed().as_secs(),
        }))
    }

    async fn hooks_list(&self) -> ServiceResult {
        let inner = self.state.inner.read().await;
        let hooks: Vec<_> = inner
            .discovered_hooks
            .iter()
            .map(|h| {
                serde_json::json!({
                    "name": h.name,
                    "description": h.description,
                    "emoji": h.emoji,
                    "events": h.events,
                    "enabled": h.enabled,
                    "eligible": h.eligible,
                    "callCount": h.call_count,
                    "failureCount": h.failure_count,
                    "source": h.source,
                    "priority": h.priority,
                })
            })
            .collect();
        Ok(serde_json::json!(hooks))
    }

    async fn heartbeat_status(&self) -> ServiceResult {
        let inner = self.state.inner.read().await;
        Ok(serde_json::json!({ "config": inner.heartbeat_config }))
    }

    async fn heartbeat_runs(&self, _params: Value) -> ServiceResult {
        Ok(serde_json::json!([]))
    }
}

async fn resolve_graphql_auth(
    state: &AppState,
    identity: Option<&AuthIdentity>,
    headers: &HeaderMap,
    remote_addr: Option<SocketAddr>,
) -> Result<moltis_graphql::GqlAuth, Box<Response>> {
    if let Some(id) = identity {
        return resolve_graphql_auth_inner(state.gateway.credential_store.is_some(), Some(id));
    }

    let Some(ref store) = state.gateway.credential_store else {
        return Ok(moltis_graphql::GqlAuth::unrestricted());
    };

    // In headless builds (graphql enabled without web-ui), `auth_gate` does not
    // run, so fall back to `check_auth` directly using request headers/peer info.
    let is_local = remote_addr.is_some_and(|addr| {
        moltis_auth::is_local_connection(
            headers,
            addr,
            state.gateway.behind_proxy,
            state.gateway.trust_docker_loopback,
        )
    });
    match auth_middleware::check_auth(store, headers, is_local).await {
        auth_middleware::AuthResult::Allowed(id) => resolve_graphql_auth_inner(true, Some(&id)),
        auth_middleware::AuthResult::SetupRequired | auth_middleware::AuthResult::Unauthorized => {
            resolve_graphql_auth_inner(true, None)
        },
    }
}

fn resolve_graphql_auth_inner(
    has_credential_store: bool,
    identity: Option<&AuthIdentity>,
) -> Result<moltis_graphql::GqlAuth, Box<Response>> {
    match identity {
        Some(id) if id.method == AuthMethod::ApiKey => {
            Ok(moltis_graphql::GqlAuth::with_scopes(id.scopes.clone()))
        },
        Some(_) => Ok(moltis_graphql::GqlAuth::unrestricted()),
        None if has_credential_store => Err(Box::new(
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "not authenticated" })),
            )
                .into_response(),
        )),
        None => Ok(moltis_graphql::GqlAuth::unrestricted()),
    }
}

fn is_valid_graphql_ws_origin(headers: &HeaderMap, behind_proxy: bool) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let Some(host) = websocket_origin_host(headers, behind_proxy) else {
        return false;
    };
    is_same_origin(origin, &host)
}

/// Handle GET `/graphql`:
///
/// - Standard HTTP GET: returns GraphiQL.
/// - WebSocket upgrade GET: upgrades to GraphQL subscriptions.
pub async fn graphql_get_handler(State(state): State<AppState>, req: Request) -> impl IntoResponse {
    if !state.gateway.is_graphql_enabled() {
        return graphql_disabled_response();
    }

    let (mut parts, _body) = req.into_parts();

    if is_websocket_upgrade_request(&parts.headers) {
        if !is_valid_graphql_ws_origin(&parts.headers, state.gateway.behind_proxy) {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "cross-origin WebSocket upgrade rejected" })),
            )
                .into_response();
        }

        let remote_addr = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| *addr);
        let gql_auth = match resolve_graphql_auth(
            &state,
            parts.extensions.get::<AuthIdentity>(),
            &parts.headers,
            remote_addr,
        )
        .await
        {
            Ok(auth) => auth,
            Err(resp) => return *resp,
        };

        let protocol =
            match async_graphql_axum::GraphQLProtocol::from_request_parts(&mut parts, &()).await {
                Ok(protocol) => protocol,
                Err(status) => return status.into_response(),
            };

        let ws = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(ws) => ws,
            Err(rejection) => return rejection.into_response(),
        };

        return graphql_ws_response(&state, protocol, ws, gql_auth);
    }

    graphiql_response()
}

/// Handle GraphQL queries and mutations.
pub async fn graphql_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    identity: Option<Extension<AuthIdentity>>,
    req: async_graphql_axum::GraphQLRequest,
) -> impl IntoResponse {
    if !state.gateway.is_graphql_enabled() {
        return graphql_disabled_response();
    }

    let remote_addr = connect_info.map(|Extension(ConnectInfo(addr))| addr);
    let gql_auth = match resolve_graphql_auth(
        &state,
        identity.as_ref().map(|Extension(id)| id),
        &headers,
        remote_addr,
    )
    .await
    {
        Ok(auth) => auth,
        Err(resp) => return *resp,
    };

    async_graphql_axum::GraphQLResponse::from(
        state
            .graphql_schema
            .execute(req.into_inner().data(gql_auth))
            .await,
    )
    .into_response()
}

fn graphql_ws_response(
    state: &AppState,
    protocol: async_graphql_axum::GraphQLProtocol,
    ws: WebSocketUpgrade,
    gql_auth: moltis_graphql::GqlAuth,
) -> Response {
    let schema = state.graphql_schema.clone();
    ws.protocols(["graphql-transport-ws", "graphql-ws"])
        .on_upgrade(move |socket| {
            let mut data = async_graphql::Data::default();
            data.insert(gql_auth);
            let resp =
                async_graphql_axum::GraphQLWebSocket::new(socket, schema, protocol).with_data(data);
            async move {
                resp.serve().await;
            }
        })
        .into_response()
}

fn graphiql_response() -> Response {
    let asset_guard_plugin = GraphiQLPlugin {
        name: "MoltisGraphiQLAssetGuard",
        constructor: "",
        head_assets: Some(
            r##"<script>
  (function () {
    function fallbackUi() {
      if (window.React && window.React.createElement) {
        return window.React.createElement(
          "div",
          {
            style: {
              padding: "1rem",
              fontFamily: "system-ui, sans-serif",
              color: "#666"
            }
          },
          "GraphiQL assets failed to load. Check network access and reload."
        );
      }
      return null;
    }

    if (!window.React) {
      window.React = {
        createElement: function () {
          return null;
        }
      };
    }

    if (!window.GraphiQL) {
      function GraphiQLFallback() {
        return fallbackUi();
      }
      GraphiQLFallback.createFetcher = function () {
        return function () {
          return Promise.resolve();
        };
      };
      window.GraphiQL = GraphiQLFallback;
    }

    if (!window.ReactDOM) {
      window.ReactDOM = {
        createRoot: function () {
          return {
            render: function () {
              var root = document.getElementById("graphiql");
              if (root) {
                root.textContent = "GraphiQL assets failed to load. Check network access and reload.";
                root.style.padding = "1rem";
                root.style.fontFamily = "system-ui, sans-serif";
                root.style.color = "#666";
              }
            }
          };
        }
      };
    }
  })();
</script>"##,
        ),
        body_assets: None,
        pre_configs: None,
        props: None,
    };
    let plugins = [asset_guard_plugin];

    Html(
        GraphiQLSource::build()
            .endpoint("/graphql")
            .subscription_endpoint("/graphql")
            .plugins(&plugins)
            .finish(),
    )
    .into_response()
}

fn graphql_disabled_response() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({ "error": "graphql server is disabled" })),
    )
        .into_response()
}

fn is_websocket_upgrade_request(headers: &HeaderMap) -> bool {
    // A proper WS upgrade has Connection: Upgrade AND Upgrade: websocket,
    // but we also accept the presence of Sec-WebSocket-Key as a fallback
    // since some clients (e.g. graphql-ws) may omit the Connection header.
    let has_upgrade_header = headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(',')
                .any(|t| t.trim().eq_ignore_ascii_case("websocket"))
        })
        .unwrap_or(false);

    has_upgrade_header || headers.contains_key(header::SEC_WEBSOCKET_KEY)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_identity_preserves_scoped_permissions() {
        let readonly = AuthIdentity {
            method: AuthMethod::ApiKey,
            scopes: vec!["operator.read".into()],
        };
        let auth = resolve_graphql_auth_inner(true, Some(&readonly)).unwrap();
        assert!(auth.can_read());
        assert!(!auth.can_write());
        assert!(!auth.is_admin());

        let admin = AuthIdentity {
            method: AuthMethod::ApiKey,
            scopes: vec!["operator.admin".into()],
        };
        let auth = resolve_graphql_auth_inner(true, Some(&admin)).unwrap();
        assert!(auth.is_admin());
    }

    #[test]
    fn password_session_is_unrestricted() {
        let session = AuthIdentity {
            method: AuthMethod::Password,
            scopes: Vec::new(),
        };
        let auth = resolve_graphql_auth_inner(true, Some(&session)).unwrap();
        assert!(auth.is_admin());
    }

    #[test]
    fn missing_identity_fails_closed_when_credential_store_is_enabled() {
        let err = resolve_graphql_auth_inner(true, None).unwrap_err();
        assert_eq!(err.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn headless_graphql_auth_fallback_authenticates_headers_and_preserves_scopes() {
        use {
            crate::server::build_gateway_base,
            moltis_gateway::{
                auth::{self, CredentialStore},
                methods::MethodRegistry,
                services::GatewayServices,
            },
            std::net::{IpAddr, Ipv4Addr},
        };

        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let store = Arc::new(
            CredentialStore::with_config(pool, &moltis_config::AuthConfig::default())
                .await
                .unwrap(),
        );
        let test_password = format!("test-{}", uuid::Uuid::new_v4());
        store.set_initial_password(&test_password).await.unwrap();
        let (_, read_key) = store
            .create_api_key("readonly", Some(&["operator.read".to_string()]))
            .await
            .unwrap();
        let (_, admin_key) = store
            .create_api_key("admin", Some(&["operator.admin".to_string()]))
            .await
            .unwrap();
        let session = store.create_session().await.unwrap();

        let gateway = GatewayState::with_options(
            auth::resolve_auth(None, None),
            GatewayServices::noop(),
            moltis_config::MoltisConfig::default(),
            None,
            Some(Arc::clone(&store)),
            None,
            false,
            true,
            false,
            false,
            None,
            None,
            Arc::new(moltis_code_index::CodeIndex::config_only(
                moltis_code_index::CodeIndexConfig::default(),
            )),
            18789,
            false,
            None,
            None,
            #[cfg(feature = "metrics")]
            None,
            #[cfg(feature = "metrics")]
            None,
            #[cfg(feature = "vault")]
            None,
        );
        let methods = Arc::new(MethodRegistry::new());
        #[cfg(feature = "push-notifications")]
        let (_router, app_state) = build_gateway_base(gateway, methods, None, None);
        #[cfg(not(feature = "push-notifications"))]
        let (_router, app_state) = build_gateway_base(gateway, methods, None);

        let remote = Some(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10)),
            44321,
        ));

        // Missing credentials with no AuthIdentity extension still fails closed.
        let unauthed = resolve_graphql_auth(&app_state, None, &HeaderMap::new(), remote).await;
        assert_eq!(unauthed.unwrap_err().status(), StatusCode::UNAUTHORIZED);

        // Bearer read-only API key authenticates via check_auth and preserves scopes.
        let mut read_headers = HeaderMap::new();
        read_headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {read_key}").parse().unwrap(),
        );
        let read_ctx = resolve_graphql_auth(&app_state, None, &read_headers, remote)
            .await
            .expect("valid read API key should authenticate in headless mode");
        assert!(read_ctx.can_read());
        assert!(!read_ctx.can_write());
        assert!(!read_ctx.is_admin());

        // Bearer admin API key preserves admin scope.
        let mut admin_headers = HeaderMap::new();
        admin_headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {admin_key}").parse().unwrap(),
        );
        let admin_ctx = resolve_graphql_auth(&app_state, None, &admin_headers, remote)
            .await
            .expect("valid admin API key should authenticate in headless mode");
        assert!(admin_ctx.is_admin());

        // Session cookie authenticates as unrestricted interactive session.
        let mut cookie_headers = HeaderMap::new();
        cookie_headers.insert(
            header::COOKIE,
            format!("moltis_session={session}").parse().unwrap(),
        );
        let session_ctx = resolve_graphql_auth(&app_state, None, &cookie_headers, remote)
            .await
            .expect("valid session cookie should authenticate in headless mode");
        assert!(session_ctx.is_admin());
    }
}
