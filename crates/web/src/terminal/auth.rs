use std::sync::Arc;

/// Locality detection lives in `moltis_auth::locality` — the single source
/// of truth for the three-tier auth model's "is this connection local?"
/// question. This used to be a separate copy of the same logic in this file,
/// which silently fell out of sync with the real implementation (it never
/// picked up `MOLTIS_TRUST_DOCKER_LOOPBACK`, so the terminal WebSocket
/// handler kept rejecting Docker-loopback connections the global auth gate
/// had already accepted). Re-export instead of duplicating.
pub(crate) use moltis_auth::locality::is_local_connection;

/// Outcome of authenticating and authorizing a host terminal WebSocket upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerminalAuthOutcome {
    /// Authenticated caller with `operator.admin` scope (or unrestricted session/loopback).
    Allowed,
    /// Missing or invalid credentials.
    Unauthorized,
    /// Authenticated caller lacking `operator.admin` scope.
    Forbidden,
}

/// Authenticate a terminal WebSocket upgrade request and enforce
/// `operator.admin` scope (or unrestricted session/loopback auth).
///
/// Preserves the `AuthIdentity` returned by `check_auth` (or injected by
/// `auth_gate`) so low-privilege scoped API keys (e.g. `operator.read`,
/// `operator.write`) are rejected with [`TerminalAuthOutcome::Forbidden`]
/// instead of being granted an unsandboxed host shell.
pub(crate) async fn authorize_terminal_websocket(
    headers: &axum::http::HeaderMap,
    existing_identity: Option<&moltis_gateway::auth::AuthIdentity>,
    credential_store: Option<&Arc<moltis_gateway::auth::CredentialStore>>,
    is_local: bool,
) -> TerminalAuthOutcome {
    if let Some(identity) = existing_identity {
        return if moltis_httpd::auth_middleware::require_admin_scope(Some(identity)).is_ok() {
            TerminalAuthOutcome::Allowed
        } else {
            TerminalAuthOutcome::Forbidden
        };
    }

    let Some(store) = credential_store else {
        return TerminalAuthOutcome::Unauthorized;
    };

    match moltis_httpd::auth_middleware::check_auth(store, headers, is_local).await {
        moltis_httpd::auth_middleware::AuthResult::Allowed(identity) => {
            if moltis_httpd::auth_middleware::require_admin_scope(Some(&identity)).is_ok() {
                TerminalAuthOutcome::Allowed
            } else {
                TerminalAuthOutcome::Forbidden
            }
        },
        moltis_httpd::auth_middleware::AuthResult::SetupRequired
        | moltis_httpd::auth_middleware::AuthResult::Unauthorized => {
            TerminalAuthOutcome::Unauthorized
        },
    }
}

/// Resolve the host header used for WebSocket `Origin` verification.
///
/// Mirrors `websocket_origin_host` in `moltis-httpd`: when running behind a
/// reverse proxy, prefers the first `X-Forwarded-Host` entry before falling
/// back to `Host`.
pub(crate) fn terminal_origin_host(
    headers: &axum::http::HeaderMap,
    behind_proxy: bool,
) -> Option<String> {
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned);
    if !behind_proxy {
        return host;
    }
    headers
        .get("x-forwarded-host")
        .and_then(|v| v.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .or(host)
}

/// Check whether a WebSocket `Origin` header matches the request `Host`.
///
/// Extracts the host portion of the origin URL and compares it to the Host
/// header.  Accepts `localhost`, `127.0.0.1`, and `[::1]` interchangeably
/// so that `http://localhost:8080` matches a Host of `127.0.0.1:8080`.
pub(crate) fn is_same_origin(origin: &str, host: &str) -> bool {
    // Origin is a full URL (e.g. "https://localhost:8080"), Host is just
    // "host:port" or "host".
    let origin_host = origin
        .split("://")
        .nth(1)
        .unwrap_or(origin)
        .split('/')
        .next()
        .unwrap_or("");

    fn strip_port(h: &str) -> &str {
        if h.starts_with('[') {
            // IPv6: [::1]:port
            h.rsplit_once("]:")
                .map_or(h, |(addr, _)| addr)
                .trim_start_matches('[')
                .trim_end_matches(']')
        } else {
            h.rsplit_once(':').map_or(h, |(addr, _)| addr)
        }
    }
    fn get_port(h: &str) -> Option<&str> {
        if h.starts_with('[') {
            h.rsplit_once("]:").map(|(_, p)| p)
        } else {
            h.rsplit_once(':').map(|(_, p)| p)
        }
    }

    let origin_port = get_port(origin_host);
    let host_port = get_port(host);

    let oh = strip_port(origin_host);
    let hh = strip_port(host);

    // Normalise loopback variants so 127.0.0.1 == localhost == ::1.
    // Subdomains of .localhost (e.g. moltis.localhost) are also loopback per RFC 6761.
    let is_loopback =
        |h: &str| matches!(h, "localhost" | "127.0.0.1" | "::1") || h.ends_with(".localhost");

    (oh == hh || (is_loopback(oh) && is_loopback(hh))) && origin_port == host_port
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use {super::*, axum::http::HeaderMap, moltis_gateway::auth::CredentialStore};

    #[tokio::test]
    async fn terminal_ws_auth_rejects_non_admin_api_keys_and_allows_admin_and_session() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let store = Arc::new(CredentialStore::new(pool).await.unwrap());
        let test_password = format!("test-{}", uuid::Uuid::new_v4());
        store.set_initial_password(&test_password).await.unwrap();

        let (_, read_key) = store
            .create_api_key("readonly", Some(&["operator.read".to_string()]))
            .await
            .unwrap();
        let (_, write_key) = store
            .create_api_key("writeonly", Some(&["operator.write".to_string()]))
            .await
            .unwrap();
        let (_, admin_key) = store
            .create_api_key("admin", Some(&["operator.admin".to_string()]))
            .await
            .unwrap();
        let session_token = store.create_session().await.unwrap();

        // Unauthenticated -> Unauthorized
        assert_eq!(
            authorize_terminal_websocket(&HeaderMap::new(), None, Some(&store), false).await,
            TerminalAuthOutcome::Unauthorized
        );

        // No credential store -> Unauthorized (fail closed)
        assert_eq!(
            authorize_terminal_websocket(&HeaderMap::new(), None, None, false).await,
            TerminalAuthOutcome::Unauthorized
        );

        // operator.read API key -> Forbidden
        let mut read_headers = HeaderMap::new();
        read_headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {read_key}").parse().unwrap(),
        );
        assert_eq!(
            authorize_terminal_websocket(&read_headers, None, Some(&store), false).await,
            TerminalAuthOutcome::Forbidden
        );

        // operator.write API key -> Forbidden
        let mut write_headers = HeaderMap::new();
        write_headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {write_key}").parse().unwrap(),
        );
        assert_eq!(
            authorize_terminal_websocket(&write_headers, None, Some(&store), false).await,
            TerminalAuthOutcome::Forbidden
        );

        // operator.admin API key -> Allowed
        let mut admin_headers = HeaderMap::new();
        admin_headers.insert(
            axum::http::header::AUTHORIZATION,
            format!("Bearer {admin_key}").parse().unwrap(),
        );
        assert_eq!(
            authorize_terminal_websocket(&admin_headers, None, Some(&store), false).await,
            TerminalAuthOutcome::Allowed
        );

        // Valid browser session cookie -> Allowed
        let mut cookie_headers = HeaderMap::new();
        cookie_headers.insert(
            axum::http::header::COOKIE,
            format!("moltis_session={session_token}").parse().unwrap(),
        );
        assert_eq!(
            authorize_terminal_websocket(&cookie_headers, None, Some(&store), false).await,
            TerminalAuthOutcome::Allowed
        );
    }
}
