use {
    super::*,
    moltis_agents::model::{ChatMessage, CompletionResponse, StreamEvent, Usage},
    moltis_config::schema::{AgentIdentity, PresetToolPolicy},
    std::{pin::Pin, sync::Mutex},
    tokio::sync::Notify,
    tokio_stream::Stream,
};

use crate::spawn_agent_tasks::{SpawnCancelTool, SpawnResultTool, SpawnStatusTool};

/// Mock provider that returns a fixed response.
struct MockProvider {
    response: String,
    model_id: String,
    seen_tool_names: Arc<Mutex<Vec<String>>>,
}

struct NotifyProvider {
    response: String,
    notify: Arc<Notify>,
}

#[async_trait]
impl LlmProvider for NotifyProvider {
    fn name(&self) -> &str {
        "notify"
    }

    fn id(&self) -> &str {
        "notify-model"
    }

    async fn complete(
        &self,
        _messages: &[ChatMessage],
        _tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        self.notify.notified().await;
        Ok(CompletionResponse {
            reasoning: None,
            text: Some(self.response.clone()),
            tool_calls: vec![],
            usage: Usage::default(),
        })
    }

    fn stream(
        &self,
        _messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::empty())
    }
}

struct FailingProvider;

#[async_trait]
impl LlmProvider for FailingProvider {
    fn name(&self) -> &str {
        "failing"
    }

    fn id(&self) -> &str {
        "failing-model"
    }

    async fn complete(
        &self,
        _messages: &[ChatMessage],
        _tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        Err(anyhow::anyhow!("provider failed"))
    }

    fn stream(
        &self,
        _messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::empty())
    }
}

impl MockProvider {
    fn with_capture(
        response: impl Into<String>,
        model_id: impl Into<String>,
    ) -> (Arc<dyn LlmProvider>, Arc<Mutex<Vec<String>>>) {
        let seen_tool_names = Arc::new(Mutex::new(Vec::new()));
        let provider: Arc<dyn LlmProvider> = Arc::new(Self {
            response: response.into(),
            model_id: model_id.into(),
            seen_tool_names: Arc::clone(&seen_tool_names),
        });
        (provider, seen_tool_names)
    }
}

#[async_trait]
impl LlmProvider for MockProvider {
    fn name(&self) -> &str {
        "mock"
    }

    fn id(&self) -> &str {
        &self.model_id
    }

    async fn complete(
        &self,
        _messages: &[ChatMessage],
        tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        let tool_names = tools
            .iter()
            .filter_map(|tool| {
                tool.get("name")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .collect();
        *self.seen_tool_names.lock().unwrap() = tool_names;
        Ok(CompletionResponse {
            reasoning: None,
            text: Some(self.response.clone()),
            tool_calls: vec![],
            usage: Usage {
                input_tokens: 10,
                output_tokens: 5,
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

    fn supports_tools(&self) -> bool {
        true
    }
}

fn make_empty_provider_registry() -> Arc<tokio::sync::RwLock<ProviderRegistry>> {
    let env_overrides = std::collections::HashMap::new();
    Arc::new(tokio::sync::RwLock::new(
        ProviderRegistry::from_config_with_static_catalogs(
            &Default::default(),
            &env_overrides,
            std::collections::HashMap::new(),
        ),
    ))
}

struct DummyNamedTool {
    name: String,
}

#[async_trait]
impl AgentTool for DummyNamedTool {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        "dummy"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({})
    }

    async fn execute(&self, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        Ok(params)
    }
}

fn registry_with_tools(names: &[&str]) -> Arc<ToolRegistry> {
    let mut registry = ToolRegistry::new();
    for name in names {
        registry.register(Box::new(DummyNamedTool {
            name: (*name).to_string(),
        }));
    }
    Arc::new(registry)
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
async fn test_sub_agent_runs_and_returns_result() {
    let (provider, _) = MockProvider::with_capture("Sub-agent result", "mock-model");
    let tool_registry = Arc::new(ToolRegistry::new());
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        Arc::clone(&provider),
        tool_registry,
    );

    let params = serde_json::json!({ "task": "do something" });
    let result = spawn_tool.execute(params).await.unwrap();

    assert_eq!(result["text"], "Sub-agent result");
    assert_eq!(result["iterations"], 1);
    assert_eq!(result["tool_calls_made"], 0);
    assert_eq!(result["model"], "mock-model");
}

#[tokio::test]
async fn test_depth_limit_rejects() {
    let (provider, _) = MockProvider::with_capture("nope", "mock");
    let tool_registry = Arc::new(ToolRegistry::new());
    let spawn_tool = SpawnAgentTool::new(make_empty_provider_registry(), provider, tool_registry);

    let params = serde_json::json!({
        "task": "do something",
        "_spawn_depth": MAX_SPAWN_DEPTH,
    });
    let result = spawn_tool.execute(params).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("nesting depth"));
}

#[tokio::test]
async fn test_nonblocking_returns_task_handle_before_completion() {
    let notify = Arc::new(Notify::new());
    let provider: Arc<dyn LlmProvider> = Arc::new(NotifyProvider {
        response: "background result".to_string(),
        notify: Arc::clone(&notify),
    });
    let store = Arc::new(SpawnTaskStore::default());
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_task_store(Arc::clone(&store));

    let result = tokio::time::timeout(
        std::time::Duration::from_millis(100),
        spawn_tool.execute(serde_json::json!({
            "task": "do something later",
            "nonblocking": true,
            "_session_key": "session-a",
        })),
    )
    .await
    .expect("nonblocking spawn should return before provider completes")
    .unwrap();

    let task_id = result["task_id"].as_str().unwrap();
    assert_eq!(result["status"], "running");

    let status_tool = SpawnStatusTool::new(Arc::clone(&store));
    let status = status_tool
        .execute(serde_json::json!({
            "task_id": task_id,
            "_session_key": "session-a",
        }))
        .await
        .unwrap();
    assert_eq!(status["status"], "running");

    notify.notify_one();
    let result_tool = SpawnResultTool::new(store);
    let mut final_result = serde_json::Value::Null;
    for _ in 0..20 {
        final_result = result_tool
            .execute(serde_json::json!({
                "task_id": task_id,
                "_session_key": "session-a",
            }))
            .await
            .unwrap();
        if final_result["status"] == "completed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(final_result["status"], "completed");
    assert_eq!(final_result["text"], "background result");
    assert_eq!(final_result["iterations"], 1);
}

#[tokio::test]
async fn test_nonblocking_result_enforces_session_key() {
    let (provider, _) = MockProvider::with_capture("done", "mock");
    let store = Arc::new(SpawnTaskStore::default());
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_task_store(Arc::clone(&store));

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "private task",
            "nonblocking": true,
            "_session_key": "session-a",
        }))
        .await
        .unwrap();
    let task_id = result["task_id"].as_str().unwrap();
    let status_tool = SpawnStatusTool::new(store);
    let denied = status_tool
        .execute(serde_json::json!({
            "task_id": task_id,
            "_session_key": "session-b",
        }))
        .await;

    assert!(denied.is_err());
    assert!(denied.unwrap_err().to_string().contains("access denied"));
}

#[tokio::test]
async fn test_nonblocking_failure_is_persisted() {
    let provider: Arc<dyn LlmProvider> = Arc::new(FailingProvider);
    let store = Arc::new(SpawnTaskStore::default());
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_task_store(Arc::clone(&store));

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "fail in background",
            "nonblocking": true,
        }))
        .await
        .unwrap();
    let task_id = result["task_id"].as_str().unwrap();
    let result_tool = SpawnResultTool::new(store);

    let mut final_result = serde_json::Value::Null;
    for _ in 0..20 {
        final_result = result_tool
            .execute(serde_json::json!({ "task_id": task_id }))
            .await
            .unwrap();
        if final_result["status"] == "failed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    assert_eq!(final_result["status"], "failed");
    assert!(
        final_result["error"]
            .as_str()
            .unwrap()
            .contains("provider failed")
    );
}

#[test]
fn test_nonblocking_and_companion_tool_schemas() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");
    let store = Arc::new(SpawnTaskStore::default());
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_task_store(Arc::clone(&store));

    assert!(
        spawn_tool.parameters_schema()["properties"]
            .get("nonblocking")
            .is_some()
    );
    assert_eq!(
        SpawnStatusTool::new(Arc::clone(&store)).parameters_schema()["required"][0],
        "task_id"
    );
    assert_eq!(
        SpawnResultTool::new(store).parameters_schema()["required"][0],
        "task_id"
    );
    assert_eq!(
        SpawnCancelTool::new(Arc::new(SpawnTaskStore::default())).parameters_schema()["required"]
            [0],
        "task_id"
    );
}

#[tokio::test]
async fn test_spawn_agent_excluded_from_sub_registry() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");

    // Create a registry with spawn_agent in it.
    let mut registry = ToolRegistry::new();

    struct DummyTool;
    #[async_trait]
    impl AgentTool for DummyTool {
        fn name(&self) -> &str {
            "spawn_agent"
        }

        fn description(&self) -> &str {
            "dummy"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({})
        }

        async fn execute(&self, _: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::json!("dummy"))
        }
    }

    struct EchoTool;
    #[async_trait]
    impl AgentTool for EchoTool {
        fn name(&self) -> &str {
            "echo"
        }

        fn description(&self) -> &str {
            "echo"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({})
        }

        async fn execute(&self, p: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(p)
        }
    }

    registry.register(Box::new(DummyTool));
    registry.register(Box::new(EchoTool));

    let filtered = registry.clone_without(&["spawn_agent"]);
    assert!(filtered.get("spawn_agent").is_none());
    assert!(filtered.get("echo").is_some());

    // Also verify schemas don't include spawn_agent.
    let schemas = filtered.list_schemas();
    assert_eq!(schemas.len(), 1);
    assert_eq!(schemas[0]["name"], "echo");

    // Ensure original is unaffected.
    assert!(registry.get("spawn_agent").is_some());

    // The SpawnAgentTool itself should work with the filtered registry.
    let spawn_tool =
        SpawnAgentTool::new(make_empty_provider_registry(), provider, Arc::new(registry));
    let result = spawn_tool
        .execute(serde_json::json!({ "task": "test" }))
        .await
        .unwrap();
    assert_eq!(result["text"], "ok");
}

#[tokio::test]
async fn test_context_passed_to_sub_agent() {
    let (provider, _) = MockProvider::with_capture("done with context", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    );

    let params = serde_json::json!({
        "task": "analyze code",
        "context": "The code is in src/main.rs",
    });
    let result = spawn_tool.execute(params).await.unwrap();
    assert_eq!(result["text"], "done with context");
}

#[tokio::test]
async fn test_null_optional_array_params_are_treated_as_absent() {
    let (provider, seen_tool_names) = MockProvider::with_capture("done", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&["spawn_agent", "exec", "web_fetch", "task_list"]),
    );

    let params = serde_json::json!({
        "task": "analyze code",
        "allow_tools": null,
        "deny_tools": null,
        "context": null,
        "model": null,
        "preset": null,
        "delegate_only": null,
    });
    let result = spawn_tool.execute(params).await.unwrap();
    assert_eq!(result["text"], "done");
    let mut seen = seen_tool_names.lock().unwrap().clone();
    seen.sort();
    assert_eq!(seen, vec![
        "exec".to_string(),
        "task_list".to_string(),
        "web_fetch".to_string(),
    ]);
}

#[tokio::test]
async fn test_missing_task_parameter() {
    let (provider, _) = MockProvider::with_capture("nope", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    );

    let result = spawn_tool.execute(serde_json::json!({})).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("task"));
}

#[tokio::test]
async fn test_build_sub_tools_applies_allow_and_deny() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&["spawn_agent", "exec", "web_fetch", "task_list"]),
    );

    let filtered = spawn_tool.build_sub_tools(
        &[
            "exec".to_string(),
            "task_list".to_string(),
            "spawn_agent".to_string(),
        ],
        &["task_list".to_string()],
        false,
    );
    assert!(filtered.get("exec").is_some());
    assert!(filtered.get("task_list").is_none());
    assert!(filtered.get("spawn_agent").is_none());
    assert!(filtered.get("web_fetch").is_none());
}

#[tokio::test]
async fn test_build_sub_tools_delegate_only_uses_delegate_set() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&[
            "spawn_agent",
            "spawn_status",
            "spawn_result",
            "spawn_list",
            "cancel_spawn",
            "sessions_list",
            "sessions_history",
            "sessions_send",
            "task_list",
            "exec",
        ]),
    );

    let filtered = spawn_tool.build_sub_tools(&[], &[], true);
    assert!(filtered.get("spawn_agent").is_some());
    assert!(filtered.get("spawn_status").is_some());
    assert!(filtered.get("spawn_result").is_some());
    assert!(filtered.get("spawn_list").is_some());
    assert!(filtered.get("cancel_spawn").is_some());
    assert!(filtered.get("sessions_list").is_some());
    assert!(filtered.get("sessions_history").is_some());
    assert!(filtered.get("sessions_send").is_some());
    assert!(filtered.get("task_list").is_some());
    assert!(filtered.get("exec").is_none());
}

#[tokio::test]
async fn test_delegate_only_injects_spawn_agent_with_shared_task_store() {
    let (provider, _) = MockProvider::with_capture("nested result", "mock");
    let store = Arc::new(SpawnTaskStore::default());
    let registry = registry_with_tools(&["spawn_status", "spawn_result", "spawn_list"]);
    let spawn_tool = SpawnAgentTool::new(make_empty_provider_registry(), provider, registry)
        .with_task_store(Arc::clone(&store));

    let filtered = spawn_tool.build_sub_tools(&[], &[], true);
    let nested_spawn = filtered.get("spawn_agent").expect("injected spawn_agent");
    let result = nested_spawn
        .execute(serde_json::json!({
            "task": "nested background task",
            "nonblocking": true,
            "_session_key": "session-a",
        }))
        .await
        .unwrap();
    let task_id = result["task_id"].as_str().unwrap();

    let result_tool = SpawnResultTool::new(store);
    let mut final_result = serde_json::Value::Null;
    for _ in 0..20 {
        final_result = result_tool
            .execute(serde_json::json!({
                "task_id": task_id,
                "_session_key": "session-a",
            }))
            .await
            .unwrap();
        if final_result["status"] == "completed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }

    assert_eq!(final_result["status"], "completed");
    assert_eq!(final_result["text"], "nested result");
}

#[tokio::test]
async fn test_resolve_preset_uses_explicit_name() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_agents_config(agents_config_with_presets(Some("default"), &[(
        "research",
        AgentPreset {
            delegate_only: true,
            ..Default::default()
        },
    )]));

    let (name, preset) = spawn_tool
        .resolve_preset(&serde_json::json!({ "preset": "research" }))
        .await
        .expect("resolve preset");
    assert_eq!(name.as_deref(), Some("research"));
    assert_eq!(preset.as_ref().map(|p| p.delegate_only), Some(true));
}

#[tokio::test]
async fn test_resolve_preset_uses_default_when_missing() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_agents_config(agents_config_with_presets(Some("default"), &[(
        "default",
        AgentPreset {
            tools: PresetToolPolicy {
                allow: vec!["task_list".to_string()],
                ..Default::default()
            },
            ..Default::default()
        },
    )]));

    let (name, preset) = spawn_tool
        .resolve_preset(&serde_json::json!({}))
        .await
        .expect("resolve default preset");
    assert_eq!(name.as_deref(), Some("default"));
    assert_eq!(
        preset
            .as_ref()
            .map(|p| p.tools.allow.clone())
            .unwrap_or_default(),
        vec!["task_list".to_string()]
    );
}

#[tokio::test]
async fn test_resolve_preset_errors_when_name_missing() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_agents_config(agents_config_with_presets(None, &[]));

    let result = spawn_tool
        .resolve_preset(&serde_json::json!({ "preset": "missing" }))
        .await;
    assert!(result.is_err());
    assert!(
        result
            .err()
            .map(|e| e.to_string().contains("not found"))
            .unwrap_or(false)
    );
}

#[test]
fn test_identity_injected_into_system_prompt() {
    let preset = AgentPreset {
        identity: AgentIdentity {
            name: Some("scout".into()),
            emoji: Some("🔍".into()),
            theme: Some("thorough".into()),
        },
        system_prompt_suffix: Some("Focus on accuracy.".into()),
        ..Default::default()
    };

    let prompt = build_sub_agent_prompt("find bugs", "in main.rs", Some(&preset), Some("scout"));

    assert!(prompt.contains("You are scout (🔍)"));
    assert!(prompt.contains("Your style is thorough"));
    assert!(prompt.contains("Task: find bugs"));
    assert!(prompt.contains("Context: in main.rs"));
    assert!(prompt.contains("Focus on accuracy."));
}

#[test]
fn test_no_identity_uses_default_prompt() {
    let prompt = build_sub_agent_prompt("do work", "", None, None);

    assert!(prompt.contains("You are a sub-agent"));
    assert!(prompt.contains("Task: do work"));
    assert!(prompt.contains("Managed Files: use $MOLTIS_FILES_DIR"));
    assert!(prompt.contains(crate::sandbox::SANDBOX_FILES_DIR));
    assert!(prompt.contains(&moltis_config::managed_files_dir().display().to_string()));
    assert!(!prompt.contains("Context:"));
}

#[test]
fn test_memory_injected_into_system_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let memory_dir = dir.path().join("agent-memory").join("researcher");
    std::fs::create_dir_all(&memory_dir).unwrap();
    std::fs::write(
        memory_dir.join("MEMORY.md"),
        "- Always check edge cases\n- Prefer iterators",
    )
    .unwrap();

    // Load memory directly to verify the function works.
    let content = load_memory_from_dir(&memory_dir, 200);
    assert!(content.is_some());
    let content = content.unwrap();
    assert!(content.contains("Always check edge cases"));
    assert!(content.contains("Prefer iterators"));
}

#[test]
fn test_load_memory_truncates() {
    let dir = tempfile::tempdir().unwrap();
    let memory_dir = dir.path();
    let lines: Vec<String> = (0..10).map(|i| format!("Line {i}")).collect();
    std::fs::write(memory_dir.join("MEMORY.md"), lines.join("\n")).unwrap();

    let content = load_memory_from_dir(memory_dir, 3).unwrap();
    assert!(content.contains("Line 0"));
    assert!(content.contains("Line 2"));
    assert!(!content.contains("Line 3"));
}

#[test]
fn test_load_memory_empty_returns_none() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("MEMORY.md"), "   \n  \n").unwrap();

    let content = load_memory_from_dir(dir.path(), 200);
    assert!(content.is_none());
}

#[test]
fn test_load_memory_missing_file_returns_none() {
    let dir = tempfile::tempdir().unwrap();
    let content = load_memory_from_dir(dir.path(), 200);
    assert!(content.is_none());
}

#[tokio::test]
async fn test_timeout_cancels_long_running_agent() {
    // Mock provider with a slow response.
    struct SlowProvider;

    #[async_trait]
    impl LlmProvider for SlowProvider {
        fn name(&self) -> &str {
            "slow"
        }

        fn id(&self) -> &str {
            "slow-model"
        }

        async fn complete(
            &self,
            _messages: &[ChatMessage],
            _tools: &[serde_json::Value],
        ) -> anyhow::Result<CompletionResponse> {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            Ok(CompletionResponse {
                reasoning: None,
                text: Some("too late".into()),
                tool_calls: vec![],
                usage: Usage::default(),
            })
        }

        fn stream(
            &self,
            _messages: Vec<ChatMessage>,
        ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
            Box::pin(tokio_stream::empty())
        }
    }

    let provider: Arc<dyn LlmProvider> = Arc::new(SlowProvider);
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        Arc::new(ToolRegistry::new()),
    )
    .with_agents_config(agents_config_with_presets(None, &[("slow", AgentPreset {
        timeout_secs: Some(1),
        ..Default::default()
    })]));

    let params = serde_json::json!({
        "task": "do something slowly",
        "preset": "slow",
    });
    let result = spawn_tool.execute(params).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("timed out"));
}

// ── Issue #1277: active_tools: [] handling ──────────────────────────────

#[tokio::test]
async fn test_empty_active_tools_preserves_default_tools() {
    let (provider, seen_tool_names) = MockProvider::with_capture("done", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&["spawn_agent", "exec", "web_fetch", "task_list"]),
    );

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "inspect page",
            "active_tools": [],
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "done");
    let mut seen = seen_tool_names.lock().unwrap().clone();
    seen.sort();
    assert_eq!(seen, vec![
        "exec".to_string(),
        "task_list".to_string(),
        "web_fetch".to_string(),
    ]);
}

#[tokio::test]
async fn test_empty_active_tools_preserves_preset_allow_and_handles_full_optional_payload() {
    // Reproduces the DeepSeek-V4-Flash / vLLM tool-call payload from #1277 where
    // the model populates every optional schema property with empty arrays / nulls.
    let (provider, seen_tool_names) = MockProvider::with_capture("snapshotted", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&["spawn_agent", "browser", "exec", "web_fetch", "task_list"]),
    )
    .with_agents_config(agents_config_with_presets(None, &[("qa", AgentPreset {
        tools: PresetToolPolicy {
            allow: vec!["browser".into(), "exec".into(), "task_list".into()],
            deny: vec!["task_list".into()],
        },
        ..Default::default()
    })]));

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "navigate to https://example.com and snapshot",
            "preset": "qa",
            "context": "smoke test",
            "active_tools": [],
            "allow_tools": [],
            "deny_tools": [],
            "model": null,
            "nonblocking": false,
            "tool_choice": { "type": "auto", "name": null },
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "snapshotted");
    let mut seen = seen_tool_names.lock().unwrap().clone();
    seen.sort();
    assert_eq!(seen, vec!["browser".to_string(), "exec".to_string()]);
}

#[tokio::test]
async fn test_empty_or_null_active_tools_preserves_preset_tool_controls() {
    let (provider, seen_tool_names) = MockProvider::with_capture("routed", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&["browser", "exec", "web_fetch"]),
    )
    .with_agents_config(agents_config_with_presets(None, &[(
        "router",
        AgentPreset {
            tool_controls: moltis_config::schema::AgentToolControls {
                active_tools: Some(vec!["web_fetch".into()]),
                tool_choice: Some(moltis_config::schema::ToolChoice::Auto),
                session_key: None,
            },
            ..Default::default()
        },
    )]));

    // Empty array keeps preset's active_tools.
    spawn_tool
        .execute(serde_json::json!({
            "task": "fetch",
            "preset": "router",
            "active_tools": [],
            "tool_choice": null,
        }))
        .await
        .unwrap();
    assert_eq!(seen_tool_names.lock().unwrap().clone(), vec![
        "web_fetch".to_string()
    ]);

    // Null active_tools also keeps preset's active_tools.
    spawn_tool
        .execute(serde_json::json!({
            "task": "fetch again",
            "preset": "router",
            "active_tools": null,
        }))
        .await
        .unwrap();
    assert_eq!(seen_tool_names.lock().unwrap().clone(), vec![
        "web_fetch".to_string()
    ]);

    // Explicit non-empty active_tools overrides preset's active_tools.
    spawn_tool
        .execute(serde_json::json!({
            "task": "run exec",
            "preset": "router",
            "active_tools": ["exec"],
        }))
        .await
        .unwrap();
    assert_eq!(seen_tool_names.lock().unwrap().clone(), vec![
        "exec".to_string()
    ]);
}

#[tokio::test]
async fn test_tool_choice_none_still_disables_all_tools() {
    let (provider, seen_tool_names) = MockProvider::with_capture("text-only", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&["exec", "web_fetch"]),
    );

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "summarize without tools",
            "tool_choice": { "type": "none" },
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "text-only");
    assert!(seen_tool_names.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_invalid_active_tools_still_errors() {
    let (provider, _) = MockProvider::with_capture("ok", "mock");
    let spawn_tool = SpawnAgentTool::new(
        make_empty_provider_registry(),
        provider,
        registry_with_tools(&["exec"]),
    );

    let err = spawn_tool
        .execute(serde_json::json!({
            "task": "bad type",
            "active_tools": "exec",
        }))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("must be an array"));
}

// ── Issue #949: sub-agent provider failover ─────────────────────────────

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

    let spawn_tool =
        SpawnAgentTool::new(reg, primary, Arc::new(ToolRegistry::new())).with_agents_config(
            agents_config_with_presets(None, &[("scout", AgentPreset {
                model: Some("primary-model".into()),
                fallback_models: vec!["fallback-model".into()],
                ..Default::default()
            })]),
        );

    let result = spawn_tool
        .execute(serde_json::json!({
            "task": "check logs",
            "preset": "scout",
        }))
        .await
        .unwrap();

    assert_eq!(result["text"], "recovered via fallback");
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(fallback_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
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
    assert_eq!(primary_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(backup_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}
