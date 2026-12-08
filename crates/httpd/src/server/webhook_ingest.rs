//! Generic inbound HTTP webhook ingestion route.
//!
//! Webhooks are server-to-server HTTP POST endpoints. Responses intentionally
//! omit permissive wildcard CORS headers (`Access-Control-Allow-Origin: *`)
//! and `OPTIONS` preflight approval so third-party web pages cannot read
//! webhook responses or send preflighted cross-origin requests from a user's
//! browser.

use std::sync::Arc;

use axum::{
    Router,
    extract::ConnectInfo,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Json},
    routing::post,
};

use moltis_gateway::state::GatewayState;

/// Attach the generic webhook ingest endpoint (`POST /api/webhooks/ingest/{public_id}`).
pub(super) fn attach_webhook_ingest_routes<S>(
    app: Router<S>,
    state: Arc<GatewayState>,
    allow_unauthenticated: bool,
) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    app.route(
        "/api/webhooks/ingest/{public_id}",
        post(
            move |axum::extract::Path(public_id): axum::extract::Path<String>,
                  ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
                  headers: HeaderMap,
                  body: axum::body::Bytes| {
                let gw = Arc::clone(&state);
                async move {
                    handle_webhook_ingest(gw, public_id, peer, headers, body, allow_unauthenticated)
                        .await
                }
            },
        ),
    )
}

async fn handle_webhook_ingest(
    gw: Arc<GatewayState>,
    public_id: String,
    peer: std::net::SocketAddr,
    headers: HeaderMap,
    body: axum::body::Bytes,
    allow_unauthenticated: bool,
) -> axum::response::Response {
    // Extract remote IP using trusted-proxy-aware rightmost-untrusted
    // resolution so client-prepended X-Forwarded-For values cannot spoof
    // the webhook CIDR allowlist.
    let resolved_ip = crate::request_throttle::resolve_client_ip_with_trusted_proxies(
        &headers,
        peer,
        gw.behind_proxy,
        &gw.trusted_proxies,
    );
    let remote_ip = Some(resolved_ip.to_string());

    let Some(store) = gw.webhook_store.get() else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "webhooks not configured" })),
        )
            .into_response();
    };

    // Look up webhook by public_id.
    let webhook = match store.get_webhook_by_public_id(&public_id).await {
        Ok(w) if w.enabled => w,
        Ok(_) | Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "webhook not found" })),
            )
                .into_response();
        },
    };

    #[allow(unused_mut)]
    // Secret decryption mutates the webhook only when the vault feature is enabled.
    let mut webhook = webhook;

    #[cfg(feature = "vault")]
    if let Err(error) =
        moltis_gateway::webhooks::decrypt_webhook_secrets(&mut webhook, gw.vault.as_ref()).await
    {
        tracing::warn!(
            public_id = %webhook.public_id,
            error = %error,
            "webhook secrets unavailable for runtime verification"
        );
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({
                "error": "webhook secrets unavailable",
            })),
        )
            .into_response();
    }

    // Check CIDR allowlist (before auth to avoid timing side-channels).
    if !webhook.allowed_cidrs.is_empty()
        && !is_webhook_ip_allowed(resolved_ip, &webhook.allowed_cidrs)
    {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "IP not in allowlist" })),
        )
            .into_response();
    }

    // Check body size limit.
    if body.len() > webhook.max_body_bytes {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({
                "error": "payload too large",
                "maxBytes": webhook.max_body_bytes,
            })),
        )
            .into_response();
    }

    // Enforce explicit opt-in for unauthenticated webhooks (`AuthMode::None`).
    if webhook.auth_mode == moltis_webhooks::types::AuthMode::None {
        if !allow_unauthenticated {
            tracing::warn!(
                webhook_id = webhook.id,
                public_id = %webhook.public_id,
                "rejected unsigned request for auth_mode=none webhook (webhooks.allow_unauthenticated is false)"
            );
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "unauthenticated webhooks are disabled"
                })),
            )
                .into_response();
        }
        tracing::warn!(
            webhook_id = webhook.id,
            public_id = %webhook.public_id,
            remote_ip = remote_ip.as_deref().unwrap_or("unknown"),
            "accepting unsigned webhook request (auth_mode=none)"
        );
    }

    // Verify authentication.
    if let Err(e) = moltis_webhooks::auth::verify(
        &webhook.auth_mode,
        webhook.auth_config.as_ref(),
        &headers,
        &body,
    ) {
        tracing::warn!(
            webhook_id = webhook.id,
            public_id = %webhook.public_id,
            error = %e,
            "webhook auth verification failed"
        );
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "authentication failed" })),
        )
            .into_response();
    }

    // Parse event type and delivery key from source profile.
    let profile_registry = moltis_webhooks::profiles::ProfileRegistry::new();
    let profile = profile_registry.get(&webhook.source_profile);
    let event_type = profile.and_then(|p| p.parse_event_type(&headers, &body));
    let delivery_key = profile.and_then(|p| p.parse_delivery_key(&headers, &body));

    // Check event filter.
    if let Some(ref et) = event_type
        && !webhook.event_filter.accepts(et)
    {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "status": "filtered",
                "eventType": et,
            })),
        )
            .into_response();
    }

    // Check rate limit.
    if !gw
        .webhook_rate_limiter
        .check(webhook.id, webhook.rate_limit_per_minute)
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(serde_json::json!({ "error": "rate limited" })),
        )
            .into_response();
    }

    // Dedup check.
    if let Some(ref dk) = delivery_key {
        match moltis_webhooks::dedup::check_duplicate(store.as_ref(), webhook.id, Some(dk.as_str()))
            .await
        {
            Ok(Some(existing_id)) => {
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "status": "deduplicated",
                        "existingDeliveryId": existing_id,
                    })),
                )
                    .into_response();
            },
            Ok(None) => {},
            Err(e) => {
                tracing::error!(
                    webhook_id = webhook.id,
                    error = %e,
                    "dedup check failed"
                );
            },
        }
    }

    // Build timestamp.
    let received_at = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());

    // Extract entity key.
    let entity_key = if let (Some(p), Some(et)) = (profile, &event_type) {
        let body_val: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        p.entity_key(et, &body_val)
    } else {
        None
    };

    // Extract safe headers for audit logging.
    let safe_headers = moltis_webhooks::normalize::extract_safe_headers(&headers);
    let headers_json = serde_json::to_string(&safe_headers).ok();

    let content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    // Persist delivery.
    let delivery = moltis_webhooks::store::NewDelivery {
        webhook_id: webhook.id,
        received_at: received_at.clone(),
        status: moltis_webhooks::types::DeliveryStatus::Queued,
        event_type: event_type.clone(),
        entity_key,
        delivery_key,
        http_method: Some("POST".into()),
        content_type,
        remote_ip: remote_ip.clone(),
        headers_json,
        body_size: body.len(),
        body_blob: Some(body.to_vec()),
        rejection_reason: None,
    };

    let delivery_id = match store.insert_delivery(&delivery).await {
        Ok(id) => id,
        Err(e) => {
            tracing::error!(
                webhook_id = webhook.id,
                error = %e,
                "failed to persist webhook delivery"
            );
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({
                    "error": "failed to persist delivery"
                })),
            )
                .into_response();
        },
    };

    // Update denormalized delivery count.
    if let Err(e) = store
        .increment_delivery_count(webhook.id, &received_at)
        .await
    {
        tracing::warn!(
            webhook_id = webhook.id,
            error = %e,
            "failed to increment delivery count"
        );
    }

    // Queue for async processing.
    if let Some(tx) = gw.webhook_worker_tx.get()
        && let Err(e) = tx.send(delivery_id).await
    {
        tracing::error!(
            delivery_id,
            error = %e,
            "failed to queue webhook delivery for processing"
        );
    }

    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "deliveryId": delivery_id,
            "status": "queued",
            "webhookId": webhook.public_id,
            "eventType": event_type,
            "receivedAt": received_at,
        })),
    )
        .into_response()
}

/// Check whether a resolved webhook client IP matches at least one configured
/// CIDR or exact IP entry in `allowed_cidrs`.
fn is_webhook_ip_allowed(resolved_ip: std::net::IpAddr, allowed_cidrs: &[String]) -> bool {
    let ip = crate::request_throttle::canonical_ip(resolved_ip);
    let ip_str = ip.to_string();
    allowed_cidrs.iter().any(|cidr| {
        if let Ok(net) = cidr.parse::<ipnet::IpNet>() {
            net.contains(&ip)
        } else if let Ok(exact) = cidr.parse::<std::net::IpAddr>() {
            crate::request_throttle::canonical_ip(exact) == ip
        } else {
            cidr == &ip_str
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use {
        axum::{
            body::Body,
            http::{Method, Request, header},
        },
        moltis_gateway::{auth, services::GatewayServices, state::GatewayState},
        moltis_webhooks::{
            store::{SqliteWebhookStore, WebhookStore},
            types::{AuthMode, EventFilter, SessionMode, WebhookCreate},
        },
        sqlx::SqlitePool,
        std::net::{IpAddr, Ipv4Addr, SocketAddr},
        tower::ServiceExt,
    };

    use super::*;

    async fn setup_state_with_webhook(
        auth_mode: AuthMode,
        auth_config: Option<serde_json::Value>,
    ) -> (Arc<GatewayState>, String) {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        moltis_webhooks::run_migrations(&pool).await.unwrap();
        let store: Arc<dyn WebhookStore> = Arc::new(SqliteWebhookStore::with_pool(pool));
        let wh = store
            .create_webhook(WebhookCreate {
                name: "test-hook".into(),
                description: None,
                agent_id: None,
                model: None,
                system_prompt_suffix: None,
                tool_policy: None,
                auth_mode,
                auth_config,
                source_profile: "generic".into(),
                source_config: None,
                event_filter: EventFilter::default(),
                session_mode: SessionMode::PerDelivery,
                named_session_key: None,
                allowed_cidrs: Vec::new(),
                max_body_bytes: 1_048_576,
                rate_limit_per_minute: 60,
                deliver_only: false,
                prompt_template: None,
                deliver_to: None,
                deliver_extra: None,
            })
            .await
            .unwrap();

        let state = GatewayState::new(auth::resolve_auth(None, None), GatewayServices::noop());
        let _ = state.webhook_store.set(store);
        (state, wh.public_id)
    }

    fn peer_addr() -> SocketAddr {
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 42424)
    }

    #[tokio::test]
    async fn ingest_does_not_emit_wildcard_cors_headers() {
        let (state, public_id) = setup_state_with_webhook(
            AuthMode::StaticHeader,
            Some(serde_json::json!({ "header": "x-secret", "value": "topsecret" })),
        )
        .await;
        let app = attach_webhook_ingest_routes(Router::new(), state, false);

        let mut req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/webhooks/ingest/{public_id}"))
            .header("content-type", "application/json")
            .header("x-secret", "topsecret")
            .header("origin", "https://evil.example")
            .body(Body::from(r#"{"hello":"world"}"#))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(peer_addr()));

        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::ACCEPTED);
        assert!(
            resp.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "webhook ingest must not return Access-Control-Allow-Origin"
        );

        let mut opt_req = Request::builder()
            .method(Method::OPTIONS)
            .uri(format!("/api/webhooks/ingest/{public_id}"))
            .header("origin", "https://evil.example")
            .body(Body::empty())
            .unwrap();
        opt_req.extensions_mut().insert(ConnectInfo(peer_addr()));

        let opt_resp = app.oneshot(opt_req).await.unwrap();
        assert_eq!(opt_resp.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert!(
            opt_resp
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "OPTIONS on webhook ingest must not return Access-Control-Allow-Origin"
        );
    }

    #[tokio::test]
    async fn auth_mode_none_rejected_by_default_and_allowed_with_opt_in() {
        let (state, public_id) = setup_state_with_webhook(AuthMode::None, None).await;

        let locked_app = attach_webhook_ingest_routes(Router::new(), Arc::clone(&state), false);
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/webhooks/ingest/{public_id}"))
            .header("content-type", "application/json")
            .body(Body::from(r#"{"event":"ping"}"#))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(peer_addr()));

        let resp = locked_app.oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert!(
            resp.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "rejected response must not return Access-Control-Allow-Origin"
        );

        let opt_in_app = attach_webhook_ingest_routes(Router::new(), state, true);
        let mut req2 = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/webhooks/ingest/{public_id}"))
            .header("content-type", "application/json")
            .body(Body::from(r#"{"event":"ping"}"#))
            .unwrap();
        req2.extensions_mut().insert(ConnectInfo(peer_addr()));

        let resp2 = opt_in_app.oneshot(req2).await.unwrap();
        assert_eq!(resp2.status(), StatusCode::ACCEPTED);
        assert!(
            resp2
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "opt-in auth_mode=none response must not return Access-Control-Allow-Origin"
        );
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod webhook_cidr_tests {
    use {
        super::is_webhook_ip_allowed,
        crate::request_throttle::resolve_client_ip_with_trusted_proxies,
        axum::http::{HeaderMap, HeaderValue},
        moltis_config::schema::TrustedProxyPolicy,
        std::net::{IpAddr, SocketAddr},
    };

    #[test]
    fn webhook_cidr_blocks_spoofed_leftmost_xff_behind_proxy() {
        let allowed = vec!["192.0.2.1/32".to_string()];
        let proxy_peer: SocketAddr = "127.0.0.1:40000".parse().unwrap();

        // Attacker prepends allowlisted 192.0.2.1; reverse proxy appends real IP 203.0.113.50.
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("192.0.2.1, 203.0.113.50"),
        );
        let ip = resolve_client_ip_with_trusted_proxies(
            &headers,
            proxy_peer,
            true,
            &TrustedProxyPolicy::DefaultLoopback,
        );
        let expected: IpAddr = "203.0.113.50".parse().unwrap();
        assert!(ip == expected);
        assert!(!is_webhook_ip_allowed(ip, &allowed));
    }

    #[test]
    fn webhook_cidr_blocks_direct_public_and_lan_peers_with_spoofed_xff_and_xri() {
        let allowed = vec!["192.0.2.1/32".to_string()];
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("192.0.2.1"));
        headers.insert("x-real-ip", HeaderValue::from_static("192.0.2.1"));

        for peer_str in ["203.0.113.50:40000", "172.17.0.5:40000", "10.0.0.42:40000"] {
            let peer: SocketAddr = peer_str.parse().unwrap();
            let ip = resolve_client_ip_with_trusted_proxies(
                &headers,
                peer,
                true,
                &TrustedProxyPolicy::DefaultLoopback,
            );
            assert!(ip == peer.ip());
            assert!(!is_webhook_ip_allowed(ip, &allowed));
        }
    }

    #[test]
    fn webhook_cidr_blocks_unlisted_proxy_when_trusted_proxies_configured() {
        let allowed = vec!["192.0.2.1/32".to_string()];
        let trusted = TrustedProxyPolicy::Explicit(vec!["127.0.0.1/32".parse().unwrap()]);
        let docker_bridge_peer: SocketAddr = "172.17.0.1:40000".parse().unwrap();

        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", HeaderValue::from_static("192.0.2.1"));

        let ip =
            resolve_client_ip_with_trusted_proxies(&headers, docker_bridge_peer, true, &trusted);
        assert!(ip == docker_bridge_peer.ip());
        assert!(!is_webhook_ip_allowed(ip, &allowed));
    }

    #[test]
    fn webhook_cidr_allows_legitimate_client_via_trusted_proxy_chain() {
        let allowed = vec!["192.0.2.0/24".to_string()];
        let trusted = TrustedProxyPolicy::Explicit(vec![
            "127.0.0.1/32".parse().unwrap(),
            "10.0.0.0/8".parse().unwrap(),
        ]);
        let proxy_peer: SocketAddr = "127.0.0.1:40000".parse().unwrap();

        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            HeaderValue::from_static("198.51.100.1, 192.0.2.42, 10.0.0.9"),
        );

        let ip = resolve_client_ip_with_trusted_proxies(&headers, proxy_peer, true, &trusted);
        let expected: IpAddr = "192.0.2.42".parse().unwrap();
        assert!(ip == expected);
        assert!(is_webhook_ip_allowed(ip, &allowed));
    }
}
