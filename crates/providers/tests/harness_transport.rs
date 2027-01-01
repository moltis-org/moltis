//! Test the provider's plain stream separately from the tracked runner API.
use std::{convert::Infallible, time::Duration};

use {
    anyhow::{Context, Result, bail},
    axum::{
        Json, Router,
        body::Body,
        http::{StatusCode, header},
        routing::post,
    },
    futures::StreamExt,
    moltis_agents::model::{ChatMessage, LlmProvider, StreamEvent},
    moltis_config::schema::WireApi,
    moltis_providers::openai::OpenAiProvider,
    secrecy::Secret,
    serde_json::{Value, json},
    tokio::{net::TcpListener, sync::mpsc, time::timeout},
};

fn provider(listener: &TcpListener) -> Result<OpenAiProvider> {
    Ok(OpenAiProvider::new_with_name(
        Secret::new("fixture".to_owned()),
        "fixture-chat".to_owned(),
        format!("http://{}/v1", listener.local_addr()?),
        "custom-transport".to_owned(),
    ))
}

#[tokio::test]
async fn provider_preserves_http_failure_and_retry_delay() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let provider = provider(&listener)?;
    let router = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            let status = if body["messages"][0]["content"] == "limited" {
                StatusCode::TOO_MANY_REQUESTS
            } else {
                StatusCode::UNAUTHORIZED
            };
            (status, [(header::RETRY_AFTER, "7")], "fixture error")
        }),
    );
    let client = async {
        for (prompt, status) in [("limited", "429"), ("invalid", "401")] {
            let mut stream = provider.stream(vec![ChatMessage::user(prompt)]);
            let Some(StreamEvent::Error(message)) = stream.next().await else {
                bail!("missing HTTP {status} failure")
            };
            assert!(message.contains(status));
            if status == "429" {
                assert!(message.contains("retry_after_ms=7000"));
            }
            assert!(stream.next().await.is_none());
        }
        Ok(())
    };
    tokio::select! {
        result = axum::serve(listener, router).into_future() => bail!("unexpected server exit {result:?}"),
        result = timeout(Duration::from_secs(10), client) => result?,
    }
}

async fn next_delta(
    stream: &mut (impl futures::Stream<Item = StreamEvent> + Unpin),
) -> Result<String> {
    while let Some(event) = stream.next().await {
        match event {
            StreamEvent::Delta(text) => return Ok(text),
            StreamEvent::ProviderRaw(_) => continue,
            other => bail!("expected delta, got {other:?}"),
        }
    }
    bail!("missing text delta")
}

#[tokio::test]
async fn responses_waits_for_observation_and_disconnects_on_drop() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let provider = provider(&listener)?.with_wire_api(WireApi::Responses);
    let (requests, mut accepted) = mpsc::channel(1);
    let router = Router::new().route(
        "/v1/responses",
        post(move |Json(body): Json<Value>| async move {
            assert_eq!(body["stream"], true);
            let (send, mut receive) = mpsc::channel::<Vec<u8>>(1);
            let _ = requests.send(send).await;
            let chunks = async_stream::stream! {
                while let Some(chunk) = receive.recv().await {
                    yield Ok::<_, Infallible>(chunk);
                }
            };
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                Body::from_stream(chunks),
            )
        }),
    );
    let client = async {
        for cancel in [false, true] {
            let mut stream = provider.stream(vec![ChatMessage::user("ping")]);
            let mut first =
                b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"first\"}\n\n".to_vec();
            let second = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"✓\"}\n\n";
            let split = second.find('✓').context("missing marker")? + 1;
            first.extend_from_slice(&second.as_bytes()[..split]);
            let start = async {
                let send = accepted.recv().await.context("request not received")?;
                send.send(first).await?;
                Ok::<_, anyhow::Error>(send)
            };
            let (send, text) = tokio::try_join!(start, next_delta(&mut stream))?;
            assert_eq!(text, "first");
            if cancel {
                drop(stream);
                send.closed().await;
                continue;
            }
            let mut tail = second.as_bytes()[split..].to_vec();
            tail.extend(
                format!(
                    "data: {}\n\n",
                    json!({"type":"response.completed",
                "response":{"usage":{"input_tokens":5,"output_tokens":2}}})
                )
                .bytes(),
            );
            send.send(tail).await?;
            assert_eq!(next_delta(&mut stream).await?, "✓");
            let Some(StreamEvent::Done(usage)) = stream.next().await else {
                bail!("missing completion")
            };
            assert_eq!((usage.input_tokens, usage.output_tokens), (5, 2));
            assert!(stream.next().await.is_none());
        }
        Ok(())
    };
    tokio::select! {
        result = axum::serve(listener, router).into_future() => bail!("unexpected server exit {result:?}"),
        result = timeout(Duration::from_secs(10), client) => result?,
    }
}

#[tokio::test]
async fn in_band_errors_end_the_stream_once_even_with_pending_tools() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let chat = provider(&listener)?;
    let responses = provider(&listener)?.with_wire_api(WireApi::Responses);
    let chat_start = json!({"choices":[{"delta":{"tool_calls":[{"index":9,"id":"a","function":{"name":"double","arguments":"{}"}}]}}]});
    let responses_start = json!({"type":"response.output_item.added","output_index":9,
        "item":{"type":"function_call","call_id":"a","name":"double"}});
    let error = json!({"type":"error","error":{"message":"failed during streaming"}});
    let chat_body = format!("data: {chat_start}\n\ndata: {error}\n\ndata: [DONE]\n\n");
    // Also exercise a residual line on EOF.
    let responses_body = format!("data: {responses_start}\n\ndata: {error}");
    let router = Router::new()
        .route(
            "/v1/chat/completions",
            post(move || async move { ([(header::CONTENT_TYPE, "text/event-stream")], chat_body) }),
        )
        .route(
            "/v1/responses",
            post(move || async move {
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    responses_body,
                )
            }),
        );
    let client = async {
        for provider in [chat, responses] {
            let events: Vec<_> = provider
                .stream(vec![ChatMessage::user("test")])
                .filter(|event| {
                    std::future::ready(!matches!(
                        event,
                        StreamEvent::ProviderRaw(_) | StreamEvent::ToolCallArgumentsDelta { .. }
                    ))
                })
                .collect()
                .await;
            assert!(
                matches!(&events[..], [
                    StreamEvent::ToolCallStart { .. },
                    StreamEvent::Error(_)
                ]),
                "{events:?}"
            );
        }
        Ok(())
    };
    tokio::select! {
        result = axum::serve(listener,router).into_future() => bail!("unexpected server exit {result:?}"),
        result = timeout(Duration::from_secs(5),client) => result?,
    }
}

#[tokio::test]
async fn protocol_completion_without_trailing_newline_still_succeeds() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let chat = provider(&listener)?;
    let responses = provider(&listener)?.with_wire_api(WireApi::Responses);
    let router = Router::new()
        .route(
            "/v1/chat/completions",
            post(|Json(request): Json<Value>| async move {
                let ending = if request["messages"][0]["content"] == "sentinel" {
                    "[DONE]".into()
                } else {
                    json!({"choices":[{"delta":{},"finish_reason":"stop"}]}).to_string()
                };
                let content = json!({"choices":[{"delta":{"content":"answer"}}]});
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    format!("data: {content}\n\ndata: {ending}"),
                )
            }),
        )
        .route(
            "/v1/responses",
            post(|| async {
                let content = json!({"type":"response.output_text.delta","delta":"answer"});
                let ending = json!({"type":"response.completed","response":{}});
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    format!("data: {content}\n\ndata: {ending}"),
                )
            }),
        );
    let client = async {
        for (provider, prompt) in [
            (&chat, "sentinel"),
            (&chat, "reason"),
            (&responses, "completed"),
        ] {
            let mut stream = provider.stream(vec![ChatMessage::user(prompt)]);
            assert_eq!(next_delta(&mut stream).await?, "answer");
            let mut terminal = None;
            while let Some(event) = stream.next().await {
                match event {
                    StreamEvent::ProviderRaw(_) => {},
                    StreamEvent::Done(usage) if terminal.is_none() => terminal = Some(usage),
                    other => bail!("unexpected {prompt} event {other:?}"),
                }
            }
            assert!(terminal.is_some(), "{prompt}");
        }
        Ok(())
    };
    tokio::select! {
        result = axum::serve(listener,router).into_future() => bail!("unexpected server exit {result:?}"),
        result = timeout(Duration::from_secs(5),client) => result?,
    }
}

#[tokio::test]
async fn accepted_anthropic_stream_cannot_signal_http_rejection() -> Result<()> {
    use {
        moltis_agents::provider_chain::ProviderChain,
        moltis_providers::anthropic::AnthropicProvider, std::sync::Arc,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let chain = ProviderChain::new(vec![
        Arc::new(AnthropicProvider::new(
            Secret::new("fixture".into()),
            "claude".into(),
            format!("http://{}", listener.local_addr()?),
        )),
        Arc::new(provider(&listener)?),
    ]);
    let router = Router::new().route(
        "/v1/messages",
        post(|| async {
            let frame =
                json!({"type":"error","error":{"message":"Anthropic API error HTTP 429: busy"}});
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                format!("data: {frame}\n\n"),
            )
        }),
    );
    let client = async {
        let mut stream = chain.stream(vec![ChatMessage::user("once")]);
        let Some(StreamEvent::Error(message)) = stream.next().await else {
            bail!("expected terminal stream error")
        };
        assert!(message.starts_with("Anthropic stream error:"));
        assert!(stream.next().await.is_none());
        assert_eq!(chain.active_destination().1, "claude");
        Ok(())
    };
    tokio::select! {
        result = axum::serve(listener, router).into_future() => bail!("unexpected server exit {result:?}"),
        result = timeout(Duration::from_secs(10), client) => result?,
    }
}
