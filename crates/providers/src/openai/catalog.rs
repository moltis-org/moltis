use std::{sync::mpsc, time::Duration};

use secrecy::ExposeSecret;

use tracing::{debug, warn};

use crate::DiscoveredModel;

const OPENAI_MODELS_ENDPOINT_PATH: &str = "/models";

pub use moonkit_providers::default_model_catalog;
use moonkit_providers::parse_models_payload;

fn models_endpoint(base_url: &str) -> String {
    format!(
        "{}{OPENAI_MODELS_ENDPOINT_PATH}",
        base_url.trim_end_matches('/')
    )
}

/// Fetch available models from the OpenAI-compatible `/models` endpoint.
pub async fn fetch_models_from_api(
    api_key: secrecy::Secret<String>,
    base_url: String,
) -> anyhow::Result<Vec<DiscoveredModel>> {
    let client = crate::shared_http_client();
    let response = client
        .get(models_endpoint(&base_url))
        .timeout(Duration::from_secs(15))
        .header(
            "Authorization",
            format!("Bearer {}", api_key.expose_secret()),
        )
        .header("Accept", "application/json")
        .send()
        .await?;
    let status = response.status();
    let body = response.text().await?;
    if !status.is_success() {
        anyhow::bail!("openai models API error HTTP {status}");
    }
    let payload: serde_json::Value = serde_json::from_str(&body)?;
    let models = parse_models_payload(&payload);
    if models.is_empty() {
        anyhow::bail!("openai models API returned no models");
    }
    Ok(models)
}

/// Spawn model discovery in a background thread and return the receiver
/// immediately, without blocking. Call `.recv()` later to collect the result.
pub fn start_model_discovery(
    api_key: secrecy::Secret<String>,
    base_url: String,
) -> mpsc::Receiver<anyhow::Result<Vec<DiscoveredModel>>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(anyhow::Error::from)
            .and_then(|rt| rt.block_on(fetch_models_from_api(api_key, base_url)));
        let _ = tx.send(result);
    });
    rx
}

fn fetch_models_blocking(
    api_key: secrecy::Secret<String>,
    base_url: String,
) -> anyhow::Result<Vec<DiscoveredModel>> {
    start_model_discovery(api_key, base_url)
        .recv()
        .map_err(|err| anyhow::anyhow!("openai model discovery worker failed: {err}"))?
}

pub fn live_models(
    api_key: &secrecy::Secret<String>,
    base_url: &str,
) -> anyhow::Result<Vec<DiscoveredModel>> {
    let models = fetch_models_blocking(api_key.clone(), base_url.to_string())?;
    debug!(model_count = models.len(), "loaded live models");
    Ok(models)
}

#[must_use]
pub fn available_models(api_key: &secrecy::Secret<String>, base_url: &str) -> Vec<DiscoveredModel> {
    let fallback = default_model_catalog();
    if cfg!(test) {
        return fallback;
    }

    let discovered = match live_models(api_key, base_url) {
        Ok(models) => models,
        Err(err) => {
            warn!(error = %err, base_url = %base_url, "failed to fetch openai models, using fallback catalog");
            return fallback;
        },
    };

    let merged = crate::merge_discovered_with_fallback_catalog(discovered, fallback);
    debug!(model_count = merged.len(), "loaded openai models catalog");
    merged
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parse_model_entry_preserves_discovered_context_window() {
        let entry = serde_json::json!({
            "id": "MiniMax-M3",
            "display_name": "MiniMax M3",
            "context_window": 1_000_000
        });

        let model = parse_models_payload(&serde_json::json!({"data":[entry]}))
            .pop()
            .expect("model should parse");
        let capabilities = model.capabilities.expect("capabilities should be set");

        assert_eq!(capabilities.context_window, 1_000_000);
    }

    #[test]
    fn parse_model_entry_accepts_context_length_alias() {
        let entry = serde_json::json!({
            "id": "custom-context-model",
            "context_length": 321_000
        });

        let model = parse_models_payload(&serde_json::json!({"data":[entry]}))
            .pop()
            .expect("model should parse");
        let capabilities = model.capabilities.expect("capabilities should be set");

        assert_eq!(capabilities.context_window, 321_000);
    }
}
