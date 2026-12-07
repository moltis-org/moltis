//! Pre-request CDP Fetch interception and URL policy enforcement for browser
//! sessions.
//!
//! Enforces scheme restrictions and SSRF protection before Chromium transmits
//! any outbound request — including HTTP redirects, link clicks, JS-initiated
//! navigations (`location.href`), and subresource requests — and re-validates
//! the active page URL on browser actions as defense-in-depth.

use {
    chromiumoxide::{
        Page,
        cdp::browser_protocol::{
            fetch::{
                AuthChallengeResponse, AuthChallengeResponseResponse, AuthChallengeSource,
                ContinueRequestParams, ContinueWithAuthParams, EnableParams as FetchEnableParams,
                EventAuthRequired, EventRequestPaused, FailRequestParams, RequestPattern,
                RequestStage,
            },
            network::{ErrorReason, ResourceType},
        },
    },
    futures::StreamExt,
    tracing::{debug, warn},
};

use crate::error::Error;

/// Truncate a URL for error messages (to avoid huge garbage URLs in logs).
pub(crate) fn truncate_url(url: &str) -> String {
    if url.len() > 100 {
        format!("{}...", &url[..url.floor_char_boundary(100)])
    } else {
        url.to_string()
    }
}

/// Validate a URL's syntax, scheme (`http`/`https` only), and host presence.
///
/// Used for both LLM-supplied URLs and page-supplied URLs (redirects, clicks,
/// scripts, subresources) without applying LLM-garbage heuristics.
pub(crate) fn validate_url_syntax_and_scheme(url: &str) -> Result<url::Url, Error> {
    if url.is_empty() {
        return Err(Error::InvalidAction("URL cannot be empty".to_string()));
    }

    let parsed = url::Url::parse(url)
        .map_err(|e| Error::InvalidAction(format!("invalid URL '{}': {}", truncate_url(url), e)))?;

    match parsed.scheme() {
        "http" | "https" => {},
        scheme => {
            return Err(Error::InvalidAction(format!(
                "unsupported URL scheme '{}', only http/https allowed",
                scheme
            )));
        },
    }

    if parsed.host().is_none() {
        return Err(Error::InvalidAction(format!(
            "URL '{}' has no host",
            truncate_url(url)
        )));
    }

    Ok(parsed)
}

/// Validate an LLM-supplied navigation URL: checks syntax, scheme, host
/// presence, and rejects obvious LLM prompt/JSON leakage patterns.
pub(crate) fn validate_url(url: &str) -> Result<(), Error> {
    let _ = validate_url_syntax_and_scheme(url)?;

    let suspicious_patterns = [
        "}}}",           // JSON garbage
        "]}",            // JSON array closing
        "}<",            // Mixed JSON/XML
        "assistant to=", // LLM prompt leakage
        "functions.",    // LLM function call leakage (e.g., "functions.browser")
    ];

    for pattern in suspicious_patterns {
        if url.contains(pattern) {
            warn!(
                url = %truncate_url(url),
                pattern = pattern,
                "rejecting URL with suspicious pattern (likely LLM garbage)"
            );
            return Err(Error::InvalidAction(format!(
                "URL contains invalid characters or LLM garbage: '{}'",
                truncate_url(url)
            )));
        }
    }

    Ok(())
}

/// Enforce scheme, domain allowlist, and SSRF policy (including DNS resolution
/// validation when `allowed_domains` is empty) on any URL without applying
/// LLM-input garbage heuristics.
#[tracing::instrument(level = "debug", skip(url, allowed_domains), fields(url = %truncate_url(url)))]
pub async fn validate_url_ssrf_policy(url: &str, allowed_domains: &[String]) -> Result<(), Error> {
    let parsed = validate_url_syntax_and_scheme(url)?;

    if !crate::types::is_domain_allowed(url, allowed_domains) {
        if allowed_domains.is_empty() {
            return Err(Error::NavigationFailed(format!(
                "SSRF blocked: navigation to private, loopback, link-local, or metadata URL '{}' \
                 is blocked by default (configure tools.browser.allowed_domains to allow it)",
                truncate_url(url)
            )));
        }
        return Err(Error::NavigationFailed(format!(
            "domain not in allowed list. Allowed domains: {:?}",
            allowed_domains
        )));
    }

    if allowed_domains.is_empty() {
        moltis_common::ssrf::ssrf_check(&parsed, &[])
            .await
            .map_err(|e| Error::NavigationFailed(e.to_string()))?;
    }

    Ok(())
}

/// Full navigation URL policy check for LLM-supplied `navigate` calls:
/// validates syntax/scheme/LLM-garbage, checks `allowed_domains`, and enforces
/// SSRF protection (including DNS resolution checks) when `allowed_domains` is
/// empty.
#[tracing::instrument(level = "debug", skip(url, allowed_domains), fields(url = %truncate_url(url)))]
pub async fn validate_navigation_url(url: &str, allowed_domains: &[String]) -> Result<(), Error> {
    validate_url(url)?;
    validate_url_ssrf_policy(url, allowed_domains).await
}

/// Validate a paused CDP browser network request before Chromium sends it.
///
/// Does **not** apply LLM-garbage URL heuristics so legitimate page-supplied
/// URLs (e.g. `https://example.com/js/functions.js`) are never falsely blocked.
///
/// - Document navigations (including HTTP redirects, link clicks, iframes, and
///   JS-triggered navigations) must satisfy [`validate_url_ssrf_policy`].
/// - Non-document subresources allow `data:`/`blob:` URIs and explicitly
///   allowlisted domains, while still blocking SSRF to private/loopback/
///   link-local/metadata/IPv6-transition targets and dangerous schemes.
#[tracing::instrument(level = "debug", skip(url, allowed_domains), fields(url = %truncate_url(url)))]
pub async fn validate_browser_request_url(
    url: &str,
    is_document: bool,
    allowed_domains: &[String],
) -> Result<(), Error> {
    if url == "about:blank" {
        return Ok(());
    }

    if !is_document {
        if url.starts_with("data:") || url.starts_with("blob:") {
            return Ok(());
        }
        if !allowed_domains.is_empty() && crate::types::is_domain_allowed(url, allowed_domains) {
            return Ok(());
        }
        return validate_url_ssrf_policy(url, &[]).await;
    }

    validate_url_ssrf_policy(url, allowed_domains).await
}

/// Install a CDP `Fetch.requestPaused` interceptor on `page` so every browser
/// request — including HTTP redirects, link clicks, JS navigations, and
/// subresources — is validated against the URL/SSRF policy *before* Chromium
/// transmits it on the wire.
///
/// Always fails closed if CDP `Fetch` interception cannot be enabled so no
/// browser engine can follow redirects or load URLs without pre-request
/// validation.
#[tracing::instrument(level = "debug", skip(page, allowed_domains, proxy_credentials))]
pub(crate) async fn install_request_interceptor(
    page: &Page,
    allowed_domains: Vec<String>,
    session_id: &str,
    proxy_credentials: Option<crate::ssrf_proxy::ProxyCredentials>,
) -> Result<(), Error> {
    let mut paused_events = page
        .event_listener::<EventRequestPaused>()
        .await
        .map_err(|e| {
            Error::LaunchFailed(format!(
                "failed to subscribe to CDP Fetch.requestPaused events for SSRF guard: {e}"
            ))
        })?;

    let auth_events = if proxy_credentials.is_some() {
        Some(page.event_listener::<EventAuthRequired>().await.map_err(|e| {
            Error::LaunchFailed(format!(
                "failed to subscribe to CDP Fetch.authRequired events for SSRF proxy auth: {e}"
            ))
        })?)
    } else {
        None
    };

    let mut enable_builder = FetchEnableParams::builder().pattern(
        RequestPattern::builder()
            .url_pattern("*")
            .request_stage(RequestStage::Request)
            .build(),
    );
    if proxy_credentials.is_some() {
        enable_builder = enable_builder.handle_auth_requests(true);
    }
    let enable = enable_builder.build();

    page.execute(enable).await.map_err(|e| {
        Error::LaunchFailed(format!(
            "failed to enable CDP Fetch request interception for SSRF guard: {e}"
        ))
    })?;

    if let (Some(mut auth_stream), Some(creds)) = (auth_events, proxy_credentials) {
        let page_auth = page.clone();
        let sid_auth = session_id.to_string();
        tokio::spawn(async move {
            while let Some(event) = auth_stream.next().await {
                let page_for_auth = page_auth.clone();
                let creds_for_auth = creds.clone();
                let sid_for_auth = sid_auth.clone();
                tokio::spawn(async move {
                    let is_our_proxy = event.auth_challenge.source
                        == Some(AuthChallengeSource::Proxy)
                        && event.auth_challenge.realm == crate::ssrf_proxy::PROXY_AUTH_REALM;
                    let response = if is_our_proxy {
                        AuthChallengeResponse {
                            response: AuthChallengeResponseResponse::ProvideCredentials,
                            username: Some(creds_for_auth.username().to_string()),
                            password: Some(creds_for_auth.password_exposed().to_string()),
                        }
                    } else {
                        AuthChallengeResponse::new(AuthChallengeResponseResponse::Default)
                    };
                    if let Err(e) = page_for_auth
                        .execute(ContinueWithAuthParams::new(
                            event.request_id.clone(),
                            response,
                        ))
                        .await
                    {
                        debug!(
                            session_id = %sid_for_auth,
                            error = %e,
                            "failed to respond to CDP Fetch.authRequired challenge"
                        );
                    }
                });
            }
        });
    }

    let page_clone = page.clone();
    let sid = session_id.to_string();
    tokio::spawn(async move {
        while let Some(event) = paused_events.next().await {
            let page_for_req = page_clone.clone();
            let domains = allowed_domains.clone();
            let sid_for_req = sid.clone();
            tokio::spawn(async move {
                let req_url = &event.request.url;
                let is_document = event.resource_type == ResourceType::Document;
                match validate_browser_request_url(req_url, is_document, &domains).await {
                    Ok(()) => {
                        if let Err(e) = page_for_req
                            .execute(ContinueRequestParams::new(event.request_id.clone()))
                            .await
                        {
                            debug!(
                                session_id = %sid_for_req,
                                url = %truncate_url(req_url),
                                error = %e,
                                "failed to continue allowed browser request"
                            );
                        }
                    },
                    Err(err) => {
                        warn!(
                            session_id = %sid_for_req,
                            url = %truncate_url(req_url),
                            resource_type = ?event.resource_type,
                            error = %err,
                            "blocked browser request before transmission"
                        );
                        let _ = page_for_req
                            .execute(FailRequestParams::new(
                                event.request_id.clone(),
                                ErrorReason::BlockedByClient,
                            ))
                            .await;
                    },
                }
            });
        }
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn browser_request_url_blocks_private_redirect_and_subresource_ssrf() {
        for blocked in [
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1:18080/probe",
            "http://[::1]:8080/",
            "http://[64:ff9b::a9fe:a9fe]/",
            "file:///etc/passwd",
            "chrome://settings",
        ] {
            assert!(
                validate_browser_request_url(blocked, true, &[])
                    .await
                    .is_err(),
                "document request to {blocked} must be blocked"
            );
            assert!(
                validate_browser_request_url(blocked, false, &[])
                    .await
                    .is_err(),
                "subresource request to {blocked} must be blocked"
            );
        }
    }

    #[tokio::test]
    async fn browser_request_url_allows_legitimate_page_scripts_without_llm_heuristics() {
        // Legitimate subresources and redirected page paths containing substrings
        // like `functions.` must not be blocked by LLM-garbage heuristics.
        assert!(
            validate_browser_request_url("https://8.8.8.8/js/functions.js", false, &[])
                .await
                .is_ok()
        );
        assert!(
            validate_browser_request_url("https://8.8.8.8/docs/functions.html", true, &[])
                .await
                .is_ok()
        );
        // LLM-provided `navigate` input still rejects obvious LLM leakage.
        assert!(
            validate_navigation_url("https://8.8.8.8/path/functions.browser", &[])
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn browser_request_url_allows_data_blob_only_for_subresources() {
        assert!(
            validate_browser_request_url("about:blank", true, &[])
                .await
                .is_ok()
        );
        assert!(
            validate_browser_request_url("data:image/png;base64,AAAA", false, &[])
                .await
                .is_ok()
        );
        assert!(
            validate_browser_request_url("blob:https://example.com/123", false, &[])
                .await
                .is_ok()
        );
        assert!(
            validate_browser_request_url("data:text/html,<script>alert(1)</script>", true, &[])
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn browser_request_url_honors_explicit_allowlist_for_documents_and_subresources() {
        let allowed = vec!["127.0.0.1".to_string()];
        assert!(
            validate_browser_request_url("http://127.0.0.1:8080/app", true, &allowed)
                .await
                .is_ok()
        );
        assert!(
            validate_browser_request_url("http://127.0.0.1:8080/js/functions.js", false, &allowed)
                .await
                .is_ok()
        );
        assert!(
            validate_browser_request_url(
                "http://169.254.169.254/latest/meta-data/",
                true,
                &allowed
            )
            .await
            .is_err()
        );
        assert!(
            validate_browser_request_url(
                "http://169.254.169.254/latest/meta-data/",
                false,
                &allowed
            )
            .await
            .is_err()
        );
    }
}
