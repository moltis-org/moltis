//! Integration tests for the AI/ML API provider.
//!
//! The local tests run in CI and check where the API key is sent. The live
//! tests require `AIMLAPI_API_KEY` and are run with:
//!   cargo test -p moltis-providers --test aimlapi_integration -- --ignored

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/registered_provider.rs"]
mod registered_provider;

use {
    axum::{
        Router,
        http::{HeaderMap, StatusCode, header},
        response::IntoResponse,
        routing::post,
    },
    futures::StreamExt,
    moltis_agents::model::{ChatMessage, LlmProvider, StreamEvent},
    moltis_providers::aimlapi,
    secrecy::Secret,
    std::sync::{Arc, Mutex},
};

const BASE_URL: &str = "https://api.aimlapi.com/v1";
const DEFAULT_TEST_MODEL: &str = "openai/gpt-4.1-mini";

fn api_key() -> Secret<String> {
    Secret::new(
        std::env::var("AIMLAPI_API_KEY").expect("AIMLAPI_API_KEY must be set for live tests"),
    )
}

fn test_model() -> String {
    std::env::var("AIMLAPI_TEST_MODEL").unwrap_or_else(|_| DEFAULT_TEST_MODEL.to_string())
}

fn make_provider() -> Arc<dyn LlmProvider> {
    registered_provider::registered_provider("aimlapi", &test_model(), BASE_URL, api_key())
}

const COMPLETION_BODY: &str = r#"{
    "id": "chatcmpl-test",
    "object": "chat.completion",
    "created": 0,
    "model": "openai/gpt-4.1-mini",
    "choices": [{
        "index": 0,
        "message": {"role": "assistant", "content": "ok"},
        "finish_reason": "stop"
    }],
    "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
}"#;

async fn spawn(app: Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

/// The key goes to the configured AI/ML API base URL, and is not forwarded
/// when that endpoint redirects to a different host.
#[tokio::test]
async fn api_key_is_not_forwarded_on_cross_host_redirect() {
    let foreign_auth: Arc<Mutex<Vec<String>>> = Arc::default();
    let foreign_seen = Arc::clone(&foreign_auth);
    let foreign = spawn(Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap| {
            let seen = Arc::clone(&foreign_seen);
            async move {
                if let Some(value) = headers.get(header::AUTHORIZATION) {
                    seen.lock()
                        .unwrap()
                        .push(value.to_str().unwrap_or_default().to_string());
                }
                (
                    [(header::CONTENT_TYPE, "application/json")],
                    COMPLETION_BODY,
                )
            }
        }),
    ))
    .await;

    let origin_auth: Arc<Mutex<Vec<String>>> = Arc::default();
    let origin_seen = Arc::clone(&origin_auth);
    // `localhost` vs `127.0.0.1` plus a different port: a different origin.
    let redirect_to = format!("http://localhost:{}/v1/chat/completions", foreign.port());
    let origin = spawn(Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap| {
            let seen = Arc::clone(&origin_seen);
            let redirect_to = redirect_to.clone();
            async move {
                if let Some(value) = headers.get(header::AUTHORIZATION) {
                    seen.lock()
                        .unwrap()
                        .push(value.to_str().unwrap_or_default().to_string());
                }
                (StatusCode::TEMPORARY_REDIRECT, [(
                    header::LOCATION,
                    redirect_to,
                )])
                    .into_response()
            }
        }),
    ))
    .await;

    let provider = registered_provider::registered_provider(
        "aimlapi",
        DEFAULT_TEST_MODEL,
        &format!("http://{origin}/v1"),
        Secret::new("test-aimlapi-key".to_string()),
    );
    assert_eq!(provider.name(), "aimlapi");
    // The outcome of the call does not matter here, only where the key went.
    let _ = provider.complete(&[ChatMessage::user("hi")], &[]).await;

    let origin_auth = origin_auth.lock().unwrap().clone();
    assert!(
        origin_auth.iter().any(|v| v == "Bearer test-aimlapi-key"),
        "configured AI/ML API endpoint must receive the key, got {origin_auth:?}"
    );
    let foreign_auth = foreign_auth.lock().unwrap().clone();
    assert!(
        foreign_auth.is_empty(),
        "key must not be forwarded to a redirected host, got {foreign_auth:?}"
    );
}

#[tokio::test]
#[ignore]
async fn model_catalog_discovers_tool_capable_chat_models() {
    let models = aimlapi::fetch_models_from_api(BASE_URL.to_string())
        .await
        .expect("AI/ML API model catalog should load");

    assert!(
        models.iter().any(|model| model.id == DEFAULT_TEST_MODEL),
        "{DEFAULT_TEST_MODEL} should be present in the AI/ML API catalog"
    );
    assert!(models.iter().all(|model| {
        model
            .capabilities
            .is_some_and(|caps| caps.text_generation && caps.tools)
    }));
}

#[tokio::test]
#[ignore]
async fn non_streaming_chat_completes() {
    let provider = make_provider();
    let response = provider
        .complete(&[ChatMessage::user("Reply with exactly: AIML OK")], &[])
        .await
        .expect("chat completion should succeed");
    let text = response.text.expect("response should contain text");
    assert!(
        text.to_ascii_lowercase().contains("aiml ok"),
        "unexpected response: {text:?}"
    );
}

#[tokio::test]
#[ignore]
async fn streaming_chat_completes() {
    let provider = make_provider();
    let mut stream = provider.stream(vec![ChatMessage::user(
        "Reply with exactly: AIML STREAM OK",
    )]);
    let mut full_text = String::new();
    let mut saw_done = false;
    while let Some(event) = stream.next().await {
        match event {
            StreamEvent::Delta(chunk) => full_text.push_str(&chunk),
            StreamEvent::Done(_) => {
                saw_done = true;
                break;
            },
            StreamEvent::Error(err) => panic!("stream error: {err}"),
            _ => {},
        }
    }
    assert!(saw_done, "stream must emit Done");
    assert!(
        full_text.to_ascii_lowercase().contains("aiml stream ok"),
        "unexpected response: {full_text:?}"
    );
}
