use {
    super::*,
    moltis_agents::model::{ChatMessage, CompletionResponse, StreamEvent, Usage},
    std::{pin::Pin, sync::Mutex},
    tokio_stream::Stream,
};

use crate::spawn_agent_tasks::SpawnResultTool;

struct ErroringProvider {
    provider_name: String,
    model_id: String,
    error_msg: String,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl ErroringProvider {
    fn with_counter(
        provider_name: impl Into<String>,
        model_id: impl Into<String>,
        error_msg: impl Into<String>,
    ) -> (Arc<dyn LlmProvider>, Arc<std::sync::atomic::AtomicUsize>) {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let provider: Arc<dyn LlmProvider> = Arc::new(Self {
            provider_name: provider_name.into(),
            model_id: model_id.into(),
            error_msg: error_msg.into(),
            calls: Arc::clone(&calls),
        });
        (provider, calls)
    }
}

#[async_trait]
impl LlmProvider for ErroringProvider {
    fn name(&self) -> &str {
        &self.provider_name
    }

    fn id(&self) -> &str {
        &self.model_id
    }

    fn supports_tools(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        _messages: &[ChatMessage],
        _tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        anyhow::bail!("{}", self.error_msg)
    }

    fn stream(
        &self,
        _messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::once(StreamEvent::Error(
            self.error_msg.clone(),
        )))
    }
}

struct NamedSuccessProvider {
    provider_name: String,
    model_id: String,
    response: String,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

impl NamedSuccessProvider {
    fn with_counter(
        provider_name: impl Into<String>,
        model_id: impl Into<String>,
        response: impl Into<String>,
    ) -> (Arc<dyn LlmProvider>, Arc<std::sync::atomic::AtomicUsize>) {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let provider: Arc<dyn LlmProvider> = Arc::new(Self {
            provider_name: provider_name.into(),
            model_id: model_id.into(),
            response: response.into(),
            calls: Arc::clone(&calls),
        });
        (provider, calls)
    }
}

#[async_trait]
impl LlmProvider for NamedSuccessProvider {
    fn name(&self) -> &str {
        &self.provider_name
    }

    fn id(&self) -> &str {
        &self.model_id
    }

    fn supports_tools(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        _messages: &[ChatMessage],
        _tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(CompletionResponse {
            reasoning: None,
            text: Some(self.response.clone()),
            tool_calls: vec![],
            usage: Usage {
                input_tokens: 4,
                output_tokens: 2,
                ..Default::default()
            },
        })
    }

    fn stream(
        &self,
        _messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::empty())
    }
}

fn registry_with_providers(
    entries: &[(&str, &str, Arc<dyn LlmProvider>)],
) -> Arc<tokio::sync::RwLock<ProviderRegistry>> {
    let mut reg = ProviderRegistry::empty();
    for (provider_name, model_id, provider) in entries {
        reg.register(
            moltis_providers::ModelInfo {
                id: (*model_id).to_string(),
                provider: (*provider_name).to_string(),
                display_name: (*model_id).to_string(),
                created_at: None,
                recommended: false,
                capabilities: moltis_providers::ModelCapabilities::default(),
            },
            Arc::clone(provider),
        );
    }
    Arc::new(tokio::sync::RwLock::new(reg))
}

fn agents_config_with_presets(
    default_preset: Option<&str>,
    presets: &[(&str, AgentPreset)],
) -> Arc<tokio::sync::RwLock<AgentsConfig>> {
    let mut cfg = AgentsConfig {
        default_preset: default_preset.map(String::from),
        ..Default::default()
    };
    for (name, preset) in presets {
        cfg.presets.insert((*name).to_string(), preset.clone());
    }
    Arc::new(tokio::sync::RwLock::new(cfg))
}

#[tokio::test]
async fn test_preset_fallback_models_failover_on_rate_limit() {
    let (primary, primary_calls) =
        ErroringProvider::with_counter("openai", "primary-model", "429 rate limit exceeded");
    let (fallback, fallback_calls) =
        NamedSuccessProvider::with_counter("anthropic", "fallback-model", "recovered via fallback");
    let reg = registry_with_providers(&[
        ("openai", "primary-model", Arc::clone(&primary)),
        ("anthropic", "fallback-model", Arc::clone(&fallback)),
    ]);

    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let events_cb = Arc::clone(&events);
    let on_event: OnSpawnEvent = Arc::new(move |event| match event {
        RunnerEvent::SubAgentStart { model, .. } => {
            events_cb.lock().unwrap().push(format!("start:{model}"));
        },
        RunnerEvent::SubAgentEnd { model, .. } => {
            events_cb.lock().unwrap().push(format!("end:{model}"));
        },
        _ => {},
    });

    let spawn_tool = SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new()))
        .with_on_event(on_event)
        .with_agents_config(agents_config_with_presets(None, &[(
            "scout",
            AgentPreset {
                model: Some("primary-model".into()),
                fallback_models: vec!["fallback-model".into()],
                ..Default::default()
            },
        )]));

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "check logs",
            "preset": "scout",
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "recovered via fallback");
    assert_eq!(result["model"], "anthropic::fallback-model");
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(events.lock().unwrap().clone(), vec![
        "start:openai::primary-model".to_string(),
        "end:anthropic::fallback-model".to_string(),
    ]);
}

#[tokio::test]
async fn test_nonblocking_failover_reports_actual_fallback_model() {
    let (primary, primary_calls) =
        ErroringProvider::with_counter("openai", "primary-model", "429 rate limit exceeded");
    let (fallback, fallback_calls) =
        NamedSuccessProvider::with_counter("anthropic", "fallback-model", "async fallback result");
    let reg = registry_with_providers(&[
        ("openai", "primary-model", Arc::clone(&primary)),
        ("anthropic", "fallback-model", Arc::clone(&fallback)),
    ]);

    let store = Arc::new(SpawnTaskStore::default());
    let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let events_cb = Arc::clone(&events);
    let on_event: OnSpawnEvent = Arc::new(move |event| match event {
        RunnerEvent::SubAgentStart { model, .. } => {
            events_cb.lock().unwrap().push(format!("start:{model}"));
        },
        RunnerEvent::SubAgentEnd { model, .. } => {
            events_cb.lock().unwrap().push(format!("end:{model}"));
        },
        _ => {},
    });

    let spawn_tool = SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new()))
        .with_on_event(on_event)
        .with_task_store(Arc::clone(&store))
        .with_agents_config(agents_config_with_presets(None, &[(
            "scout",
            AgentPreset {
                model: Some("primary-model".into()),
                fallback_models: vec!["fallback-model".into()],
                ..Default::default()
            },
        )]));

    let start_result = spawn_tool
        .execute(serde_json::json!({
            "task": "background recon",
            "preset": "scout",
            "nonblocking": true,
        }))
        .await
        .unwrap();
    let task_id = start_result["task_id"].as_str().unwrap();

    let result_tool = SpawnResultTool::new(store);
    let mut final_result = serde_json::Value::Null;
    for _ in 0..40 {
        final_result = result_tool
            .execute(serde_json::json!({ "task_id": task_id }))
            .await
            .unwrap();
        if final_result["status"] == "completed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    assert_eq!(final_result["status"], "completed");
    assert_eq!(final_result["text"], "async fallback result");
    assert_eq!(final_result["model"], "anthropic::fallback-model");
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(events.lock().unwrap().clone(), vec![
        "start:openai::primary-model".to_string(),
        "end:anthropic::fallback-model".to_string(),
    ]);
}

#[tokio::test]
async fn test_preset_fallback_models_walks_chain_skips_unknown_and_deduplicates() {
    let (primary, primary_calls) =
        ErroringProvider::with_counter("provider-a", "model-a", "503 service unavailable");
    let (first_fb, first_fb_calls) = ErroringProvider::with_counter(
        "provider-b",
        "model-b",
        "401 unauthorized: invalid api key",
    );
    let (second_fb, second_fb_calls) =
        NamedSuccessProvider::with_counter("provider-c", "model-c", "third time charm");
    let reg = registry_with_providers(&[
        ("provider-a", "model-a", Arc::clone(&primary)),
        ("provider-b", "model-b", Arc::clone(&first_fb)),
        ("provider-c", "model-c", Arc::clone(&second_fb)),
    ]);

    let spawn_tool =
        SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new())).with_agents_config(
            agents_config_with_presets(None, &[("analyst", AgentPreset {
                model: Some("model-a".into()),
                // Includes primary duplicate, unknown model, duplicate fallback, then valid fallback.
                fallback_models: vec![
                    "model-a".into(),
                    "nonexistent-model".into(),
                    "model-b".into(),
                    "model-b".into(),
                    "model-c".into(),
                ],
                ..Default::default()
            })]),
        );

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "deep analysis",
            "preset": "analyst",
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "third time charm");
    assert_eq!(result["model"], "provider-c::model-c");
    // Deduplication ensures primary and first fallback are each tried only once.
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(first_fb_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(second_fb_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_preset_fallback_models_does_not_failover_on_invalid_request() {
    let (primary, primary_calls) = ErroringProvider::with_counter(
        "openai",
        "primary-model",
        "400 bad request: invalid_request",
    );
    let (fallback, fallback_calls) =
        NamedSuccessProvider::with_counter("anthropic", "fallback-model", "should not run");
    let reg = registry_with_providers(&[
        ("openai", "primary-model", Arc::clone(&primary)),
        ("anthropic", "fallback-model", Arc::clone(&fallback)),
    ]);

    let spawn_tool =
        SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new())).with_agents_config(
            agents_config_with_presets(None, &[("scout", AgentPreset {
                model: Some("primary-model".into()),
                fallback_models: vec!["fallback-model".into()],
                ..Default::default()
            })]),
        );

    let err = spawn_tool
        .execute(serde_json::json!({
            "task": "bad payload",
            "preset": "scout",
        }))
        .await
        .unwrap_err();

    assert!(err.to_string().contains("bad request"));
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_preset_fallback_models_override_global_failover_chain() {
    let (primary, _) =
        ErroringProvider::with_counter("openai", "primary-model", "429 rate limit exceeded");
    let (preset_fb, preset_fb_calls) =
        NamedSuccessProvider::with_counter("copilot", "preset-fallback", "from preset fallback");
    let (global_fb, global_fb_calls) =
        NamedSuccessProvider::with_counter("openrouter", "global-fallback", "from global fallback");
    let reg = registry_with_providers(&[
        ("openai", "primary-model", Arc::clone(&primary)),
        ("copilot", "preset-fallback", Arc::clone(&preset_fb)),
        ("openrouter", "global-fallback", Arc::clone(&global_fb)),
    ]);

    let spawn_tool = SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new()))
        .with_failover(FailoverConfig {
            enabled: true,
            exact_model: true, // even with exact_model=true, explicit preset fallback_models runs
            fallback_models: vec!["global-fallback".into()],
        })
        .with_agents_config(agents_config_with_presets(None, &[(
            "scout",
            AgentPreset {
                model: Some("primary-model".into()),
                fallback_models: vec!["preset-fallback".into()],
                ..Default::default()
            },
        )]));

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "recon",
            "preset": "scout",
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "from preset fallback");
    assert_eq!(result["model"], "copilot::preset-fallback");
    assert_eq!(preset_fb_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(global_fb_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_preset_missing_primary_promotes_registered_fallback() {
    let (default_p, default_calls) =
        NamedSuccessProvider::with_counter("default", "default-model", "from default");
    let (fallback, fallback_calls) =
        NamedSuccessProvider::with_counter("backup", "backup-model", "from backup");
    let reg = registry_with_providers(&[("backup", "backup-model", Arc::clone(&fallback))]);

    let spawn_tool =
        SpawnAgentTool::new(reg, default_p, Arc::new(ToolRegistry::new())).with_agents_config(
            agents_config_with_presets(None, &[("analyst", AgentPreset {
                model: Some("offline-ollama-model".into()),
                fallback_models: vec!["backup-model".into()],
                ..Default::default()
            })]),
        );

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "analyze",
            "preset": "analyst",
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "from backup");
    assert_eq!(result["model"], "backup::backup-model");
    assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(default_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_global_failover_applies_to_default_sub_agent_provider() {
    let (primary, primary_calls) =
        ErroringProvider::with_counter("openai", "default-model", "429 rate limit exceeded");
    let (backup, backup_calls) =
        NamedSuccessProvider::with_counter("anthropic", "backup-model", "from global failover");
    let reg = registry_with_providers(&[
        ("openai", "default-model", Arc::clone(&primary)),
        ("anthropic", "backup-model", Arc::clone(&backup)),
    ]);

    let spawn_tool = SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new()))
        .with_failover(FailoverConfig {
            enabled: true,
            exact_model: false,
            fallback_models: Vec::new(), // auto-discover registered fallbacks
        });

    let result = spawn_tool
        .execute(serde_json::json!({ "task": "do task" }))
        .await
        .unwrap();

    assert_eq!(result["text"], "from global failover");
    assert_eq!(result["model"], "anthropic::backup-model");
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(backup_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_global_failover_respects_disabled_and_exact_model() {
    let (primary, primary_calls) = ErroringProvider::with_counter(
        "openai",
        "pinned-model",
        "401 unauthorized: invalid api key",
    );
    let (backup, backup_calls) =
        NamedSuccessProvider::with_counter("anthropic", "backup-model", "should not run");
    let reg = registry_with_providers(&[
        ("openai", "pinned-model", Arc::clone(&primary)),
        ("anthropic", "backup-model", Arc::clone(&backup)),
    ]);

    // Case 1: failover disabled.
    let disabled_tool = SpawnAgentTool::new(
        Arc::clone(&reg),
        Arc::clone(&primary),
        Arc::new(ToolRegistry::new()),
    )
    .with_failover(FailoverConfig {
        enabled: false,
        exact_model: false,
        fallback_models: vec!["backup-model".into()],
    });
    let err = disabled_tool
        .execute(serde_json::json!({ "task": "no failover" }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("401 unauthorized"));
    assert_eq!(backup_calls.load(std::sync::atomic::Ordering::SeqCst), 0);

    // Case 2: exact_model = true suppresses global failover when a model is pinned.
    let exact_tool = SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new()))
        .with_failover(FailoverConfig {
            enabled: true,
            exact_model: true,
            fallback_models: vec!["backup-model".into()],
        });
    let err = exact_tool
        .execute(serde_json::json!({
            "task": "exact model",
            "model": "pinned-model",
        }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("401 unauthorized"));
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(backup_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_delegate_only_child_spawn_inherits_failover_config() {
    let (primary, primary_calls) =
        ErroringProvider::with_counter("openai", "default-model", "429 rate limit exceeded");
    let (backup, backup_calls) = NamedSuccessProvider::with_counter(
        "anthropic",
        "backup-model",
        "nested failover succeeded",
    );
    let reg = registry_with_providers(&[
        ("openai", "default-model", Arc::clone(&primary)),
        ("anthropic", "backup-model", Arc::clone(&backup)),
    ]);

    let spawn_tool = SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new()))
        .with_failover(FailoverConfig {
            enabled: true,
            exact_model: false,
            fallback_models: vec!["backup-model".into()],
        });

    let child_tools = spawn_tool.build_sub_tools(&[], &[], true);
    let nested_spawn = child_tools.get("spawn_agent").expect("nested spawn_agent");
    let result = nested_spawn
        .execute(serde_json::json!({ "task": "nested task" }))
        .await
        .unwrap();

    assert_eq!(result["text"], "nested failover succeeded");
    assert_eq!(result["model"], "anthropic::backup-model");
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(backup_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_equivalent_qualified_and_unqualified_model_names_keep_preset_fallbacks() {
    let (primary, primary_calls) =
        ErroringProvider::with_counter("openai", "gpt-5.2", "429 rate limit exceeded");
    let (fallback, fallback_calls) =
        NamedSuccessProvider::with_counter("anthropic", "fallback-model", "kept preset backup");
    let (other, other_calls) =
        ErroringProvider::with_counter("other", "other-model", "401 unauthorized: invalid api key");
    let reg = registry_with_providers(&[
        ("openai", "gpt-5.2", Arc::clone(&primary)),
        ("anthropic", "fallback-model", Arc::clone(&fallback)),
        ("other", "other-model", Arc::clone(&other)),
    ]);

    let spawn_tool = SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new()))
        .with_failover(FailoverConfig {
            enabled: false,
            exact_model: true,
            fallback_models: Vec::new(),
        })
        .with_agents_config(agents_config_with_presets(None, &[
            ("scout-raw", AgentPreset {
                model: Some("gpt-5.2".into()),
                fallback_models: vec!["fallback-model".into()],
                ..Default::default()
            }),
            ("scout-qualified", AgentPreset {
                model: Some("openai::gpt-5.2".into()),
                fallback_models: vec!["fallback-model".into()],
                ..Default::default()
            }),
        ]));

    // Preset uses raw ID, caller passes qualified ID for the same model -> keeps preset backup.
    let res1 = spawn_tool
        .execute(serde_json::json!({
            "task": "qualified caller",
            "preset": "scout-raw",
            "model": "openai::gpt-5.2",
        }))
        .await
        .unwrap();
    assert_eq!(res1["text"], "kept preset backup");
    assert_eq!(res1["model"], "anthropic::fallback-model");

    // Preset uses qualified ID, caller passes raw ID for the same model -> keeps preset backup.
    let res2 = spawn_tool
        .execute(serde_json::json!({
            "task": "raw caller",
            "preset": "scout-qualified",
            "model": "gpt-5.2",
        }))
        .await
        .unwrap();
    assert_eq!(res2["text"], "kept preset backup");
    assert_eq!(res2["model"], "anthropic::fallback-model");
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 2);

    // Caller overrides to a genuinely different model -> skips preset backups (global failover disabled).
    let err = spawn_tool
        .execute(serde_json::json!({
            "task": "different model override",
            "preset": "scout-raw",
            "model": "other-model",
        }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("401 unauthorized"));
    assert_eq!(other_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn test_preset_pinned_model_without_fallbacks_does_not_failover_to_global() {
    let (local_ollama, ollama_calls) =
        ErroringProvider::with_counter("ollama", "llama", "401 unauthorized: local error");
    let (cloud_openai, openai_calls) =
        NamedSuccessProvider::with_counter("openai", "gpt-5.2", "leaked to cloud");
    let reg = registry_with_providers(&[
        ("ollama", "llama", Arc::clone(&local_ollama)),
        ("openai", "gpt-5.2", Arc::clone(&cloud_openai)),
    ]);

    // Global failover is enabled with exact_model = false (the default),
    // and OpenAI is registered as a fallback candidate in the registry.
    let spawn_tool = SpawnAgentTool::new(reg, cloud_openai, Arc::new(ToolRegistry::new()))
        .with_failover(FailoverConfig {
            enabled: true,
            exact_model: false,
            fallback_models: Vec::new(),
        })
        .with_agents_config(agents_config_with_presets(None, &[(
            "local-only",
            AgentPreset {
                model: Some("ollama::llama".into()),
                fallback_models: Vec::new(),
                ..Default::default()
            },
        )]));

    // Omitting `model` keeps the preset pin exact: must NOT silently fail over to OpenAI.
    let err = spawn_tool
        .execute(serde_json::json!({
            "task": "sensitive local task",
            "preset": "local-only",
        }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("local error"));
    assert_eq!(ollama_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(openai_calls.load(std::sync::atomic::Ordering::SeqCst), 0);

    // Passing an equivalent bare ID for the same preset-pinned model also stays pinned.
    let err2 = spawn_tool
        .execute(serde_json::json!({
            "task": "sensitive local task 2",
            "preset": "local-only",
            "model": "llama",
        }))
        .await
        .unwrap_err();
    assert!(err2.to_string().contains("local error"));
    assert_eq!(ollama_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(openai_calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}
