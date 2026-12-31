use {
    super::helpers::*,
    crate::{
        model::{ChatMessage, CompletionResponse, LlmProvider, StreamEvent, ToolCall, Usage},
        tool_registry::AgentTool,
    },
    async_trait::async_trait,
    moltis_common::hooks::{HookAction, HookEvent, HookHandler, HookPayload, HookRegistry},
    std::{
        collections::{HashMap, VecDeque},
        pin::Pin,
        sync::{Arc, Mutex},
        time::Duration,
    },
    tokio_stream::Stream,
};

struct ToolLifecycleRecorder {
    payloads: Arc<Mutex<Vec<HookPayload>>>,
}

#[async_trait]
impl HookHandler for ToolLifecycleRecorder {
    fn name(&self) -> &str {
        "tool-lifecycle-recorder"
    }

    fn events(&self) -> &[HookEvent] {
        &[
            HookEvent::BeforeToolCall,
            HookEvent::AfterToolCall,
            HookEvent::ToolResultPersist,
        ]
    }

    async fn handle(
        &self,
        _event: HookEvent,
        payload: &HookPayload,
    ) -> moltis_common::error::Result<HookAction> {
        self.payloads.lock().unwrap().push(payload.clone());
        Ok(HookAction::Continue)
    }
}

struct DelayedEchoTool;

#[async_trait]
impl AgentTool for DelayedEchoTool {
    fn name(&self) -> &str {
        "delayed_echo"
    }

    fn description(&self) -> &str {
        "Echoes a label after an optional delay"
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "label": { "type": "string" },
                "delay_ms": { "type": "integer" }
            },
            "required": ["label"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        let delay_ms = params
            .get("delay_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        Ok(serde_json::json!({ "label": params["label"] }))
    }
}

struct ScriptedToolProvider {
    responses: Mutex<VecDeque<CompletionResponse>>,
    streaming: bool,
}

#[async_trait]
impl LlmProvider for ScriptedToolProvider {
    fn name(&self) -> &str {
        "tool-hook-id-test"
    }

    fn id(&self) -> &str {
        "tool-hook-id-test-model"
    }

    fn supports_tools(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        _messages: &[ChatMessage],
        _tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        assert!(!self.streaming, "streaming test must use stream_with_tools");
        Ok(self.responses.lock().unwrap().pop_front().unwrap())
    }

    fn stream(
        &self,
        _messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        panic!("runner must use stream_with_tools")
    }

    fn stream_with_tools(
        &self,
        _messages: Vec<ChatMessage>,
        _tools: Vec<serde_json::Value>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        assert!(self.streaming);
        let response = self.responses.lock().unwrap().pop_front().unwrap();
        let mut events = Vec::new();
        if let Some(text) = response.text {
            events.push(StreamEvent::Delta(text));
        }
        for (index, call) in response.tool_calls.into_iter().enumerate() {
            events.push(StreamEvent::ToolCallStart {
                id: call.id,
                name: call.name,
                index,
                metadata: None,
            });
            events.push(StreamEvent::ToolCallArgumentsDelta {
                index,
                delta: call.arguments.to_string(),
            });
            events.push(StreamEvent::ToolCallComplete { index });
        }
        events.push(StreamEvent::Done(response.usage));
        Box::pin(tokio_stream::iter(events))
    }
}

async fn run_with_tool_calls(
    streaming: bool,
    tools: &ToolRegistry,
    tool_calls: Vec<ToolCall>,
) -> Vec<HookPayload> {
    let mut responses = VecDeque::new();
    responses.push_back(CompletionResponse {
        text: None,
        reasoning: None,
        tool_calls,
        usage: Usage::default(),
    });
    responses.push_back(CompletionResponse {
        text: Some(GH_628_LONG_ANSWER.into()),
        reasoning: None,
        tool_calls: vec![],
        usage: Usage::default(),
    });
    let provider = Arc::new(ScriptedToolProvider {
        responses: Mutex::new(responses),
        streaming,
    });
    let payloads = Arc::new(Mutex::new(Vec::new()));
    let mut hooks = HookRegistry::new();
    hooks.register(Arc::new(ToolLifecycleRecorder {
        payloads: Arc::clone(&payloads),
    }));
    let hooks = Some(Arc::new(hooks));
    let context = Some(serde_json::json!({ "_session_key": "hook-id-session" }));
    let user = UserContent::text("Run the tools.");
    let result = if streaming {
        run_agent_loop_streaming(
            provider.clone(),
            tools,
            "Test bot",
            &user,
            None,
            None,
            context,
            hooks,
            None,
            None,
        )
        .await
    } else {
        run_agent_loop_with_context(
            provider.clone(),
            tools,
            "Test bot",
            &user,
            None,
            None,
            context,
            hooks,
            None,
        )
        .await
    };
    assert!(result.is_ok(), "runner failed: {result:?}");
    assert!(provider.responses.lock().unwrap().is_empty());
    payloads.lock().unwrap().clone()
}

#[tokio::test]
async fn concurrent_same_tool_calls_correlate_across_lifecycle_hooks() {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(DelayedEchoTool));

    for streaming in [false, true] {
        let tool_calls = vec![
            ToolCall {
                id: "call_slow".into(),
                name: "delayed_echo".into(),
                arguments: serde_json::json!({ "label": "first", "delay_ms": 40 }),
                argument_diagnostic: None,
                metadata: None,
            },
            ToolCall {
                id: "call_fast".into(),
                name: "delayed_echo".into(),
                arguments: serde_json::json!({ "label": "second", "delay_ms": 0 }),
                argument_diagnostic: None,
                metadata: None,
            },
        ];
        let payloads = run_with_tool_calls(streaming, &tools, tool_calls).await;

        let mut before_labels = HashMap::new();
        let mut after_labels = HashMap::new();
        let mut persist_labels = HashMap::new();

        for payload in payloads {
            match payload {
                HookPayload::BeforeToolCall {
                    tool_name,
                    arguments,
                    tool_call_id,
                    ..
                } => {
                    assert_eq!(tool_name, "delayed_echo");
                    let id = tool_call_id.expect("BeforeToolCall must carry tool_call_id");
                    before_labels.insert(id, arguments["label"].as_str().unwrap().to_string());
                },
                HookPayload::AfterToolCall {
                    tool_name,
                    success,
                    result,
                    tool_call_id,
                    ..
                } => {
                    assert_eq!(tool_name, "delayed_echo");
                    assert!(success);
                    let id = tool_call_id.expect("AfterToolCall must carry tool_call_id");
                    let label = result.unwrap()["label"].as_str().unwrap().to_string();
                    after_labels.insert(id, label);
                },
                HookPayload::ToolResultPersist {
                    tool_name,
                    result,
                    tool_call_id,
                    ..
                } => {
                    assert_eq!(tool_name, "delayed_echo");
                    let id = tool_call_id.expect("ToolResultPersist must carry tool_call_id");
                    let label = result["result"]["label"].as_str().unwrap().to_string();
                    persist_labels.insert(id, label);
                },
                other => panic!("unexpected hook payload: {other:?}"),
            }
        }

        let expected = HashMap::from([
            ("call_slow".to_string(), "first".to_string()),
            ("call_fast".to_string(), "second".to_string()),
        ]);
        assert_eq!(before_labels, expected, "streaming={streaming}");
        assert_eq!(after_labels, expected, "streaming={streaming}");
        assert_eq!(persist_labels, expected, "streaming={streaming}");
    }
}

#[tokio::test]
async fn failed_tool_call_preserves_tool_call_id_across_lifecycle_hooks() {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(FailTool));

    for streaming in [false, true] {
        let tool_calls = vec![ToolCall {
            id: "call_fail_1".into(),
            name: "fail_tool".into(),
            arguments: serde_json::json!({}),
            argument_diagnostic: None,
            metadata: None,
        }];
        let payloads = run_with_tool_calls(streaming, &tools, tool_calls).await;

        assert_eq!(payloads.len(), 3, "streaming={streaming}");
        assert!(matches!(
            &payloads[0],
            HookPayload::BeforeToolCall {
                tool_name,
                tool_call_id: Some(id),
                ..
            } if tool_name == "fail_tool" && id == "call_fail_1"
        ));
        assert!(matches!(
            &payloads[1],
            HookPayload::AfterToolCall {
                tool_name,
                success: false,
                result: None,
                tool_call_id: Some(id),
                ..
            } if tool_name == "fail_tool" && id == "call_fail_1"
        ));
        assert!(matches!(
            &payloads[2],
            HookPayload::ToolResultPersist {
                tool_name,
                tool_call_id: Some(id),
                ..
            } if tool_name == "fail_tool" && id == "call_fail_1"
        ));
    }
}

#[tokio::test]
async fn empty_tool_call_id_is_omitted_in_tool_lifecycle_hooks() {
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(EchoTool));

    for streaming in [false, true] {
        let tool_calls = vec![ToolCall {
            id: String::new(),
            name: "echo_tool".into(),
            arguments: serde_json::json!({ "text": "hello" }),
            argument_diagnostic: None,
            metadata: None,
        }];
        let payloads = run_with_tool_calls(streaming, &tools, tool_calls).await;

        assert_eq!(payloads.len(), 3, "streaming={streaming}");
        assert!(matches!(
            &payloads[0],
            HookPayload::BeforeToolCall {
                tool_call_id: None,
                ..
            }
        ));
        assert!(matches!(
            &payloads[1],
            HookPayload::AfterToolCall {
                tool_call_id: None,
                ..
            }
        ));
        assert!(matches!(
            &payloads[2],
            HookPayload::ToolResultPersist {
                tool_call_id: None,
                ..
            }
        ));
    }
}
