//! AI/ML API model discovery helpers.
//!
//! The `/models` endpoint is public and lists every model on the platform
//! (chat, image, video, audio, embeddings), with the same ID repeated once per
//! endpoint type. Discovery keeps only entries served through
//! `openai/chat-completions` that support tool calling, since that is the API
//! surface the OpenAI-compatible provider speaks.

use {
    crate::{DiscoveredModel, ModelCapabilities},
    reqwest::StatusCode,
    serde::Deserialize,
    std::{collections::HashSet, sync::mpsc, time::Duration},
    thiserror::Error,
};

// `include=all` adds the `capabilities` and `modalities` fields used below.
const MODELS_PATH: &str = "/models?include=all";
const CHAT_COMPLETIONS_TYPE: &str = "openai/chat-completions";

/// Models surfaced first in the picker: current flagship and low-cost options
/// that support tool calling, streaming and vision through chat completions.
const RECOMMENDED_MODELS: &[&str] = &[
    "openai/gpt-4.1-mini",
    "anthropic/claude-sonnet-5-6",
    "google/gemini-3-8-flash",
];

#[derive(Debug, Error)]
pub enum Error {
    #[error("AI/ML API model list request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("AI/ML API model list at {endpoint} returned HTTP {status}")]
    HttpStatus {
        endpoint: String,
        status: StatusCode,
    },
    #[error("failed to parse AI/ML API model list JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("AI/ML API model list returned no chat models")]
    NoChatModels,
    #[error("failed to create AI/ML API model discovery runtime: {0}")]
    Runtime(#[from] std::io::Error),
}

#[derive(Debug, Deserialize)]
struct AimlModelList {
    #[serde(default)]
    data: Vec<AimlModel>,
}

#[derive(Debug, Deserialize)]
struct AimlModel {
    id: String,
    #[serde(default, rename = "type")]
    model_type: Option<String>,
    #[serde(default)]
    info: AimlModelInfo,
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default)]
    modalities: AimlModalities,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AimlModelInfo {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    context_length: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct AimlModalities {
    #[serde(default)]
    input: Vec<String>,
}

fn models_endpoint(base_url: &str) -> String {
    format!("{}{MODELS_PATH}", base_url.trim_end_matches('/'))
}

fn has_capability(model: &AimlModel, name: &str) -> bool {
    model
        .capabilities
        .iter()
        .any(|value| value.eq_ignore_ascii_case(name))
}

fn is_tool_capable_chat_model(model: &AimlModel) -> bool {
    model.model_type.as_deref() == Some(CHAT_COMPLETIONS_TYPE) && has_capability(model, "tools")
}

fn capabilities_for(model: &AimlModel) -> ModelCapabilities {
    let mut capabilities = ModelCapabilities::infer(&model.id);
    capabilities.text_generation = true;
    capabilities.tools = true;
    capabilities.vision = has_capability(model, "vision")
        || model
            .modalities
            .input
            .iter()
            .any(|value| value.eq_ignore_ascii_case("image"));
    // Every entry kept here is served through chat completions.
    capabilities.requires_responses_api = false;
    if let Some(context_window) = model
        .info
        .context_length
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
    {
        capabilities.context_window = context_window;
    }
    capabilities
}

fn display_name_for(model: &AimlModel) -> String {
    model
        .info
        .name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&model.id)
        .to_string()
}

fn parse_models_payload(payload: &str) -> Result<Vec<DiscoveredModel>, Error> {
    let parsed: AimlModelList = serde_json::from_str(payload)?;
    let mut seen = HashSet::new();
    let mut models: Vec<DiscoveredModel> = parsed
        .data
        .into_iter()
        .filter(is_tool_capable_chat_model)
        .filter(|model| seen.insert(model.id.clone()))
        .map(|model| {
            let recommended = RECOMMENDED_MODELS.contains(&model.id.as_str());
            DiscoveredModel::new(model.id.clone(), display_name_for(&model))
                .with_recommended(recommended)
                .with_capabilities(capabilities_for(&model))
        })
        .collect();

    models.sort_by(|a, b| {
        b.recommended
            .cmp(&a.recommended)
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(models)
}

/// Fetch tool-capable chat models from AI/ML API's public model catalog.
///
/// The catalog does not require authentication, so no API key is sent.
pub async fn fetch_models_from_api(base_url: String) -> Result<Vec<DiscoveredModel>, Error> {
    let client = crate::shared_http_client();
    let endpoint = models_endpoint(&base_url);
    let response = client
        .get(&endpoint)
        .timeout(Duration::from_secs(15))
        .header("Accept", "application/json")
        .send()
        .await?;
    let status = response.status();
    let body = response.text().await?;
    if !status.is_success() {
        return Err(Error::HttpStatus { endpoint, status });
    }
    let models = parse_models_payload(&body)?;
    if models.is_empty() {
        return Err(Error::NoChatModels);
    }
    Ok(models)
}

/// Spawn AI/ML API model discovery in a background thread and return immediately.
pub fn start_model_discovery(
    base_url: String,
) -> mpsc::Receiver<Result<Vec<DiscoveredModel>, Error>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = (|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            rt.block_on(fetch_models_from_api(base_url))
        })();
        let _ = tx.send(result);
    });
    rx
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_appends_models_path() {
        assert_eq!(
            models_endpoint("https://api.aimlapi.com/v1"),
            "https://api.aimlapi.com/v1/models?include=all"
        );
        assert_eq!(
            models_endpoint("https://api.aimlapi.com/v1/"),
            "https://api.aimlapi.com/v1/models?include=all"
        );
    }

    #[test]
    fn keeps_only_tool_capable_chat_completions_models() {
        let payload = r#"{
            "object": "list",
            "data": [
                {
                    "id": "openai/gpt-4.1-mini",
                    "type": "openai/chat-completions",
                    "info": {"name": "GPT-4.1 Mini", "contextLength": 1000000},
                    "capabilities": ["streaming", "tools", "vision"],
                    "modalities": {"input": ["image", "text"], "output": ["text"]}
                },
                {
                    "id": "openai/gpt-4.1-mini",
                    "type": "openai/responses/submit",
                    "info": {"name": "GPT-4.1 Mini"},
                    "capabilities": ["streaming", "tools", "vision"]
                },
                {
                    "id": "openai/gpt-4.1-mini",
                    "type": "anthropic/messages",
                    "info": {"name": "GPT-4.1 Mini"},
                    "capabilities": ["streaming", "tools", "vision"]
                },
                {
                    "id": "deepseek/deepseek-chat",
                    "type": "openai/chat-completions",
                    "info": {"name": "DeepSeek V3", "contextLength": 128000},
                    "capabilities": ["streaming", "tools"],
                    "modalities": {"input": ["text"], "output": ["text"]}
                },
                {
                    "id": "some/legacy-chat",
                    "type": "openai/chat-completions",
                    "info": {"name": "No tools"},
                    "capabilities": ["streaming"]
                },
                {
                    "id": "google/veo-3",
                    "type": "internal/video-generations/submit",
                    "info": {"name": "Veo 3"}
                },
                {
                    "id": "openai/gpt-image-1",
                    "type": "openai/image-generations",
                    "info": {"name": "GPT Image 1"}
                },
                {
                    "id": "openai/text-embedding-3-large",
                    "type": "openai/embeddings",
                    "info": {"name": "Embedding 3 Large"}
                }
            ]
        }"#;

        let models = parse_models_payload(payload).expect("payload parses");
        let ids: Vec<&str> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, vec!["openai/gpt-4.1-mini", "deepseek/deepseek-chat"]);

        let mini = &models[0];
        assert!(mini.recommended);
        assert_eq!(mini.display_name, "GPT-4.1 Mini");
        let caps = mini.capabilities.expect("capabilities");
        assert!(caps.text_generation && caps.tools && caps.vision);
        assert!(!caps.requires_responses_api);
        assert_eq!(caps.context_window, 1_000_000);

        let deepseek = models[1].capabilities.expect("capabilities");
        assert!(!deepseek.vision);
        assert_eq!(deepseek.context_window, 128_000);
    }

    #[test]
    fn empty_catalog_parses_to_no_models() {
        let models = parse_models_payload(r#"{"object":"list","data":[]}"#).expect("parses");
        assert!(models.is_empty());
    }

    /// Discovery hits the public catalog and must never carry the user's key.
    #[tokio::test]
    async fn discovery_does_not_send_authorization_header() {
        use {
            axum::{
                Router,
                http::{HeaderMap, Uri},
                routing::get,
            },
            std::sync::{Arc, Mutex},
        };

        let seen_auth: Arc<Mutex<Option<bool>>> = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&seen_auth);
        let app = Router::new().route(
            "/v1/models",
            get(move |headers: HeaderMap, uri: Uri| {
                let seen = Arc::clone(&seen);
                async move {
                    assert_eq!(uri.query(), Some("include=all"));
                    *seen.lock().unwrap() = Some(headers.contains_key("authorization"));
                    r#"{"data":[{"id":"openai/gpt-4.1-mini","type":"openai/chat-completions","capabilities":["tools"]}]}"#
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let models = fetch_models_from_api(format!("http://{addr}/v1"))
            .await
            .expect("discovery succeeds");
        assert_eq!(models.len(), 1);
        assert_eq!(*seen_auth.lock().unwrap(), Some(false));
    }
}
