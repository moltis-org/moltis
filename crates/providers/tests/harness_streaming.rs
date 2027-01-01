//! Exercise the public registry, HTTP client, SSE parser, and agent loop together.
//! The loopback server cannot finish a response until the runner publishes text.
use std::{convert::Infallible, time::Duration};

use {
    anyhow::{Context, Result, ensure},
    axum::{
        Json, Router,
        body::Body,
        http::{HeaderMap, header},
        routing::{get, post},
    },
    moltis_agents::{
        model::{ChatMessage, ToolCall, Usage, UserContent},
        runner::{OnEvent, RunnerEvent, run_agent_loop_streaming},
        tool_registry::{AgentTool, ToolRegistry},
    },
    moltis_config::schema::ProvidersConfig,
    moltis_providers::{ProviderRegistry, fetch_discoverable_models},
    serde_json::{Value, json},
    tokio::{
        net::TcpListener,
        sync::{mpsc, oneshot},
        time::timeout,
    },
};

const FIRST: &str = "Checking ";
const AFTER_TOOL: &str = "The result ";
const ANSWER: &str = "is 42, obtained by doubling the input value.";
const MODEL: &str = "fixture-chat";
const INSTANCE: &str = "custom-loopback";

struct Double;

#[async_trait::async_trait]
impl AgentTool for Double {
    fn name(&self) -> &str {
        "double"
    }

    fn description(&self) -> &str {
        "Double an integer"
    }

    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{"value":{"type":"integer"}},"required":["value"]})
    }

    async fn execute(&self, params: Value) -> Result<Value> {
        Ok(json!({"product": 2 * params["value"].as_i64().context("incomplete argument")?}))
    }
}

struct Request {
    body: Value,
    release: oneshot::Sender<String>,
}

fn delta(value: Value) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"index":0,"delta":value}]})
    )
}

fn finish(reason: &str) -> String {
    let end = json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]});
    let usage = json!({"choices":[], "usage":{
        "prompt_tokens":13,"prompt_tokens_details":{"cached_tokens":3},"completion_tokens":7
    }});
    format!("data: {end}\n\ndata: {usage}\n\ndata: [DONE]\n\n")
}

fn endpoint(requests: mpsc::Sender<Request>) -> Router {
    Router::new()
        .route("/v1/models", get(|headers: HeaderMap| async move {
            assert_eq!(headers[header::AUTHORIZATION], "Bearer fixture");
            Json(json!({"data":[{"id":MODEL},{"id":MODEL},{"id":"text-embedding-3-small"}]}))
        }))
        .route("/v1/chat/completions", post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers[header::AUTHORIZATION], "Bearer fixture");
            let first = if body["messages"].as_array().and_then(|m| m.last()).is_some_and(|m| m["role"] == "tool") {
                AFTER_TOOL
            } else {
                FIRST
            };
            let include_reasoning = first == AFTER_TOOL || body.get("tools").is_none();
            let (release, released) = oneshot::channel();
            let stream = async_stream::stream! {
                if requests.send(Request { body, release }).await.is_err() {
                    return;
                }
                let mut head = delta(json!({"content":first})).into_bytes();
                let mut tail = Vec::new();
                if include_reasoning {
                    // Split both the reasoning tag and a UTF-8 scalar. The gate prevents
                    // the transport from coalescing the two halves in one read.
                    head.extend(delta(json!({"content":"<thi"})).bytes());
                    let frame = delta(json!({"content":"nk>✓ verified</th"}));
                    let split = frame.find('✓').unwrap_or_else(|| panic!("missing marker")) + 1;
                    head.extend_from_slice(&frame.as_bytes()[..split]);
                    tail.extend_from_slice(&frame.as_bytes()[split..]);
                }
                yield Ok::<_, Infallible>(head);
                if let Ok(rest) = released.await {
                    tail.extend(rest.bytes());
                    yield Ok(tail);
                }
            };
            ([(header::CONTENT_TYPE,"text/event-stream")], Body::from_stream(stream))
        }))
}

async fn drive(
    with_tools: bool,
    mut requests: mpsc::Receiver<Request>,
    mut events: mpsc::UnboundedReceiver<RunnerEvent>,
) -> Result<()> {
    for iteration in 0..=usize::from(with_tools) {
        let Request { body, release } = requests.recv().await.context("missing request")?;
        assert_eq!(body["model"], MODEL);
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"]["include_usage"], true);
        if with_tools {
            let function = &body["tools"][0]["function"];
            assert_eq!(function["name"], "double");
            assert_eq!(
                function["parameters"]["properties"]["value"]["type"],
                "integer"
            );
        } else {
            assert!(body.get("tools").is_none());
        }
        if iteration == 1 {
            let messages = body["messages"].as_array().context("missing messages")?;
            let result = messages.last().context("missing result")?;
            assert_eq!(result["role"], "tool");
            assert_eq!(result["tool_call_id"], "call_7");
            assert!(result["content"].as_str().is_some_and(|s| s.contains("42")));
            let call = &messages[messages.len() - 2]["tool_calls"][0];
            assert_eq!(call["id"], "call_7");
            assert_eq!(call["function"]["name"], "double");
        }

        let expected = if iteration == 0 {
            FIRST
        } else {
            AFTER_TOOL
        };
        loop {
            match events
                .recv()
                .await
                .context("runner stopped before first delta")?
            {
                RunnerEvent::TextDelta(text) => {
                    assert_eq!(text, expected);
                    break;
                },
                RunnerEvent::ToolCallStart { .. } | RunnerEvent::ToolCallRejected { .. } => {
                    anyhow::bail!("tool dispatched before first delta")
                },
                _ => {},
            }
        }
        let requesting_tool = with_tools && iteration == 0;
        let tail = if requesting_tool {
            delta(
                json!({"tool_calls":[{"index":7,"id":"call_7","type":"function",
                "function":{"name":"double","arguments":"{\"value\":2"}}]}),
            ) + &delta(json!({"tool_calls":[{"index":7,"function":{"arguments":"1}"}}]}))
                + &finish("tool_calls")
        } else {
            delta(json!({"content":"ink>"})) + &delta(json!({"content":ANSWER})) + &finish("stop")
        };
        ensure!(release.send(tail).is_ok(), "response dropped at gate");
        if requesting_tool {
            loop {
                match events.recv().await.context("runner stopped during tool")? {
                    RunnerEvent::ToolCallStart { id, arguments, .. } => {
                        assert_eq!(id, "call_7");
                        assert_eq!(arguments["value"], 21);
                        break;
                    },
                    RunnerEvent::ProgressText(text) => assert_eq!(text, FIRST),
                    RunnerEvent::ToolCallRejected { error, .. } => anyhow::bail!("{error}"),
                    _ => {},
                }
            }
            match events.recv().await.context("missing tool result")? {
                RunnerEvent::ToolCallEnd { id, success, .. } => {
                    assert_eq!(id, "call_7");
                    assert!(success);
                },
                event => anyhow::bail!("expected tool result, got {event:?}"),
            }
        }
    }
    let mut remaining = String::new();
    let mut reasoning = None;
    while let Some(event) = events.recv().await {
        match event {
            RunnerEvent::TextDelta(text) => remaining.push_str(&text),
            RunnerEvent::ThinkingText(text) => reasoning = Some(text),
            _ => {},
        }
    }
    assert_eq!(remaining, ANSWER);
    assert_eq!(reasoning.as_deref(), Some("✓ verified"));
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
struct Report {
    text: String,
    iterations: usize,
    tool_calls_made: usize,
    request_usage: Usage,
    usage: Usage,
}

async fn moltis_turn(
    base_url: &str,
    tools: ToolRegistry,
    tx: mpsc::UnboundedSender<RunnerEvent>,
) -> Result<Report> {
    let config: ProvidersConfig = serde_json::from_value(json!({
        "offered":[INSTANCE], (INSTANCE):{"api_key":"fixture","base_url":base_url,"tool_mode":"native"}
    }))?;
    let env = Default::default();
    let found = fetch_discoverable_models(&config, &env, Some(INSTANCE)).await;
    let mut registry = ProviderRegistry::empty();
    registry.register_rediscovered_models(&config, &env, &found);
    assert_eq!(
        registry.register_rediscovered_models(&config, &env, &found),
        0
    );
    let provider = registry
        .get(&format!("{INSTANCE}::{MODEL}"))
        .context("discovery failed")?;
    assert!(registry.get("text-embedding-3-small").is_none());
    assert_eq!(provider.name(), INSTANCE);
    assert_eq!(provider.id(), format!("{INSTANCE}::{MODEL}"));
    run_moltis(provider, tools, tx).await
}

fn registry(with_tools: bool) -> ToolRegistry {
    let mut tools = ToolRegistry::new();
    if with_tools {
        tools.register(Box::new(Double));
    }
    tools
}

async fn run_moltis(
    provider: std::sync::Arc<dyn moltis_agents::model::LlmProvider>,
    tools: ToolRegistry,
    tx: mpsc::UnboundedSender<RunnerEvent>,
) -> Result<Report> {
    let callback: OnEvent = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let result = run_agent_loop_streaming(
        provider,
        &tools,
        "Use arithmetic.",
        &UserContent::text("Double 21"),
        Some(&callback),
        None,
        None,
        None,
        None,
        None,
    )
    .await?;
    Ok(Report {
        text: result.text,
        iterations: result.iterations,
        tool_calls_made: result.tool_calls_made,
        request_usage: result.request_usage,
        usage: result.usage,
    })
}

#[cfg(feature = "moonkit-runner")]
#[path = "harness_streaming/adapter.rs"]
mod adapter;
#[path = "harness_streaming/moonkit.rs"]
mod moonkit;
#[path = "harness_streaming/websocket.rs"]
mod websocket;

#[derive(Clone, Copy)]
enum Backend {
    Moltis,
    Moonkit,
}

async fn exercise(with_tools: bool, backend: Backend) -> Result<Report> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}/v1", listener.local_addr()?);
    let (send, requests) = mpsc::channel(1);
    let server = axum::serve(listener, endpoint(send));
    let run = async {
        let tools = registry(with_tools);
        let (tx, events) = mpsc::unbounded_channel();
        let client = async move {
            match backend {
                Backend::Moonkit => moonkit::turn(&base_url, tools, tx).await,
                Backend::Moltis => moltis_turn(&base_url, tools, tx).await,
            }
        };
        let (result, ()) = tokio::try_join!(client, drive(with_tools, requests, events))?;
        let prefix = if with_tools {
            AFTER_TOOL
        } else {
            FIRST
        };
        assert_eq!(result.text, format!("{prefix}{ANSWER}"));
        assert_eq!(result.tool_calls_made, usize::from(with_tools));
        assert_eq!(result.iterations, 1 + usize::from(with_tools));
        assert_eq!(result.request_usage.input_tokens, 10);
        assert_eq!(result.request_usage.output_tokens, 7);
        assert_eq!(result.request_usage.cache_read_tokens, 3);
        let calls = result.iterations as u32;
        assert_eq!(result.usage.input_tokens, 10 * calls);
        assert_eq!(result.usage.output_tokens, 7 * calls);
        assert_eq!(result.usage.cache_read_tokens, 3 * calls);
        Ok(result)
    };
    tokio::select! {
        result = server.into_future() => anyhow::bail!("loopback server stopped: {result:?}"),
        result = timeout(Duration::from_secs(10), run) => result.context("buffered or stalled stream")?,
    }
}

#[tokio::test]
async fn progressive_plain_and_tool_turns() -> Result<()> {
    // Config directory overrides are process-wide. Keep them in one integration test.
    let dir = tempfile::tempdir()?;
    moltis_config::set_config_dir(dir.path().to_owned());
    moltis_config::set_data_dir(dir.path().to_owned());
    #[cfg(feature = "moonkit-runner")]
    adapter::exercise().await?;
    for with_tools in [false, true] {
        let reference = exercise(with_tools, Backend::Moltis).await?;
        let shared = exercise(with_tools, Backend::Moonkit).await?;
        assert_eq!(reference, shared);
        let reference = websocket::exercise(with_tools, Backend::Moltis).await?;
        let shared = websocket::exercise(with_tools, Backend::Moonkit).await?;
        assert_eq!(reference, shared);
    }
    Ok(())
}
