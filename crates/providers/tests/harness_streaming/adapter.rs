//! Production Moltis entry point with its real hook dispatcher and tool registry.
use std::sync::Arc;

use {
    moltis_common::hooks::{HookAction, HookEvent, HookHandler, HookPayload, HookRegistry},
    moltis_providers::openai::OpenAiProvider,
};

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Allow,
    Block,
    Hidden,
    Disabled,
    DisabledInterrupt,
    TextParts,
    InvalidEdit,
    BlockRequest,
    BlockResponse,
    Interrupt,
    InitialOverflow,
    AfterToolOverflow,
    Vision,
    Legacy,
}

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

impl Case {
    fn model(self) -> &'static str {
        match self {
            Self::Vision => "gpt-4o",
            Self::Legacy | Self::TextParts => "gpt-3.5-turbo",
            _ => MODEL,
        }
    }
}

struct Policy {
    case: Case,
    observed: mpsc::UnboundedSender<HookEvent>,
}

#[async_trait::async_trait]
impl HookHandler for Policy {
    fn name(&self) -> &str {
        "offline-policy"
    }

    fn events(&self) -> &[HookEvent] {
        HookEvent::ALL
    }

    async fn handle(
        &self,
        event: HookEvent,
        payload: &HookPayload,
    ) -> moltis_common::Result<HookAction> {
        let _ = self.observed.send(event);
        let action = match payload {
            HookPayload::BeforeAgentStart { session_key, model } => {
                assert_eq!(session_key, "fixture-session");
                assert_eq!(model, self.case.model());
                HookAction::Continue
            },
            HookPayload::BeforeLLMCall {
                iteration: 1,
                messages,
                provider,
                ..
            } => {
                assert_eq!(provider, INSTANCE);
                if self.case == Case::BlockRequest {
                    return Ok(HookAction::Block("request denied".into()));
                }
                let mut edited = messages.clone();
                edited[0]["content"] = "Updated instruction".into();
                HookAction::ModifyPayload(edited)
            },
            HookPayload::AfterLLMCall { .. } if self.case == Case::BlockResponse => {
                HookAction::Block("response denied".into())
            },
            HookPayload::BeforeToolCall {
                arguments, channel, ..
            } => {
                assert_eq!(arguments["_session_key"], "fixture-session");
                assert_eq!(
                    channel.as_ref().and_then(|v| v.surface.as_deref()),
                    Some("fixture")
                );
                assert_eq!(arguments["value"], 21);
                match self.case {
                    Case::Allow | Case::AfterToolOverflow => {
                        HookAction::ModifyPayload(json!({"value":22}))
                    },
                    Case::Block | Case::Vision | Case::TextParts | Case::Legacy => {
                        HookAction::Block("permission denied".into())
                    },
                    Case::InvalidEdit => HookAction::ModifyPayload(json!({"value":[]})),
                    _ => panic!("unexpected permission check"),
                }
            },
            HookPayload::AfterToolCall {
                success, result, ..
            } => {
                assert!(*success);
                assert_eq!(*result, Some(json!({"product":44})));
                HookAction::Continue
            },
            HookPayload::ToolResultPersist { result, .. } => {
                if matches!(self.case, Case::Allow | Case::AfterToolOverflow) {
                    assert_eq!(result["result"]["product"], 44);
                    HookAction::ModifyPayload(json!({"result":"filtered"}))
                } else {
                    assert!(result["error"].is_string());
                    HookAction::Block("unavailable".into())
                }
            },
            HookPayload::AgentEnd {
                text,
                iterations,
                tool_calls,
                ..
            } => {
                assert_eq!(text, ANSWER);
                assert_eq!((*iterations, *tool_calls), (2, 1));
                HookAction::Continue
            },
            _ => HookAction::Continue,
        };
        Ok(action)
    }
}

struct RecordedDouble {
    name: &'static str,
    executed: mpsc::UnboundedSender<Value>,
}

#[async_trait::async_trait]
impl AgentTool for RecordedDouble {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        Double.description()
    }

    fn parameters_schema(&self) -> Value {
        Double.parameters_schema()
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let _ = self.executed.send(args.clone());
        Double.execute(args).await
    }
}

async fn scenario(case: Case) -> Result<()> {
    use HookEvent::*;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let provider = OpenAiProvider::new_with_name(
        secrecy::Secret::new("fixture".into()),
        case.model().into(),
        format!("http://{}/v1", listener.local_addr()?),
        INSTANCE.into(),
    )
    .with_tool_mode(
        if matches!(case, Case::Disabled | Case::DisabledInterrupt) {
            moltis_config::ToolMode::Off
        } else {
            moltis_config::ToolMode::Native
        },
    );
    let (requests, mut bodies) = mpsc::unbounded_channel();
    let router = Router::new().route("/v1/chat/completions", post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
        assert_eq!(headers[header::AUTHORIZATION], "Bearer fixture");
        let first = body["messages"].as_array().is_some_and(|m| m.len()==2);
        let _ = requests.send(body);
        if case == Case::InitialOverflow || (case == Case::AfterToolOverflow && !first) {
            return (http::StatusCode::BAD_REQUEST, [(header::CONTENT_TYPE, "text/plain")], "context_length_exceeded".to_string());
        }
        let stream = if !first {
            delta(json!({"content":ANSWER})) + &finish("stop")
        } else if matches!(case, Case::Interrupt|Case::DisabledInterrupt) {
            delta(json!({"content":FIRST})) + "data: {\"error\":{\"message\":\"fixture interruption\"}}\n\n"
        } else {
            delta(json!({"content":FIRST})) + &delta(json!({"tool_calls":[{
                "index":7,"id":"call_7","type":"function","function":{"name":"double","arguments":"{\"value\":21}"}
            }]})) + &finish("tool_calls")
        };
        (http::StatusCode::OK, [(header::CONTENT_TYPE, "text/event-stream")], stream)
    }));
    let (observed, mut hooks) = mpsc::unbounded_channel();
    let mut policies = HookRegistry::new();
    policies.register(Arc::new(Policy { case, observed }));
    let (executed, mut calls) = mpsc::unbounded_channel();
    let mut tools = ToolRegistry::new();
    if case != Case::Interrupt {
        if case == Case::Vision {
            // Reserve the guest name in the registry. This session explicitly
            // selects only double, so the guest tool must remain invisible.
            tools.register(Box::new(RecordedDouble {
                name: "virtual_mac",
                executed: executed.clone(),
            }));
        }
        tools.register(Box::new(RecordedDouble {
            name: "double",
            executed,
        }));
    }
    let (tx, mut events) = mpsc::unbounded_channel();
    let callback: OnEvent = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let active = if matches!(
        case,
        Case::Hidden | Case::Disabled | Case::DisabledInterrupt
    ) {
        vec![]
    } else {
        vec!["double"]
    };
    let context = json!({"_session_key":"fixture-session","_channel":{"surface":"fixture"},"active_tools":active});
    let inbox = Arc::new(tokio::sync::Mutex::new(vec!["check the math".to_string()]));
    use moltis_agents::model::ContentPart;
    let input = if matches!(case, Case::Vision | Case::Legacy) {
        UserContent::Multimodal(vec![
            ContentPart::Text("Double 21".into()),
            ContentPart::Image {
                media_type: "image/png".into(),
                data: PNG.into(),
            },
        ])
    } else if case == Case::TextParts {
        UserContent::Multimodal(vec![ContentPart::Text("Double 21".into())])
    } else {
        UserContent::text("Double 21")
    };
    let run = run_agent_loop_streaming(
        Arc::new(provider),
        &tools,
        "Original",
        &input,
        Some(&callback),
        None,
        Some(context),
        Some(Arc::new(policies)),
        None,
        Some(inbox),
    );
    let result = tokio::select! {
        result = axum::serve(listener, router).into_future() => anyhow::bail!("server stopped {result:?}"),
        result = timeout(Duration::from_secs(5), run) => result?,
    };
    let requests: Vec<_> = std::iter::from_fn(|| bodies.try_recv().ok()).collect();
    let history: Vec<_> = std::iter::from_fn(|| hooks.try_recv().ok()).collect();
    let events: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    if matches!(case, Case::Allow | Case::AfterToolOverflow) {
        let args = calls.try_recv()?;
        assert_eq!(args["value"], 22);
        assert_eq!(args["_session_key"], "fixture-session");
    }
    assert!(
        calls.try_recv().is_err(),
        "unexpected execution for {case:?}"
    );
    let mut expected = vec![BeforeAgentStart, BeforeLLMCall];
    if case == Case::BlockRequest {
        assert!(requests.is_empty());
        assert_eq!(history, expected);
        assert!(
            result
                .err()
                .context("unexpected successful turn")?
                .to_string()
                .contains("request denied")
        );
        return Ok(());
    }
    let first = &requests[0];
    assert_eq!(first["messages"][0]["content"], "Updated instruction");
    if matches!(
        case,
        Case::Hidden | Case::Disabled | Case::DisabledInterrupt
    ) {
        assert!(first.get("tools").is_none());
    }
    if matches!(case, Case::InitialOverflow | Case::AfterToolOverflow) {
        use moltis_agents::runner::AgentRunError;
        let error = result.err().context("unexpected successful turn")?;
        if case == Case::InitialOverflow {
            assert_eq!(requests.len(), 1);
            assert!(matches!(error, AgentRunError::ContextWindowExceeded(_)));
        } else {
            assert_eq!(requests.len(), 2);
            expected.extend([
                AfterLLMCall,
                BeforeToolCall,
                AfterToolCall,
                ToolResultPersist,
                BeforeLLMCall,
            ]);
            // The gateway automatically replays ContextWindowExceeded.
            assert!(matches!(error, AgentRunError::Other(_)));
            assert!(error.to_string().contains("context window"));
        }
        assert_eq!(history, expected);
        return Ok(());
    }
    if !matches!(case, Case::Interrupt | Case::DisabledInterrupt) {
        expected.push(AfterLLMCall);
    }
    if matches!(
        case,
        Case::BlockResponse | Case::Interrupt | Case::DisabledInterrupt
    ) {
        assert_eq!(requests.len(), 1);
        assert_eq!(history, expected);
        let error = result.err().context("unexpected successful turn")?;
        if matches!(case, Case::Interrupt | Case::DisabledInterrupt) {
            let moltis_agents::runner::AgentRunError::Other(error) = error else {
                anyhow::bail!("unexpected error type");
            };
            assert!(
                matches!(
                    error.downcast_ref::<moonkit_harness::Error>(),
                    Some(moonkit_harness::Error::Interrupted(_))
                ),
                "{error:?}"
            );
        } else {
            assert!(error.to_string().contains("response denied"));
        }
        return Ok(());
    }
    let result = result?;
    assert_eq!(result.text, ANSWER);
    assert!(
        result
            .raw_llm_responses
            .iter()
            .any(|event| event["choices"][0]["delta"]["content"] == FIRST)
    );
    assert_eq!(requests.len(), 2);
    if case == Case::Vision {
        for request in &requests {
            assert!(!request["tools"].to_string().contains("virtual_mac"));
            assert_eq!(request["tools"][0]["function"]["name"], "double");
            let parts = &request["messages"][1]["content"];
            assert_eq!(parts[0]["text"], "Double 21");
            assert_eq!(
                parts[1]["image_url"]["url"],
                format!("data:image/png;base64,{PNG}")
            );
        }
    }
    let messages = requests[1]["messages"]
        .as_array()
        .context("missing history")?;
    assert_eq!(messages[0]["content"], "Updated instruction");
    let last = messages.last().context("missing steering note")?;
    assert_eq!(last["role"], "system");
    assert!(
        last["content"]
            .as_str()
            .is_some_and(|s| s.contains("check the math"))
    );
    let persisted = &messages[messages.len() - 2];
    assert_eq!(persisted["role"], "tool");
    let text = persisted["content"].as_str().context("missing result")?;
    assert!(
        !requests[1]["messages"]
            .to_string()
            .contains("fixture-session")
    );
    assert!(text.contains(if case == Case::Allow {
        "filtered"
    } else {
        "unavailable"
    }));
    assert!(!text.contains("44"));
    if !matches!(
        case,
        Case::Hidden | Case::Disabled | Case::DisabledInterrupt
    ) {
        expected.push(BeforeToolCall);
    }
    if case == Case::Allow {
        expected.push(AfterToolCall);
    }
    expected.extend([ToolResultPersist, BeforeLLMCall, AfterLLMCall, AgentEnd]);
    assert_eq!(history, expected);
    let mut output = String::new();
    let mut progress = Vec::new();
    let mut lifecycle = Vec::new();
    for event in events {
        match event {
            RunnerEvent::FinalText(text) => output.push_str(&text),
            RunnerEvent::ProgressText(text) => progress.push(text),
            RunnerEvent::ToolCallStart { .. } => lifecycle.push("start"),
            RunnerEvent::ToolCallEnd { success, .. } => lifecycle.push(if success {
                "ok"
            } else {
                "failed"
            }),
            RunnerEvent::ToolCallRejected { .. } => lifecycle.push("rejected"),
            _ => {},
        }
    }
    assert_eq!(output, format!("{FIRST}{ANSWER}"));
    assert_eq!(progress, [FIRST]);
    match case {
        Case::Allow => assert_eq!(lifecycle, ["start", "ok"]),
        Case::Legacy => assert_eq!(lifecycle, ["start", "failed"]),
        _ => assert_eq!(lifecycle, ["rejected"]),
    }
    Ok(())
}

pub(super) async fn exercise() -> Result<()> {
    for case in [
        Case::Allow,
        Case::Block,
        Case::Hidden,
        Case::Disabled,
        Case::DisabledInterrupt,
        Case::TextParts,
        Case::InvalidEdit,
        Case::BlockRequest,
        Case::BlockResponse,
        Case::Interrupt,
        Case::InitialOverflow,
        Case::AfterToolOverflow,
        Case::Vision,
        Case::Legacy,
    ] {
        scenario(case)
            .await
            .with_context(|| format!("Moltis adapter {case:?}"))?;
    }
    Ok(())
}
