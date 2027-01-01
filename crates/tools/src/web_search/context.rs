use std::sync::OnceLock;

use serde::Deserialize;

use {
    super::{BraveResult, WebSearchTool},
    crate::error::Error,
};

const ENDPOINT: &str = "https://api.context.dev/v1/web/search";
const MAX_RESPONSE_BYTES: usize = 2_000_000;
static CLIENT: OnceLock<Result<reqwest::Client, ()>> = OnceLock::new();

#[derive(Deserialize)]
struct Response {
    results: Vec<ResultRow>,
    #[serde(default)]
    partial: bool,
}

#[derive(Deserialize)]
struct ResultRow {
    title: Option<String>,
    url: Option<String>,
    description: Option<String>,
    highlights: Option<Highlights>,
}

#[derive(Deserialize)]
struct Highlights {
    code: String,
    highlights: Option<Vec<String>>,
}

fn client() -> crate::Result<&'static reqwest::Client> {
    CLIENT
        .get_or_init(|| {
            let mut builder = reqwest::Client::builder()
                .default_headers(moltis_common::http_client::build_default_headers())
                .redirect(reqwest::redirect::Policy::none());
            if let Some(url) = crate::client::effective_proxy_url() {
                let proxy = reqwest::Proxy::all(url)
                    .map_err(|_| ())?
                    .no_proxy(reqwest::NoProxy::from_string("localhost,127.0.0.1,::1"));
                builder = builder.proxy(proxy);
            }
            builder.build().map_err(|_| ())
        })
        .as_ref()
        .map_err(|_| Error::message("Context search HTTP client could not be initialized"))
}

#[tracing::instrument(skip_all)]
pub(super) async fn search(
    tool: &WebSearchTool,
    query: &str,
    count: u8,
    api_key: &str,
) -> crate::Result<serde_json::Value> {
    if query.trim().is_empty() || query.chars().count() > 500 {
        return Err(Error::message(
            "Context search query must contain 1-500 characters",
        ));
    }
    if api_key.trim().is_empty() {
        return Ok(serde_json::json!({
            "error": "Context API key not configured",
            "hint": "Set CONTEXT_DEV_API_KEY environment variable or tools.web.search.api_key in config"
        }));
    }
    let endpoint = ENDPOINT;
    #[cfg(test)]
    let endpoint = tool
        .context_endpoint_override
        .as_deref()
        .unwrap_or(endpoint);
    let mut response = client()?
        .post(endpoint)
        .timeout(tool.timeout)
        .bearer_auth(api_key)
        .json(&serde_json::json!({
            "query": query,
            "numResults": count,
            "highlightsOptions": {"enabled": true}
        }))
        .send()
        .await
        .map_err(|_| Error::message("Context search request failed"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(Error::message(format!(
            "Context search returned HTTP {status}"
        )));
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err(Error::message("Context search response exceeds size limit"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| Error::message("Context search returned an invalid response"))?
    {
        if chunk.len() > MAX_RESPONSE_BYTES - body.len() {
            return Err(Error::message("Context search response exceeds size limit"));
        }
        body.extend_from_slice(&chunk);
    }
    let response: Response = serde_json::from_slice(&body)
        .map_err(|_| Error::message("Context search returned an invalid response"))?;
    let results: Vec<_> = response
        .results
        .into_iter()
        .filter_map(|row| {
            let title = row.title?.trim().to_owned();
            let url = row.url?.trim().to_owned();
            if title.is_empty() || url.is_empty() {
                return None;
            }
            let passages = row
                .highlights
                .filter(|value| value.code == "SUCCESS")
                .and_then(|value| value.highlights)
                .unwrap_or_default();
            let description = passages
                .iter()
                .map(|passage| passage.trim())
                .filter(|passage| !passage.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            Some(BraveResult {
                title,
                url,
                description: if description.is_empty() {
                    row.description.unwrap_or_default()
                } else {
                    description
                },
            })
        })
        .take(usize::from(count))
        .collect();
    let mut result = serde_json::json!({"provider": "context", "query": query, "results": results});
    if response.partial {
        result["partial"] = true.into();
    }
    Ok(result)
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
#[path = "context_body_tests.rs"]
mod body_tests;
