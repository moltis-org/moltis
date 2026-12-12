//! Authenticated HTTP REST bridge to a connected Moltis daemon (`/api/*`).
//!
//! Shares the active [`Endpoint`] and [`TlsTrust`] (CA or pinned fingerprint)
//! with the WebSocket RPC connection and presents the server's Bearer API key.

use std::time::Duration;

use {
    moltis_client::{Endpoint, SecretString},
    reqwest::Method,
    secrecy::ExposeSecret,
    serde_json::Value,
};

/// Result of a generic HTTP REST call to the daemon.
#[derive(Debug)]
pub struct HttpReply {
    pub status: u16,
    pub body: Value,
}

/// Execute an authenticated REST request against `endpoint`.
pub async fn request(
    endpoint: &Endpoint,
    api_key: Option<&SecretString>,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> anyhow::Result<HttpReply> {
    let parsed_method = Method::from_bytes(method.trim().to_ascii_uppercase().as_bytes())?;
    let client = endpoint.http_client(Duration::from_secs(30))?;
    let url = endpoint.http_url(path);
    let mut req = client.request(parsed_method, url);
    if let Some(key) = api_key
        && endpoint.protects_credentials()
    {
        req = req.bearer_auth(key.expose_secret());
    }
    if let Some(payload) = body
        && !payload.is_null()
    {
        req = req.json(payload);
    }
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let parsed = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| {
        if text.is_empty() {
            Value::Null
        } else {
            Value::String(text)
        }
    });
    Ok(HttpReply {
        status,
        body: parsed,
    })
}

#[cfg(test)]
mod tests {
    use {
        crate::provider::http::request,
        moltis_client::{Endpoint, SecretString, TlsTrust},
        std::{env, process::Command, time::Duration},
        tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::TcpListener,
        },
    };

    #[tokio::test]
    async fn forwarded_rest_credentials_bypass_environment_proxy() -> anyhow::Result<()> {
        // Only the subprocess sees the proxy settings. Other tests may be
        // issuing requests concurrently and must not inherit them.
        const CHILD: &str = "MOLTIS_TEST_REST_PROXY_CHILD";
        if env::var_os(CHILD).is_none() {
            let proxy = std::net::TcpListener::bind("127.0.0.1:0")?;
            let url = format!("http://{}", proxy.local_addr()?);
            let status = Command::new(env::current_exe()?)
                .arg("forwarded_rest_credentials_bypass_environment_proxy")
                .env(CHILD, "1")
                .env("HTTP_PROXY", &url)
                .env("http_proxy", &url)
                .env("ALL_PROXY", &url)
                .env("all_proxy", &url)
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .env_remove("REQUEST_METHOD")
                .status()?;
            proxy.set_nonblocking(true)?;
            assert!(
                matches!(proxy.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
            );
            assert!(status.success());
            return Ok(());
        }

        let gateway = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = Endpoint::parse(
            &format!("http://{}", gateway.local_addr()?),
            TlsTrust::System,
        )?;
        let key = SecretString::new("fixture".into());
        let serve = async {
            let (mut stream, _) = gateway.accept().await?;
            let mut lines = BufReader::new(&mut stream).lines();
            assert_eq!(
                lines.next_line().await?.as_deref(),
                Some("GET /api/status HTTP/1.1")
            );
            let mut authorized = false;
            while let Some(line) = lines.next_line().await? {
                if line.is_empty() {
                    break;
                }
                authorized |= line.eq_ignore_ascii_case("authorization: Bearer fixture");
            }
            assert!(authorized);
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .await?;
            Ok::<_, anyhow::Error>(())
        };
        let (response, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::try_join!(
                request(&endpoint, Some(&key), "GET", "/api/status", None),
                serve
            )
        })
        .await??;
        assert_eq!(response.status, 204);
        Ok(())
    }
}
