//! Observe the actual gateway, including a synchronous background completion
//! inside the shipped spawn tool. All model traffic stays on loopback.
use {
    super::*,
    axum::{
        Json, Router,
        body::Body,
        http::{StatusCode, header},
        response::IntoResponse,
        routing::post,
    },
    futures::{StreamExt, stream},
    moltis_observability::{
        Event, Level, ObservationKind, ObservationSink, clear_global_sink, set_global_sink,
    },
    std::convert::Infallible,
    tokio::sync::oneshot,
};

pub(super) const TASK: &str = "Return the local fixture outcome.";
const CHILD: &str = "Background result.";
const FIRST: &str = "Received ";
const FINAL: &str = "Received the result.";
const PRIVATE: &str = "private-p5-sentinel";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Plain,
    AbortPlain,
    Complete,
    AbortComplete,
    Failure,
    StreamOnly,
    DisabledTool,
    Lazy,
}

impl Mode {
    fn child(self) -> bool {
        matches!(self, Self::Complete | Self::AbortComplete)
    }

    fn abort(self) -> bool {
        matches!(self, Self::AbortPlain | Self::AbortComplete)
    }
}

pub(super) struct Sink(pub(super) mpsc::UnboundedSender<Event>);

#[async_trait::async_trait]
impl ObservationSink for Sink {
    fn name(&self) -> &str {
        "gateway-local-observer"
    }

    fn record(&self, event: Event) {
        let _ = self.0.send(event);
    }

    async fn flush(&self, _: Duration) -> Result<()> {
        Ok(())
    }
}

pub(super) struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        clear_global_sink();
    }
}

struct Request {
    body: Value,
    gate: oneshot::Sender<()>,
}

fn router(mode: Mode, posted: mpsc::UnboundedSender<Request>) -> Router {
    Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| async move { respond(mode, posted, body) }),
    )
}

fn respond(
    mode: Mode,
    posted: mpsc::UnboundedSender<Request>,
    body: Value,
) -> axum::response::Response {
    let streaming = body["stream"] == true;
    let followup = body["messages"]
        .as_array()
        .is_some_and(|rows| rows.iter().any(|row| row["role"] == "tool"));
    let (gate, wait) = oneshot::channel();
    let _ = posted.send(Request { body, gate });
    if mode == Mode::Failure {
        return (StatusCode::BAD_GATEWAY, format!("{PRIVATE} HTTP 429")).into_response();
    }
    if !streaming {
        let result = json!({"choices":[{"message":{"role":"assistant","content":CHILD,"reasoning_content":PRIVATE},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":11,"completion_tokens":3}});
        let body = Body::from_stream(stream::once(async move {
            let _ = wait.await;
            Ok::<_, Infallible>(result.to_string())
        }));
        return ([(header::CONTENT_TYPE, "application/json")], body).into_response();
    }
    let headers = [(header::CONTENT_TYPE, "text/event-stream")];
    if (mode.child() || matches!(mode, Mode::DisabledTool | Mode::Lazy)) && !followup {
        let (name, args) = if mode == Mode::Lazy {
            ("tool_search", json!({"name":"exec"}))
        } else if mode.child() {
            (
                "spawn_agent",
                json!({"task":TASK,"tool_choice":{"type":"none"}}),
            )
        } else {
            ("exec", json!({"command":endpoint::COMMAND}))
        };
        let event = json!({"choices":[{"index":0,"delta":{"tool_calls":[{
                "index":0, "id":"private-p5-sentinel-call", "type":"function","thought_signature":PRIVATE,
                "function":{"name":name,"arguments":args.to_string()}
            }]},"finish_reason":"tool_calls"}]});
        return (headers, format!("data: {event}\n\ndata: [DONE]\n\n")).into_response();
    }
    let start = json!({"choices":[{"index":0,"delta":{"content":FIRST}}]});
    let end = json!({"choices":[{"index":0,"delta":{"content":"the result."},"finish_reason":"stop"}],
                     "usage":{"prompt_tokens":19,"completion_tokens":6,"completion_tokens_details":{"reasoning_tokens":2}}});
    let thinking = json!({"choices":[{"index":0,"delta":{"reasoning_content":PRIVATE}}]});
    let stream = stream::once(async move { Ok::<_, Infallible>(format!("data: {start}\n\n")) })
        .chain(stream::once(async move {
            let _ = wait.await;
            Ok(format!(
                "data: {thinking}\n\ndata: {end}\n\ndata: [DONE]\n\n"
            ))
        }));
    (headers, Body::from_stream(stream)).into_response()
}

fn verify_events(mode: Mode, sampled: bool, records: Vec<Event>) -> Result<()> {
    if !sampled || mode == Mode::StreamOnly {
        assert!(records.is_empty(), "unexpected trace");
        return Ok(());
    }
    let mut traces = Vec::new();
    let mut generations = Vec::new();
    let mut tools = 0;
    for record in records {
        match record {
            Event::Trace(trace) => {
                assert!(!serde_json::to_string(&trace)?.contains(PRIVATE));
                traces.push(trace);
            },
            Event::ObservationEnd(step) => {
                assert!(
                    !serde_json::to_string(&step)?.contains(PRIVATE),
                    "private observation: {:?}",
                    step.kind
                );
                match step.kind {
                    ObservationKind::Generation => generations.push(step),
                    ObservationKind::Tool => {
                        if mode == Mode::Lazy {
                            assert_eq!(step.name, "tool_search");
                            assert_eq!(step.level, Level::Default);
                        } else if mode == Mode::DisabledTool {
                            assert_eq!(step.name, "exec");
                            assert_eq!(step.level, Level::Error);
                        } else {
                            assert_eq!(step.name, "spawn_agent");
                            assert_eq!(step.level == Level::Error, mode.abort());
                            if mode.abort() {
                                assert!(
                                    step.status_message
                                        .as_deref()
                                        .is_some_and(|v| v.contains("cancel"))
                                );
                                assert!(step.output.is_none());
                            }
                        }
                        tools += 1;
                    },
                    _ => {},
                }
            },
            _ => {},
        }
    }
    assert_eq!(
        traces.len(),
        if mode.child() {
            2
        } else {
            1
        }
    );
    assert_eq!(
        tools,
        usize::from(mode.child() || matches!(mode, Mode::DisabledTool | Mode::Lazy))
    );
    assert_eq!(generations.len(), match mode {
        Mode::Complete => 3,
        Mode::AbortComplete | Mode::DisabledTool | Mode::Lazy => 2,
        _ => 1,
    });
    let shared = traces
        .iter()
        .filter(|t| t.metadata.get("runner") == Some(&json!("moonkit")))
        .count();
    assert_eq!(
        shared,
        usize::from(cfg!(feature = "moonkit-runner") && mode != Mode::Lazy) * traces.len(),
        "wrong runner for {mode:?}"
    );
    let mut errors = 0;
    for step in generations {
        assert_eq!(
            step.model.as_deref(),
            Some(format!("{PROVIDER}::{MODEL}").as_str())
        );
        let trace = traces
            .iter()
            .find(|t| t.id == step.trace_id)
            .context("orphan generation")?;
        let child = trace.input.as_ref() == Some(&json!(TASK));
        if step.level == Level::Error {
            errors += 1;
            assert!(trace.metadata.contains_key("error"));
            if mode == Mode::Failure {
                assert_eq!(
                    step.status_message.as_deref(),
                    Some("provider request failed (HTTP 502)")
                );
            }
            if mode.abort() {
                assert!(
                    step.status_message
                        .as_deref()
                        .is_some_and(|s| s.contains("cancel"))
                );
                assert_eq!(mode.child(), child);
            }
            continue;
        }
        assert_eq!(step.level, Level::Default);
        assert_eq!(step.completion_start_time.is_some(), !child);
        let usage = step.usage.context("missing usage")?;
        if child {
            assert_eq!((usage.input, usage.output), (11, 3));
            assert_eq!(step.output.context("no completion output")?["text"], CHILD);
        } else if step.metadata.get("tool_calls").is_none() {
            assert_eq!((usage.input, usage.output, usage.reasoning), (19, 6, 2));
            assert_eq!(step.output.context("no stream output")?["text"], FINAL);
            assert_eq!(step.metadata.get("finish_reason"), Some(&json!("stop")));
        }
    }
    assert_eq!(errors, usize::from(mode.abort() || mode == Mode::Failure));
    Ok(())
}

async fn scenario(mode: Mode, sampled: bool) -> Result<()> {
    let root = tempfile::tempdir()?;
    moltis_config::set_config_dir(root.path().to_owned());
    moltis_config::set_data_dir(root.path().to_owned());
    if mode == Mode::Lazy {
        std::fs::write(
            root.path().join("moltis.toml"),
            "[tools]\nregistry_mode = \"lazy\"\n",
        )?;
    }
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let backup = TcpListener::bind("127.0.0.1:0").await?;
    let (observed, _hooks) = mpsc::unbounded_channel();
    let mut gateway = Gateway::with_completion_tool(
        &listener,
        &backup,
        Policy {
            decision: Case::Allow,
            observed,
        },
        root.path(),
        mode.child(),
    )
    .await?;
    let mut writer = client(&gateway.state, scopes::WRITE).await?;
    let (observations, mut events) = mpsc::unbounded_channel();
    let _reset = Reset;
    if sampled {
        set_global_sink(Arc::new(Sink(observations)));
    }
    let (requests, mut posted) = mpsc::unbounded_channel::<Request>();
    let mut params = json!({"_session_key":SESSION,"text":"Check the local result.","model":format!("{PROVIDER}::{MODEL}")});
    if mode.child() {
        params["active_tools"] = json!(["spawn_agent"]);
    } else if mode != Mode::Lazy {
        params["tool_choice"] = json!({"type":"none"});
    }
    if mode == Mode::StreamOnly {
        params["stream_only"] = true.into();
    }
    let drive =
        async {
            let response = gateway.rpc(scopes::WRITE, "chat.send", params).await;
            ensure!(response.ok, "send failed {:?}", response.error);
            let id = response.payload.context("missing start")?["runId"].clone();
            let mut request = posted.recv().await.context("no stream request")?;
            assert_eq!(request.body["stream"], true);
            assert_eq!(request.body["model"], MODEL);
            if mode.child() {
                assert_eq!(request.body["tools"][0]["function"]["name"], "spawn_agent");
                request = posted.recv().await.context("no background request")?;
                assert_ne!(request.body["stream"], true);
                assert!(request.body["messages"].to_string().contains(TASK));
                assert!(request.body.get("tools").is_none());
                if !mode.abort() {
                    request
                        .gate
                        .send(())
                        .map_err(|_| anyhow::anyhow!("background disconnected"))?;
                    request = posted.recv().await.context("no follow-up request")?;
                    assert_eq!(request.body["stream"], true);
                    assert!(request.body["messages"].to_string().contains(CHILD));
                }
            } else if mode == Mode::Lazy {
                let schemas = request.body["tools"]
                    .as_array()
                    .context("missing lazy tools")?;
                assert_eq!(schemas.len(), 1);
                assert_eq!(schemas[0]["function"]["name"], "tool_search");
                request = posted.recv().await.context("no activation response")?;
                let schemas = request.body["tools"]
                    .as_array()
                    .context("missing activated tools")?;
                assert!(
                    schemas
                        .iter()
                        .any(|schema| schema["function"]["name"] == "exec")
                );
            } else {
                assert!(request.body.get("tools").is_none());
            }
            if mode == Mode::DisabledTool {
                request = posted.recv().await.context("no rejection response")?;
                assert!(request.body.get("tools").is_none());
                let rows = request.body["messages"].as_array().context("history")?;
                assert!(rows.iter().any(
                    |row| row["role"] == "tool" && row["content"].to_string().contains("error")
                ));
            }
            let mut rejected = false;
            let mut gate = Some(request.gate);
            let mut abort_now = mode == Mode::AbortComplete;
            let mut fragments = String::new();
            loop {
                if abort_now {
                    abort_now = false;
                    let response = gateway
                        .rpc(scopes::WRITE, "chat.abort", json!({"runId":id}))
                        .await;
                    assert_eq!(response.payload.context("missing abort")?["aborted"], true);
                    gate.as_mut().context("missing gate")?.closed().await;
                }
                let frame: Value =
                    serde_json::from_str(&writer.recv().await.context("writer closed")?)?;
                if frame["event"] != "chat" {
                    continue;
                }
                let payload = &frame["payload"];
                match payload["state"].as_str() {
                    Some("delta") => {
                        let text = payload["text"].as_str().context("no delta")?;
                        fragments.push_str(text);
                        if mode == Mode::AbortPlain {
                            assert_eq!(text, FIRST);
                            abort_now = true;
                        } else if let Some(gate) = gate.take() {
                            assert_eq!(text, FIRST);
                            gate.send(())
                                .map_err(|_| anyhow::anyhow!("stream closed"))?;
                        }
                    },
                    Some("tool_call_start") => assert_ne!(mode, Mode::DisabledTool),
                    Some("tool_call_end") if mode == Mode::DisabledTool => {
                        assert_eq!(payload["success"], false);
                        assert_eq!(payload["rejected"], true);
                        assert!(!rejected);
                        rejected = true;
                    },
                    Some("aborted") => {
                        assert!(mode.abort());
                        break;
                    },
                    Some("final") => {
                        assert!(!mode.abort());
                        assert_eq!(payload["text"], FINAL);
                        assert_eq!(fragments, FINAL);
                        break;
                    },
                    Some("error") => {
                        assert_eq!(mode, Mode::Failure);
                        break;
                    },
                    Some("retrying" | "auto_compact") => anyhow::bail!("unexpected replay"),
                    _ => {},
                }
            }
            assert_eq!(rejected, mode == Mode::DisabledTool);
            assert!(posted.try_recv().is_err());
            assert!(gateway.approvals.pending_ids().await.is_empty());
            Ok::<_, anyhow::Error>(())
        };
    tokio::select! {
        result=axum::serve(listener,router(mode,requests)).into_future()=>anyhow::bail!("fixture stopped {result:?}"),
        result=drive=>result?,
    }
    assert!(gateway.completed.try_recv().is_err());
    assert!(moltis_observability::wait_for_active_turns(Duration::from_secs(2)).await);
    verify_events(
        mode,
        sampled,
        std::iter::from_fn(|| events.try_recv().ok()).collect(),
    )?;
    let rows = gateway.store.read(SESSION).await?;
    if mode == Mode::AbortPlain {
        assert_eq!(rows.last().context("missing partial")?["content"], FIRST);
    }
    if mode.abort() || mode == Mode::Failure {
        assert!(!rows.iter().any(|row| row["content"] == FINAL));
    }
    Ok(())
}

pub(super) async fn run() -> Result<()> {
    for sampled in [false, true] {
        for mode in [
            Mode::Plain,
            Mode::AbortPlain,
            Mode::Complete,
            Mode::AbortComplete,
            Mode::Failure,
            Mode::StreamOnly,
            Mode::DisabledTool,
            Mode::Lazy,
        ] {
            eprintln!("gateway recording {mode:?}, sampled={sampled}");
            timeout(Duration::from_secs(10), scenario(mode, sampled))
                .await
                .with_context(|| format!("gateway stalled in {mode:?}, sampled={sampled}"))??;
        }
    }
    Ok(())
}
