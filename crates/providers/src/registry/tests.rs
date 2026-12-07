use {
    super::{ProviderRegistry, registration::openai_builtin_capabilities},
    crate::openai::ResponsesWebSocketPolicy,
    anyhow::Context as _,
    moltis_agents::model::{ChatMessage, ToolCall},
    moltis_config::schema::{ProviderEntry, ProvidersConfig},
    secrecy::Secret,
    serde_json::Value,
    std::{
        collections::HashMap,
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
    },
};

const FIREWORKS_KIMI_ROUTER: &str = "accounts/fireworks/routers/kimi-k2p5-turbo";

#[test]
fn reasoning_provider_id_round_trips_and_replaces_suffix() -> anyhow::Result<()> {
    use {moltis_agents::model::ReasoningEffort, std::sync::Arc};

    let mut registry = ProviderRegistry::empty();
    registry.register(
        crate::ModelInfo {
            id: "o3".into(),
            provider: "openai".into(),
            display_name: "o3".into(),
            created_at: None,
            recommended: false,
            capabilities: crate::ModelCapabilities::infer("o3"),
        },
        Arc::new(crate::openai::OpenAiProvider::new(
            Secret::new("test-key".into()),
            "o3".into(),
            "https://api.openai.com/v1".into(),
        )),
    );
    let base = registry.get("openai::o3").context("base provider")?;
    for &effort in ReasoningEffort::ALL {
        let id = format!("openai::o3@reasoning-{}", effort.as_str());
        let explicit = registry.get(&id).context("explicit reasoning")?;
        let default = Arc::clone(&base)
            .with_reasoning_effort(effort)
            .context("default reasoning")?;
        for provider in [explicit, default] {
            assert_eq!(provider.id(), id);
            let restored = registry.get(provider.id()).context("persisted provider")?;
            assert_eq!(restored.reasoning_effort(), Some(effort));
            assert_eq!(restored.id(), id);
            assert!(
                registry
                    .fallback_providers_for(provider.id(), provider.name())
                    .is_empty()
            );
            let changed = provider
                .with_reasoning_effort(ReasoningEffort::Low)
                .context("change effort")?;
            assert_eq!(changed.id(), "openai::o3@reasoning-low");
            assert_eq!(changed.reasoning_effort(), Some(ReasoningEffort::Low));
        }
    }
    assert_eq!(base.id(), "openai::o3");
    assert_eq!(base.reasoning_effort(), None);
    Ok(())
}

#[test]
fn openai_default_base_url_enables_responses_websocket() {
    let capabilities = openai_builtin_capabilities("https://api.openai.com/v1");
    assert_eq!(
        capabilities.responses_websocket_policy,
        ResponsesWebSocketPolicy::OpenAiPlatform,
    );
    assert!(capabilities.responses_required_for_reasoning_tools);
}

#[test]
fn openai_explicit_default_base_url_enables_responses_routing() {
    for base_url in [
        " https://api.openai.com/v1/ ",
        "https://API.OPENAI.COM/v1",
        "https://api.openai.com:443/v1",
    ] {
        let capabilities = openai_builtin_capabilities(base_url);
        assert_eq!(
            capabilities.responses_websocket_policy,
            ResponsesWebSocketPolicy::OpenAiPlatform,
            "{base_url}",
        );
        assert!(
            capabilities.responses_required_for_reasoning_tools,
            "{base_url}"
        );
    }
}

#[test]
fn openai_custom_base_url_disables_responses_websocket() {
    for base_url in [
        "https://openai-compatible.example/v1",
        "http://api.openai.com/v1",
        "https://api.openai.com/v1?proxy=true",
    ] {
        let capabilities = openai_builtin_capabilities(base_url);
        assert_eq!(
            capabilities.responses_websocket_policy,
            ResponsesWebSocketPolicy::Unsupported,
            "{base_url}",
        );
        assert!(
            !capabilities.responses_required_for_reasoning_tools,
            "{base_url}"
        );
    }
}

fn capture_one_json_request() -> anyhow::Result<(String, mpsc::Receiver<anyhow::Result<Value>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").context("bind test server")?;
    let base_url = format!("http://{}", listener.local_addr().context("local addr")?);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = (|| -> anyhow::Result<Value> {
            let (mut stream, _) = listener.accept().context("accept request")?;
            let mut buffer = Vec::new();
            let mut chunk = [0_u8; 4096];
            let content_length = loop {
                let read = stream.read(&mut chunk).context("read request")?;
                anyhow::ensure!(
                    read > 0,
                    "connection closed before request headers completed"
                );
                buffer.extend_from_slice(&chunk[..read]);
                let headers = String::from_utf8_lossy(&buffer);
                if let Some((head, _)) = headers.split_once("\r\n\r\n") {
                    break head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then_some(value.trim())
                        })
                        .and_then(|value| value.parse::<usize>().ok())
                        .context("content length")?;
                }
            };
            let body_start = buffer
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .context("body")?
                + 4;
            while buffer.len() - body_start < content_length {
                let read = stream.read(&mut chunk).context("read body")?;
                anyhow::ensure!(read > 0, "connection closed before request body completed");
                buffer.extend_from_slice(&chunk[..read]);
            }
            let body = &buffer[body_start..body_start + content_length];
            let value = serde_json::from_slice(body).context("json body")?;
            stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 53\r\n\r\n{\"choices\":[{\"message\":{\"content\":\"ok\"}}],\"usage\":{}}").context("write response")?;
            Ok(value)
        })();
        let _ = tx.send(result);
    });
    Ok((base_url, rx))
}

async fn capture_fireworks_kimi_request(
    model: &str,
    strict_tools: Option<bool>,
) -> anyhow::Result<Value> {
    let (base_url, body_rx) = capture_one_json_request()?;
    let mut config = ProvidersConfig {
        offered: vec!["fireworks".into()],
        ..ProvidersConfig::default()
    };
    config.providers.insert("fireworks".into(), ProviderEntry {
        api_key: Some(Secret::new("test-key".into())),
        base_url: Some(base_url),
        models: vec![model.into()],
        strict_tools,
        ..ProviderEntry::default()
    });

    let mut registry = ProviderRegistry::empty();
    registry.register_openai_compatible_providers(&config, &HashMap::new(), &HashMap::new());
    let provider = registry
        .get(&format!("fireworks::{model}"))
        .context("registered Fireworks Kimi model")?;
    provider
        .complete(
            &[
                ChatMessage::user("weather?"),
                ChatMessage::assistant_with_tools(Some("need weather".into()), vec![ToolCall {
                    id: "call_1".into(),
                    name: "get_weather".into(),
                    arguments: serde_json::json!({"location": "Berlin"}),
                    argument_diagnostic: None,
                    metadata: None,
                }]),
                ChatMessage::tool("call_1", r#"{"temperature":20}"#),
            ],
            &[serde_json::json!({
                "name": "get_weather",
                "description": "Get weather",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "location": { "type": "string" }
                    },
                    "required": ["location"]
                }
            })],
        )
        .await
        .context("completion succeeds")?;

    body_rx
        .recv()
        .context("captured request body")?
        .context("test server captured request body")
}

#[tokio::test]
async fn initial_openai_compat_registration_applies_provider_rewrite_quirks() -> anyhow::Result<()>
{
    let (base_url, body_rx) = capture_one_json_request()?;
    let mut config = ProvidersConfig {
        offered: vec!["minimax".into()],
        ..ProvidersConfig::default()
    };
    config.providers.insert("minimax".into(), ProviderEntry {
        api_key: Some(Secret::new("test-key".into())),
        base_url: Some(base_url),
        models: vec!["MiniMax-M2.7".into()],
        ..ProviderEntry::default()
    });

    let mut registry = ProviderRegistry::empty();
    registry.register_openai_compatible_providers(&config, &HashMap::new(), &HashMap::new());
    let provider = registry
        .get("minimax::MiniMax-M2.7")
        .context("registered minimax model")?;
    provider
        .complete(
            &[
                ChatMessage::system("sys"),
                ChatMessage::user_named("hello", "Alice"),
            ],
            &[],
        )
        .await
        .context("completion succeeds")?;

    let body = body_rx
        .recv()
        .context("captured request body")?
        .context("test server captured request body")?;
    let messages = body["messages"].as_array().context("messages array")?;
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["role"], "user");
    assert!(messages[0].get("name").is_none());
    assert_eq!(
        messages[0]["content"],
        "[System Instructions]\nsys\n[End System Instructions]\n\nhello"
    );
    Ok(())
}

#[tokio::test]
async fn initial_fireworks_kimi_registration_applies_model_scoped_quirks() -> anyhow::Result<()> {
    for model in [FIREWORKS_KIMI_ROUTER, "accounts/fireworks/models/kimi-k3"] {
        let body = capture_fireworks_kimi_request(model, None).await?;

        assert_eq!(body["model"], model);
        assert_eq!(body["tools"][0]["function"]["strict"], false);
        let messages = body["messages"].as_array().context("messages array")?;
        let assistant_tool_message = messages
            .iter()
            .find(|message| message.get("tool_calls").is_some())
            .context("assistant tool-call message")?;
        assert_eq!(assistant_tool_message["reasoning_content"], "need weather");
    }
    Ok(())
}

#[tokio::test]
async fn explicit_strict_tools_overrides_fireworks_kimi_default() -> anyhow::Result<()> {
    for model in [FIREWORKS_KIMI_ROUTER, "accounts/fireworks/models/kimi-k3"] {
        let body = capture_fireworks_kimi_request(model, Some(true)).await?;

        assert_eq!(body["model"], model);
        assert_eq!(body["tools"][0]["function"]["strict"], true);
    }
    Ok(())
}

#[tokio::test]
async fn builtin_openai_honors_wire_api_responses_and_registers_gpt6_reasoning()
-> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").context("bind test server")?;
    let base_url = format!("http://{}/v1", listener.local_addr().context("local addr")?);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = (|| -> anyhow::Result<(String, Value)> {
            let (mut stream, _) = listener.accept().context("accept request")?;
            let mut buffer = Vec::new();
            let mut chunk = [0_u8; 4096];
            let (path, content_length) = loop {
                let read = stream.read(&mut chunk).context("read request")?;
                anyhow::ensure!(read > 0, "connection closed before headers completed");
                buffer.extend_from_slice(&chunk[..read]);
                let headers = String::from_utf8_lossy(&buffer);
                if let Some((head, _)) = headers.split_once("\r\n\r\n") {
                    let request_line = head.lines().next().unwrap_or("");
                    let path = request_line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_string();
                    let len = head
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then_some(value.trim())
                        })
                        .and_then(|value| value.parse::<usize>().ok())
                        .context("content length")?;
                    break (path, len);
                }
            };
            let body_start = buffer
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .context("body")?
                + 4;
            while buffer.len() - body_start < content_length {
                let read = stream.read(&mut chunk).context("read body")?;
                anyhow::ensure!(read > 0, "connection closed before body completed");
                buffer.extend_from_slice(&chunk[..read]);
            }
            let body: Value =
                serde_json::from_slice(&buffer[body_start..body_start + content_length])
                    .context("json body")?;
            let sse = concat!(
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n",
                "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":2}}}\n\n",
                "data: [DONE]\n\n"
            );
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\r\n{}",
                sse.len(),
                sse
            );
            stream
                .write_all(resp.as_bytes())
                .context("write response")?;
            Ok((path, body))
        })();
        let _ = tx.send(result);
    });

    let mut config = ProvidersConfig {
        offered: vec!["openai".into()],
        ..ProvidersConfig::default()
    };
    config.providers.insert("openai".into(), ProviderEntry {
        api_key: Some(Secret::new("test-key".into())),
        base_url: Some(base_url),
        models: vec!["gpt-6-luna".into()],
        fetch_models: false,
        wire_api: moltis_config::WireApi::Responses,
        ..ProviderEntry::default()
    });

    let mut registry = ProviderRegistry::empty();
    registry.register_builtin_providers(&config, &HashMap::new(), &HashMap::new());

    let listed = registry.list_models_with_reasoning_variants();
    assert!(
        listed.iter().any(|m| m.id == "openai::gpt-6-luna"
            && m.capabilities.reasoning
            && m.capabilities.tools),
        "gpt-6-luna must be registered with reasoning + tools capabilities"
    );
    assert!(
        listed
            .iter()
            .any(|m| m.id == "openai::gpt-6-luna@reasoning-high"),
        "gpt-6-luna must expose reasoning variants"
    );

    let provider = registry
        .get("openai::gpt-6-luna@reasoning-high")
        .context("registered gpt-6-luna provider")?;
    let controls = moltis_agents::model::AgentToolControls {
        session_key: Some("session:issue-1298".into()),
        ..Default::default()
    };
    let response = provider
        .complete_with_options(
            &[ChatMessage::system("sys"), ChatMessage::user("hi")],
            &[],
            &controls,
        )
        .await
        .context("responses completion succeeds")?;
    assert_eq!(response.text.as_deref(), Some("ok"));

    let (path, body) = rx
        .recv()
        .context("captured request")?
        .context("test server captured request")?;
    assert_eq!(
        path, "/v1/responses",
        "built-in openai provider must honor wire_api = \"responses\""
    );
    assert_eq!(body["model"], "gpt-6-luna");
    assert_eq!(body["reasoning"]["effort"], "high");
    assert_eq!(
        body["prompt_cache_key"],
        crate::openai_compat::derive_prompt_cache_key("session:issue-1298").unwrap_or_default()
    );
    Ok(())
}

#[test]
fn deepseek_flash_and_v4_1_variants_expose_reasoning_capabilities() {
    let mut config = ProvidersConfig::default();
    config.providers.insert("deepseek".into(), ProviderEntry {
        enabled: true,
        api_key: Some(Secret::new("sk-deepseek-test".into())),
        fetch_models: false,
        models: vec![
            "deepseek-flash".into(),
            "deepseek-flash-preview".into(),
            "DeepSeek-V4.1-Flash".into(),
        ],
        ..Default::default()
    });

    let registry = ProviderRegistry::from_env_with_config_and_overrides(
        &config,
        &HashMap::new(),
        HashMap::new(),
    );
    let listed = registry.list_models_with_reasoning_variants();

    for model in [
        "deepseek::deepseek-flash",
        "deepseek::deepseek-flash-preview",
        "deepseek::DeepSeek-V4.1-Flash",
    ] {
        assert!(
            listed
                .iter()
                .any(|m| m.id == model && m.capabilities.reasoning),
            "{model} must be registered with reasoning capability"
        );
        assert!(
            listed
                .iter()
                .any(|m| m.id == format!("{model}@reasoning-max")),
            "{model} must expose @reasoning-max variant"
        );
    }

    assert!(
        super::registration::CUSTOM_REASONING_CONTENT_MODEL_PREFIXES.contains(&"deepseek-flash"),
        "custom OpenAI-compatible providers must also replay reasoning_content for deepseek-flash"
    );
}
