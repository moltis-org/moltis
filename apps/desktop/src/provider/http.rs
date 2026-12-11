//! Authenticated HTTP REST bridge to a connected Moltis daemon (`/api/*`).
//!
//! Shares the active [`Endpoint`] and [`TlsTrust`] (CA or pinned fingerprint)
//! with the WebSocket RPC connection and presents the server's Bearer API key.

use std::time::Duration;

use {
    moltis_client::{Endpoint, SecretString, tls::client_config},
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
    let mut builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none());
    if endpoint.is_tls() {
        let config = client_config(&endpoint.tls)?;
        builder = builder.tls_backend_preconfigured((*config).clone());
    }
    let client = builder.build()?;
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
