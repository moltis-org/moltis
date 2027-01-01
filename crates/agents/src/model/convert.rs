use crate::{multimodal::parse_data_uri, runner::sanitize_tool_result};

use super::{
    ChatMessage, ContentPart, ToolCall, UserContent, decode_tool_call_arguments_with_diagnostic,
    extract_tool_call_metadata,
    history::{Replay, portable_ids},
};

fn document_absolute_path_from_media_ref(media_ref: &str) -> String {
    use std::path::Path;
    if Path::new(media_ref).is_absolute() {
        return media_ref.to_string();
    }

    moltis_config::data_dir()
        .join("sessions")
        .join(media_ref)
        .to_string_lossy()
        .to_string()
}

/// Lossless local session conversion. Use `destination_history` for model requests.
///
/// Skips messages that don't have a valid `role` field, logging a warning.
/// Metadata fields (`created_at`, `model`, `provider`, `inputTokens`,
/// `outputTokens`, `channel`) are silently dropped — they only exist in
/// the persisted JSON, not in `ChatMessage`.
pub fn values_to_chat_messages(values: &[serde_json::Value]) -> Vec<ChatMessage> {
    values_to_chat_messages_inner(values, true, None, Replay::Local)
}

/// Convert persisted JSON messages (from session store) to typed `ChatMessage`s,
/// bounding tool results and omitting private data for an unknown destination.
pub fn values_to_chat_messages_with_tool_result_limit(
    values: &[serde_json::Value],
    max_tool_result_bytes: usize,
) -> Vec<ChatMessage> {
    values_to_chat_messages_inner(values, true, Some(max_tool_result_bytes), Replay::Portable)
}

/// Replay private fields only for rows originating on the selected client.
pub fn destination_history(
    provider: &dyn super::LlmProvider,
    values: &[serde_json::Value],
    max_tool_result_bytes: usize,
) -> Vec<ChatMessage> {
    values_to_chat_messages_inner(
        values,
        true,
        Some(max_tool_result_bytes),
        Replay::Destination(provider),
    )
}

/// Convert provider-format JSON messages to typed `ChatMessage`s without
/// dropping tool results.
///
/// Hook-modified LLM payloads are already provider-bound, so preserve their
/// tool messages exactly instead of applying session-store orphan filtering.
pub fn provider_values_to_chat_messages(values: &[serde_json::Value]) -> Vec<ChatMessage> {
    values_to_chat_messages_inner(values, false, None, Replay::Local)
}

fn maybe_limit_tool_result_content(
    content: String,
    max_tool_result_bytes: Option<usize>,
) -> String {
    max_tool_result_bytes
        .map(|max_bytes| sanitize_tool_result(&content, max_bytes))
        .unwrap_or(content)
}

fn values_to_chat_messages_inner(
    values: &[serde_json::Value],
    filter_orphan_tool_results: bool,
    max_tool_result_bytes: Option<usize>,
    replay: Replay<'_>,
) -> Vec<ChatMessage> {
    let mut messages = Vec::with_capacity(values.len());
    // Track tool_call IDs emitted by assistant messages so we only include
    // tool/tool_result messages that have a matching assistant tool_call.
    // Orphan tool results (e.g. from explicit /sh commands) would cause
    // provider API errors.
    let mut pending = std::collections::HashMap::new();
    let mut portable_id = portable_ids(values);
    for (i, val) in values.iter().enumerate() {
        let Some(role) = val["role"].as_str() else {
            tracing::warn!(index = i, "skipping message with missing/invalid role");
            continue;
        };
        match role {
            "system" => {
                let content = val["content"].as_str().unwrap_or("").to_string();
                messages.push(ChatMessage::system(content));
            },
            "user" => {
                // Extract sender name from persisted channel metadata.
                let sender_name = val
                    .get("channel")
                    .and_then(|ch| {
                        ch["sender_name"]
                            .as_str()
                            .or_else(|| ch["username"].as_str())
                    })
                    .or_else(|| val["name"].as_str())
                    .map(|s| s.to_string());

                let document_context = val["documents"].as_array().and_then(|documents| {
                    let mut sections = Vec::new();
                    for document in documents {
                        let Some(display_name) = document["display_name"].as_str() else {
                            continue;
                        };
                        let Some(mime_type) = document["mime_type"].as_str() else {
                            continue;
                        };
                        let Some(media_ref) = document["media_ref"].as_str() else {
                            continue;
                        };
                        let absolute_path = document_absolute_path_from_media_ref(media_ref);
                        sections.push(format!(
                            "filename: {display_name}\nmime_type: {mime_type}\nlocal_path: {absolute_path}\nmedia_ref: {media_ref}"
                        ));
                    }
                    if sections.is_empty() {
                        None
                    } else {
                        let mut rendered = vec!["[Inbound documents available]".to_string()];
                        rendered.extend(sections);
                        Some(rendered.join("\n\n"))
                    }
                });

                // Content can be a string or an array (multimodal).
                if let Some(text) = val["content"].as_str() {
                    let content = if let Some(ref document_context) = document_context {
                        if text.trim().is_empty() {
                            document_context.clone()
                        } else {
                            format!("{text}\n\n{document_context}")
                        }
                    } else {
                        text.to_string()
                    };
                    messages.push(ChatMessage::User {
                        content: UserContent::Text(content),
                        name: sender_name,
                    });
                } else if let Some(arr) = val["content"].as_array() {
                    let mut parts: Vec<ContentPart> = arr
                        .iter()
                        .filter_map(|block| {
                            let block_type = block["type"].as_str()?;
                            match block_type {
                                "text" => {
                                    let text = block["text"].as_str()?.to_string();
                                    Some(ContentPart::Text(text))
                                },
                                "image_url" => {
                                    let url = block["image_url"]["url"].as_str()?;
                                    let (media_type, data) = parse_data_uri(url)?;
                                    Some(ContentPart::Image {
                                        media_type: media_type.to_string(),
                                        data: data.to_string(),
                                    })
                                },
                                _ => None,
                            }
                        })
                        .collect();
                    if let Some(document_context) = document_context {
                        if let Some(ContentPart::Text(text)) = parts
                            .iter_mut()
                            .find(|part| matches!(part, ContentPart::Text(_)))
                        {
                            if !text.trim().is_empty() {
                                text.push_str("\n\n");
                            }
                            text.push_str(&document_context);
                        } else {
                            parts.insert(0, ContentPart::Text(document_context));
                        }
                    }
                    messages.push(ChatMessage::User {
                        content: UserContent::Multimodal(parts),
                        name: sender_name,
                    });
                } else {
                    messages.push(ChatMessage::User {
                        content: UserContent::Text(document_context.unwrap_or_default()),
                        name: sender_name,
                    });
                }
            },
            "assistant" => {
                let private = replay.allows_private(val);
                let content = val["content"].as_str().map(|s| s.to_string());
                let reasoning = val["reasoning"].as_str().filter(|_| private).and_then(|s| {
                    let trimmed = s.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                });
                let tool_calls: Vec<ToolCall> = val["tool_calls"]
                    .as_array()
                    .map(|tcs| {
                        tcs.iter()
                            .filter_map(|tc| {
                                let original = tc["id"].as_str()?;
                                let name = tc["function"]["name"].as_str()?.to_string();
                                let decoded = decode_tool_call_arguments_with_diagnostic(
                                    tc["function"].get("arguments"),
                                );
                                let id = if private {
                                    original.to_owned()
                                } else {
                                    portable_id()
                                };
                                pending.insert(original, (id.clone(), private));
                                let metadata =
                                    private.then(|| extract_tool_call_metadata(tc)).flatten();
                                Some(ToolCall {
                                    id,
                                    name,
                                    arguments: decoded.arguments,
                                    argument_diagnostic: decoded.diagnostic.filter(|_| private),
                                    metadata,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                messages.push(ChatMessage::Assistant {
                    content,
                    tool_calls,
                    reasoning,
                });
            },
            "tool" => {
                let tool_call_id = val["tool_call_id"].as_str().unwrap_or("");
                let call = pending.remove(tool_call_id);
                if filter_orphan_tool_results && call.is_none() {
                    tracing::debug!(tool_call_id, "skipping orphan tool message");
                    continue;
                }
                let tool_call_id = call.map_or_else(|| tool_call_id.to_owned(), |(id, _)| id);
                let content = if let Some(s) = val["content"].as_str() {
                    s.to_string()
                } else {
                    val["content"].to_string()
                };
                let content = maybe_limit_tool_result_content(content, max_tool_result_bytes);
                messages.push(ChatMessage::tool(tool_call_id, content));
            },
            // tool_result entries are persisted tool execution output; convert
            // them to standard tool messages so the LLM sees its own results.
            "tool_result" => {
                let tool_call_id = val["tool_call_id"].as_str().unwrap_or("");
                let call = pending.remove(tool_call_id);
                if filter_orphan_tool_results && call.is_none() {
                    tracing::debug!(tool_call_id, "skipping orphan tool_result message");
                    continue;
                }
                let (tool_call_id, private) =
                    call.unwrap_or_else(|| (tool_call_id.to_owned(), true));
                if private
                    && replay.allows_private(val)
                    && let Some(reasoning) = val["reasoning"].as_str().and_then(|s| {
                        let trimmed = s.trim();
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    })
                {
                    attach_reasoning_to_assistant_tool_call(
                        &mut messages,
                        &tool_call_id,
                        reasoning,
                    );
                }
                let content = if let Some(err) = val["error"].as_str() {
                    format!("Error: {err}")
                } else if let Some(result) = val.get("result") {
                    if let Some(s) = result.as_str() {
                        s.to_string()
                    } else {
                        result.to_string()
                    }
                } else {
                    String::new()
                };
                let content = maybe_limit_tool_result_content(content, max_tool_result_bytes);
                messages.push(ChatMessage::tool(tool_call_id, content));
            },
            // notice entries are UI-only informational messages.
            "notice" => continue,
            other => {
                tracing::warn!(
                    index = i,
                    role = other,
                    "skipping message with unknown role"
                );
            },
        }
    }
    messages
}

fn attach_reasoning_to_assistant_tool_call(
    messages: &mut [ChatMessage],
    tool_call_id: &str,
    tool_reasoning: String,
) {
    for message in messages.iter_mut().rev() {
        let ChatMessage::Assistant {
            tool_calls,
            reasoning,
            ..
        } = message
        else {
            continue;
        };

        if tool_calls
            .iter()
            .any(|tool_call| tool_call.id == tool_call_id)
        {
            if reasoning.is_none() {
                *reasoning = Some(tool_reasoning);
            }
            return;
        }
    }
    tracing::debug!(
        tool_call_id,
        "no assistant message found for reasoning attachment"
    );
}
