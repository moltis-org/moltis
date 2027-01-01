//! Background completion attempts with actual loopback clients. The local
//! observation sink exercises payload-disabled recording on both runners.
use std::{sync::Arc, time::Duration};

use {
    anyhow::{Context, Result, bail},
    axum::{
        Json, Router,
        extract::Path,
        http::{StatusCode, header},
        response::IntoResponse,
        routing::post,
    },
    moltis_agents::{
        model::{LlmProvider, UserContent},
        provider_chain::ProviderCircuits,
        runner::{AgentRunError, OnEvent, run_agent_loop_with_context},
        tool_registry::ToolRegistry,
    },
    moltis_observability::{
        Event, Level, ObservationKind, ObservationSink, clear_global_sink, set_global_sink,
    },
    moltis_providers::openai::OpenAiProvider,
    serde_json::{Value, json},
    tokio::{net::TcpListener, sync::mpsc, time::timeout},
};

struct Sink(mpsc::UnboundedSender<Event>);
#[async_trait::async_trait]
impl ObservationSink for Sink {
    fn name(&self) -> &str {
        "private-completions"
    }

    fn record(&self, event: Event) {
        let _ = self.0.send(event);
    }

    async fn flush(&self, _: Duration) -> Result<()> {
        Ok(())
    }
}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        clear_global_sink();
    }
}

fn response(route: &str) -> axum::response::Response {
    match route {
        "busy" => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "90")],
            "secret-busy",
        )
            .into_response(),
        "ambiguous" => (StatusCode::BAD_GATEWAY, "HTTP 429: secret-failure").into_response(),
        "overflow" => (
            StatusCode::BAD_REQUEST,
            "context_length_exceeded: secret-failure",
        )
            .into_response(),
        "broken" => (
            [(header::CONTENT_TYPE, "application/json")],
            "{\"choices\":[",
        )
            .into_response(),
        _ => Json(json!({
            "choices":[{"message":{"role":"assistant","content":"secret-output",
                "reasoning_content":"secret-thinking"},"finish_reason":"stop"}],
            "usage":{"prompt_tokens":12,"completion_tokens":4}
        }))
        .into_response(),
    }
}

#[tokio::test]
async fn completions_preserve_attempt_scope_cooldown_and_capture_settings() -> Result<()> {
    let root = tempfile::tempdir()?;
    moltis_config::set_config_dir(root.path().to_owned());
    moltis_config::set_data_dir(root.path().to_owned());
    std::fs::write(
        root.path().join("moltis.toml"),
        "[instrumentation.langfuse]\ncapture_input = false\ncapture_output = false\ncapture_tool_io = false\n",
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (tx, mut posted) = mpsc::unbounded_channel();
    let router = Router::new().route(
        "/{route}/v1/chat/completions",
        post(
            move |Path(route): Path<String>, Json(body): Json<Value>| async move {
                assert_ne!(body["stream"], true);
                assert!(body.get("tools").is_none());
                assert!(body["messages"].to_string().contains("secret-input"));
                let _ = tx.send(route.clone());
                response(&route)
            },
        ),
    );
    let provider = |route: &str| -> Arc<dyn LlmProvider> {
        Arc::new(OpenAiProvider::new_with_name(
            secrecy::Secret::new("secret-credential".into()),
            "same".into(),
            format!("http://{addr}/{route}/v1"),
            route.into(),
        ))
    };
    let (events, mut recorded) = mpsc::unbounded_channel();
    set_global_sink(Arc::new(Sink(events)));
    let _reset = Reset;
    let drive = async {
        let circuits = ProviderCircuits::default();
        let busy = provider("busy");
        let backup = provider("next");
        let tools = ToolRegistry::new();
        let input = UserContent::text("secret-input");
        let cb: OnEvent = Box::new(|_| {});
        for route in [
            "busy",
            "cooldown",
            "ambiguous",
            "overflow",
            "broken",
            "callback",
        ] {
            let primary = match route {
                "busy" | "cooldown" => busy.clone(),
                _ => provider(route),
            };
            let chain = Arc::new(circuits.chain(vec![primary, backup.clone()]));
            let result = run_agent_loop_with_context(
                chain.clone(),
                &tools,
                "system",
                &input,
                (route == "callback").then_some(&cb),
                None,
                Some(json!({"tool_choice":{"type":"none"},"_session_key":"fixture"})),
                None,
                None,
            )
            .await;
            let success = matches!(route, "busy" | "cooldown" | "callback");
            if success {
                let run = result?;
                assert_eq!(run.text, "secret-output");
                assert_eq!(
                    (
                        run.request_usage.input_tokens,
                        run.request_usage.output_tokens
                    ),
                    (12, 4)
                );
                assert_eq!(
                    chain.active_destination().0,
                    if route == "callback" {
                        "callback"
                    } else {
                        "next"
                    }
                );
            } else {
                assert!(result.is_err());
                assert_eq!(
                    matches!(result, Err(AgentRunError::ContextWindowExceeded(_))),
                    route == "overflow"
                );
            }
            let attempts = std::iter::from_fn(|| posted.try_recv().ok()).collect::<Vec<_>>();
            let expected = match route {
                "busy" => vec!["busy", "next"],
                "cooldown" => vec!["next"],
                _ => vec![route],
            };
            assert_eq!(attempts, expected);
            let mut spans = Vec::new();
            let mut traces = 0;
            while let Ok(event) = recorded.try_recv() {
                match event {
                    Event::Trace(t) => {
                        traces += 1;
                        assert!(!serde_json::to_string(&t)?.contains("secret-"));
                        assert!(t.input.is_none() && t.output.is_none());
                        assert_eq!(t.metadata.contains_key("error"), !success);
                        assert_eq!(
                            t.metadata.get("runner") == Some(&json!("moonkit")),
                            cfg!(feature = "moonkit-runner") && route != "callback"
                        );
                        assert_eq!(
                            t.metadata["provider"],
                            expected.last().context("no attempts")?.to_string()
                        );
                    },
                    Event::ObservationEnd(step) => {
                        assert!(!serde_json::to_string(&step)?.contains("secret-"));
                        assert_eq!(step.kind, ObservationKind::Generation);
                        assert!(step.input.is_none() && step.output.is_none());
                        assert!(step.completion_start_time.is_none());
                        assert_eq!(step.model_parameters["tool_choice"], json!({"type":"none"}));
                        assert_eq!(
                            step.level == Level::Error,
                            !success || step.name == "busy/same"
                        );
                        if step.name == "busy/same" {
                            assert_eq!(
                                step.status_message.as_deref(),
                                Some("provider request failed (HTTP 429)")
                            );
                        }
                        spans.push(step.name);
                    },
                    _ => {},
                }
            }
            assert_eq!(traces, 1);
            assert_eq!(
                spans,
                expected
                    .iter()
                    .map(|route| format!("{route}/same"))
                    .collect::<Vec<_>>()
            );
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        r=axum::serve(listener,router).into_future()=>bail!("fixture exited: {r:?}"),
        r=timeout(Duration::from_secs(10),drive)=>r?,
    }
}
