//! The first response and the continuation must share the pooled socket.
use {
    futures::{SinkExt, StreamExt},
    moltis_config::schema::ProviderStreamTransport,
    moltis_providers::openai::OpenAiProvider,
    tokio_tungstenite::{accept_async, tungstenite::Message},
};

use super::*;

fn frame(value: Value) -> Message {
    Message::Text(value.to_string().into())
}

async fn serve(
    listener: TcpListener,
    with_tools: bool,
    backend: Backend,
    mut events: mpsc::UnboundedReceiver<RunnerEvent>,
) -> Result<()> {
    let mut socket = accept_async(listener.accept().await?.0).await?;
    for index in 0..=usize::from(with_tools) {
        let request = socket.next().await.context("missing response.create")??;
        let request: Value = serde_json::from_str(request.to_text()?)?;
        assert_eq!(request["type"], "response.create");
        // Lumen in Moltis keeps the Moltis client. Running Lumen directly
        // with Moonkit's transport uses a flat Responses WebSocket frame.
        let body = match backend {
            Backend::Moltis => {
                assert_eq!(request["response"]["stream"], true);
                &request["response"]
            },
            Backend::Moonkit => {
                for key in ["response", "stream", "background"] {
                    assert!(request.get(key).is_none(), "unexpected field {key}");
                }
                &request
            },
        };
        assert_eq!(body["store"], false);
        assert!(body["input"].is_array());
        assert_eq!(body["model"], MODEL);
        if with_tools {
            assert_eq!(body["tools"][0]["name"], "double");
            assert_eq!(
                body["tools"][0]["parameters"]["properties"]["value"]["type"],
                "integer"
            );
        } else {
            assert!(body.get("tools").is_none());
        }
        if index == 1 {
            let outputs: Vec<_> = body["input"]
                .as_array()
                .context("no input")?
                .iter()
                .filter(|item| item["type"] == "function_call_output")
                .map(|item| (&item["call_id"], &item["output"]))
                .collect();
            let [(a, first), (b, second)] = outputs.as_slice() else {
                anyhow::bail!("expected both tool results");
            };
            assert_eq!(a.as_str(), Some("a"));
            assert_eq!(b.as_str(), Some("b"));
            assert!(first.as_str().is_some_and(|s| s.contains("42")));
            assert!(second.as_str().is_some_and(|s| s.contains("64")));
        }

        let prefix = if index == 0 {
            FIRST
        } else {
            AFTER_TOOL
        };
        socket
            .send(frame(
                json!({"type":"response.output_text.delta","delta":prefix}),
            ))
            .await?;
        loop {
            if let RunnerEvent::TextDelta(text) = events.recv().await.context("missing text")? {
                assert_eq!(text, prefix);
                break;
            }
        }
        if with_tools && index == 0 {
            // Complete interleaved sparse calls in reverse order. The results must
            // still be returned in first-appearance order.
            for (slot, id, tens) in [(7, "a", 2), (13, "b", 3)] {
                socket
                    .send(frame(
                        json!({"type":"response.output_item.added","output_index":slot,
                    "item":{"type":"function_call","call_id":id,"name":"double"}}),
                    ))
                    .await?;
                socket
                    .send(frame(
                        json!({"type":"response.function_call_arguments.delta",
                    "output_index":slot,"delta":format!("{{\"value\":{tens}")}),
                    ))
                    .await?;
            }
            for (slot, suffix) in [(13, "2}"), (7, "1}")] {
                socket
                    .send(frame(
                        json!({"type":"response.function_call_arguments.delta",
                    "output_index":slot,"delta":suffix}),
                    ))
                    .await?;
                socket
                    .send(frame(
                        json!({"type":"response.function_call_arguments.done",
                    "output_index":slot}),
                    ))
                    .await?;
            }
        } else {
            socket
                .send(frame(
                    json!({"type":"response.output_text.delta","delta":ANSWER}),
                ))
                .await?;
        }
        socket.send(frame(json!({"type":"response.completed","response":{
            "usage":{"input_tokens":13,"output_tokens":7,"input_tokens_details":{"cached_tokens":3}}
        }}))).await?;
    }
    Ok(())
}

pub(super) async fn exercise(with_tools: bool, backend: Backend) -> Result<Report> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://{}/v1", listener.local_addr()?);
    let (tx, events) = mpsc::unbounded_channel();
    let run = async {
        let client = async move {
            let tools = registry(with_tools);
            match backend {
                Backend::Moltis => {
                    let provider = OpenAiProvider::new(
                        secrecy::Secret::new("fixture".into()),
                        MODEL.into(),
                        base_url,
                    )
                    .with_stream_transport(ProviderStreamTransport::Websocket)
                    .with_tool_mode(moltis_config::ToolMode::Native);
                    run_moltis(std::sync::Arc::new(provider), tools, tx).await
                },
                Backend::Moonkit => {
                    let provider =
                        moonkit_providers::Endpoint::new(INSTANCE, &base_url, Some("fixture"))?
                            .with_protocol(moonkit_providers::Protocol::Responses)
                            .model(MODEL)
                            .with_stream_transport(ProviderStreamTransport::Websocket)
                            .with_tool_mode(moltis_config::ToolMode::Native);
                    moonkit::run_provider(provider, tools, tx).await
                },
            }
        };
        let (report, ()) = tokio::try_join!(client, serve(listener, with_tools, backend, events))?;
        let prefix = if with_tools {
            AFTER_TOOL
        } else {
            FIRST
        };
        assert_eq!(report.text, format!("{prefix}{ANSWER}"));
        assert_eq!(
            report.tool_calls_made,
            if with_tools {
                2
            } else {
                0
            }
        );
        assert_eq!(report.iterations, 1 + usize::from(with_tools));
        assert_eq!(report.usage.input_tokens, 10 * report.iterations as u32);
        assert_eq!(report.usage.cache_read_tokens, 3 * report.iterations as u32);
        Ok(report)
    };
    timeout(Duration::from_secs(10), run)
        .await
        .context("WebSocket stream stalled")?
}
