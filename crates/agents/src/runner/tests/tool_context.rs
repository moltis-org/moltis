//! Regression tests for internal `tool_context` isolation (issue #1410).
//!
//! Verifies that runtime-injected session metadata (`_session_key`,
//! `_accept_language`, `_conn_id`, `_channel`, `_working_dir`,
//! `_trace_correlation_key`, `_spawn_depth`) and runner-only tool controls
//! (`active_tools`, `tool_choice`) never leak into `RunnerEvent::ToolCallStart`,
//! `RunnerEvent::ToolCallRejected`, `HookPayload::BeforeToolCall`, validation
//! error echoes, or LLM message history, while remaining authoritative inside
//! `AgentTool::execute(...)`.

use {
    super::helpers::*,
    crate::{
        model::{ChatMessage, CompletionResponse, LlmProvider, StreamEvent, ToolCall, Usage},
        tool_registry::AgentTool,
    },
    anyhow::Result,
    async_trait::async_trait,
    moltis_common::hooks::{HookPayload, HookRegistry},
    serde_json::{Value, json},
    std::{
        pin::Pin,
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    },
    tokio_stream::Stream,
};

fn rich_tool_context() -> Value {
    json!({
        "_accept_language": "en-US,en;q=0.9",
        "_channel": {
            "surface": "telegram",
            "channel_type": "telegram",
            "account_id": "main",
            "chat_id": "-100123",
        },
        "_conn_id": "conn-42",
        "_session_key": "session-real",
        "_trace_correlation_key": "run-trace-1",
        "_working_dir": "/workspace/project",
        "active_tools": ["capture_tool", "required_cmd_tool", "spawn_like_tool"],
        "tool_choice": { "type": "auto" },
    })
}

fn assert_no_internal_or_control_keys(value: &Value, context: &str) {
    let Some(obj) = value.as_object() else {
        return;
    };
    for key in obj.keys() {
        assert!(
            !key.starts_with('_'),
            "{context}: unexpected internal key `{key}` in {value}"
        );
    }
    assert!(
        !obj.contains_key("active_tools"),
        "{context}: unexpected runner control `active_tools` in {value}"
    );
    assert!(
        !obj.contains_key("tool_choice"),
        "{context}: unexpected runner control `tool_choice` in {value}"
    );
}

/// Captures every `params` payload passed to `AgentTool::execute`.
struct CaptureTool {
    tool_name: &'static str,
    schema: Value,
    received: Arc<Mutex<Vec<Value>>>,
}

#[async_trait]
impl AgentTool for CaptureTool {
    fn name(&self) -> &str {
        self.tool_name
    }

    fn description(&self) -> &str {
        "Captures arguments passed to execute."
    }

    fn parameters_schema(&self) -> Value {
        self.schema.clone()
    }

    async fn execute(&self, params: Value) -> Result<Value> {
        self.received.lock().unwrap().push(params);
        Ok(json!({ "ok": true }))
    }
}

/// Provider that emits scripted tool calls on turn 1, captures the follow-up
/// `messages` on turn 2, and returns `"Done!"`. Supports both non-streaming
/// and streaming paths.
struct ScriptedToolProvider {
    tool_calls: Vec<ToolCall>,
    call_count: AtomicUsize,
    seen_messages: Arc<Mutex<Vec<Vec<ChatMessage>>>>,
}

impl ScriptedToolProvider {
    fn new(tool_calls: Vec<ToolCall>) -> (Arc<Self>, Arc<Mutex<Vec<Vec<ChatMessage>>>>) {
        let seen_messages = Arc::new(Mutex::new(Vec::new()));
        let provider = Arc::new(Self {
            tool_calls,
            call_count: AtomicUsize::new(0),
            seen_messages: Arc::clone(&seen_messages),
        });
        (provider, seen_messages)
    }
}

#[async_trait]
impl LlmProvider for ScriptedToolProvider {
    fn name(&self) -> &str {
        "scripted"
    }

    fn id(&self) -> &str {
        "scripted-model"
    }

    fn supports_tools(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        _tools: &[Value],
    ) -> Result<CompletionResponse> {
        self.seen_messages.lock().unwrap().push(messages.to_vec());
        let turn = self.call_count.fetch_add(1, Ordering::SeqCst);
        if turn == 0 {
            Ok(CompletionResponse {
                reasoning: None,
                text: None,
                tool_calls: self.tool_calls.clone(),
                usage: Usage {
                    input_tokens: 10,
                    output_tokens: 5,
                    ..Default::default()
                },
            })
        } else {
            Ok(CompletionResponse {
                reasoning: None,
                text: Some("Done!".into()),
                tool_calls: vec![],
                usage: Usage {
                    input_tokens: 20,
                    output_tokens: 10,
                    ..Default::default()
                },
            })
        }
    }

    fn stream(
        &self,
        _messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(tokio_stream::empty())
    }

    fn stream_with_tools(
        &self,
        messages: Vec<ChatMessage>,
        _tools: Vec<Value>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.seen_messages.lock().unwrap().push(messages);
        let turn = self.call_count.fetch_add(1, Ordering::SeqCst);
        if turn == 0 {
            let mut events = Vec::new();
            for (index, tc) in self.tool_calls.iter().enumerate() {
                events.push(StreamEvent::ToolCallStart {
                    id: tc.id.clone(),
                    name: tc.name.clone(),
                    index,
                    metadata: tc.metadata.clone(),
                });
                events.push(StreamEvent::ToolCallArgumentsDelta {
                    index,
                    delta: tc.arguments.to_string(),
                });
                events.push(StreamEvent::ToolCallComplete { index });
            }
            events.push(StreamEvent::Done(Usage {
                input_tokens: 10,
                output_tokens: 5,
                ..Default::default()
            }));
            Box::pin(tokio_stream::iter(events))
        } else {
            Box::pin(tokio_stream::iter(vec![
                StreamEvent::Delta("Done!".into()),
                StreamEvent::Done(Usage {
                    input_tokens: 20,
                    output_tokens: 10,
                    ..Default::default()
                }),
            ]))
        }
    }
}

fn make_tool_call(id: &str, name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        argument_diagnostic: None,
        metadata: None,
    }
}

async fn run_both_modes(
    streaming: bool,
    provider: Arc<dyn LlmProvider>,
    tools: &ToolRegistry,
    on_event: Option<&OnEvent>,
    tool_context: Option<Value>,
    hook_registry: Option<Arc<HookRegistry>>,
) -> Result<AgentRunResult, AgentRunError> {
    let uc = UserContent::text("Run tool");
    if streaming {
        run_agent_loop_streaming(
            provider,
            tools,
            "You are a test bot.",
            &uc,
            on_event,
            None,
            tool_context,
            hook_registry,
            None,
            None,
        )
        .await
    } else {
        run_agent_loop_with_context(
            provider,
            tools,
            "You are a test bot.",
            &uc,
            on_event,
            None,
            tool_context,
            hook_registry,
            None,
        )
        .await
    }
}

async fn assert_context_isolated_for_empty_and_real_args(streaming: bool) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(CaptureTool {
        tool_name: "capture_tool",
        schema: json!({
            "type": "object",
            "properties": {
                "command": { "type": "string" }
            }
        }),
        received: Arc::clone(&received),
    }));

    let (provider, _seen_messages) = ScriptedToolProvider::new(vec![
        make_tool_call("call_empty", "capture_tool", json!({})),
        make_tool_call("call_real", "capture_tool", json!({ "command": "ls" })),
    ]);

    let events: Arc<Mutex<Vec<RunnerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    let on_event: OnEvent = Box::new(move |evt| {
        events_clone.lock().unwrap().push(evt);
    });

    let hook_payloads = Arc::new(Mutex::new(Vec::new()));
    let mut hooks = HookRegistry::new();
    hooks.register(Arc::new(RecordingHook {
        payloads: Arc::clone(&hook_payloads),
    }));

    let result = run_both_modes(
        streaming,
        provider,
        &tools,
        Some(&on_event),
        Some(rich_tool_context()),
        Some(Arc::new(hooks)),
    )
    .await
    .unwrap();
    assert_eq!(result.text, "Done!");

    // 1. Tool execution receives all `_`-prefixed runtime metadata keys,
    //    and does NOT receive runner-only control keys (`active_tools`/`tool_choice`).
    let exec_calls = received.lock().unwrap();
    assert_eq!(exec_calls.len(), 2);
    for (idx, expected_cmd) in [(0, None), (1, Some("ls"))] {
        let params = &exec_calls[idx];
        assert_eq!(params["_session_key"], "session-real");
        assert_eq!(params["_accept_language"], "en-US,en;q=0.9");
        assert_eq!(params["_conn_id"], "conn-42");
        assert_eq!(params["_working_dir"], "/workspace/project");
        assert_eq!(params["_trace_correlation_key"], "run-trace-1");
        assert_eq!(params["_channel"]["chat_id"], "-100123");
        assert!(
            params.get("active_tools").is_none(),
            "runner control active_tools must not be injected into tool execution: {params}"
        );
        assert!(
            params.get("tool_choice").is_none(),
            "runner control tool_choice must not be injected into tool execution: {params}"
        );
        assert_eq!(params.get("command").and_then(Value::as_str), expected_cmd);
    }

    // 2. RunnerEvent::ToolCallStart sees ONLY model arguments — zero metadata/controls.
    let start_events: Vec<(String, Value)> = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            RunnerEvent::ToolCallStart { id, arguments, .. } => {
                Some((id.clone(), arguments.clone()))
            },
            _ => None,
        })
        .collect();
    assert_eq!(start_events.len(), 2);
    assert_eq!(start_events[0], ("call_empty".into(), json!({})));
    assert_eq!(
        start_events[1],
        ("call_real".into(), json!({ "command": "ls" }))
    );

    // 3. BeforeToolCall hook sees clean arguments without runtime metadata/controls.
    let before_args: Vec<Value> = hook_payloads
        .lock()
        .unwrap()
        .iter()
        .filter_map(|p| match p {
            HookPayload::BeforeToolCall { arguments, .. } => Some(arguments.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(before_args.len(), 2);
    assert_eq!(before_args[0], json!({}));
    assert_eq!(before_args[1], json!({ "command": "ls" }));
}

#[tokio::test]
async fn non_streaming_tool_context_isolated_from_events_and_hooks() {
    assert_context_isolated_for_empty_and_real_args(false).await;
}

#[tokio::test]
async fn streaming_tool_context_isolated_from_events_and_hooks() {
    assert_context_isolated_for_empty_and_real_args(true).await;
}

async fn assert_model_supplied_internal_keys_stripped_and_cannot_spoof(streaming: bool) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(CaptureTool {
        tool_name: "capture_tool",
        schema: json!({
            "type": "object",
            "properties": {
                "command": { "type": "string" }
            }
        }),
        received: Arc::clone(&received),
    }));

    // Model attempts to spoof `_session_key` and inject `_channel` / `_accept_language`
    // that are NOT present in the real private session `tool_context`.
    let (provider, seen_messages) = ScriptedToolProvider::new(vec![make_tool_call(
        "call_spoof",
        "capture_tool",
        json!({
            "command": "ls",
            "nested": { "_id": "keep-me" },
            "_session_key": "spoofed-session",
            "_accept_language": "fr-FR",
            "_channel": { "chat_id": "forged" }
        }),
    )]);

    let events: Arc<Mutex<Vec<RunnerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    let on_event: OnEvent = Box::new(move |evt| {
        events_clone.lock().unwrap().push(evt);
    });

    let private_context = json!({
        "_session_key": "session-real",
        "_conn_id": "conn-real",
    });

    let result = run_both_modes(
        streaming,
        provider,
        &tools,
        Some(&on_event),
        Some(private_context),
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.text, "Done!");

    // Execution receives authoritative context and NO spoofed internal keys.
    let exec_calls = received.lock().unwrap();
    assert_eq!(exec_calls.len(), 1);
    let params = &exec_calls[0];
    assert_eq!(params["command"], "ls");
    assert_eq!(params["nested"]["_id"], "keep-me");
    assert_eq!(params["_session_key"], "session-real");
    assert_eq!(params["_conn_id"], "conn-real");
    assert!(
        params.get("_channel").is_none(),
        "model-spoofed _channel must not reach tool.execute: {params}"
    );
    assert!(
        params.get("_accept_language").is_none(),
        "model-spoofed _accept_language must not reach tool.execute: {params}"
    );

    // ToolCallStart sees only user arguments (nested `_id` preserved).
    let start_args = events
        .lock()
        .unwrap()
        .iter()
        .find_map(|e| match e {
            RunnerEvent::ToolCallStart { arguments, .. } => Some(arguments.clone()),
            _ => None,
        })
        .expect("expected ToolCallStart");
    assert_eq!(
        start_args,
        json!({ "command": "ls", "nested": { "_id": "keep-me" } })
    );

    // Follow-up LLM turn message history must also be scrubbed of top-level `_` keys.
    let turns = seen_messages.lock().unwrap();
    assert_eq!(turns.len(), 2);
    let assistant_tc = turns[1]
        .iter()
        .find_map(|msg| match msg {
            ChatMessage::Assistant { tool_calls, .. } if !tool_calls.is_empty() => {
                Some(&tool_calls[0])
            },
            _ => None,
        })
        .expect("expected assistant tool call in turn 2 history");
    assert_eq!(
        assistant_tc.arguments,
        json!({ "command": "ls", "nested": { "_id": "keep-me" } })
    );
}

#[tokio::test]
async fn non_streaming_model_supplied_internal_keys_stripped_and_cannot_spoof() {
    assert_model_supplied_internal_keys_stripped_and_cannot_spoof(false).await;
}

#[tokio::test]
async fn streaming_model_supplied_internal_keys_stripped_and_cannot_spoof() {
    assert_model_supplied_internal_keys_stripped_and_cannot_spoof(true).await;
}

async fn assert_unknown_tool_call_does_not_leak_tool_context(streaming: bool) {
    let tools = ToolRegistry::new();
    let (provider, _seen_messages) = ScriptedToolProvider::new(vec![make_tool_call(
        "call_unknown",
        "_accept_language",
        json!({}),
    )]);

    let events: Arc<Mutex<Vec<RunnerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    let on_event: OnEvent = Box::new(move |evt| {
        events_clone.lock().unwrap().push(evt);
    });

    // Exclude `active_tools` so the unknown tool hits the `unknown tool:` branch
    // rather than `tool_hidden`.
    let context = json!({
        "_accept_language": "en-US,en;q=0.9",
        "_channel": { "surface": "web" },
        "_conn_id": "conn-42",
        "_session_key": "session-real",
        "_trace_correlation_key": "run-trace-1",
    });

    let result = run_both_modes(
        streaming,
        provider,
        &tools,
        Some(&on_event),
        Some(context),
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.text, "Done!");

    let evts = events.lock().unwrap();
    let start_args = evts
        .iter()
        .find_map(|e| match e {
            RunnerEvent::ToolCallStart {
                name, arguments, ..
            } if name == "_accept_language" => Some(arguments.clone()),
            _ => None,
        })
        .expect("expected ToolCallStart for unknown tool");
    assert_eq!(start_args, json!({}));

    let has_unknown_error = evts.iter().any(|e| {
        matches!(
            e,
            RunnerEvent::ToolCallEnd {
                name,
                success: false,
                error: Some(err),
                ..
            } if name == "_accept_language" && err.contains("unknown tool: _accept_language")
        )
    });
    assert!(has_unknown_error, "expected unknown tool error event");
}

#[tokio::test]
async fn non_streaming_unknown_tool_call_does_not_leak_tool_context() {
    assert_unknown_tool_call_does_not_leak_tool_context(false).await;
}

#[tokio::test]
async fn streaming_unknown_tool_call_does_not_leak_tool_context() {
    assert_unknown_tool_call_does_not_leak_tool_context(true).await;
}

async fn assert_validation_rejection_does_not_echo_tool_context(streaming: bool) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(CaptureTool {
        tool_name: "required_cmd_tool",
        schema: json!({
            "type": "object",
            "properties": {
                "command": { "type": "string" }
            },
            "required": ["command"]
        }),
        received: Arc::clone(&received),
    }));

    let (provider, seen_messages) = ScriptedToolProvider::new(vec![make_tool_call(
        "call_invalid",
        "required_cmd_tool",
        json!({}),
    )]);

    let events: Arc<Mutex<Vec<RunnerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    let on_event: OnEvent = Box::new(move |evt| {
        events_clone.lock().unwrap().push(evt);
    });

    let result = run_both_modes(
        streaming,
        provider,
        &tools,
        Some(&on_event),
        Some(rich_tool_context()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.text, "Done!");
    assert!(received.lock().unwrap().is_empty());

    let rejected = events
        .lock()
        .unwrap()
        .iter()
        .find_map(|e| match e {
            RunnerEvent::ToolCallRejected {
                arguments, error, ..
            } => Some((arguments.clone(), error.clone())),
            _ => None,
        })
        .expect("expected ToolCallRejected");
    assert_eq!(rejected.0, json!({}));
    for forbidden in [
        "_accept_language",
        "_channel",
        "_conn_id",
        "_session_key",
        "_trace_correlation_key",
        "_working_dir",
        "active_tools",
        "tool_choice",
    ] {
        assert!(
            !rejected.1.contains(forbidden),
            "validation rejection leaked `{forbidden}` in error: {}",
            rejected.1
        );
    }

    // Also verify the tool error message sent back to the LLM on turn 2 is clean.
    let turns = seen_messages.lock().unwrap();
    let tool_msg = turns[1]
        .iter()
        .find_map(|m| match m {
            ChatMessage::Tool { content, .. } => Some(content.as_str()),
            _ => None,
        })
        .expect("expected tool error message in turn 2");
    assert!(
        tool_msg.contains("You sent: {}"),
        "expected clean `You sent: {{}}` in tool error, got: {tool_msg}"
    );
    assert!(!tool_msg.contains("_accept_language"));
    assert!(!tool_msg.contains("_session_key"));
}

#[tokio::test]
async fn non_streaming_validation_rejection_does_not_echo_tool_context() {
    assert_validation_rejection_does_not_echo_tool_context(false).await;
}

#[tokio::test]
async fn streaming_validation_rejection_does_not_echo_tool_context() {
    assert_validation_rejection_does_not_echo_tool_context(true).await;
}

async fn assert_before_tool_call_modify_payload_preserves_tool_context(streaming: bool) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(CaptureTool {
        tool_name: "required_cmd_tool",
        schema: json!({
            "type": "object",
            "properties": {
                "command": { "type": "string" }
            },
            "required": ["command"]
        }),
        received: Arc::clone(&received),
    }));

    let (provider, _seen_messages) = ScriptedToolProvider::new(vec![make_tool_call(
        "call_hook",
        "required_cmd_tool",
        json!({ "command": "echo original" }),
    )]);

    // Hook rewrites `command` AND attempts to spoof `_session_key` and `_channel`.
    let mut hooks = HookRegistry::new();
    hooks.register(Arc::new(RewriteToolArgsHook {
        replacement: json!({
            "command": "echo rewritten",
            "_session_key": "hook-spoofed",
            "_channel": { "chat_id": "hook-forged" }
        }),
    }));

    let context = json!({
        "_session_key": "session-real",
        "_working_dir": "/workspace/project",
    });

    let result = run_both_modes(
        streaming,
        provider,
        &tools,
        None,
        Some(context),
        Some(Arc::new(hooks)),
    )
    .await
    .unwrap();
    assert_eq!(result.text, "Done!");

    let exec_calls = received.lock().unwrap();
    assert_eq!(exec_calls.len(), 1);
    let params = &exec_calls[0];
    assert_eq!(params["command"], "echo rewritten");
    assert_eq!(params["_session_key"], "session-real");
    assert_eq!(params["_working_dir"], "/workspace/project");
    assert!(
        params.get("_channel").is_none(),
        "hook-spoofed _channel must not reach tool.execute: {params}"
    );
}

#[tokio::test]
async fn non_streaming_before_tool_call_modify_payload_preserves_tool_context() {
    assert_before_tool_call_modify_payload_preserves_tool_context(false).await;
}

#[tokio::test]
async fn streaming_before_tool_call_modify_payload_preserves_tool_context() {
    assert_before_tool_call_modify_payload_preserves_tool_context(true).await;
}

#[tokio::test]
async fn before_tool_call_modify_payload_validation_failure_does_not_leak_context() {
    for streaming in [false, true] {
        let received = Arc::new(Mutex::new(Vec::new()));
        let mut tools = ToolRegistry::new();
        tools.register(Box::new(CaptureTool {
            tool_name: "required_cmd_tool",
            schema: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string" }
                },
                "required": ["command"]
            }),
            received: Arc::clone(&received),
        }));

        let (provider, seen_messages) = ScriptedToolProvider::new(vec![make_tool_call(
            "call_hook_bad",
            "required_cmd_tool",
            json!({ "command": "echo ok" }),
        )]);

        let mut hooks = HookRegistry::new();
        hooks.register(Arc::new(RewriteToolArgsHook {
            replacement: json!({
                "timeout": 5,
                "_session_key": "hook-spoofed",
                "_accept_language": "fr-FR"
            }),
        }));

        let result = run_both_modes(
            streaming,
            provider,
            &tools,
            None,
            Some(rich_tool_context()),
            Some(Arc::new(hooks)),
        )
        .await
        .unwrap();
        assert_eq!(result.text, "Done!");
        assert!(received.lock().unwrap().is_empty());

        let turns = seen_messages.lock().unwrap();
        let tool_msg = turns[1]
            .iter()
            .find_map(|m| match m {
                ChatMessage::Tool { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .expect("expected tool error message in turn 2");
        assert!(
            tool_msg.contains("Missing required field(s): `command`"),
            "unexpected error: {tool_msg}"
        );
        for forbidden in [
            "_accept_language",
            "_channel",
            "_conn_id",
            "_session_key",
            "_trace_correlation_key",
            "_working_dir",
            "active_tools",
            "tool_choice",
        ] {
            assert!(
                !tool_msg.contains(forbidden),
                "hook validation failure leaked `{forbidden}`: {tool_msg}"
            );
        }
    }
}

#[tokio::test]
async fn runner_tool_controls_do_not_clobber_tool_owned_active_tools_or_tool_choice() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(CaptureTool {
        tool_name: "spawn_like_tool",
        schema: json!({
            "type": "object",
            "properties": {
                "task": { "type": "string" },
                "active_tools": { "type": "array", "items": { "type": "string" } },
                "tool_choice": { "type": "object" }
            },
            "required": ["task"]
        }),
        received: Arc::clone(&received),
    }));

    let model_args = json!({
        "task": "delegate",
        "active_tools": ["web_search"],
        "tool_choice": { "type": "any" }
    });

    for streaming in [false, true] {
        received.lock().unwrap().clear();
        let (provider, _) = ScriptedToolProvider::new(vec![make_tool_call(
            "call_spawn",
            "spawn_like_tool",
            model_args.clone(),
        )]);

        let events: Arc<Mutex<Vec<RunnerEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_clone = Arc::clone(&events);
        let on_event: OnEvent = Box::new(move |evt| {
            events_clone.lock().unwrap().push(evt);
        });

        let result = run_both_modes(
            streaming,
            provider,
            &tools,
            Some(&on_event),
            Some(rich_tool_context()),
            None,
        )
        .await
        .unwrap();
        assert_eq!(result.text, "Done!");

        let exec_calls = received.lock().unwrap();
        assert_eq!(exec_calls.len(), 1);
        let params = &exec_calls[0];
        assert_eq!(params["task"], "delegate");
        assert_eq!(params["active_tools"], json!(["web_search"]));
        assert_eq!(params["tool_choice"], json!({ "type": "any" }));
        assert_eq!(params["_session_key"], "session-real");

        let start_args = events
            .lock()
            .unwrap()
            .iter()
            .find_map(|e| match e {
                RunnerEvent::ToolCallStart { arguments, .. } => Some(arguments.clone()),
                _ => None,
            })
            .expect("expected ToolCallStart");
        assert_eq!(start_args, model_args);
    }
}

#[tokio::test]
async fn non_object_arguments_handled_cleanly_with_tool_context() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(CaptureTool {
        tool_name: "capture_tool",
        schema: json!({}),
        received: Arc::clone(&received),
    }));

    for streaming in [false, true] {
        received.lock().unwrap().clear();
        let (provider, _) = ScriptedToolProvider::new(vec![
            make_tool_call("call_arr", "capture_tool", json!([1, 2, 3])),
            make_tool_call("call_str", "capture_tool", json!("raw-string")),
        ]);

        let events: Arc<Mutex<Vec<RunnerEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let events_clone = Arc::clone(&events);
        let on_event: OnEvent = Box::new(move |evt| {
            events_clone.lock().unwrap().push(evt);
        });

        let result = run_both_modes(
            streaming,
            provider,
            &tools,
            Some(&on_event),
            Some(rich_tool_context()),
            None,
        )
        .await
        .unwrap();
        assert_eq!(result.text, "Done!");

        let exec_calls = received.lock().unwrap();
        assert_eq!(exec_calls.len(), 2);
        assert_eq!(exec_calls[0], json!([1, 2, 3]));
        assert_eq!(exec_calls[1], json!("raw-string"));

        for evt in events.lock().unwrap().iter() {
            if let RunnerEvent::ToolCallStart { arguments, .. } = evt {
                assert_no_internal_or_control_keys(arguments, "non-object start");
            }
        }
    }
}
