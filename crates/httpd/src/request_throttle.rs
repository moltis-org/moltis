use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use {
    axum::{
        extract::{ConnectInfo, State},
        http::{HeaderMap, Method, StatusCode},
        middleware::Next,
        response::{IntoResponse, Json, Response},
    },
    dashmap::{DashMap, mapref::entry::Entry},
    moltis_auth::locality::is_local_connection,
};

use crate::server::AppState;

const CLEANUP_EVERY_REQUESTS: u64 = 512;
const RATE_LIMITED: &str = "RATE_LIMITED";

#[derive(Clone)]
pub struct RequestThrottle {
    limits: ThrottleLimits,
    buckets: Arc<DashMap<ThrottleKey, WindowState>>,
    requests_seen: Arc<AtomicU64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ThrottleScope {
    Login,
    AuthApi,
    Api,
    Share,
    Ws,
    #[cfg(any(feature = "slack", test))]
    SlackCallbackPreauth,
}

impl ThrottleScope {
    fn from_request(method: &Method, path: &str) -> Option<Self> {
        #[cfg(feature = "slack")]
        if method == Method::POST && crate::auth_middleware::is_slack_callback_path(path) {
            return Some(Self::SlackCallbackPreauth);
        }
        if path == "/api/auth/login" && method == Method::POST {
            return Some(Self::Login);
        }
        if path.starts_with("/api/auth/") {
            return Some(Self::AuthApi);
        }
        if path.starts_with("/api/") {
            return Some(Self::Api);
        }
        if path.starts_with("/share/") {
            return Some(Self::Share);
        }
        if path.starts_with("/ws/") {
            return Some(Self::Ws);
        }
        None
    }

    fn permits_authenticated_bypass(self) -> bool {
        #[cfg(any(feature = "slack", test))]
        if self == Self::SlackCallbackPreauth {
            return false;
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ThrottleKey {
    ip: IpAddr,
    scope: ThrottleScope,
}

#[derive(Debug, Clone, Copy)]
struct WindowState {
    started_at: Instant,
    count: usize,
}

#[derive(Debug, Clone, Copy)]
struct RateLimit {
    max_requests: usize,
    window: Duration,
}

#[derive(Debug, Clone, Copy)]
struct ThrottleLimits {
    login: RateLimit,
    auth_api: RateLimit,
    api: RateLimit,
    share: RateLimit,
    ws: RateLimit,
    #[cfg(any(feature = "slack", test))]
    callback_preauth: RateLimit,
}

impl Default for ThrottleLimits {
    fn default() -> Self {
        Self {
            // Brute-force protection for password login attempts.
            login: RateLimit {
                max_requests: 5,
                window: Duration::from_secs(60),
            },
            // Login/setup status endpoints need a bit more headroom.
            auth_api: RateLimit {
                max_requests: 120,
                window: Duration::from_secs(60),
            },
            // Normal API usage: allow sustained usage while preventing abuse.
            api: RateLimit {
                max_requests: 180,
                window: Duration::from_secs(60),
            },
            // Public share links should be accessible but protected from abuse.
            share: RateLimit {
                max_requests: 90,
                window: Duration::from_secs(60),
            },
            // Limit reconnect storms for websocket upgrades.
            ws: RateLimit {
                max_requests: 30,
                window: Duration::from_secs(60),
            },
            #[cfg(any(feature = "slack", test))]
            // This IP-level ceiling runs before account lookup and signature
            // verification. It is intentionally above Slack's three callback
            // endpoints at their verified 600/minute + 200 burst policy.
            callback_preauth: RateLimit {
                max_requests: 5_000,
                window: Duration::from_secs(60),
            },
        }
    }
}

enum ThrottleDecision {
    Allowed,
    Denied { retry_after: Duration },
}

impl RequestThrottle {
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(ThrottleLimits::default())
    }

    fn with_limits(limits: ThrottleLimits) -> Self {
        Self {
            limits,
            buckets: Arc::new(DashMap::new()),
            requests_seen: Arc::new(AtomicU64::new(0)),
        }
    }

    fn limit_for(&self, scope: ThrottleScope) -> RateLimit {
        match scope {
            ThrottleScope::Login => self.limits.login,
            ThrottleScope::AuthApi => self.limits.auth_api,
            ThrottleScope::Api => self.limits.api,
            ThrottleScope::Share => self.limits.share,
            ThrottleScope::Ws => self.limits.ws,
            #[cfg(any(feature = "slack", test))]
            ThrottleScope::SlackCallbackPreauth => self.limits.callback_preauth,
        }
    }

    fn check(&self, ip: IpAddr, scope: ThrottleScope) -> ThrottleDecision {
        self.check_at(ip, scope, Instant::now())
    }

    fn check_at(&self, ip: IpAddr, scope: ThrottleScope, now: Instant) -> ThrottleDecision {
        let limit = self.limit_for(scope);
        if limit.max_requests == 0 {
            return ThrottleDecision::Denied {
                retry_after: limit.window.max(Duration::from_secs(1)),
            };
        }

        let key = ThrottleKey { ip, scope };
        let decision = match self.buckets.entry(key) {
            Entry::Occupied(mut occupied) => {
                let state = occupied.get_mut();
                let elapsed = now.duration_since(state.started_at);
                if elapsed >= limit.window {
                    state.started_at = now;
                    state.count = 1;
                    ThrottleDecision::Allowed
                } else if state.count < limit.max_requests {
                    state.count += 1;
                    ThrottleDecision::Allowed
                } else {
                    ThrottleDecision::Denied {
                        retry_after: limit.window.saturating_sub(elapsed),
                    }
                }
            },
            Entry::Vacant(vacant) => {
                vacant.insert(WindowState {
                    started_at: now,
                    count: 1,
                });
                ThrottleDecision::Allowed
            },
        };

        self.cleanup_if_needed(now);
        decision
    }

    fn cleanup_if_needed(&self, now: Instant) {
        let seen = self.requests_seen.fetch_add(1, Ordering::Relaxed) + 1;
        if !seen.is_multiple_of(CLEANUP_EVERY_REQUESTS) {
            return;
        }
        let stale_after = self.max_window().saturating_mul(3);
        self.buckets
            .retain(|_, state| now.duration_since(state.started_at) <= stale_after);
    }

    fn max_window(&self) -> Duration {
        let max_window = [
            self.limits.login.window,
            self.limits.auth_api.window,
            self.limits.api.window,
            self.limits.share.window,
            self.limits.ws.window,
        ]
        .into_iter()
        .max()
        .unwrap_or(Duration::from_secs(60));
        #[cfg(any(feature = "slack", test))]
        let max_window = max_window.max(self.limits.callback_preauth.window);
        max_window
    }
}

impl Default for RequestThrottle {
    fn default() -> Self {
        Self::new()
    }
}

pub async fn throttle_gate(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    request: axum::http::Request<axum::body::Body>,
    next: Next,
) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let Some(scope) = ThrottleScope::from_request(&method, &path) else {
        return next.run(request).await;
    };

    if scope.permits_authenticated_bypass()
        && should_bypass_throttling(&state, request.headers(), addr).await
    {
        return next.run(request).await;
    }

    let client_ip = resolve_client_ip_with_trusted_proxies(
        request.headers(),
        addr,
        state.gateway.behind_proxy,
        &state.gateway.trusted_proxies,
    );
    match state.request_throttle.check(client_ip, scope) {
        ThrottleDecision::Allowed => next.run(request).await,
        ThrottleDecision::Denied { retry_after } => rate_limited_response(path, retry_after),
    }
}

async fn should_bypass_throttling(state: &AppState, headers: &HeaderMap, addr: SocketAddr) -> bool {
    let Some(store) = state.gateway.credential_store.as_ref() else {
        // No credential store means auth is not enforced.
        return true;
    };

    let is_local = is_local_connection(
        headers,
        addr,
        state.gateway.behind_proxy,
        state.gateway.trust_docker_loopback,
    );
    matches!(
        crate::auth_middleware::check_auth(store, headers, is_local).await,
        crate::auth_middleware::AuthResult::Allowed(_)
    )
}

fn rate_limited_response(path: String, retry_after: Duration) -> Response {
    let retry_after_secs = retry_after.as_secs().max(1);
    let mut response = if path.starts_with("/api/") {
        (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({
                "code": RATE_LIMITED,
                "error": "too many requests",
                "retry_after_seconds": retry_after_secs
            })),
        )
            .into_response()
    } else {
        (
            StatusCode::TOO_MANY_REQUESTS,
            format!("too many requests, retry after {retry_after_secs}s"),
        )
            .into_response()
    };

    if let Ok(value) = retry_after_secs.to_string().parse() {
        response
            .headers_mut()
            .insert(axum::http::header::RETRY_AFTER, value);
    }
    response
}

/// Normalize IPv4-mapped IPv6 addresses (`::ffff:a.b.c.d`) to their native IPv4
/// representation so CIDR comparisons and trusted-proxy checks work reliably on
/// dual-stack sockets.
#[must_use]
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        v4 => v4,
    }
}

/// Returns `true` when `ip` is a loopback address (`127.0.0.0/8`, `::1`, or
/// IPv4-mapped loopback `::ffff:127.x.x.x`).
///
/// Used as the default proxy-peer guard when `MOLTIS_BEHIND_PROXY=true` and no
/// explicit `server.trusted_proxies` / `MOLTIS_TRUSTED_PROXIES` list has been
/// configured, preventing both public and arbitrary LAN/container-network peers
/// from spoofing `X-Forwarded-For` / `X-Real-IP`.
fn is_default_trusted_proxy_ip(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn is_ip_in_nets(ip: IpAddr, nets: &[ipnet::IpNet]) -> bool {
    let canonical = canonical_ip(ip);
    nets.iter().any(|net| net.contains(&canonical))
}

fn is_trusted_proxy_peer(
    peer_ip: IpAddr,
    policy: &moltis_config::schema::TrustedProxyPolicy,
) -> bool {
    match policy {
        moltis_config::schema::TrustedProxyPolicy::DefaultLoopback => {
            is_default_trusted_proxy_ip(peer_ip)
        },
        moltis_config::schema::TrustedProxyPolicy::Explicit(nets) => is_ip_in_nets(peer_ip, nets),
    }
}

/// Resolve the effective client IP for rate limiting and webhook CIDR checks
/// using default loopback trusted-proxy peer validation (loopback proxy peers,
/// single rightmost `X-Forwarded-For` hop).
pub fn resolve_client_ip(headers: &HeaderMap, addr: SocketAddr, behind_proxy: bool) -> IpAddr {
    resolve_client_ip_with_trusted_proxies(
        headers,
        addr,
        behind_proxy,
        &moltis_config::schema::TrustedProxyPolicy::DefaultLoopback,
    )
}

/// Resolve the effective client IP while preventing `X-Forwarded-For` spoofing:
///
/// - When `behind_proxy` is `false`, all forwarding headers are ignored and the
///   TCP peer IP is returned.
/// - When `behind_proxy` is `true`, forwarding headers are honored **only** if
///   the TCP peer is a trusted proxy:
///   - `TrustedProxyPolicy::DefaultLoopback`: only loopback peers (`127.0.0.0/8`,
///     `::1`) are trusted by default (not arbitrary LAN or container peers).
///   - `TrustedProxyPolicy::Explicit(nets)`: only peers matching `nets` are
///     trusted (an empty list fails closed and trusts no proxy peers).
/// - `X-Forwarded-For` (across all header instances) is parsed **right-to-left**:
///   - Under `Explicit(nets)`, trusted proxy hops are stripped from the right
///     and the **rightmost untrusted IP** is returned.
///   - Under `DefaultLoopback`, only the single **rightmost** entry appended
///     by the local reverse proxy is trusted.
///   - If a malformed entry is encountered before finding an untrusted IP, we
///     fail closed to the TCP peer IP (never walking into client-supplied
///     leftmost entries).
/// - `X-Real-IP` / `CF-Connecting-IP` are consulted only when the peer is a
///   trusted proxy and no `X-Forwarded-For` entries are present.
#[must_use]
pub fn resolve_client_ip_with_trusted_proxies(
    headers: &HeaderMap,
    addr: SocketAddr,
    behind_proxy: bool,
    trusted_proxies: &moltis_config::schema::TrustedProxyPolicy,
) -> IpAddr {
    let peer_ip = canonical_ip(addr.ip());
    if !behind_proxy {
        return peer_ip;
    }
    if !is_trusted_proxy_peer(peer_ip, trusted_proxies) {
        if matches!(
            trusted_proxies,
            moltis_config::schema::TrustedProxyPolicy::DefaultLoopback
        ) && (headers.contains_key("x-forwarded-for")
            || headers.contains_key("x-real-ip")
            || headers.contains_key("cf-connecting-ip"))
        {
            static WARNED_UNTRUSTED_PROXY: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !WARNED_UNTRUSTED_PROXY.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    peer_ip = %peer_ip,
                    "ignoring forwarding headers from non-loopback peer while MOLTIS_BEHIND_PROXY=true \
                     and server.trusted_proxies / MOLTIS_TRUSTED_PROXIES is unset; all clients behind \
                     this proxy will share one rate-limit bucket until trusted_proxies is configured"
                );
            }
        }
        return peer_ip;
    }
    extract_forwarded_ip(headers, trusted_proxies).unwrap_or(peer_ip)
}

fn extract_forwarded_ip(
    headers: &HeaderMap,
    trusted_proxies: &moltis_config::schema::TrustedProxyPolicy,
) -> Option<IpAddr> {
    // Collect all X-Forwarded-For tokens across every header instance in wire
    // order (an attacker may send one header while the proxy appends a second).
    let mut xff_tokens: Vec<&str> = Vec::new();
    for value in headers.get_all("x-forwarded-for") {
        let Ok(raw) = value.to_str() else {
            // Non-ASCII / malformed XFF header: fail closed to peer IP.
            return None;
        };
        for token in raw.split(',') {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                xff_tokens.push(trimmed);
            }
        }
    }

    if !xff_tokens.is_empty() {
        let mut last_trusted: Option<IpAddr> = None;
        for token in xff_tokens.iter().rev() {
            // Fail closed on unparseable entries rather than continuing left
            // into client-controlled values.
            let ip = canonical_ip(parse_ip(token)?);
            match trusted_proxies {
                moltis_config::schema::TrustedProxyPolicy::DefaultLoopback => {
                    // Single-proxy loopback default: trust only the rightmost
                    // entry appended by the local reverse proxy.
                    return Some(ip);
                },
                moltis_config::schema::TrustedProxyPolicy::Explicit(nets) => {
                    if is_ip_in_nets(ip, nets) {
                        last_trusted = Some(ip);
                        continue;
                    }
                    return Some(ip);
                },
            }
        }
        return last_trusted;
    }

    let xri = headers.get("x-real-ip").and_then(|v| v.to_str().ok());
    if let Some(xri) = xri
        && let Some(ip) = parse_ip(xri.trim())
    {
        return Some(canonical_ip(ip));
    }

    let cf_ip = headers
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok());
    if let Some(cf_ip) = cf_ip
        && let Some(ip) = parse_ip(cf_ip.trim())
    {
        return Some(canonical_ip(ip));
    }

    None
}

fn parse_ip(value: &str) -> Option<IpAddr> {
    if value.is_empty() {
        return None;
    }
    if let Ok(ip) = value.parse::<IpAddr>() {
        return Some(ip);
    }
    if let Ok(addr) = value.parse::<SocketAddr>() {
        return Some(addr.ip());
    }
    None
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_login_request() {
        assert_eq!(
            ThrottleScope::from_request(&Method::POST, "/api/auth/login"),
            Some(ThrottleScope::Login)
        );
    }

    #[test]
    fn classify_general_api_request() {
        assert_eq!(
            ThrottleScope::from_request(&Method::GET, "/api/bootstrap"),
            Some(ThrottleScope::Api)
        );
    }

    #[cfg(feature = "slack")]
    #[test]
    fn exact_slack_callbacks_use_preauth_throttle_scope() {
        for path in [
            "/api/channels/slack/account/events",
            "/api/channels/slack/account/interactions",
            "/api/channels/slack/account/commands",
        ] {
            assert_eq!(
                ThrottleScope::from_request(&Method::POST, path),
                Some(ThrottleScope::SlackCallbackPreauth),
                "{path}"
            );
        }
        for path in [
            "/api/channels/slack/account/config",
            "/api/channels/slack/account/events/extra",
            "/api/channels/slack//events",
        ] {
            assert_eq!(
                ThrottleScope::from_request(&Method::POST, path),
                Some(ThrottleScope::Api),
                "{path}"
            );
        }
        assert_eq!(
            ThrottleScope::from_request(&Method::GET, "/api/channels/slack/account/events"),
            Some(ThrottleScope::Api)
        );
    }

    #[test]
    fn classify_ws_request() {
        assert_eq!(
            ThrottleScope::from_request(&Method::GET, "/ws/chat"),
            Some(ThrottleScope::Ws)
        );
    }

    #[test]
    fn legacy_ws_root_path_is_not_classified() {
        assert_eq!(ThrottleScope::from_request(&Method::GET, "/ws"), None);
    }

    #[test]
    fn classify_share_request() {
        assert_eq!(
            ThrottleScope::from_request(&Method::GET, "/share/abc123"),
            Some(ThrottleScope::Share)
        );
    }

    #[test]
    fn login_window_limits_requests() {
        let throttle = RequestThrottle::with_limits(ThrottleLimits {
            login: RateLimit {
                max_requests: 2,
                window: Duration::from_secs(10),
            },
            auth_api: RateLimit {
                max_requests: 100,
                window: Duration::from_secs(10),
            },
            api: RateLimit {
                max_requests: 100,
                window: Duration::from_secs(10),
            },
            share: RateLimit {
                max_requests: 100,
                window: Duration::from_secs(10),
            },
            ws: RateLimit {
                max_requests: 100,
                window: Duration::from_secs(10),
            },
            callback_preauth: RateLimit {
                max_requests: 100,
                window: Duration::from_secs(10),
            },
        });

        let ip = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        let now = Instant::now();

        assert!(matches!(
            throttle.check_at(ip, ThrottleScope::Login, now),
            ThrottleDecision::Allowed
        ));
        assert!(matches!(
            throttle.check_at(ip, ThrottleScope::Login, now),
            ThrottleDecision::Allowed
        ));

        let decision = throttle.check_at(ip, ThrottleScope::Login, now);
        match decision {
            ThrottleDecision::Denied { retry_after } => {
                assert_eq!(retry_after, Duration::from_secs(10));
            },
            ThrottleDecision::Allowed => panic!("expected third request to be throttled"),
        }

        assert!(matches!(
            throttle.check_at(ip, ThrottleScope::Login, now + Duration::from_secs(11)),
            ThrottleDecision::Allowed
        ));
    }

    #[cfg(feature = "slack")]
    #[test]
    fn callback_preauth_scope_limits_floods_without_authenticated_bypass() {
        let limits = ThrottleLimits {
            callback_preauth: RateLimit {
                max_requests: 2,
                window: Duration::from_secs(10),
            },
            ..ThrottleLimits::default()
        };
        let throttle = RequestThrottle::with_limits(limits);
        let ip = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        let now = Instant::now();

        assert!(!ThrottleScope::SlackCallbackPreauth.permits_authenticated_bypass());
        assert!(matches!(
            throttle.check_at(ip, ThrottleScope::SlackCallbackPreauth, now),
            ThrottleDecision::Allowed
        ));
        assert!(matches!(
            throttle.check_at(ip, ThrottleScope::SlackCallbackPreauth, now),
            ThrottleDecision::Allowed
        ));
        assert!(matches!(
            throttle.check_at(ip, ThrottleScope::SlackCallbackPreauth, now),
            ThrottleDecision::Denied { .. }
        ));
    }

    #[cfg(feature = "slack")]
    #[test]
    fn callback_preauth_ceiling_does_not_override_verified_slack_burst() {
        let throttle = RequestThrottle::new();
        assert!(
            throttle.limits.callback_preauth.max_requests > 3 * (600 + 200),
            "preauth must allow one account's three endpoint bursts"
        );
        let verified = moltis_gateway::channel_webhook_rate_limit::ChannelWebhookRateLimiter::new();
        let policy = moltis_channels::ChannelWebhookRatePolicy {
            max_requests_per_minute: 600,
            burst: 200,
        };
        let ip = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        let now = Instant::now();

        for _ in 0..800 {
            assert!(matches!(
                throttle.check_at(ip, ThrottleScope::SlackCallbackPreauth, now),
                ThrottleDecision::Allowed
            ));
            assert!(
                verified
                    .check("slack", "account", "events", &policy)
                    .is_ok()
            );
        }
        assert!(matches!(
            throttle.check_at(ip, ThrottleScope::SlackCallbackPreauth, now),
            ThrottleDecision::Allowed
        ));
        assert!(
            verified
                .check("slack", "account", "events", &policy)
                .is_err()
        );
    }

    #[test]
    fn forwarded_ip_uses_rightmost_xff_value_ignoring_spoofed_leftmost() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1, 203.0.113.50"),
        );
        let proxy_peer: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        assert_eq!(
            resolve_client_ip(&headers, proxy_peer, true),
            IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 50))
        );
    }

    #[test]
    fn forwarded_ip_ignores_headers_when_not_behind_proxy() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1"),
        );
        let peer: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        assert_eq!(
            resolve_client_ip(&headers, peer, false),
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        );
    }

    #[test]
    fn forwarded_ip_ignores_headers_from_untrusted_public_and_lan_peers_by_default() {
        // Direct attacker connecting from a public IP or arbitrary LAN/container
        // peer with spoofed XFF / X-Real-IP cannot spoof their IP under the
        // default loopback-only trusted-proxy policy.
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1"),
        );
        headers.insert(
            "x-real-ip",
            axum::http::HeaderValue::from_static("192.0.2.1"),
        );
        let direct_attacker: SocketAddr = "198.51.100.77:55555".parse().unwrap();
        assert_eq!(
            resolve_client_ip(&headers, direct_attacker, true),
            IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 77))
        );

        let lan_peer: SocketAddr = "172.17.0.5:55555".parse().unwrap();
        assert_eq!(
            resolve_client_ip(&headers, lan_peer, true),
            IpAddr::V4(std::net::Ipv4Addr::new(172, 17, 0, 5))
        );
    }

    #[test]
    fn forwarded_ip_walks_rightmost_untrusted_with_explicit_trusted_proxies() {
        let trusted = moltis_config::schema::TrustedProxyPolicy::Explicit(vec![
            "127.0.0.1/32".parse().unwrap(),
            "10.0.0.0/8".parse().unwrap(),
        ]);
        let proxy_peer: SocketAddr = "127.0.0.1:41234".parse().unwrap();

        // Attacker prepends 192.0.2.1, edge proxy at 10.0.0.5 appends real client
        // 203.0.113.50, local proxy at 127.0.0.1 appends 10.0.0.5.
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1, 203.0.113.50, 10.0.0.5"),
        );
        assert_eq!(
            resolve_client_ip_with_trusted_proxies(&headers, proxy_peer, true, &trusted),
            IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 50))
        );

        // Connection from an unlisted private peer (e.g. Docker bridge 172.17.0.1)
        // must NOT trust forwarding headers when explicit trusted_proxies is set.
        let unlisted_peer: SocketAddr = "172.17.0.1:54321".parse().unwrap();
        assert_eq!(
            resolve_client_ip_with_trusted_proxies(&headers, unlisted_peer, true, &trusted),
            IpAddr::V4(std::net::Ipv4Addr::new(172, 17, 0, 1))
        );
    }

    #[test]
    fn forwarded_ip_fails_closed_when_explicit_trusted_proxies_is_empty() {
        // An explicit policy whose configured entries were all invalid resolves
        // to `Explicit(vec![])` and must trust NO proxy peer (not even loopback).
        let empty_explicit = moltis_config::schema::TrustedProxyPolicy::Explicit(Vec::new());
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1"),
        );
        let loopback_peer: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        assert_eq!(
            resolve_client_ip_with_trusted_proxies(&headers, loopback_peer, true, &empty_explicit),
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        );
    }

    #[test]
    fn forwarded_ip_handles_multiple_xff_headers_right_to_left() {
        let mut headers = HeaderMap::new();
        headers.append(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1"),
        );
        headers.append(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("203.0.113.99"),
        );
        let proxy_peer: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        assert_eq!(
            resolve_client_ip(&headers, proxy_peer, true),
            IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 99))
        );
    }

    #[test]
    fn forwarded_ip_fails_closed_on_malformed_rightmost_xff_entry() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1, not-an-ip"),
        );
        headers.insert(
            "x-real-ip",
            axum::http::HeaderValue::from_static("192.0.2.1"),
        );
        let proxy_peer: SocketAddr = "127.0.0.1:41234".parse().unwrap();
        assert_eq!(
            resolve_client_ip(&headers, proxy_peer, true),
            IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
        );
    }

    #[test]
    fn forwarded_ip_normalizes_ipv4_mapped_ipv6_peer_for_trusted_proxies() {
        let trusted = moltis_config::schema::TrustedProxyPolicy::Explicit(vec![
            "127.0.0.1/32".parse().unwrap(),
        ]);
        let mapped_peer: SocketAddr = "[::ffff:127.0.0.1]:41234".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_static("192.0.2.1, 203.0.113.50"),
        );
        assert_eq!(
            resolve_client_ip_with_trusted_proxies(&headers, mapped_peer, true, &trusted),
            IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 50))
        );
    }
}
