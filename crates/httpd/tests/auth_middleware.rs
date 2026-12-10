#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Integration tests for the auth middleware protecting API endpoints.

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use secrecy::ExposeSecret;

use tokio::net::TcpListener;
#[cfg(all(feature = "graphql", feature = "web-ui"))]
use tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest};

use async_trait::async_trait;

use {
    moltis_gateway::{
        auth::{self, CredentialStore},
        methods::MethodRegistry,
        services::{GatewayServices, OnboardingService, ServiceResult},
        state::GatewayState,
    },
    moltis_httpd::server::{build_gateway_base, finalize_gateway_app},
};

fn next_test_secret_id() -> u64 {
    static NEXT_TEST_SECRET_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_TEST_SECRET_ID.fetch_add(1, Ordering::Relaxed)
}

fn generated_password() -> String {
    format!("pw-{:016x}", next_test_secret_id())
}

fn different_password(forbidden: &str) -> String {
    loop {
        let candidate = generated_password();
        if candidate != forbidden {
            return candidate;
        }
    }
}

fn generated_setup_code() -> String {
    format!("{:06}", (next_test_secret_id() % 900_000) + 100_000)
}

fn different_setup_code(forbidden: &str) -> String {
    loop {
        let candidate = generated_setup_code();
        if candidate != forbidden {
            return candidate;
        }
    }
}

fn json_password(password: &str) -> String {
    serde_json::json!({ "password": password }).to_string()
}

fn json_password_with_setup_code(password: &str, setup_code: &str) -> String {
    serde_json::json!({
        "password": password,
        "setup_code": setup_code,
    })
    .to_string()
}

fn json_new_password(new_password: &str) -> String {
    serde_json::json!({ "new_password": new_password }).to_string()
}

async fn set_initial_test_password(store: &CredentialStore) -> String {
    let password = generated_password();
    store.set_initial_password(&password).await.unwrap();
    password
}

/// Start a test server with a credential store (auth enabled).
async fn start_auth_server() -> (SocketAddr, Arc<CredentialStore>) {
    let (addr, store, _state) = start_auth_server_with_state().await;
    (addr, store)
}

/// Start a test server and also return the GatewayState for setup code tests.
async fn start_auth_server_with_state() -> (SocketAddr, Arc<CredentialStore>, Arc<GatewayState>) {
    start_auth_server_impl(false, false).await
}

/// Start a localhost-only test server.
async fn start_localhost_server() -> (SocketAddr, Arc<CredentialStore>, Arc<GatewayState>) {
    start_auth_server_impl(true, false).await
}

/// Start a test server that simulates being behind a proxy (all connections
/// treated as remote even though they originate from loopback).
async fn start_proxied_server() -> (SocketAddr, Arc<CredentialStore>, Arc<GatewayState>) {
    start_auth_server_impl(false, true).await
}

async fn start_auth_server_impl(
    localhost_only: bool,
    behind_proxy: bool,
) -> (SocketAddr, Arc<CredentialStore>, Arc<GatewayState>) {
    // Isolate each test process with its own config/data directory so
    // concurrent nextest processes don't race on shared config files.
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    // Leak the TempDir so it outlives the test (cleaned up on process exit).
    std::mem::forget(tmp);

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    let auth_config = moltis_config::AuthConfig::default();
    let cred_store = Arc::new(
        CredentialStore::with_config(pool, &auth_config)
            .await
            .unwrap(),
    );

    let resolved_auth = auth::resolve_auth(None, None);
    let services = GatewayServices::noop();
    let state = GatewayState::with_options(
        resolved_auth,
        services,
        moltis_config::MoltisConfig::default(),
        None,
        Some(Arc::clone(&cred_store)),
        None, // pairing_store
        localhost_only,
        behind_proxy,
        false, // trust_docker_loopback
        false,
        None,
        None,
        Arc::new(moltis_code_index::CodeIndex::config_only(
            moltis_code_index::CodeIndexConfig::default(),
        )),
        18789,
        false,
        None,
        None, // session_event_bus
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "vault")]
        None,
    );
    let state_clone = Arc::clone(&state);
    let methods = Arc::new(MethodRegistry::new());
    #[cfg(feature = "push-notifications")]
    let (router, app_state) = build_gateway_base(state, methods, None, None);
    #[cfg(not(feature = "push-notifications"))]
    let (router, app_state) = build_gateway_base(state, methods, None);

    let router = router.merge(moltis_web::web_routes());
    let app = finalize_gateway_app(router, app_state, false);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (addr, cred_store, state_clone)
}

/// Start a localhost test server with a vault attached.
#[cfg(feature = "vault")]
async fn start_localhost_server_with_vault() -> (
    SocketAddr,
    Arc<CredentialStore>,
    Arc<GatewayState>,
    Arc<moltis_vault::Vault>,
) {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    std::mem::forget(tmp);

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    moltis_vault::run_migrations(&pool).await.unwrap();
    let auth_config = moltis_config::AuthConfig::default();
    let vault = Arc::new(moltis_vault::Vault::new(pool.clone()).await.unwrap());
    let cred_store = Arc::new(
        CredentialStore::with_vault(pool, &auth_config, Some(Arc::clone(&vault)))
            .await
            .unwrap(),
    );

    let resolved_auth = auth::resolve_auth(None, None);
    let services = GatewayServices::noop();
    let state = GatewayState::with_options(
        resolved_auth,
        services,
        moltis_config::MoltisConfig::default(),
        None,
        Some(Arc::clone(&cred_store)),
        None, // pairing_store
        true,
        false,
        false, // trust_docker_loopback
        false,
        None,
        None,
        Arc::new(moltis_code_index::CodeIndex::config_only(
            moltis_code_index::CodeIndexConfig::default(),
        )),
        18789,
        false,
        None,
        None, // session_event_bus
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "vault")]
        Some(Arc::clone(&vault)),
    );
    let state_clone = Arc::clone(&state);
    let methods = Arc::new(MethodRegistry::new());
    #[cfg(feature = "push-notifications")]
    let (router, app_state) = build_gateway_base(state, methods, None, None);
    #[cfg(not(feature = "push-notifications"))]
    let (router, app_state) = build_gateway_base(state, methods, None);

    let router = router.merge(moltis_web::web_routes());
    let app = finalize_gateway_app(router, app_state, false);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (addr, cred_store, state_clone, vault)
}

/// Start a localhost test server with a vault and session store attached.
#[cfg(feature = "vault")]
async fn start_localhost_server_with_vault_and_session_store() -> (
    SocketAddr,
    Arc<CredentialStore>,
    Arc<GatewayState>,
    Arc<moltis_vault::Vault>,
    Arc<moltis_sessions::store::SessionStore>,
) {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    let sessions_dir = tmp.path().join("sessions");
    std::mem::forget(tmp);

    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    moltis_vault::run_migrations(&pool).await.unwrap();
    let auth_config = moltis_config::AuthConfig::default();
    let vault = Arc::new(moltis_vault::Vault::new(pool.clone()).await.unwrap());
    let cred_store = Arc::new(
        CredentialStore::with_vault(pool, &auth_config, Some(Arc::clone(&vault)))
            .await
            .unwrap(),
    );
    let session_store = Arc::new(moltis_sessions::store::SessionStore::new(sessions_dir));

    let resolved_auth = auth::resolve_auth(None, None);
    let services = GatewayServices::noop().with_session_store(Arc::clone(&session_store));
    let state = GatewayState::with_options(
        resolved_auth,
        services,
        moltis_config::MoltisConfig::default(),
        None,
        Some(Arc::clone(&cred_store)),
        None, // pairing_store
        true,
        false,
        false, // trust_docker_loopback
        false,
        None,
        None,
        Arc::new(moltis_code_index::CodeIndex::config_only(
            moltis_code_index::CodeIndexConfig::default(),
        )),
        18789,
        false,
        None,
        None, // session_event_bus
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "metrics")]
        None,
        #[cfg(feature = "vault")]
        Some(Arc::clone(&vault)),
    );
    let state_clone = Arc::clone(&state);
    let methods = Arc::new(MethodRegistry::new());
    #[cfg(feature = "push-notifications")]
    let (router, app_state) = build_gateway_base(state, methods, None, None);
    #[cfg(not(feature = "push-notifications"))]
    let (router, app_state) = build_gateway_base(state, methods, None);

    let router = router.merge(moltis_web::web_routes());
    let app = finalize_gateway_app(router, app_state, false);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (addr, cred_store, state_clone, vault, session_store)
}

/// Start a test server without a credential store (no auth).
async fn start_noauth_server() -> SocketAddr {
    let tmp = tempfile::tempdir().unwrap();
    moltis_config::set_config_dir(tmp.path().to_path_buf());
    moltis_config::set_data_dir(tmp.path().to_path_buf());
    std::mem::forget(tmp);

    let resolved_auth = auth::resolve_auth(None, None);
    let services = GatewayServices::noop();
    let state = GatewayState::new(resolved_auth, services);
    let methods = Arc::new(MethodRegistry::new());
    #[cfg(feature = "push-notifications")]
    let (router, app_state) = build_gateway_base(state, methods, None, None);
    #[cfg(not(feature = "push-notifications"))]
    let (router, app_state) = build_gateway_base(state, methods, None);

    let router = router.merge(moltis_web::web_routes());
    let app = finalize_gateway_app(router, app_state, false);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    addr
}

/// When no credential store is configured, all API routes pass through.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn no_auth_configured_passes_through() {
    let addr = start_noauth_server().await;
    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

/// When auth is configured but setup is not complete (no password set),
/// all API routes pass through.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn setup_not_complete_passes_through() {
    let (addr, _store) = start_auth_server().await;
    // No password set yet, so setup is not complete.
    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

/// When auth is configured and setup is complete, unauthenticated requests
/// to protected endpoints return 401.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn unauthenticated_returns_401() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error"], "not authenticated");
}

/// Authenticated request with a valid session cookie succeeds.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn session_cookie_auth_succeeds() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;
    let token = store.create_session().await.unwrap();

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://{addr}/api/bootstrap"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

/// Authenticated request with a valid API key in Bearer header succeeds.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn api_key_auth_succeeds() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;
    let (_id, raw_key) = store.create_api_key("test", None).await.unwrap();

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://{addr}/api/bootstrap"))
        .header("Authorization", format!("Bearer {raw_key}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

/// Unauthenticated request to /api/images/cached returns 401 when auth is set up.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn images_endpoint_returns_401() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    let resp = reqwest::get(format!("http://{addr}/api/images/cached"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

/// Public routes remain accessible without auth even when auth is configured.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn public_routes_accessible_without_auth() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    // /health is always public.
    let resp = reqwest::get(format!("http://{addr}/health")).await.unwrap();
    assert_eq!(resp.status(), 200);

    // /api/auth/status is public.
    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // /ws (node WebSocket endpoint) is public so device-token auth
    // happens at the WebSocket protocol layer, not HTTP middleware.
    // A plain GET returns 400 (not a WebSocket upgrade), but crucially
    // it must NOT return a 303 redirect to /login.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let resp = client
        .get(format!("http://{addr}/ws"))
        .send()
        .await
        .unwrap();
    assert_ne!(
        resp.status(),
        303,
        "/ws should not redirect to login — it must bypass auth middleware"
    );
    assert_eq!(
        resp.status(),
        400,
        "/ws should return 400 for a plain GET (not a WebSocket upgrade), confirming the handler was reached"
    );

    // SPA fallback (root page) is public.
    let resp = reqwest::get(format!("http://{addr}/")).await.unwrap();
    assert_eq!(resp.status(), 200);
}

/// GraphQL route is not public and requires authentication.
#[cfg(all(feature = "web-ui", feature = "graphql"))]
#[tokio::test]
async fn graphql_requires_auth_when_enabled() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let resp = client
        .get(format!("http://{addr}/graphql"))
        .send()
        .await
        .unwrap();

    assert!(resp.status().is_redirection());
    assert_eq!(
        resp.headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok()),
        Some("/login")
    );
}

/// Runtime GraphQL toggle takes effect immediately without restart.
#[cfg(all(feature = "web-ui", feature = "graphql"))]
#[tokio::test]
async fn graphql_runtime_toggle_applies_immediately() {
    let (addr, store, state) = start_auth_server_with_state().await;
    set_initial_test_password(&store).await;
    let token = store.create_session().await.unwrap();

    let client = reqwest::Client::new();
    let auth_header = format!("moltis_session={token}");

    let resp = client
        .get(format!("http://{addr}/graphql"))
        .header("Cookie", &auth_header)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    state.set_graphql_enabled(false);

    let resp = client
        .get(format!("http://{addr}/graphql"))
        .header("Cookie", &auth_header)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 503);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["error"], "graphql server is disabled");

    state.set_graphql_enabled(true);

    let resp = client
        .get(format!("http://{addr}/graphql"))
        .header("Cookie", &auth_header)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

/// GraphQL status query always returns an `uptimeMs` value.
#[cfg(all(feature = "web-ui", feature = "graphql"))]
#[tokio::test]
async fn graphql_status_includes_uptime_ms() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;
    let token = store.create_session().await.unwrap();

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/graphql"))
        .header("Cookie", format!("moltis_session={token}"))
        .header("Content-Type", "application/json")
        .body(serde_json::json!({ "query": "{ status { uptimeMs } }" }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    let body: serde_json::Value = resp.json().await.unwrap();
    let uptime_ms = body["data"]["status"]["uptimeMs"]
        .as_u64()
        .expect("uptimeMs should be present");
    assert!(uptime_ms < 60_000);
}

/// GraphQL subscriptions upgrade on `/graphql` with GraphQL WS subprotocols.
#[cfg(all(feature = "web-ui", feature = "graphql"))]
#[tokio::test]
async fn graphql_websocket_upgrade_supported_on_graphql_path() {
    let addr = start_noauth_server().await;

    let mut request = format!("ws://{addr}/graphql")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        "graphql-transport-ws".parse().unwrap(),
    );

    let (_socket, response) = connect_async(request).await.unwrap();
    assert_eq!(response.status().as_u16(), 101);
    assert_eq!(
        response
            .headers()
            .get("Sec-WebSocket-Protocol")
            .and_then(|value| value.to_str().ok()),
        Some("graphql-transport-ws")
    );
}

/// Legacy `/graphql/ws` endpoint is not supported, subscriptions must use `/graphql`.
#[cfg(all(feature = "web-ui", feature = "graphql"))]
#[tokio::test]
async fn graphql_websocket_upgrade_not_supported_on_legacy_path() {
    let addr = start_noauth_server().await;

    let mut request = format!("ws://{addr}/graphql/ws")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        "graphql-transport-ws".parse().unwrap(),
    );

    let result = connect_async(request).await;
    assert!(result.is_err());
}

/// Invalid session cookie returns 401.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn invalid_session_cookie_returns_401() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://{addr}/api/bootstrap"))
        .header("Cookie", "moltis_session=invalid_token")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

/// POST /api/auth/reset removes all auth and subsequent requests pass through.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn reset_auth_removes_all_authentication() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;
    let token = store.create_session().await.unwrap();

    // Protected endpoint requires auth.
    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);

    // Reset auth (requires session).
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/reset"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Now auth is disabled, so middleware passes through.
    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Auth-disabled mode should also bypass endpoint throttling.
    for _ in 0..220 {
        let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            200,
            "requests should not be rate-limited when auth is disabled"
        );
    }

    // /api/auth/status should report authenticated: true, auth_disabled: true.
    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["authenticated"], true);
    assert_eq!(body["setup_required"], false);
    assert_eq!(body["auth_disabled"], true);
}

/// After resetting auth then re-setting up, auth_disabled is cleared.
/// Reset generates a new setup code that must be provided.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn reenable_auth_after_reset() {
    let (addr, store, state) = start_auth_server_with_state().await;
    set_initial_test_password(&store).await;
    let token = store.create_session().await.unwrap();
    let new_password = generated_password();

    // Reset auth.
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/reset"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Reset should have generated a new setup code.
    let code = state
        .inner
        .read()
        .await
        .setup_code
        .as_ref()
        .unwrap()
        .expose_secret()
        .clone();

    // Setup without code should fail.
    let resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password(&new_password))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);

    // Re-enable: set up a new password with the correct setup code.
    let resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&new_password, &code))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Status should show auth_disabled: false, authenticated depends on cookie.
    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["auth_disabled"], false);
    assert_eq!(body["setup_required"], false);

    // Protected endpoints require auth again.
    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

/// Reset without session returns 401.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn reset_auth_requires_session() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/reset"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

/// Revoked API key returns 401.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn revoked_api_key_returns_401() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;
    let (id, raw_key) = store.create_api_key("test", None).await.unwrap();
    store.revoke_api_key(id).await.unwrap();

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://{addr}/api/bootstrap"))
        .header("Authorization", format!("Bearer {raw_key}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);
}

// ── Setup code tests ─────────────────────────────────────────────────────────

/// Setup without code when code is required returns 403.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn setup_without_code_when_required_returns_403() {
    let (addr, _store, state) = start_auth_server_with_state().await;
    let setup_code = generated_setup_code();
    let password = generated_password();
    state.inner.write().await.setup_code = Some(secrecy::Secret::new(setup_code));

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password(&password))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);
}

/// Setup with wrong code returns 403.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn setup_with_wrong_code_returns_403() {
    let (addr, _store, state) = start_auth_server_with_state().await;
    let setup_code = generated_setup_code();
    let wrong_code = different_setup_code(&setup_code);
    let password = generated_password();
    state.inner.write().await.setup_code = Some(secrecy::Secret::new(setup_code));

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&password, &wrong_code))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);
}

/// Setup with correct code succeeds.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn setup_with_correct_code_succeeds() {
    let (addr, _store, state) = start_auth_server_with_state().await;
    let setup_code = generated_setup_code();
    let password = generated_password();
    state.inner.write().await.setup_code = Some(secrecy::Secret::new(setup_code.clone()));

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/setup"))
        .header("Content-Type", "application/json")
        .body(json_password_with_setup_code(&password, &setup_code))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Code should be cleared after successful setup.
    assert!(state.inner.read().await.setup_code.is_none());
}

/// Setup code not required when already set up.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn setup_code_not_required_when_already_setup() {
    let (addr, store, _state) = start_auth_server_with_state().await;
    set_initial_test_password(&store).await;

    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["setup_code_required"], false);
}

/// Status reports setup_code_required when code is set.
/// Uses a "proxied" server so the local connection is treated as remote
/// (otherwise the three-tier model auto-bypasses auth for local connections
/// without a password, making setup_required = false).
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn status_reports_setup_code_required() {
    let (addr, _store, state) = start_proxied_server().await;
    let setup_code = generated_setup_code();
    state.inner.write().await.setup_code = Some(secrecy::Secret::new(setup_code));

    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["setup_code_required"], true);
    assert_eq!(body["setup_required"], true);
}

/// Setup code not required when auth is disabled.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn setup_code_not_required_when_auth_disabled() {
    let (addr, store, _state) = start_auth_server_with_state().await;
    set_initial_test_password(&store).await;
    let token = store.create_session().await.unwrap();

    // Reset auth to disable it.
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/reset"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["auth_disabled"], true);
    // After reset, a setup code is generated so setup_code_required is true.
    assert_eq!(body["setup_code_required"], true);
}

// ── Localhost tests ──────────────────────────────────────────────────────────

/// On localhost with no password, status returns authenticated: true.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn localhost_no_password_status_authenticated() {
    let (addr, _store, _state) = start_localhost_server().await;

    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["authenticated"], true);
    assert_eq!(body["setup_required"], false);
    assert_eq!(body["has_password"], false);
    assert_eq!(body["localhost_only"], true);
}

/// On localhost with no password, session-protected endpoints work (AuthSession bypass).
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn localhost_no_password_session_endpoints_accessible() {
    let (addr, _store, _state) = start_localhost_server().await;

    // /api/auth/api-keys requires AuthSession — should work on localhost without password.
    let resp = reqwest::get(format!("http://{addr}/api/auth/api-keys"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

/// On localhost with no password, can set a password via /api/auth/password/change.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn localhost_set_password_without_current() {
    let (addr, store, _state) = start_localhost_server().await;
    let new_password = generated_password();

    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/auth/password/change"))
        .header("Content-Type", "application/json")
        .body(json_new_password(&new_password))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    // Password should now be set.
    assert!(store.has_password().await.unwrap());
    assert!(store.verify_password(&new_password).await.unwrap());

    // After adding a password, localhost bypass should stop applying.
    let status = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let body: serde_json::Value = status.json().await.unwrap();
    assert_eq!(body["has_password"], true);
    assert_eq!(body["authenticated"], false);

    let protected = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(protected.status(), 401);
}

/// Unauthenticated POST to /api/sessions/:key/upload returns 401.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn upload_endpoint_requires_auth() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    // Unauthenticated POST should get 401.
    let client = reqwest::Client::new();
    let resp = client
        .post(format!("http://{addr}/api/sessions/main/upload"))
        .header("Content-Type", "audio/webm")
        .body(vec![0u8; 100])
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);

    // Authenticated POST should NOT get 401 (may get 503 since session store
    // is noop, but definitely not 401).
    let token = store.create_session().await.unwrap();
    let resp = client
        .post(format!("http://{addr}/api/sessions/main/upload"))
        .header("Cookie", format!("moltis_session={token}"))
        .header("Content-Type", "audio/webm")
        .body(vec![0u8; 100])
        .send()
        .await
        .unwrap();
    assert_ne!(resp.status(), 401);
}

/// Unauthenticated GET to /api/sessions/:key/media/:file returns 401.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn media_endpoint_requires_auth() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    // Unauthenticated GET should get 401.
    let resp = reqwest::get(format!("http://{addr}/api/sessions/main/media/test.png"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);

    // Authenticated GET should NOT get 401.
    let token = store.create_session().await.unwrap();
    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://{addr}/api/sessions/main/media/test.png"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_ne!(resp.status(), 401);
}

/// On localhost with password set, status returns has_password: true.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn localhost_with_password_requires_login() {
    let (addr, store, _state) = start_localhost_server().await;
    set_initial_test_password(&store).await;

    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    let body: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(body["has_password"], true);
    assert_eq!(body["setup_required"], false);
    // Not authenticated without a session.
    assert_eq!(body["authenticated"], false);
}

/// On localhost with a passkey registered, unauthenticated requests require login.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn localhost_with_passkey_requires_login() {
    let (addr, store, _state) = start_localhost_server().await;
    store
        .store_passkey(b"cred-1", "MacBook Touch ID", b"serialized-passkey")
        .await
        .unwrap();

    let status = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let body: serde_json::Value = status.json().await.unwrap();
    assert_eq!(body["has_passkeys"], true);
    assert_eq!(body["setup_required"], false);
    assert_eq!(body["authenticated"], false);

    let protected = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(protected.status(), 401);
}

/// When a new passkey host is detected after passkeys already exist, status
/// should expose a host-update warning for the UI banner.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn status_reports_passkey_host_update_warning() {
    let (addr, store, state) = start_localhost_server().await;
    store
        .store_passkey(b"cred-1", "MacBook Touch ID", b"serialized-passkey")
        .await
        .unwrap();

    state
        .add_passkey_host_update_pending("mybox.tail12345.ts.net")
        .await;

    let status = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let body: serde_json::Value = status.json().await.unwrap();
    assert_eq!(body["passkey_host_update_required"], true);
    assert_eq!(
        body["passkey_host_update_hosts"],
        serde_json::json!(["mybox.tail12345.ts.net"])
    );
}

// ── Three-tier model tests ──────────────────────────────────────────────────

/// Tier 3: proxied server + no password → protected API returns 401.
/// Remote connections without a password can only reach /api/auth/* for setup.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn proxied_no_password_protected_returns_401() {
    let (addr, _store, _state) = start_proxied_server().await;
    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        401,
        "remote connection without password must not access protected API"
    );
}

/// Tier 3: proxied server + no password → auth status is accessible (public route).
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn proxied_no_password_auth_status_accessible() {
    let (addr, _store, _state) = start_proxied_server().await;
    let resp = reqwest::get(format!("http://{addr}/api/auth/status"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.unwrap();
    // Remote connection: not auto-authenticated despite no password.
    assert_eq!(body["authenticated"], false);
    assert_eq!(body["setup_required"], true);
}

/// Tier 1: proxied server + password set → always requires auth.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn proxied_with_password_requires_auth() {
    let (addr, store, _state) = start_proxied_server().await;
    set_initial_test_password(&store).await;

    let resp = reqwest::get(format!("http://{addr}/api/bootstrap"))
        .await
        .unwrap();
    assert_eq!(resp.status(), 401);

    // With a valid session, it works.
    let token = store.create_session().await.unwrap();
    let client = reqwest::Client::new();
    let resp = client
        .get(format!("http://{addr}/api/bootstrap"))
        .header("Cookie", format!("moltis_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

// ── Cookie domain tests ─────────────────────────────────────────────────────

/// Login via /api/auth/login with a Host header containing a .localhost
/// subdomain (e.g. moltis.localhost) should set Domain=localhost on the
/// session cookie so the cookie is shared across all loopback hostnames.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn login_cookie_includes_domain_for_localhost_subdomain() {
    let (addr, store, _state) = start_localhost_server().await;
    let password = set_initial_test_password(&store).await;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let resp = client
        .post(format!("http://{addr}/api/auth/login"))
        .header("Host", "moltis.localhost:18080")
        .header("Content-Type", "application/json")
        .body(json_password(&password))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "login should succeed");

    let cookie_header = resp
        .headers()
        .get("set-cookie")
        .expect("login response must set a session cookie")
        .to_str()
        .unwrap();

    assert!(
        cookie_header.contains("Domain=localhost"),
        "session cookie should include Domain=localhost for .localhost host, got: {cookie_header}"
    );
    assert!(cookie_header.contains("moltis_session="));
}

/// Login with a plain localhost Host should also include Domain=localhost
/// so the cookie works for both localhost and moltis.localhost.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn login_cookie_includes_domain_for_plain_localhost() {
    let (addr, store, _state) = start_localhost_server().await;
    let password = set_initial_test_password(&store).await;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let resp = client
        .post(format!("http://{addr}/api/auth/login"))
        .header("Host", "localhost:18080")
        .header("Content-Type", "application/json")
        .body(json_password(&password))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    let cookie_header = resp
        .headers()
        .get("set-cookie")
        .expect("login response must set a session cookie")
        .to_str()
        .unwrap();

    assert!(
        cookie_header.contains("Domain=localhost"),
        "session cookie should include Domain=localhost for localhost host, got: {cookie_header}"
    );
}

/// Login with an external Host header should NOT add a Domain attribute
/// to the cookie (host-only cookie, no domain sharing).
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn login_cookie_omits_domain_for_external_host() {
    let (addr, store, _state) = start_localhost_server().await;
    let password = set_initial_test_password(&store).await;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let resp = client
        .post(format!("http://{addr}/api/auth/login"))
        .header("Host", "mybox.example.com:443")
        .header("Content-Type", "application/json")
        .body(json_password(&password))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);

    let cookie_header = resp
        .headers()
        .get("set-cookie")
        .expect("login response must set a session cookie")
        .to_str()
        .unwrap();

    assert!(
        !cookie_header.contains("Domain="),
        "session cookie should NOT include Domain for external host, got: {cookie_header}"
    );
}

/// Password login attempts are throttled to reduce brute-force attempts.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn login_endpoint_rate_limited_after_repeated_failures() {
    let (addr, store) = start_auth_server().await;
    let password = set_initial_test_password(&store).await;
    let wrong_password = different_password(&password);

    let client = reqwest::Client::new();

    for _ in 0..5 {
        let resp = client
            .post(format!("http://{addr}/api/auth/login"))
            .header("Content-Type", "application/json")
            .body(json_password(&wrong_password))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            401,
            "login should fail before throttle engages"
        );
    }

    let throttled = client
        .post(format!("http://{addr}/api/auth/login"))
        .header("Content-Type", "application/json")
        .body(json_password(&wrong_password))
        .send()
        .await
        .unwrap();

    assert_eq!(throttled.status(), 429);

    let retry_after = throttled
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    assert!(
        retry_after >= 1,
        "expected Retry-After header on throttled login response"
    );
}

/// Normal API endpoints are also throttled with a higher ceiling for regular use.
#[cfg(feature = "web-ui")]
#[tokio::test]
async fn api_endpoint_rate_limited_after_high_request_volume() {
    let (addr, store) = start_auth_server().await;
    set_initial_test_password(&store).await;

    let client = reqwest::Client::new();

    for _ in 0..180 {
        let resp = client
            .get(format!("http://{addr}/api/bootstrap"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            401,
            "unauthenticated protected requests should pass through auth middleware before throttle engages"
        );
    }

    let throttled = client
        .get(format!("http://{addr}/api/bootstrap"))
        .send()
        .await
        .unwrap();

    assert_eq!(throttled.status(), 429);
}

#[path = "auth_middleware/more.rs"]
mod more;

#[path = "auth_middleware/reset_setup_code.rs"]
mod reset_setup_code;
