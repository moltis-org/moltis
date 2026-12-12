use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{ConnectInfo, FromRef, FromRequestParts},
    http::{HeaderMap, StatusCode, request::Parts},
    middleware::Next,
    response::{IntoResponse, Json},
};

#[cfg(all(feature = "vault", not(feature = "web-ui")))]
use axum::extract::State;
#[cfg(feature = "web-ui")]
use axum::{extract::State, response::Redirect};
#[cfg(feature = "web-ui")]
use tracing::{debug, warn};

use {
    moltis_auth::locality::is_local_connection,
    moltis_gateway::{
        auth::{AuthIdentity, AuthMethod, CredentialStore},
        state::GatewayState,
    },
};

/// Session cookie name.
pub const SESSION_COOKIE: &str = "moltis_session";
#[cfg(feature = "web-ui")]
const AUTH_SETUP_REQUIRED: &str = "AUTH_SETUP_REQUIRED";
#[cfg(feature = "web-ui")]
const AUTH_NOT_AUTHENTICATED: &str = "AUTH_NOT_AUTHENTICATED";

// ── AuthResult — single source of truth for auth decisions ──────────────────

/// Outcome of an auth check against a credential store.
#[derive(Debug, Clone)]
pub enum AuthResult {
    /// Request is authorized.
    Allowed(AuthIdentity),
    /// No credentials configured yet; only local connections may pass.
    SetupRequired,
    /// Credentials exist but request is not authenticated.
    Unauthorized,
}

/// Single source of truth for auth decisions.
///
/// Every code path that needs to decide "is this request authenticated?" must
/// call this function instead of reimplementing the logic. This prevents the
/// split-brain bugs that arise when `is_setup_complete()` and `has_password()`
/// diverge (e.g. passkey-only setups).
pub async fn check_auth(
    store: &CredentialStore,
    headers: &HeaderMap,
    is_local: bool,
) -> AuthResult {
    check_auth_with_key(store, headers, is_local).await.0
}

/// Keep the verified key ID for long-lived connections, never the bearer.
pub(crate) async fn check_auth_with_key(
    store: &CredentialStore,
    headers: &HeaderMap,
    is_local: bool,
) -> (AuthResult, Option<i64>) {
    if store.is_auth_disabled() || !store.is_setup_complete() {
        return if is_local {
            (
                AuthResult::Allowed(AuthIdentity {
                    method: AuthMethod::Loopback,
                    scopes: Vec::new(),
                }),
                None,
            )
        } else {
            (AuthResult::SetupRequired, None)
        };
    }

    if let Some(token) = cookie_header(headers).and_then(|h| parse_cookie(h, SESSION_COOKIE))
        && store.validate_session(token).await.unwrap_or(false)
    {
        return (
            AuthResult::Allowed(AuthIdentity {
                method: AuthMethod::Password,
                scopes: Vec::new(),
            }),
            None,
        );
    }
    if let Some(key) = bearer_token(headers)
        && let Some(verification) = store.verify_api_key(key).await.ok().flatten()
    {
        return (
            AuthResult::Allowed(AuthIdentity {
                method: AuthMethod::ApiKey,
                scopes: verification.scopes,
            }),
            Some(verification.key_id),
        );
    }

    (AuthResult::Unauthorized, None)
}

/// Resolve caller [`AuthIdentity`] from request extensions (inserted by
/// `auth_gate`) or fall back to [`check_auth`] in headless builds where
/// `auth_gate` (`web-ui`) is not mounted.
///
/// Returns `Ok(Some(identity))` when authenticated, `Ok(None)` when no
/// credential store is configured, or `Err(())` when authentication fails.
pub(crate) async fn resolve_request_identity(
    gateway: &GatewayState,
    identity: Option<&AuthIdentity>,
    headers: &HeaderMap,
    remote_addr: Option<SocketAddr>,
) -> Result<Option<AuthIdentity>, ()> {
    if let Some(id) = identity {
        return Ok(Some(id.clone()));
    }
    let Some(ref store) = gateway.credential_store else {
        return Ok(None);
    };
    let is_local = remote_addr.is_some_and(|addr| {
        is_local_connection(
            headers,
            addr,
            gateway.behind_proxy,
            gateway.trust_docker_loopback,
        )
    });
    match check_auth(store, headers, is_local).await {
        AuthResult::Allowed(id) => Ok(Some(id)),
        AuthResult::SetupRequired | AuthResult::Unauthorized => Err(()),
    }
}

// ── auth_gate — covers the entire router ────────────────────────────────────

/// Middleware that applies auth to **all** routes.
///
/// Public paths (assets, auth endpoints, health, etc.) are allowed through
/// without authentication. Everything else goes through [`check_auth()`].
#[cfg(feature = "web-ui")]
pub async fn auth_gate(
    State(state): State<super::server::AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    mut request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> axum::response::Response {
    let path = request.uri().path();

    // Trace every SPA page request to diagnose CI hangs.
    if !path.starts_with("/api/")
        && !path.starts_with("/assets/")
        && path != "/health"
        && path != "/ws"
    {
        tracing::warn!(path, "auth_gate: SPA request entering middleware");
    }

    // Public paths — no auth needed.
    if is_public_path(path) {
        return next.run(request).await;
    }

    let Some(ref store) = state.gateway.credential_store else {
        // No credential store configured — pass through.
        return next.run(request).await;
    };

    let is_local = is_local_connection(
        request.headers(),
        addr,
        state.gateway.behind_proxy,
        state.gateway.trust_docker_loopback,
    );

    match check_auth(store, request.headers(), is_local).await {
        AuthResult::Allowed(identity) => {
            request.extensions_mut().insert(identity);
            next.run(request).await
        },
        AuthResult::SetupRequired => {
            if path.starts_with("/api/") || path.starts_with("/ws/") {
                if path.starts_with("/ws/") {
                    warn!(
                        path,
                        remote = %addr,
                        is_local,
                        "auth reject: setup required for websocket connection"
                    );
                }
                (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "code": AUTH_SETUP_REQUIRED,
                        "error": "setup required"
                    })),
                )
                    .into_response()
            } else if is_local || path == "/onboarding" || path == "/onboarding/" {
                // Local connections and /onboarding pass through during
                // setup.  Local: the SPA handles onboarding redirects
                // itself.  Remote /onboarding: the page's own auth step
                // (step 0) requires a setup code, so it is safe to
                // render without full auth (#310, #350).
                request.extensions_mut().insert(AuthIdentity {
                    method: AuthMethod::Loopback,
                    scopes: Vec::new(),
                });
                next.run(request).await
            } else {
                // Remote connections to other pages when auth is not
                // configured yet: send them to /onboarding so they can
                // complete first-time setup via the setup-code flow
                // (#350, #646).  The original redirect loop between `/`
                // and `/onboarding` was fixed separately at the SPA
                // template layer via `should_redirect_from_onboarding`,
                // which keeps remote visitors on /onboarding while auth
                // setup is pending.  The setup code (printed to stdout)
                // still prevents an unauthorized remote visitor from
                // claiming the instance.
                Redirect::to("/onboarding").into_response()
            }
        },
        AuthResult::Unauthorized => {
            // During onboarding, local requests may lack a valid session
            // cookie (e.g. STT test button uses HTTP fetch, not WS).
            // Allow only the paths the wizard needs — not all of /api/*.
            if is_local && is_onboarding_bypass_path(path) {
                let onboarded = state
                    .gateway
                    .services
                    .onboarding
                    .wizard_status()
                    .await
                    .ok()
                    .and_then(|v| v.get("onboarded").and_then(|v| v.as_bool()))
                    .unwrap_or(true);
                if !onboarded {
                    debug!(path, remote = %addr, "auth bypass: local request during onboarding");
                    request.extensions_mut().insert(AuthIdentity {
                        method: AuthMethod::Loopback,
                        scopes: Vec::new(),
                    });
                    return next.run(request).await;
                }
            }

            if path.starts_with("/api/") || path.starts_with("/ws/") {
                if path.starts_with("/ws/") {
                    let has_bearer = bearer_token(request.headers()).is_some();
                    let has_session_cookie = cookie_header(request.headers())
                        .is_some_and(|h| parse_cookie(h, SESSION_COOKIE).is_some());
                    warn!(
                        path,
                        remote = %addr,
                        is_local,
                        has_bearer,
                        has_session_cookie,
                        "auth reject: unauthorized websocket connection"
                    );
                }
                (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "code": AUTH_NOT_AUTHENTICATED,
                        "error": "not authenticated"
                    })),
                )
                    .into_response()
            } else {
                Redirect::to("/login").into_response()
            }
        },
    }
}

/// Exactly the three Slack callback endpoints, and nothing else under the
/// Slack namespace.
///
/// Matching the whole `/api/channels/slack/` prefix would also expose any
/// future management route added there, so the suffix is checked explicitly.
#[cfg(feature = "slack")]
pub(crate) fn is_slack_callback_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/channels/slack/") else {
        return false;
    };
    matches!(
        rest.split_once('/'),
        Some((account_id, suffix))
            if !account_id.is_empty()
                && matches!(suffix, "events" | "interactions" | "commands")
    )
}

/// Paths that never require authentication.
#[cfg(feature = "web-ui")]
fn is_public_path(path: &str) -> bool {
    matches!(
        path,
        "/health"
            | "/auth/callback"
            | "/manifest.json"
            | "/offline.html"
            | "/sw.js"
            | "/login"
            | "/setup-required"
            | "/ws"
    ) || path.starts_with("/api/auth/")
        || path.starts_with("/api/public/")
        || {
            #[cfg(feature = "msteams")]
            {
                path.starts_with("/api/channels/msteams/")
            }
            #[cfg(not(feature = "msteams"))]
            {
                false
            }
        }
        // Slack calls these endpoints itself and cannot present a Moltis
        // session, so gateway auth would reject every callback before the
        // handler runs. They are not unauthenticated: each verifies Slack's
        // HMAC signature (and timestamp freshness) before doing any work.
        || {
            #[cfg(feature = "slack")]
            {
                is_slack_callback_path(path)
            }
            #[cfg(not(feature = "slack"))]
            {
                false
            }
        }
        || path.starts_with("/api/webhooks/ingest/")
        || path.starts_with("/assets/")
        || path.starts_with("/share/")
}

/// Paths eligible for the onboarding auth bypass (local + not-yet-onboarded).
///
/// Kept narrow so that privileged endpoints like `/api/config` or
/// `/api/restart` are never reachable without credentials.
#[cfg(feature = "web-ui")]
fn is_onboarding_bypass_path(path: &str) -> bool {
    path.starts_with("/api/sessions/")  // STT upload / media
        || path.starts_with("/api/bootstrap")
        || path == "/api/gon"
        || path.starts_with("/api/tailscale/")
        || path.starts_with("/ws/") // WS RPCs (voice, provider config)
}

// ── Vault guard ─────────────────────────────────────────────────────────────

/// Whether an API path should bypass the sealed-vault guard.
///
/// Session history/media and bootstrap payloads are not currently encrypted by
/// the vault, so they remain accessible while sealed. This keeps the UI honest
/// about what is actually protected today. If per-session encryption lands,
/// narrow the `/api/sessions/*` exemption to only the remaining unencrypted
/// sub-paths instead of blindly allowing the whole tree.
#[cfg(feature = "vault")]
fn is_vault_guard_exempt_path(path: &str) -> bool {
    path.starts_with("/api/auth/")
        || path.starts_with("/api/public/")
        || path == "/api/gon"
        || path == "/api/bootstrap"
        || path == "/api/sessions"
        || path.starts_with("/api/sessions/")
}

/// Middleware that blocks vault-protected API requests when the vault is
/// sealed.
///
/// Returns 423 Locked for encrypted API surfaces when the vault is in
/// `Sealed` state. `Uninitialized` is not blocked because there's nothing to
/// protect yet.
#[cfg(feature = "vault")]
pub async fn vault_guard(
    State(state): State<super::server::AppState>,
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> axum::response::Response {
    let Some(ref vault) = state.gateway.vault else {
        return next.run(request).await;
    };
    let path = request.uri().path();
    // Allow non-API routes and unencrypted API surfaces through.
    if !path.starts_with("/api/") || is_vault_guard_exempt_path(path) {
        return next.run(request).await;
    }
    // Only block when Sealed (not Uninitialized).
    if matches!(vault.status().await, Ok(moltis_vault::VaultStatus::Sealed)) {
        return (
            StatusCode::LOCKED,
            Json(serde_json::json!({"error": "vault is sealed", "status": "sealed"})),
        )
            .into_response();
    }
    next.run(request).await
}

// ── AuthSession extractor ───────────────────────────────────────────────────

/// Axum extractor that verifies the caller is authenticated (via session
/// cookie, loopback tier-2 access, or Bearer API key) and produces an
/// `AuthIdentity`. Returns 401 if authentication is missing or invalid.
///
/// NOTE: `AuthSession` checks authentication only, NOT scopes. For credential
/// management, vault management, config, or any privileged operation, use
/// [`RequireAdmin`] (or an explicit scope check) instead.
///
/// When `auth_gate` has already run, it reads the [`AuthIdentity`] the
/// middleware inserted into extensions. For auth routes (on the public
/// allowlist, where `auth_gate` skips auth), it falls back to calling
/// [`check_auth()`] directly.
pub struct AuthSession(pub AuthIdentity);

impl<S> FromRequestParts<S> for AuthSession
where
    S: Send + Sync,
    Arc<GatewayState>: FromRef<S>,
{
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        // If auth_gate already ran and set identity, use it.
        if let Some(id) = parts.extensions.get::<AuthIdentity>() {
            return Ok(AuthSession(id.clone()));
        }

        // Fallback for auth routes (allowlisted, middleware skipped):
        // validate session cookie directly, or check the local-bypass logic.
        let gw = Arc::<GatewayState>::from_ref(state);
        let Some(store) = gw.credential_store.as_ref() else {
            return Err((StatusCode::UNAUTHORIZED, "not authenticated"));
        };

        let is_local = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|ci| {
                is_local_connection(
                    &parts.headers,
                    ci.0,
                    gw.behind_proxy,
                    gw.trust_docker_loopback,
                )
            });

        match check_auth(store, &parts.headers, is_local).await {
            AuthResult::Allowed(identity) => Ok(AuthSession(identity)),
            _ => Err((StatusCode::UNAUTHORIZED, "not authenticated")),
        }
    }
}

// ── RequireAdmin extractor ───────────────────────────────────────────────────

/// Axum extractor that requires the `operator.admin` scope.
///
/// Use on routes that modify server configuration, restart the process,
/// or manage credentials. Returns 403 if the authenticated identity lacks
/// the required scope.
pub struct RequireAdmin(pub AuthIdentity);

impl<S> FromRequestParts<S> for RequireAdmin
where
    S: Send + Sync,
    Arc<GatewayState>: FromRef<S>,
{
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let AuthSession(identity) = AuthSession::from_request_parts(parts, state).await?;
        if identity.has_scope(moltis_protocol::scopes::ADMIN) {
            Ok(RequireAdmin(identity))
        } else {
            Err((
                StatusCode::FORBIDDEN,
                "insufficient scope: operator.admin required",
            ))
        }
    }
}

// ── Scope enforcement helpers & middleware ───────────────────────────────────

/// Check whether an optional `AuthIdentity` (from `auth_gate` extensions)
/// satisfies any of `allowed` scopes (or `operator.admin` / unrestricted auth).
///
/// When `identity` is `None` (no credential store / auth disabled), access is
/// allowed. Scoped API keys without a matching scope receive `403 Forbidden`.
pub fn require_any_scope(
    identity: Option<&AuthIdentity>,
    allowed: &[&str],
    required_label: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    let Some(id) = identity else {
        return Ok(());
    };
    if id.has_scope(moltis_protocol::scopes::ADMIN)
        || allowed.iter().any(|scope| id.has_scope(scope))
    {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "code": "INSUFFICIENT_SCOPE",
                "error": format!("{required_label} scope required"),
            })),
        ))
    }
}

/// Require a specific scope (or `operator.admin` / unrestricted auth).
pub fn require_scope(
    identity: Option<&AuthIdentity>,
    scope: &str,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    require_any_scope(identity, &[scope], scope)
}

/// Require `operator.admin` scope (or unrestricted session/loopback auth).
pub fn require_admin_scope(
    identity: Option<&AuthIdentity>,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    require_scope(identity, moltis_protocol::scopes::ADMIN)
}

/// Require `operator.read` (or `operator.write` / `operator.admin`).
pub fn require_read_scope(
    identity: Option<&AuthIdentity>,
) -> Result<(), (StatusCode, Json<serde_json::Value>)> {
    require_any_scope(
        identity,
        &[
            moltis_protocol::scopes::READ,
            moltis_protocol::scopes::WRITE,
        ],
        moltis_protocol::scopes::READ,
    )
}

/// Axum middleware requiring `operator.admin` scope on all wrapped routes.
///
/// Must run inside `auth_gate` so `AuthIdentity` is already present in request
/// extensions.
pub async fn require_admin_middleware(
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> axum::response::Response {
    if let Err(resp) = require_admin_scope(request.extensions().get::<AuthIdentity>()) {
        return resp.into_response();
    }
    next.run(request).await
}

/// Axum middleware requiring `operator.write` (or `operator.admin`) scope.
pub async fn require_write_middleware(
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> axum::response::Response {
    if let Err(resp) = require_scope(
        request.extensions().get::<AuthIdentity>(),
        moltis_protocol::scopes::WRITE,
    ) {
        return resp.into_response();
    }
    next.run(request).await
}

/// Axum middleware requiring `operator.read` (or `operator.write`/`operator.admin`) scope.
pub async fn require_read_middleware(
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> axum::response::Response {
    if let Err(resp) = require_read_scope(request.extensions().get::<AuthIdentity>()) {
        return resp.into_response();
    }
    next.run(request).await
}

// ── Helpers ─────────────────────────────────────────────────────────────────

/// Extract the Cookie header value.
fn cookie_header(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
}

/// Extract a Bearer token from the Authorization header.
pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

/// Parse a specific cookie value from a Cookie header string.
pub fn parse_cookie<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    for part in header.split(';') {
        let part = part.trim();
        if let Some(value) = part.strip_prefix(name)
            && let Some(value) = value.strip_prefix('=')
        {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {

    #[derive(Clone)]
    struct ExtractorTestState {
        gateway: Arc<GatewayState>,
    }

    impl FromRef<ExtractorTestState> for Arc<GatewayState> {
        fn from_ref(state: &ExtractorTestState) -> Self {
            Arc::clone(&state.gateway)
        }
    }

    #[tokio::test]
    async fn require_admin_checks_extension_identity_scope() {
        let state = ExtractorTestState {
            gateway: GatewayState::new(
                moltis_gateway::auth::resolve_auth(None, None),
                moltis_gateway::services::GatewayServices::noop(),
            ),
        };
        let mut read_parts = axum::http::Request::new(axum::body::Body::empty())
            .into_parts()
            .0;
        read_parts.extensions.insert(AuthIdentity {
            method: AuthMethod::ApiKey,
            scopes: vec!["operator.read".to_string()],
        });
        let read_result = RequireAdmin::from_request_parts(&mut read_parts, &state).await;
        assert!(matches!(read_result, Err((StatusCode::FORBIDDEN, _))));

        let mut admin_parts = axum::http::Request::new(axum::body::Body::empty())
            .into_parts()
            .0;
        admin_parts.extensions.insert(AuthIdentity {
            method: AuthMethod::ApiKey,
            scopes: vec!["operator.admin".to_string()],
        });
        let admin_result = RequireAdmin::from_request_parts(&mut admin_parts, &state).await;
        assert!(admin_result.is_ok());

        for method in [
            AuthMethod::Password,
            AuthMethod::Passkey,
            AuthMethod::Loopback,
        ] {
            let mut unrestricted_parts = axum::http::Request::new(axum::body::Body::empty())
                .into_parts()
                .0;
            unrestricted_parts.extensions.insert(AuthIdentity {
                method,
                scopes: Vec::new(),
            });
            let result = RequireAdmin::from_request_parts(&mut unrestricted_parts, &state).await;
            assert!(
                result.is_ok(),
                "{method:?} identity should have full access"
            );
        }

        let mut fallback_parts = axum::http::Request::new(axum::body::Body::empty())
            .into_parts()
            .0;
        let fallback_result = AuthSession::from_request_parts(&mut fallback_parts, &state).await;
        assert!(matches!(
            fallback_result,
            Err((StatusCode::UNAUTHORIZED, _))
        ));
    }

    #[cfg(all(feature = "slack", feature = "web-ui"))]
    #[test]
    fn slack_callback_paths_bypass_gateway_auth_but_nothing_else_does() {
        // Slack cannot present a Moltis session; these three verify Slack's
        // HMAC signature themselves.
        for p in [
            "/api/channels/slack/my-bot/events",
            "/api/channels/slack/my-bot/interactions",
            "/api/channels/slack/my-bot/commands",
        ] {
            assert!(
                is_public_path(p),
                "{p} must reach its HMAC-verifying handler"
            );
        }
        // Everything else in the namespace stays authenticated.
        for p in [
            "/api/channels/slack/my-bot/config",
            "/api/channels/slack/my-bot",
            "/api/channels/slack//events",
            "/api/channels/slack/my-bot/events/extra",
            "/api/channels/slack",
        ] {
            assert!(!is_public_path(p), "{p} must stay authenticated");
        }
    }

    #[cfg(feature = "slack")]
    #[test]
    fn slack_callback_helper_is_available_without_web_ui() {
        assert!(is_slack_callback_path("/api/channels/slack/account/events"));
        assert!(!is_slack_callback_path(
            "/api/channels/slack/account/events/extra"
        ));
    }

    #[cfg(all(feature = "slack", feature = "web-ui"))]
    #[tokio::test]
    async fn composed_router_bypasses_auth_only_for_hmac_verified_slack_callbacks()
    -> Result<(), Box<dyn std::error::Error>> {
        use {
            axum::{
                Router,
                body::Bytes,
                extract::{Path, State},
                http::Request,
                middleware::{Next, from_fn},
                response::IntoResponse,
                routing::post,
            },
            moltis_channels::ChannelWebhookVerifier as _,
            moltis_gateway::channel_webhook_dedup::ChannelWebhookDedupeStore,
            moltis_slack::channel_webhook_verifier::SlackChannelWebhookVerifier,
            secrecy::Secret,
            std::sync::RwLock,
        };

        type CallbackState = Arc<RwLock<ChannelWebhookDedupeStore>>;

        async fn callback(
            State(dedup): State<CallbackState>,
            Path((account_id, endpoint)): Path<(String, String)>,
            headers: HeaderMap,
            body: Bytes,
        ) -> axum::response::Response {
            let verifier = SlackChannelWebhookVerifier::new(Secret::new(
                "test_signing_secret_123".to_string(),
            ));
            let verified = match verifier.verify(&headers, &body) {
                Ok(verified) => verified,
                Err(_) => return StatusCode::UNAUTHORIZED.into_response(),
            };
            let duplicate = verified.idempotency_key.as_deref().is_some_and(|key| {
                dedup
                    .write()
                    .unwrap_or_else(|error| error.into_inner())
                    .check_and_insert_scoped("slack", &account_id, &endpoint, key)
            });
            if duplicate {
                return Json(serde_json::json!({ "deduplicated": true })).into_response();
            }
            let challenge = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|value| value["challenge"].as_str().map(ToOwned::to_owned));
            match challenge {
                Some(challenge) => {
                    Json(serde_json::json!({ "challenge": challenge })).into_response()
                },
                None => Json(serde_json::json!({ "deduplicated": false })).into_response(),
            }
        }

        async fn test_auth(
            request: Request<axum::body::Body>,
            next: Next,
        ) -> axum::response::Response {
            if is_public_path(request.uri().path()) {
                next.run(request).await
            } else {
                StatusCode::UNAUTHORIZED.into_response()
            }
        }

        let app = Router::new()
            .route(
                "/api/channels/slack/{account_id}/{endpoint}",
                post(callback),
            )
            .layer(from_fn(test_auth))
            .with_state(Arc::new(RwLock::new(ChannelWebhookDedupeStore::new())));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::new();
        let body = r#"{"type":"url_verification","challenge":"route-ok"}"#;
        let callback_url = format!("http://{addr}/api/channels/slack/account/events");

        let signed = client
            .post(&callback_url)
            .header("x-slack-request-timestamp", "1700000000")
            .header(
                "x-slack-signature",
                "v0=f2ff105195f235457c3d150889fb4f7743c7ee1e21de2fb7e68ae000efc0ca73",
            )
            .body(body)
            .send()
            .await?;
        assert_eq!(signed.status(), StatusCode::OK);
        assert_eq!(
            signed.json::<serde_json::Value>().await?["challenge"],
            "route-ok"
        );

        let unsigned = client.post(&callback_url).body(body).send().await?;
        assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);

        for (endpoint, body, signature, duplicate) in [
            (
                "commands",
                "command=%2Fmoltis&trigger_id=route-trigger&text=hello\n",
                "v0=ba1da8a2c1281bfc9e48a97c750a7f9906303fd4824237e9870094fdd0ff71c3",
                false,
            ),
            (
                "interactions",
                "payload=%7B%22type%22%3A%22block_actions%22%2C%22trigger_id%22%3A%22route-trigger%22%7D\n",
                "v0=007a942d6e04a0f1eecdd87b8f101a1a6505668b8e38cf35b3e1cfc344b8e424",
                false,
            ),
            (
                "commands",
                "command=%2Fmoltis&trigger_id=route-trigger&text=hello\n",
                "v0=ba1da8a2c1281bfc9e48a97c750a7f9906303fd4824237e9870094fdd0ff71c3",
                true,
            ),
        ] {
            let response = client
                .post(format!(
                    "http://{addr}/api/channels/slack/account/{endpoint}"
                ))
                .header("x-slack-request-timestamp", "1700000000")
                .header("x-slack-signature", signature)
                .body(body)
                .send()
                .await?;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.json::<serde_json::Value>().await?["deduplicated"],
                duplicate,
                "{endpoint}"
            );
        }

        for path in [
            "/api/channels/slack/account/config",
            "/api/channels/slack/account/events/extra",
        ] {
            let response = client.post(format!("http://{addr}{path}")).send().await?;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{path}");
        }

        server.abort();
        Ok(())
    }
    use {super::*, sqlx::SqlitePool};

    #[test]
    fn test_parse_cookie() {
        assert_eq!(
            parse_cookie("moltis_session=abc123; other=def", "moltis_session"),
            Some("abc123")
        );
        assert_eq!(
            parse_cookie("other=def; moltis_session=xyz", "moltis_session"),
            Some("xyz")
        );
        assert_eq!(parse_cookie("other=def", "moltis_session"), None);
        assert_eq!(parse_cookie("", "moltis_session"), None);
    }

    #[cfg(feature = "web-ui")]
    #[test]
    fn terminal_ws_path_is_not_public() {
        assert!(!is_public_path("/api/terminal/ws"));
    }

    #[cfg(feature = "web-ui")]
    #[test]
    fn chat_ws_path_is_not_public() {
        assert!(!is_public_path("/ws/chat"));
    }

    #[cfg(feature = "web-ui")]
    #[test]
    fn graphql_paths_are_not_public() {
        assert!(!is_public_path("/graphql"));
    }

    #[cfg(feature = "web-ui")]
    #[test]
    fn public_identity_path_is_public() {
        assert!(is_public_path("/api/public/identity"));
    }

    #[cfg(feature = "web-ui")]
    #[test]
    fn offline_fallback_is_public() {
        assert!(is_public_path("/offline.html"));
    }

    #[tokio::test]
    async fn auth_disabled_still_requires_setup_for_remote_requests()
    -> Result<(), Box<dyn std::error::Error>> {
        let pool = SqlitePool::connect("sqlite::memory:").await?;
        let auth_config = moltis_config::AuthConfig {
            disabled: true,
            ..Default::default()
        };
        let store = CredentialStore::with_config(pool, &auth_config).await?;
        let headers = HeaderMap::new();

        assert!(matches!(
            check_auth(&store, &headers, true).await,
            AuthResult::Allowed(AuthIdentity {
                method: AuthMethod::Loopback,
                ..
            })
        ));
        assert!(matches!(
            check_auth(&store, &headers, false).await,
            AuthResult::SetupRequired
        ));

        Ok(())
    }
}
