use std::time::{Duration, Instant};

use {
    anyhow::Result,
    secrecy::{ExposeSecret, Secret},
    serde::Deserialize,
};

use crate::config::{DEFAULT_TENANT, MsTeamsAccountConfig};

#[derive(Clone)]
pub struct CachedAccessToken {
    pub token: Secret<String>,
    pub expires_at: Instant,
}

impl CachedAccessToken {
    fn is_valid(&self) -> bool {
        let refresh_skew = Duration::from_secs(60);
        self.expires_at > Instant::now() + refresh_skew
    }
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
}

/// Default Microsoft identity platform base URL for OAuth2 token acquisition.
pub const DEFAULT_TOKEN_BASE_URL: &str = "https://login.microsoftonline.com";

/// Default OAuth scope for Microsoft Graph API.
pub const GRAPH_OAUTH_SCOPE: &str = "https://graph.microsoft.com/.default";

/// Build the Microsoft identity platform v2.0 token URL for `tenant`.
pub fn token_endpoint_url(tenant: &str) -> String {
    token_endpoint_url_with_base(DEFAULT_TOKEN_BASE_URL, tenant)
}

fn token_endpoint_url_with_base(base_url: &str, tenant: &str) -> String {
    let trimmed = tenant.trim();
    let effective = if trimmed.is_empty() {
        DEFAULT_TENANT
    } else {
        trimmed
    };
    format!(
        "{}/{}/oauth2/v2.0/token",
        base_url.trim_end_matches('/'),
        urlencoding::encode(effective),
    )
}

pub async fn get_access_token(
    client: &reqwest::Client,
    config: &MsTeamsAccountConfig,
    cache: &tokio::sync::Mutex<Option<CachedAccessToken>>,
) -> Result<Secret<String>> {
    get_access_token_with_base_url(client, DEFAULT_TOKEN_BASE_URL, config, cache).await
}

async fn get_access_token_with_base_url(
    client: &reqwest::Client,
    base_url: &str,
    config: &MsTeamsAccountConfig,
    cache: &tokio::sync::Mutex<Option<CachedAccessToken>>,
) -> Result<Secret<String>> {
    acquire_token_with_base_url(
        client,
        base_url,
        config,
        config.effective_oauth_tenant(),
        config.effective_oauth_scope(),
        cache,
    )
    .await
}

/// Acquire a token scoped to Microsoft Graph API.
pub async fn get_graph_token(
    client: &reqwest::Client,
    config: &MsTeamsAccountConfig,
    cache: &tokio::sync::Mutex<Option<CachedAccessToken>>,
) -> Result<Secret<String>> {
    get_graph_token_with_base_url(client, DEFAULT_TOKEN_BASE_URL, config, cache).await
}

async fn get_graph_token_with_base_url(
    client: &reqwest::Client,
    base_url: &str,
    config: &MsTeamsAccountConfig,
    cache: &tokio::sync::Mutex<Option<CachedAccessToken>>,
) -> Result<Secret<String>> {
    acquire_token_with_base_url(
        client,
        base_url,
        config,
        config.effective_graph_tenant(),
        GRAPH_OAUTH_SCOPE,
        cache,
    )
    .await
}

async fn acquire_token_with_base_url(
    client: &reqwest::Client,
    base_url: &str,
    config: &MsTeamsAccountConfig,
    tenant: &str,
    scope: &str,
    cache: &tokio::sync::Mutex<Option<CachedAccessToken>>,
) -> Result<Secret<String>> {
    {
        let guard = cache.lock().await;
        if let Some(token) = guard.as_ref()
            && token.is_valid()
        {
            return Ok(token.token.clone());
        }
    }

    let token_url = token_endpoint_url_with_base(base_url, tenant);
    let client_secret = config.app_password.expose_secret();
    let form = [
        ("grant_type", "client_credentials"),
        ("client_id", config.app_id.as_str()),
        ("client_secret", client_secret.as_str()),
        ("scope", scope),
    ];

    let resp = client.post(&token_url).form(&form).send().await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if body.contains("AADSTS700016") && tenant.trim().eq_ignore_ascii_case(DEFAULT_TENANT) {
            anyhow::bail!(
                "token request for tenant '{tenant}' and scope '{scope}' failed ({status}): {body} \
                 (hint: single-tenant Azure bots must set `tenant_id` or `oauth_tenant` to their Azure AD tenant ID)"
            );
        }
        anyhow::bail!(
            "token request for tenant '{tenant}' and scope '{scope}' failed ({status}): {body}"
        );
    }

    let body: TokenResponse = resp.json().await?;
    let ttl = body.expires_in.unwrap_or(3600).max(120);
    let cached = CachedAccessToken {
        token: Secret::new(body.access_token),
        expires_at: Instant::now() + Duration::from_secs(ttl),
    };
    let token = cached.token.clone();

    let mut guard = cache.lock().await;
    *guard = Some(cached);
    Ok(token)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use {
        super::*,
        tokio::io::{AsyncReadExt, AsyncWriteExt},
    };

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> (String, String) {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 1024];
        let header_end = loop {
            let n = socket.read(&mut chunk).await.unwrap();
            if n == 0 {
                break buf.len();
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };

        let headers_str = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_length = headers_str
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);

        while buf.len() < header_end + content_length {
            let n = socket.read(&mut chunk).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }

        let request_line = headers_str.lines().next().unwrap_or_default();
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or_default()
            .to_string();
        let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();
        (path, body)
    }

    async fn spawn_mock_token_server(
        status_line: &'static str,
        response_body: &'static str,
    ) -> (String, tokio::task::JoinHandle<(String, String)>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let captured = read_http_request(&mut socket).await;
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len(),
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            captured
        });
        (format!("http://{addr}"), handle)
    }

    fn test_http_client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    #[test]
    fn token_endpoint_url_uses_configured_tenant_or_default() {
        assert_eq!(
            token_endpoint_url("11111111-2222-3333-4444-555555555555"),
            "https://login.microsoftonline.com/11111111-2222-3333-4444-555555555555/oauth2/v2.0/token"
        );
        assert_eq!(
            token_endpoint_url(DEFAULT_TENANT),
            "https://login.microsoftonline.com/botframework.com/oauth2/v2.0/token"
        );
        assert_eq!(
            token_endpoint_url("   "),
            "https://login.microsoftonline.com/botframework.com/oauth2/v2.0/token"
        );
    }

    #[tokio::test]
    async fn get_access_token_uses_custom_oauth_tenant() {
        let (base_url, server) = spawn_mock_token_server(
            "200 OK",
            r#"{"access_token":"single-tenant-token","expires_in":3600}"#,
        )
        .await;
        let cfg = MsTeamsAccountConfig {
            app_id: "my-app-id".into(),
            app_password: Secret::new("my-app-secret".into()),
            oauth_tenant: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
            ..Default::default()
        };
        let cache = tokio::sync::Mutex::new(None);
        let client = test_http_client();

        let token = get_access_token_with_base_url(&client, &base_url, &cfg, &cache)
            .await
            .unwrap();
        assert_eq!(token.expose_secret(), "single-tenant-token");

        let (path, body) = server.await.unwrap();
        assert_eq!(
            path,
            "/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/oauth2/v2.0/token"
        );
        assert!(body.contains("grant_type=client_credentials"));
        assert!(body.contains("client_id=my-app-id"));
        assert!(body.contains("client_secret=my-app-secret"));
        assert!(body.contains("scope=https%3A%2F%2Fapi.botframework.com%2F.default"));

        // Second call serves from cache without hitting the closed mock server.
        let cached = get_access_token_with_base_url(&client, &base_url, &cfg, &cache)
            .await
            .unwrap();
        assert_eq!(cached.expose_secret(), "single-tenant-token");
    }

    #[tokio::test]
    async fn get_access_token_falls_back_to_tenant_id_for_single_tenant_bot() {
        let (base_url, server) = spawn_mock_token_server(
            "200 OK",
            r#"{"access_token":"tenant-id-token","expires_in":3600}"#,
        )
        .await;
        let cfg = MsTeamsAccountConfig {
            app_id: "my-app-id".into(),
            app_password: Secret::new("my-app-secret".into()),
            tenant_id: "11111111-2222-3333-4444-555555555555".into(),
            ..Default::default()
        };
        let cache = tokio::sync::Mutex::new(None);
        let client = test_http_client();

        let token = get_access_token_with_base_url(&client, &base_url, &cfg, &cache)
            .await
            .unwrap();
        assert_eq!(token.expose_secret(), "tenant-id-token");

        let (path, _) = server.await.unwrap();
        assert_eq!(
            path,
            "/11111111-2222-3333-4444-555555555555/oauth2/v2.0/token"
        );
    }

    #[tokio::test]
    async fn get_access_token_uses_default_botframework_fallback() {
        let (base_url, server) = spawn_mock_token_server(
            "200 OK",
            r#"{"access_token":"multi-tenant-token","expires_in":3600}"#,
        )
        .await;
        let cfg = MsTeamsAccountConfig {
            app_id: "my-app-id".into(),
            app_password: Secret::new("my-app-secret".into()),
            ..Default::default()
        };
        let cache = tokio::sync::Mutex::new(None);
        let client = test_http_client();

        let token = get_access_token_with_base_url(&client, &base_url, &cfg, &cache)
            .await
            .unwrap();
        assert_eq!(token.expose_secret(), "multi-tenant-token");

        let (path, _) = server.await.unwrap();
        assert_eq!(path, "/botframework.com/oauth2/v2.0/token");
    }

    #[tokio::test]
    async fn get_access_token_aadsts700016_on_default_tenant_includes_hint() {
        let (base_url, server) = spawn_mock_token_server(
            "400 Bad Request",
            r#"{"error":"unauthorized_client","error_description":"AADSTS700016: Application 'app' was not found in the directory 'Bot Framework'."}"#,
        )
        .await;
        let cfg = MsTeamsAccountConfig {
            app_id: "app".into(),
            app_password: Secret::new("secret".into()),
            ..Default::default()
        };
        let cache = tokio::sync::Mutex::new(None);
        let client = test_http_client();

        let err = get_access_token_with_base_url(&client, &base_url, &cfg, &cache)
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("botframework.com"));
        assert!(msg.contains("AADSTS700016"));
        assert!(msg.contains("single-tenant"));

        let (path, _) = server.await.unwrap();
        assert_eq!(path, "/botframework.com/oauth2/v2.0/token");
    }

    #[tokio::test]
    async fn get_graph_token_falls_back_to_single_tenant_id() {
        let (base_url, server) = spawn_mock_token_server(
            "200 OK",
            r#"{"access_token":"graph-token","expires_in":3600}"#,
        )
        .await;
        let cfg = MsTeamsAccountConfig {
            app_id: "my-app-id".into(),
            app_password: Secret::new("my-app-secret".into()),
            tenant_id: "11111111-2222-3333-4444-555555555555".into(),
            ..Default::default()
        };
        let cache = tokio::sync::Mutex::new(None);
        let client = test_http_client();

        let token = get_graph_token_with_base_url(&client, &base_url, &cfg, &cache)
            .await
            .unwrap();
        assert_eq!(token.expose_secret(), "graph-token");

        let (path, body) = server.await.unwrap();
        assert_eq!(
            path,
            "/11111111-2222-3333-4444-555555555555/oauth2/v2.0/token"
        );
        assert!(body.contains("scope=https%3A%2F%2Fgraph.microsoft.com%2F.default"));
    }
}
