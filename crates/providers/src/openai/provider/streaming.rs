use std::pin::Pin;

use {futures::StreamExt, tokio_stream::Stream};

use tracing::{debug, trace};

use crate::{
    http::{format_transport_error, retry_after_ms_from_headers, with_retry_after_marker},
    openai_compat::{
        ResponsesStreamState, SseLineResult, StreamingToolState, finalize_responses_stream,
        finalize_stream, process_openai_sse_line, process_responses_sse_line,
    },
};

use moltis_agents::model::{AgentToolControls, ChatMessage, StreamEvent};

use super::OpenAiProvider;

// A network read may split a UTF-8 scalar. Both protocols keep partial lines as
// bytes and decode once at the newline (or on EOF for a final unterminated line).
fn parse_data_line(buf: &mut Vec<u8>, parse: impl FnOnce(&str) -> SseLineResult) -> SseLineResult {
    let line = String::from_utf8_lossy(buf);
    let result = line
        .trim()
        .strip_prefix("data:")
        .map_or(SseLineResult::Skip, |data| {
            parse(data.strip_prefix(' ').unwrap_or(data))
        });
    buf.clear();
    result
}

// An HTTP body can end cleanly while the model response is still in flight.
// Only finalize pending tool calls after a protocol-level completion signal.
fn sse_events<S: Send>(
    response: reqwest::Response,
    mut state: S,
    parse: fn(&str, &mut S) -> SseLineResult,
    finalize: fn(&mut S) -> Vec<StreamEvent>,
    complete_at_eof: fn(&S) -> bool,
) -> impl Stream<Item = StreamEvent> + Send {
    async_stream::stream! {
        let mut chunks = response.bytes_stream();
        let mut buf = Vec::new();
        'body: loop {
            let chunk = match chunks.next().await {
                Some(Ok(chunk)) => Some(chunk),
                Some(Err(error)) => {
                    yield StreamEvent::Error(format_transport_error(error));
                    return;
                }
                None => None,
            };
            // Flush a final data line even if there was no trailing newline.
            let bytes = chunk.as_deref().unwrap_or(b"\n");
            for part in bytes.split_inclusive(|byte| *byte == b'\n') {
                buf.extend_from_slice(part);
                if !part.ends_with(b"\n") {
                    continue;
                }
                match parse_data_line(&mut buf, |data| parse(data, &mut state)) {
                    SseLineResult::Done => break 'body,
                    SseLineResult::Events(events) => {
                        for event in events {
                            let failed = matches!(event, StreamEvent::Error(_));
                            yield event;
                            if failed {
                                return;
                            }
                        }
                    }
                    SseLineResult::Skip => {}
                }
            }
            if chunk.is_none() {
                if !complete_at_eof(&state) {
                    yield StreamEvent::Error("SSE stream ended before completion".into());
                    return;
                }
                break;
            }
        }
        for event in finalize(&mut state) {
            yield event;
        }
    }
}

impl OpenAiProvider {
    /// Stream using the OpenAI Responses API format (`/responses`) over SSE.
    #[allow(clippy::collapsible_if)]
    pub(super) fn stream_responses_sse(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(async_stream::stream! {
            let body = match self.prepare_responses_sse_body(messages, &tools, &options) {
                Ok(body) => body,
                Err(error) => {
                    yield StreamEvent::Error(error.to_string());
                    return;
                },
            };

            debug!(
                model = %self.model,
                tools_count = tools.len(),
                "openai stream_responses_sse request"
            );
            trace!(body_bytes = serde_json::to_vec(&body).map_or(0, |value| value.len()), "openai responses stream request body prepared");

            let url = self.responses_sse_url();
            let resp = match self
                .client
                .post(&url)
                .header("Authorization", self.bearer_auth_header())
                .header("content-type", "application/json")
                .json(&body)
                .send()
                .await
            {
                Ok(r) => {
                    if let Err(e) = r.error_for_status_ref() {
                        let status = e.status().map(|s| s.as_u16()).unwrap_or(0);
                        let retry_after_ms = retry_after_ms_from_headers(r.headers());
                        let body_text = r.text().await.unwrap_or_default();
                        yield StreamEvent::Error(with_retry_after_marker(
                            format!("HTTP {status}: {body_text}"),
                            retry_after_ms,
                        ));
                        return;
                    }
                    r
                }
                Err(e) => {
                    yield StreamEvent::Error(format_transport_error(e));
                    return;
                }
            };

            let mut stream = std::pin::pin!(sse_events(
                resp, ResponsesStreamState::default(), process_responses_sse_line,
                finalize_responses_stream, |_| false,
            ));
            while let Some(event) = stream.next().await {
                yield event;
            }
        })
    }

    #[allow(clippy::collapsible_if)]
    pub(super) fn stream_with_tools_sse(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(async_stream::stream! {
            let mut openai_messages = self.serialize_messages_for_request(&messages);
            self.apply_openrouter_cache_control(&mut openai_messages);
            let mut body = serde_json::json!({
                "model": self.model,
                "messages": openai_messages,
                "stream": true,
                "stream_options": { "include_usage": true },
            });
            self.apply_system_prompt_rewrite(&mut body);

            if !tools.is_empty() {
                body["tools"] =
                    serde_json::Value::Array(self.prepare_chat_tools(&tools));
            }
            if let Err(error) = super::core::apply_openai_chat_tool_choice(&mut body, &options) {
                yield StreamEvent::Error(error.to_string());
                return;
            }

            self.apply_reasoning_effort_chat(&mut body);

            debug!(
                model = %self.model,
                messages_count = openai_messages.len(),
                tools_count = tools.len(),
                reasoning_effort = ?self.reasoning_effort,
                "openai stream_with_tools request (sse)"
            );
            trace!(body_bytes = serde_json::to_vec(&body).map_or(0, |value| value.len()), "openai stream request body prepared");

            let resp = match self.send_chat_completions_request(&body).await {
                Ok(r) => {
                    if let Err(e) = r.error_for_status_ref() {
                        let status = e.status().map(|s| s.as_u16()).unwrap_or(0);
                        let retry_after_ms = retry_after_ms_from_headers(r.headers());
                        let body_text = r.text().await.unwrap_or_default();
                        yield StreamEvent::Error(with_retry_after_marker(
                            format!("HTTP {status}: {body_text}"),
                            retry_after_ms,
                        ));
                        return;
                    }
                    r
                }
                Err(e) => {
                    yield StreamEvent::Error(format_transport_error(e));
                    return;
                }
            };

            let mut stream = std::pin::pin!(sse_events(
                resp, StreamingToolState::default(), process_openai_sse_line,
                finalize_stream, |state| state.has_finish_reason,
            ));
            while let Some(event) = stream.next().await {
                yield event;
            }
        })
    }
}
