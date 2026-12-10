use std::time::Duration;

use secrecy::ExposeSecret;

use tracing::{debug, trace, warn};

use crate::{
    http::{retry_after_ms_from_headers, with_retry_after_marker},
    ollama::normalize_ollama_api_base_url,
    openai_compat::{
        normalize_tool_call_arguments_from_schemas, parse_openai_compat_usage_from_payload,
        parse_tool_calls, split_responses_instructions_and_input, strip_think_tags,
    },
};

use moltis_agents::model::{
    AgentToolControls, ChatMessage, CompletionResponse, InputTokenAccounting, Usage,
    decode_tool_call_arguments_from_str,
};

use {
    super::OpenAiProvider,
    crate::openai::{ProbeFallbackPolicy, ProbeOutputCapPolicy},
};

fn is_chat_endpoint_unsupported_model_error(body_text: &str) -> bool {
    let lower = body_text.to_ascii_lowercase();
    lower.contains("not a chat model")
        || lower.contains("does not support chat")
        || lower.contains("only supported in v1/responses")
        || lower.contains("not supported in the v1/chat/completions endpoint")
        || lower.contains("input content or output modality contain audio")
        || lower.contains("requires audio")
}

fn should_warn_on_api_error(status: reqwest::StatusCode, body_text: &str) -> bool {
    if is_chat_endpoint_unsupported_model_error(body_text) {
        return false;
    }
    !matches!(status.as_u16(), 404)
}

impl OpenAiProvider {
    fn apply_probe_output_cap_chat(&self, body: &mut serde_json::Value) {
        if matches!(
            self.capabilities.probe_output_cap_policy,
            ProbeOutputCapPolicy::ReasoningModelsUseMaxCompletionTokens
        ) && self.model_capabilities.reasoning
        {
            // GPT-5 and reasoning models need a higher minimum output cap.
            // Values below ~10 can trigger 400 errors on some models.
            body["max_completion_tokens"] = serde_json::json!(16);
        } else {
            body["max_tokens"] = serde_json::json!(1);
        }
    }

    pub(super) async fn probe_chat_completions(&self) -> anyhow::Result<()> {
        let messages = vec![ChatMessage::user("ping")];
        let mut openai_messages = self.serialize_messages_for_request(&messages);
        self.apply_openrouter_cache_control(&mut openai_messages);
        let mut body = serde_json::json!({
            "model": self.model,
            "messages": openai_messages,
        });
        self.apply_system_prompt_rewrite(&mut body);
        // Probes only answer "can this model respond at all?".
        // Keep them cheap instead of mirroring full reasoning budgets.
        self.apply_probe_output_cap_chat(&mut body);

        let url = self.chat_completions_url();
        debug!(model = %self.model, url = %url, "openai probe request");
        trace!(
            body_bytes = serde_json::to_vec(&body).map_or(0, |value| value.len()),
            "openai probe request body prepared"
        );

        let http_resp = self.send_chat_completions_request(&body).await?;

        let status = http_resp.status();
        if !status.is_success() {
            let retry_after_ms = retry_after_ms_from_headers(http_resp.headers());
            let body_text = http_resp.text().await.unwrap_or_default();
            if should_warn_on_api_error(status, &body_text) {
                warn!(
                    status = %status,
                    model = %self.model,
                    provider = %self.provider_name,
                    url = %url,
                    body_bytes = body_text.len(),
                    "openai probe API error"
                );
            } else {
                debug!(
                    status = %status,
                    model = %self.model,
                    provider = %self.provider_name,
                    url = %url,
                    "openai probe model unsupported for chat/completions endpoint"
                );
            }
            // Ollama's OpenAI-compat layer returns 404 for models that
            // exist but aren't wired to /v1/chat/completions.  Fall back
            // to the native `/api/show` endpoint before giving up.
            if status == reqwest::StatusCode::NOT_FOUND
                && matches!(
                    self.capabilities.probe_fallback_policy,
                    ProbeFallbackPolicy::OllamaNativeShow
                )
            {
                return self.probe_ollama_native().await;
            }

            anyhow::bail!(
                "{}",
                with_retry_after_marker(
                    format!("OpenAI API error at {url} HTTP {status}: {body_text}"),
                    retry_after_ms,
                )
            );
        }

        Ok(())
    }

    /// Fallback probe for Ollama: POST `/api/show` with the model name.
    ///
    /// This confirms the model is installed and Ollama is reachable even when
    /// the OpenAI-compat `/v1/chat/completions` endpoint returns 404.
    async fn probe_ollama_native(&self) -> anyhow::Result<()> {
        let api_base = normalize_ollama_api_base_url(&self.base_url);
        let url = format!("{}/api/show", api_base.trim_end_matches('/'));

        debug!(model = %self.model, url = %url, "ollama native probe via /api/show");

        let mut req = self
            .client
            .post(&url)
            .json(&serde_json::json!({ "name": self.model }));
        let key = self.api_key.expose_secret().trim();
        if !key.is_empty() {
            req = req.header("Authorization", format!("Bearer {key}"));
        }
        let resp = req.send().await?;

        if resp.status().is_success() {
            return Ok(());
        }

        let status = resp.status();
        let body_text = resp.text().await.unwrap_or_default();
        anyhow::bail!(
            "Model '{}' not found. Make sure it is installed (ollama pull {}) \
             and try again. (Ollama /api/show returned HTTP {}: {})",
            self.model,
            self.model,
            status,
            body_text,
        )
    }

    pub(super) async fn probe_responses(&self) -> anyhow::Result<()> {
        let messages = vec![ChatMessage::user("ping")];
        let (instructions, input) = split_responses_instructions_and_input(messages);
        let mut body = serde_json::json!({
            "model": self.model,
            "input": input,
            // OpenAI's Responses API enforces a minimum of 16 for max_output_tokens.
            "max_output_tokens": 16,
        });

        if let Some(instructions) = instructions {
            body["instructions"] = serde_json::Value::String(instructions);
        }

        self.apply_reasoning_effort_responses(&mut body);

        debug!(model = %self.model, "openai responses probe request");
        trace!(
            body_bytes = serde_json::to_vec(&body).map_or(0, |value| value.len()),
            "openai responses probe request body prepared"
        );

        let url = self.responses_sse_url();
        let http_resp = self
            .client
            .post(&url)
            .header("Authorization", self.bearer_auth_header())
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .await?;

        let status = http_resp.status();
        if !status.is_success() {
            let retry_after_ms = retry_after_ms_from_headers(http_resp.headers());
            let body_text = http_resp.text().await.unwrap_or_default();
            warn!(
                status = %status,
                model = %self.model,
                provider = %self.provider_name,
                body_bytes = body_text.len(),
                "openai responses probe API error"
            );
            anyhow::bail!(
                "{}",
                with_retry_after_marker(
                    format!("OpenAI API error HTTP {status}: {body_text}"),
                    retry_after_ms,
                )
            );
        }

        Ok(())
    }

    /// Lightweight availability check via `GET /v1/models`.
    ///
    /// Verifies the provider is reachable and lists this model without
    /// triggering model loading or token generation. Falls back to
    /// [`probe()`](Self::probe_chat_completions) if the models endpoint
    /// is unavailable or does not list the model.
    pub(super) async fn check_model_in_catalog(&self) -> anyhow::Result<()> {
        let url = format!("{}/models", self.base_url.trim().trim_end_matches('/'));

        debug!(
            model = %self.model,
            provider = %self.provider_name,
            url = %url,
            "checking model availability via catalog endpoint"
        );

        let resp = self
            .client
            .get(&url)
            .timeout(Duration::from_secs(15))
            .header("Authorization", self.bearer_auth_header())
            .header("Accept", "application/json")
            .send()
            .await;

        let resp = match resp {
            Ok(r) => r,
            Err(err) => {
                debug!(
                    error = %err,
                    provider = %self.provider_name,
                    "catalog endpoint unreachable, falling back to completion probe"
                );
                return self.timed_probe_chat_completions().await;
            },
        };

        if !resp.status().is_success() {
            debug!(
                status = %resp.status(),
                provider = %self.provider_name,
                "catalog endpoint returned error, falling back to completion probe"
            );
            return self.timed_probe_chat_completions().await;
        }

        let body: serde_json::Value = match resp.json().await {
            Ok(v) => v,
            Err(err) => {
                debug!(
                    error = %err,
                    provider = %self.provider_name,
                    "catalog response parse failed, falling back to completion probe"
                );
                return self.timed_probe_chat_completions().await;
            },
        };

        // Walk the response looking for model IDs in standard locations.
        let mut ids = Vec::new();
        collect_model_ids(&body, &mut ids);

        if ids.iter().any(|id| id == &self.model) {
            debug!(
                model = %self.model,
                provider = %self.provider_name,
                "model found in catalog"
            );
            return Ok(());
        }

        // Model not listed — could mean the endpoint doesn't list all models
        // (e.g. some servers only list loaded models). Fall back to probe.
        debug!(
            model = %self.model,
            provider = %self.provider_name,
            catalog_models = ids.len(),
            "model not found in catalog, falling back to completion probe"
        );
        self.timed_probe_chat_completions().await
    }

    /// Run the configured wire API probe with the configured `probe_timeout()`.
    async fn timed_probe_chat_completions(&self) -> anyhow::Result<()> {
        let timeout = self.probe_timeout_duration();
        let fut = async {
            match self.wire_api {
                moltis_config::schema::WireApi::Responses => self.probe_responses().await,
                moltis_config::schema::WireApi::ChatCompletions => {
                    self.probe_chat_completions().await
                },
            }
        };
        tokio::time::timeout(timeout, fut).await.map_err(|_| {
            anyhow::anyhow!("Connection timed out after {} seconds", timeout.as_secs())
        })?
    }

    pub(crate) fn probe_timeout_duration(&self) -> Duration {
        self.probe_timeout_secs
            .map(|s| Duration::from_secs(s.max(1)))
            .unwrap_or_else(|| Duration::from_secs(30))
    }

    /// Non-streaming completion using the Chat Completions API.
    pub(super) async fn complete_chat(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
    ) -> anyhow::Result<CompletionResponse> {
        let mut openai_messages = self.serialize_messages_for_request(messages);
        self.apply_openrouter_cache_control(&mut openai_messages);
        let mut body = serde_json::json!({
            "model": self.model,
            "messages": openai_messages,
        });
        self.apply_system_prompt_rewrite(&mut body);

        if !tools.is_empty() {
            body["tools"] = serde_json::Value::Array(self.prepare_chat_tools(tools));
        }
        super::core::apply_openai_chat_tool_choice(&mut body, options)?;

        self.apply_reasoning_effort_chat(&mut body);

        debug!(
            model = %self.model,
            messages_count = messages.len(),
            tools_count = tools.len(),
            reasoning_effort = ?self.reasoning_effort,
            "openai complete request"
        );
        trace!(
            body_bytes = serde_json::to_vec(&body).map_or(0, |value| value.len()),
            "openai request body prepared"
        );

        let http_resp = self.send_chat_completions_request(&body).await?;

        let status = http_resp.status();
        if !status.is_success() {
            let retry_after_ms = retry_after_ms_from_headers(http_resp.headers());
            let body_text = http_resp.text().await.unwrap_or_default();
            if should_warn_on_api_error(status, &body_text) {
                warn!(
                    status = %status,
                    model = %self.model,
                    provider = %self.provider_name,
                    body_bytes = body_text.len(),
                    "openai API error"
                );
            } else {
                debug!(
                    status = %status,
                    model = %self.model,
                    provider = %self.provider_name,
                    "openai model unsupported for chat/completions endpoint"
                );
            }
            anyhow::bail!(
                "{}",
                with_retry_after_marker(
                    format!("OpenAI API error HTTP {status}: {body_text}"),
                    retry_after_ms,
                )
            );
        }

        let resp = http_resp.json::<serde_json::Value>().await?;
        trace!(
            response_bytes = serde_json::to_vec(&resp).map_or(0, |value| value.len()),
            "openai response received"
        );

        let message = &resp["choices"][0]["message"];

        let (visible, thinking) = message["content"]
            .as_str()
            .map(strip_think_tags)
            .unwrap_or_default();
        let text = (!visible.is_empty()).then_some(visible);
        let reasoning = message["reasoning_content"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| (!thinking.is_empty()).then_some(thinking));
        let mut tool_calls = parse_tool_calls(message);
        normalize_tool_call_arguments_from_schemas(&mut tool_calls, tools);

        let usage = parse_openai_compat_usage_from_payload(&resp).unwrap_or_default();

        Ok(CompletionResponse {
            text,
            reasoning,
            tool_calls,
            usage,
        })
    }

    /// Non-streaming completion using the Responses API.
    ///
    /// Sends `stream: true` and collects events into a single response, since
    /// many Responses API endpoints only support streaming.
    pub(super) async fn complete_responses(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
    ) -> anyhow::Result<CompletionResponse> {
        let body = self.prepare_responses_sse_body(messages.to_vec(), tools, options)?;

        debug!(
            model = %self.model,
            messages_count = messages.len(),
            tools_count = tools.len(),
            "openai complete_responses request"
        );
        trace!(
            body_bytes = serde_json::to_vec(&body).map_or(0, |value| value.len()),
            "openai responses request body prepared"
        );

        let url = self.responses_sse_url();
        let http_resp = self
            .client
            .post(&url)
            .header("Authorization", self.bearer_auth_header())
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .await?;

        let status = http_resp.status();
        if !status.is_success() {
            let retry_after_ms = retry_after_ms_from_headers(http_resp.headers());
            let body_text = http_resp.text().await.unwrap_or_default();
            anyhow::bail!(
                "{}",
                with_retry_after_marker(
                    format!("Responses API error HTTP {status}: {body_text}"),
                    retry_after_ms,
                )
            );
        }

        // Collect SSE events into text + tool calls.
        let mut text_buf = String::new();
        let mut fn_call_ids: Vec<String> = Vec::new();
        let mut fn_call_names: Vec<String> = Vec::new();
        let mut fn_call_args: Vec<String> = Vec::new();
        let mut input_tokens: u32 = 0;
        let mut output_tokens: u32 = 0;
        let mut cache_read_tokens: u32 = 0;
        let cache_write_tokens: u32 = 0;

        let full_body = http_resp.text().await.unwrap_or_default();
        for line in full_body.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some(data) = line
                .strip_prefix("data: ")
                .or_else(|| line.strip_prefix("data:"))
            else {
                continue;
            };
            if data == "[DONE]" {
                break;
            }

            let Ok(evt) = serde_json::from_str::<serde_json::Value>(data) else {
                continue;
            };

            match evt["type"].as_str().unwrap_or("") {
                "response.output_text.delta" => {
                    if let Some(delta) = evt["delta"].as_str() {
                        text_buf.push_str(delta);
                    }
                },
                "response.output_item.added"
                    if evt["item"]["type"].as_str() == Some("function_call") =>
                {
                    fn_call_ids.push(evt["item"]["call_id"].as_str().unwrap_or("").to_string());
                    fn_call_names.push(evt["item"]["name"].as_str().unwrap_or("").to_string());
                    fn_call_args.push(String::new());
                },
                "response.function_call_arguments.delta" => {
                    if let Some(delta) = evt["delta"].as_str()
                        && let Some(last) = fn_call_args.last_mut()
                    {
                        last.push_str(delta);
                    }
                },
                "response.completed" => {
                    if let Some(u) = evt["response"]["usage"].as_object() {
                        input_tokens =
                            u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        output_tokens =
                            u.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                        cache_read_tokens = u
                            .get("input_tokens_details")
                            .and_then(|d| d.get("cached_tokens"))
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0) as u32;
                    }
                },
                "error" | "response.failed" => {
                    let msg = evt["error"]["message"]
                        .as_str()
                        .or_else(|| evt["response"]["error"]["message"].as_str())
                        .or_else(|| evt["message"].as_str())
                        .unwrap_or("unknown error");
                    anyhow::bail!("Responses API error: {msg}");
                },
                _ => {},
            }
        }

        let text = if text_buf.is_empty() {
            None
        } else {
            Some(text_buf)
        };

        let tool_calls: Vec<moltis_agents::model::ToolCall> = fn_call_ids
            .into_iter()
            .zip(fn_call_names)
            .zip(fn_call_args)
            .filter_map(|((id, name), args)| {
                let decoded = decode_tool_call_arguments_from_str(&args);
                if name.is_empty() {
                    return None;
                }
                Some(moltis_agents::model::ToolCall {
                    id,
                    name,
                    arguments: decoded.arguments,
                    argument_diagnostic: decoded.diagnostic,
                    metadata: None,
                })
            })
            .collect();

        Ok(CompletionResponse {
            reasoning: None,
            text,
            tool_calls,
            usage: Usage::from_input_tokens(
                InputTokenAccounting::Inclusive,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_write_tokens,
            ),
        })
    }
}

/// Extract model IDs from a `/models` JSON response.
///
/// Walks standard locations: top-level `data` array (OpenAI), `models` array,
/// or the root if it is an array. Collects all `"id"` string fields found.
fn collect_model_ids<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a str>) {
    let items = match value {
        serde_json::Value::Array(arr) => arr.as_slice(),
        serde_json::Value::Object(map) => {
            for key in ["data", "models", "items", "results"] {
                if let Some(nested) = map.get(key) {
                    collect_model_ids(nested, out);
                }
            }
            return;
        },
        _ => return,
    };
    for entry in items {
        if let Some(id) = entry.get("id").and_then(serde_json::Value::as_str) {
            out.push(id);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn provider(model: &str, provider_name: &str, base_url: &str) -> OpenAiProvider {
        OpenAiProvider::new_with_name(
            secrecy::Secret::new("test-key".to_string()),
            model.to_string(),
            base_url.to_string(),
            provider_name.to_string(),
        )
    }

    #[test]
    fn nearai_probe_uses_max_tokens_for_gpt_models() {
        let provider = provider(
            "openai/gpt-oss-120b",
            "nearai",
            "https://cloud-api.near.ai/v1",
        )
        .with_capabilities(crate::openai::OpenAiProviderCapabilities {
            probe_output_cap_policy: ProbeOutputCapPolicy::MaxTokens,
            ..crate::openai::OpenAiProviderCapabilities::DEFAULT
        });
        let mut body = serde_json::json!({
            "model": "openai/gpt-oss-120b",
            "messages": [{"role": "user", "content": "ping"}],
        });

        provider.apply_probe_output_cap_chat(&mut body);

        assert_eq!(body["max_tokens"], 1);
        assert!(body.get("max_completion_tokens").is_none());
    }

    #[test]
    fn custom_provider_with_nearai_url_still_uses_default_probe_output_cap() {
        let provider = provider(
            "openai/gpt-5.2",
            "custom-nearai",
            "https://cloud-api.near.ai/v1",
        );
        let mut body = serde_json::json!({
            "model": "openai/gpt-5.2",
            "messages": [{"role": "user", "content": "ping"}],
        });

        provider.apply_probe_output_cap_chat(&mut body);

        assert_eq!(body["max_completion_tokens"], 16);
        assert!(body.get("max_tokens").is_none());
    }

    #[test]
    fn probe_output_cap_uses_resolved_model_reasoning_capability() {
        let provider = provider("custom-reasoner", "custom", "https://example.invalid/v1")
            .with_model_capabilities(crate::ModelCapabilities {
                reasoning: true,
                ..crate::ModelCapabilities::infer("custom-reasoner")
            });
        let mut body = serde_json::json!({
            "model": "custom-reasoner",
            "messages": [{"role": "user", "content": "ping"}],
        });

        provider.apply_probe_output_cap_chat(&mut body);

        assert_eq!(body["max_completion_tokens"], 16);
        assert!(body.get("max_tokens").is_none());
    }

    #[test]
    fn probe_output_cap_does_not_infer_reasoning_from_model_name_when_capability_false() {
        let provider = provider("gpt-5.2", "custom", "https://example.invalid/v1")
            .with_model_capabilities(crate::ModelCapabilities {
                reasoning: false,
                ..crate::ModelCapabilities::infer("gpt-5.2")
            });
        let mut body = serde_json::json!({
            "model": "gpt-5.2",
            "messages": [{"role": "user", "content": "ping"}],
        });

        provider.apply_probe_output_cap_chat(&mut body);

        assert_eq!(body["max_tokens"], 1);
        assert!(body.get("max_completion_tokens").is_none());
    }

    #[test]
    fn openai_probe_still_uses_max_completion_tokens_for_gpt5_models() {
        let provider = provider("gpt-5.2", "openai", "https://api.openai.com/v1");
        let mut body = serde_json::json!({
            "model": "gpt-5.2",
            "messages": [{"role": "user", "content": "ping"}],
        });

        provider.apply_probe_output_cap_chat(&mut body);

        assert_eq!(body["max_completion_tokens"], 16);
        assert!(body.get("max_tokens").is_none());
    }
}
