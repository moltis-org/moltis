//! The HTTP server sends only the first delta until the gateway broadcasts it.
use {
    super::Case,
    std::{
        convert::Infallible,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    },
};

use {
    axum::{
        Json, Router,
        body::Body,
        http::{HeaderMap, StatusCode, header},
        response::IntoResponse,
        routing::post,
    },
    futures::{StreamExt, stream},
    serde_json::{Value, json},
    tokio::sync::{mpsc, oneshot},
};

pub const COMMAND: &str = "printf gateway-proof";
pub const FIRST: &str = "Checking permission now.";
pub const FINAL: &str = "The permission check is complete.";

pub struct Request {
    pub body: Value,
    pub release: oneshot::Sender<()>,
}

fn delta(content: Value) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"index":0,"delta":content}]})
    )
}

pub fn router(case: Case, backup: bool, requests: mpsc::UnboundedSender<Request>) -> Router {
    let attempts = Arc::new(AtomicUsize::new(0));
    Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let attempt = attempts.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(headers[header::AUTHORIZATION], if backup { "Bearer secondary" } else { "Bearer fixture" });
                assert_eq!(body["model"], if backup { super::BACKUP_MODEL } else { super::MODEL });
                let plain = matches!(case,Case::Circuit | Case::PlainLimit) || body.get("tools").is_none_or(|v| v.as_array().is_none_or(Vec::is_empty));
                let followup = body["messages"]
                    .as_array()
                    .is_some_and(|list| list.iter().any(|m| m["role"] == "tool"));
                let head = delta(json!({"content":if followup || plain { FINAL } else { FIRST }}));
                let (release, released) = oneshot::channel();
                let _ = requests.send(Request { body, release });
                if !backup && (matches!(case, Case::BlockFallback | Case::EarlyLimit | Case::AbortFallback | Case::PlainLimit)
                    || (case == Case::LateLimit && followup)) {
                    return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER,"90")], "rate limit retry_after_ms=1").into_response();
                }
                if !backup && case == Case::PlainAmbiguous {
                    return (StatusCode::SERVICE_UNAVAILABLE, "HTTP 429: rate limit").into_response();
                }
                if !backup && matches!(case,Case::ExactModel | Case::Circuit) {
                    return (StatusCode::UNAUTHORIZED,"rejected").into_response();
                }
                if (case == Case::CleanOverflow && attempt == 0)
                    || (case == Case::ToolOverflow && followup)
                {
                    return (StatusCode::BAD_REQUEST, "context_length_exceeded").into_response();
                }
                if case == Case::ToolUnavailable && followup {
                    return (StatusCode::SERVICE_UNAVAILABLE, "upstream disconnected")
                        .into_response();
                }
                if case == Case::ToolEof && followup {
                    return (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        ": closed without completion\n\n",
                    )
                        .into_response();
                }
                let stream = stream::once(async { Ok::<_, Infallible>(head) }).chain(stream::once(
                    async move {
                        let mut tail = String::new();
                        let reason = if followup || plain {
                            "stop"
                        } else {
                            if released.await.is_err() {
                                return Ok(String::new());
                            }
                            tail += &delta(json!({"tool_calls":[{
                                "index":0,"id":"fixture-1","type":"function","thought_signature":"private-signature","function":{
                                    "name":"exec","arguments":json!({"command":COMMAND}).to_string()
                                }
                            }]}));
                            "tool_calls"
                        };
                        let end =
                            json!({"choices":[{"index":0,"delta":{},"finish_reason":reason}]});
                        Ok(tail + &format!("data: {end}\n\ndata: [DONE]\n\n"))
                    },
                ));
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(stream),
                )
                    .into_response()
            }
        }),
    )
}
