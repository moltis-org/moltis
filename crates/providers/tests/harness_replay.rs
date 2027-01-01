//! Gateway retry contract at the real Moltis streaming runner boundary.
//! ContextWindowExceeded is a request to replay the whole turn after compaction.
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use {
    anyhow::{Context, Result, bail},
    axum::{
        Json, Router,
        body::Body,
        http::{StatusCode, header},
        response::IntoResponse,
        routing::post,
    },
    moltis_agents::{
        model::UserContent,
        runner::{AgentRunError, OnEvent, RunnerEvent, run_agent_loop_streaming},
        tool_registry::{AgentTool, ToolRegistry},
    },
    moltis_config::{ToolMode, schema::WireApi},
    moltis_observability::{Event, ObservationSink, clear_global_sink, set_global_sink},
    moltis_providers::openai::OpenAiProvider,
    serde_json::{Value, json},
    tokio::{net::TcpListener, sync::mpsc, time::timeout},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    CleanOverflow,
    AcceptedOverflow,
    ResponsesOverflow,
    SocketOverflow,
    RateLimitThenEof,
    Unavailable,
    RequestTimeout,
    AfterToolOverflow,
    LocalBudget,
    DeltaOverflow,
    DeltaTransient,
    ReasoningOverflow,
    ResponsesIncomplete,
    ChatEof,
    ResponsesEof,
    BrokenBody,
    PendingTool,
    ToolLength,
    SocketClosed,
}

struct Effects(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl AgentTool for Effects {
    fn name(&self) -> &str {
        "increment"
    }

    fn description(&self) -> &str {
        "Increment the session counter"
    }

    fn parameters_schema(&self) -> Value {
        json!({"type":"object","properties":{"note":{"type":"string"}},"required":["note"]})
    }

    async fn execute(&self, params: Value) -> Result<Value> {
        assert!(params["note"].is_string());
        Ok(json!({"counter": self.0.fetch_add(1, Ordering::SeqCst)+1}))
    }
}

// Sampling must not change the selected runner or make an interrupted turn
// replayable. Track live attempts without an external exporter.
#[derive(Default)]
struct Observations {
    turns: AtomicUsize,
    shared: AtomicUsize,
    tools: AtomicUsize,
}

#[async_trait::async_trait]
impl ObservationSink for Observations {
    fn name(&self) -> &str {
        "replay"
    }

    fn record(&self, event: Event) {
        match event {
            Event::Trace(trace) => {
                self.turns.fetch_add(1, Ordering::Relaxed);
                if trace.metadata.get("runner") == Some(&json!("moonkit")) {
                    self.shared.fetch_add(1, Ordering::Relaxed);
                }
            },
            Event::ObservationEnd(step) if step.name == "increment" => {
                self.tools.fetch_add(1, Ordering::Relaxed);
            },
            _ => {},
        }
    }

    async fn flush(&self, _: Duration) -> Result<()> {
        Ok(())
    }
}

fn frame(value: Value) -> String {
    format!("data: {value}\n\n")
}

fn call(note: &str) -> String {
    frame(json!({"choices":[{"delta":{"tool_calls":[{
        "index":3,"id":"counter-1","type":"function","function":{
            "name":"increment","arguments":json!({"note":note}).to_string()
        }
    }]}}]}))
}

fn uses_responses(failure: Failure) -> bool {
    matches!(
        failure,
        Failure::ResponsesEof | Failure::ResponsesIncomplete | Failure::ResponsesOverflow
    )
}

// A status quoted inside a successful stream is not the request status.
fn in_band_error() -> Value {
    json!({"type":"response.failed","response":{"error":{"message":"HTTP 400: context_length_exceeded"}}})
}

fn broken_response(failure: Failure, mut gate: tokio::sync::watch::Receiver<bool>) -> Body {
    Body::from_stream(async_stream::stream! {
        if matches!(
            failure,
            Failure::AfterToolOverflow | Failure::LocalBudget | Failure::PendingTool | Failure::ToolLength
        ) {
            // A large argument overflows the next prompt even if the result is compacted.
            let note = if failure == Failure::LocalBudget { "x".repeat(3000) } else { "once".into() };
            yield Ok::<String, std::io::Error>(call(&note));
            if failure == Failure::PendingTool {
                return;
            }
            let reason = if failure == Failure::ToolLength { "length" } else { "tool_calls" };
            let end = frame(json!({"choices":[{"delta":{},"finish_reason":reason}]}));
            yield Ok(end + "data: [DONE]\n\n");
            return;
        }
        if failure == Failure::AcceptedOverflow {
            yield Ok(frame(json!({"choices":[{"delta":{},"finish_reason":"context_length_exceeded"}]})));
            return;
        }
        if failure == Failure::ResponsesOverflow {
            yield Ok(frame(in_band_error()));
            return;
        }
        let first = if uses_responses(failure) {
            json!({"type":"response.output_text.delta","delta":"visible"})
        } else if failure == Failure::ReasoningOverflow {
            json!({"choices":[{"delta":{"reasoning_content":"visible"}}]})
        } else {
            json!({"choices":[{"delta":{"content":"visible"}}]})
        };
        yield Ok(frame(first));
        // A delivered callback, rather than a timer, releases the fault.
        if gate.wait_for(|seen| *seen).await.is_err() {
            return;
        }
        match failure {
            Failure::DeltaTransient | Failure::DeltaOverflow | Failure::ReasoningOverflow => {
                let reason = if failure == Failure::DeltaTransient {
                    "HTTP 503"
                } else {
                    "context_length_exceeded"
                };
                yield Ok(frame(json!({"choices":[{"delta":{},"finish_reason":reason}]})));
            },
            Failure::ResponsesIncomplete => {
                yield Ok(frame(json!({"type":"response.incomplete"})) + "data: [DONE]\n\n");
            },
            Failure::BrokenBody => yield Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
            Failure::ChatEof | Failure::ResponsesEof | Failure::RateLimitThenEof => {},
            _ => unreachable!(),
        }
    })
}

fn server(
    failure: Failure,
    count: Arc<AtomicUsize>,
    gate: tokio::sync::watch::Receiver<bool>,
) -> Router {
    let path = if uses_responses(failure) {
        "/v1/responses"
    } else {
        "/v1/chat/completions"
    };
    Router::new().route(
        path,
        post(move |Json(request): Json<Value>| async move {
            let number = count.fetch_add(1, Ordering::SeqCst);
            assert_eq!(request["stream"], true);
            // A proxy can echo provider diagnostics. An ambiguous status
            // cannot authorize replay, even when the body looks retryable.
            if failure == Failure::Unavailable {
                return (StatusCode::SERVICE_UNAVAILABLE, "context_length_exceeded")
                    .into_response();
            }
            if failure == Failure::RequestTimeout {
                return (StatusCode::REQUEST_TIMEOUT, "rate_limit retry_after_ms=1")
                    .into_response();
            }
            if failure == Failure::RateLimitThenEof && number == 0 {
                return (StatusCode::TOO_MANY_REQUESTS, "rate_limit retry_after_ms=1")
                    .into_response();
            }
            if (number != 0 && failure != Failure::RateLimitThenEof)
                || failure == Failure::CleanOverflow
            {
                return (StatusCode::BAD_REQUEST, "context_length_exceeded").into_response();
            }
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                broken_response(failure, gate),
            )
                .into_response()
        }),
    )
}

async fn serve(
    listener: TcpListener,
    failure: Failure,
    count: Arc<AtomicUsize>,
    mut gate: tokio::sync::watch::Receiver<bool>,
) -> Result<()> {
    use {
        futures::{SinkExt, StreamExt},
        tokio_tungstenite::{accept_async, tungstenite::Message},
    };
    if !matches!(failure, Failure::SocketClosed | Failure::SocketOverflow) {
        axum::serve(listener, server(failure, count, gate)).await?;
        bail!("unexpected HTTP server exit");
    }
    let mut socket = accept_async(listener.accept().await?.0).await?;
    let request = socket.next().await.context("missing response.create")??;
    assert_eq!(
        serde_json::from_str::<Value>(request.to_text()?)?["type"],
        "response.create"
    );
    count.fetch_add(1, Ordering::SeqCst);
    if failure == Failure::SocketOverflow {
        socket
            .send(Message::Text(in_band_error().to_string().into()))
            .await?;
        listener.accept().await?;
        bail!("unexpected WebSocket reconnect after in-band context failure")
    }
    let first = json!({"type":"response.output_text.delta","delta":"visible"});
    socket.send(Message::Text(first.to_string().into())).await?;
    gate.wait_for(|seen| *seen).await?;
    for frame in [
        json!({"type":"response.output_item.added","output_index":1,
            "item":{"type":"function_call","call_id":"counter-1","name":"increment"}}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,
            "delta":json!({"note":"once"}).to_string()}),
    ] {
        socket.send(Message::Text(frame.to_string().into())).await?;
    }
    socket.close(None).await?;
    // Keep listening until the client returns, detecting accidental retries.
    listener.accept().await?;
    bail!("unexpected WebSocket reconnect after partial output")
}

async fn scenario(failure: Failure, shared_runner: bool) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let requests = Arc::new(AtomicUsize::default());
    let (released, gate) = tokio::sync::watch::channel(false);
    let key = secrecy::Secret::new("fixture".into());
    let url = format!("http://{}/v1", listener.local_addr()?);
    let provider = if matches!(failure, Failure::SocketClosed | Failure::SocketOverflow) {
        OpenAiProvider::new(key, "test-model".into(), url)
            .with_stream_transport(moltis_config::schema::ProviderStreamTransport::Websocket)
    } else {
        OpenAiProvider::new_with_name(key, "test-model".into(), url, "custom-replay".into())
    };
    let mut provider = provider.with_tool_mode(ToolMode::Native);
    if uses_responses(failure) {
        provider = provider.with_wire_api(WireApi::Responses);
    }
    if failure == Failure::LocalBudget {
        provider = provider
            .with_context_window_overrides(Default::default(), [("test-model".into(), 512)].into());
    }
    let effects = Arc::new(AtomicUsize::default());
    let mut tools = ToolRegistry::new();
    tools.register(Box::new(Effects(effects.clone())));
    let (tx, mut events) = mpsc::unbounded_channel();
    let callback: OnEvent = Box::new(move |event| {
        if matches!(&event, RunnerEvent::TextDelta(text) | RunnerEvent::ThinkingText(text) if text == "visible")
        {
            released.send_replace(true);
        }
        let _ = tx.send(event);
    });
    let prompt = UserContent::text("increment once");
    let turn = run_agent_loop_streaming(
        Arc::new(provider),
        &tools,
        "Test",
        &prompt,
        Some(&callback),
        None,
        None,
        None,
        None,
        None,
    );
    let result = tokio::select! {
        res = serve(listener, failure, requests.clone(),gate) => bail!("unexpected server exit: {res:?}"),
        res = timeout(Duration::from_secs(6),turn) => res?,
    };
    let error = result
        .err()
        .with_context(|| format!("{failure:?} was reported as a success"))?;
    let completed_tool = matches!(failure, Failure::AfterToolOverflow | Failure::LocalBudget);
    assert_eq!(
        requests.load(Ordering::SeqCst),
        if matches!(
            failure,
            Failure::AfterToolOverflow | Failure::RateLimitThenEof
        ) {
            2
        } else {
            1
        },
        "{failure:?}"
    );
    assert_eq!(
        effects.load(Ordering::SeqCst),
        usize::from(completed_tool),
        "{failure:?}"
    );
    let mut text = String::new();
    let mut retries = 0;
    while let Ok(event) = events.try_recv() {
        match event {
            RunnerEvent::TextDelta(delta) | RunnerEvent::ThinkingText(delta) => {
                text.push_str(&delta)
            },
            RunnerEvent::RetryingAfterError { .. } => retries += 1,
            _ => {},
        }
    }
    assert_eq!(
        retries,
        usize::from(failure == Failure::RateLimitThenEof),
        "{failure:?}"
    );
    if failure == Failure::CleanOverflow {
        assert!(
            matches!(error, AgentRunError::ContextWindowExceeded(_)),
            "{error:?}"
        );
        return Ok(());
    }
    let AgentRunError::Other(error) = error else {
        bail!("{failure:?} incorrectly requested full gateway replay after {text:?}");
    };
    assert_eq!(
        error.downcast_ref::<moonkit_harness::Error>().is_some(),
        shared_runner,
        "{failure:?} selected unexpected runner: {error:?}"
    );
    if !completed_tool && let Some(shared) = error.downcast_ref::<moonkit_harness::Error>() {
        assert!(
            matches!(shared, moonkit_harness::Error::Interrupted(_)),
            "{failure:?}: {shared:?}"
        );
    }
    if matches!(
        failure,
        Failure::Unavailable
            | Failure::RequestTimeout
            | Failure::AcceptedOverflow
            | Failure::ResponsesOverflow
            | Failure::SocketOverflow
    ) {
        assert!(text.is_empty());
    } else if !completed_tool && !matches!(failure, Failure::PendingTool | Failure::ToolLength) {
        assert_eq!(text, "visible", "{failure:?}");
    }
    Ok(())
}

#[tokio::test]
async fn only_clean_first_overflow_requests_gateway_replay() -> Result<()> {
    let dir = tempfile::tempdir()?;
    moltis_config::set_config_dir(dir.path().to_owned());
    moltis_config::set_data_dir(dir.path().to_owned());
    for (sampled, custom_policy) in [(false, false), (true, false), (true, true)] {
        if custom_policy {
            std::fs::write(
                dir.path().join("moltis.toml"),
                "[tools]\nagent_loop_detector_strip_tools_on_second_fire = false\n",
            )?;
        }
        let shared_runner = cfg!(feature = "moonkit-runner") && !custom_policy;
        let sink = Arc::new(Observations::default());
        if sampled {
            set_global_sink(sink.clone());
        }
        let failures = [
            Failure::CleanOverflow,
            Failure::AcceptedOverflow,
            Failure::ResponsesOverflow,
            Failure::SocketOverflow,
            Failure::RateLimitThenEof,
            Failure::Unavailable,
            Failure::RequestTimeout,
            Failure::AfterToolOverflow,
            Failure::LocalBudget,
            Failure::DeltaOverflow,
            Failure::DeltaTransient,
            Failure::ReasoningOverflow,
            Failure::ResponsesIncomplete,
            Failure::ChatEof,
            Failure::ResponsesEof,
            Failure::BrokenBody,
            Failure::PendingTool,
            Failure::ToolLength,
            Failure::SocketClosed,
        ];
        for failure in failures {
            scenario(failure, shared_runner).await.with_context(|| {
                format!("sampled={sampled}, custom_policy={custom_policy}, {failure:?}")
            })?;
        }
        clear_global_sink();
        let traces = usize::from(sampled) * failures.len();
        assert_eq!(sink.turns.load(Ordering::Relaxed), traces);
        assert_eq!(
            sink.shared.load(Ordering::Relaxed),
            traces * usize::from(shared_runner)
        );
        assert_eq!(sink.tools.load(Ordering::Relaxed), usize::from(sampled) * 2);
    }
    Ok(())
}
