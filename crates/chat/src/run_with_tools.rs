//! `run_with_tools` - agent loop with tool execution.

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use {
    serde_json::Value,
    tokio::{
        sync::{Mutex, RwLock},
        task::JoinSet,
    },
    tracing::{info, warn},
};

use {
    moltis_agents::{
        AgentRunError, UserContent,
        model::AgentToolControls,
        prompt::{
            PromptRuntimeContext, build_system_prompt_minimal_runtime_details,
            build_system_prompt_with_session_runtime_details,
        },
        provider_chain::destination_history,
        runner::{
            AgentLoopLimits, AgentRunResult, RunnerEvent, run_agent_loop_streaming_for_session,
        },
        tool_registry::ToolRegistry,
    },
    moltis_config::ToolMode,
    moltis_sessions::{PersistedMessage, store::SessionStore},
};

use crate::{
    ActiveToolCall, LiveChatService,
    agent_loop::{
        ChannelStreamDispatcher, clear_unsupported_model,
        commit_terminal_and_finish_channel_stream, compact_session, mark_unsupported_model,
        ordered_runner_event_callback,
    },
    channel_compaction::notify_channels_of_compaction,
    channels::{
        deliver_channel_error, deliver_channel_replies, dispatch_document_to_channels,
        document_payload_from_data_uri, document_payload_from_ref, generate_tts_audio,
        send_location_to_channels, send_retry_status_to_channels, send_screenshot_to_channels,
        send_tool_result_to_channels, send_tool_status_to_channels,
    },
    chat_error::parse_chat_error,
    memory_tools::{effective_tool_mode, install_agent_scoped_memory_tools},
    message::apply_voice_reply_suffix,
    models::DisabledModelsStore,
    prompt::{
        apply_runtime_tool_filters, build_policy_context, build_tool_context,
        prompt_build_limits_from_config,
    },
    runtime::ChatRuntime,
    service::{
        ActiveAssistantDraft, EventForwarder, build_tool_call_assistant_message,
        persist_tool_history_pair,
    },
    types::*,
};

#[path = "run_with_tools/channel_tasks.rs"]
mod channel_tasks;
mod steering;
use channel_tasks::channel_task_update;

#[cfg(feature = "push-notifications")]
use crate::channel_push::send_chat_push_notification;

pub(crate) async fn run_with_tools(
    persona: PromptPersona,
    state: &Arc<dyn ChatRuntime>,
    model_store: &Arc<RwLock<DisabledModelsStore>>,
    run_id: &str,
    provider: Arc<dyn moltis_agents::model::LlmProvider>,
    _model_id: &str,
    tool_registry: &Arc<RwLock<ToolRegistry>>,
    user_content: &UserContent,
    provider_name: &str,
    history_raw: &[Value],
    session_key: &str,
    agent_id: &str,
    desired_reply_medium: ReplyMedium,
    project_context: Option<&str>,
    runtime_context: Option<&PromptRuntimeContext>,
    mut user_message_index: usize,
    skills: &[moltis_skills::types::SkillMetadata],
    hook_registry: Option<Arc<moltis_common::hooks::HookRegistry>>,
    accept_language: Option<String>,
    conn_id: Option<String>,
    session_store: Option<&Arc<SessionStore>>,
    mcp_disabled: bool,
    client_seq: Option<u64>,
    active_thinking_text: Option<Arc<RwLock<HashMap<String, String>>>>,
    active_tool_calls: Option<Arc<RwLock<HashMap<String, Vec<ActiveToolCall>>>>>,
    active_partial_assistant: Option<Arc<RwLock<HashMap<String, ActiveAssistantDraft>>>>,
    active_event_forwarders: &Arc<RwLock<HashMap<String, EventForwarder>>>,
    terminal_runs: &Arc<RwLock<HashSet<String>>>,
    sender_name: Option<String>,
    tool_controls: Option<AgentToolControls>,
    private_context: bool,
    allow_steering: bool,
) -> Option<AssistantTurnOutput> {
    let run_started = Instant::now();
    let skills = if private_context {
        skills
    } else {
        &[]
    };
    let runtime_limits = persona.config.agent_runtime_limits(agent_id);
    info!(
        agent_id,
        timeout_secs = runtime_limits.timeout_secs,
        timeout_source = runtime_limits.timeout_source.as_str(),
        max_iterations = runtime_limits.max_iterations,
        max_iterations_source = runtime_limits.max_iterations_source.as_str(),
        "resolved agent runtime limits"
    );

    let tool_mode = effective_tool_mode(&*provider);
    let native_tools = matches!(tool_mode, ToolMode::Native);
    let tools_enabled = !matches!(tool_mode, ToolMode::Off);

    let policy_ctx = build_policy_context(agent_id, runtime_context, None);
    let mut filtered_registry = {
        let registry_guard = tool_registry.read().await;
        if tools_enabled {
            apply_runtime_tool_filters(
                &registry_guard,
                &persona.config,
                skills,
                mcp_disabled,
                &policy_ctx,
            )
        } else {
            registry_guard.clone_without(&[])
        }
    };
    // Agent-scoped memory tools are owner-private, so a public turn never gets
    // them. `install_agent_scoped_memory_tools` only re-registers names it just
    // unregistered, so it cannot reintroduce a tool the filters above removed.
    if private_context
        && tools_enabled
        && let Some(manager) = state.memory_manager()
    {
        install_agent_scoped_memory_tools(
            &mut filtered_registry,
            manager,
            Arc::clone(&provider),
            agent_id,
            persona.config.memory.style,
            persona.config.memory.agent_write_mode,
        );
    }
    // MCP tools this turn is actually allowed to use after the session
    // `mcp_disabled` switch, the request tool policy, and every configured
    // policy layer above. A `spawn_agent` sub-agent must not regain MCP tools
    // that were filtered out for the parent turn. Captured before the lazy
    // registry wrapper (which hides the concrete tool entries).
    let allowed_mcp_tools = filtered_registry.list_mcp_names();
    if tools_enabled
        && matches!(
            persona.config.tools.registry_mode,
            moltis_config::ToolRegistryMode::Lazy
        )
    {
        filtered_registry = moltis_agents::lazy_tools::wrap_registry_lazy(filtered_registry);
    }

    // ── Memory prefetch ────────────────────────────────────────────────
    // Before building the system prompt, query long-term memory with the
    // user's message and inject relevant results as `<recalled_context>`.
    let mut memory_text_with_prefetch: Option<String> = None;
    if private_context && persona.config.memory.enable_prefetch {
        let query_text = match user_content {
            UserContent::Text(t) => Some(t.as_str()),
            UserContent::Multimodal(parts) => parts.iter().find_map(|p| match p {
                moltis_agents::model::ContentPart::Text(t) => Some(t.as_str()),
                _ => None,
            }),
        };
        if let Some(query) = query_text
            && query.len() >= 10
            && !query.starts_with('/')
            && let Some(manager) = state.memory_manager()
        {
            #[cfg(feature = "metrics")]
            let prefetch_start = Instant::now();

            let limit = persona.config.memory.prefetch_limit.clamp(1, 10);
            match manager.recall(query, limit).await {
                Ok(results) if !results.is_empty() => {
                    let recalled = format_recalled_context(&results);
                    let mut combined = persona
                        .memory_text
                        .as_deref()
                        .unwrap_or_default()
                        .to_string();
                    if !combined.is_empty() {
                        combined.push_str("\n\n");
                    }
                    combined.push_str(&recalled);
                    memory_text_with_prefetch = Some(combined);
                    #[cfg(feature = "metrics")]
                    record_prefetch_metric("hit", prefetch_start);
                    info!(
                        results = results.len(),
                        session = %session_key,
                        "memory prefetch: injected recalled context"
                    );
                },
                Ok(_) => {
                    #[cfg(feature = "metrics")]
                    record_prefetch_metric("miss", prefetch_start);
                },
                Err(e) => {
                    #[cfg(feature = "metrics")]
                    record_prefetch_metric("error", prefetch_start);
                    warn!(error = %e, "memory prefetch failed");
                },
            }
        }
    }
    let effective_memory_text = private_context
        .then(|| {
            memory_text_with_prefetch
                .as_deref()
                .or(persona.memory_text.as_deref())
        })
        .flatten();

    let project_context = private_context.then_some(project_context).flatten();
    let user = private_context.then_some(&persona.user);
    let soul_text = private_context
        .then_some(persona.soul_text.as_deref())
        .flatten();
    let boot_text = private_context
        .then_some(persona.boot_text.as_deref())
        .flatten();
    let agents_text = private_context
        .then_some(persona.agents_text.as_deref())
        .flatten();
    let tools_text = private_context
        .then_some(persona.tools_text.as_deref())
        .flatten();
    let guidelines_text = private_context
        .then_some(persona.guidelines_text.as_deref())
        .flatten();
    let prompt_runtime_context = private_context.then_some(runtime_context).flatten();

    // Build system prompt:
    // - Native tools: full prompt with tool schemas sent via API
    // - Text tools: full prompt with tool schemas embedded + call guidance
    // - Off: minimal prompt without tools
    let prompt_limits = prompt_build_limits_from_config(&persona.config);
    let system_prompt = if tools_enabled {
        build_system_prompt_with_session_runtime_details(
            &filtered_registry,
            native_tools,
            project_context,
            skills,
            Some(&persona.identity),
            user,
            soul_text,
            boot_text,
            agents_text,
            tools_text,
            prompt_runtime_context,
            effective_memory_text,
            prompt_limits,
            guidelines_text,
        )
        .prompt
    } else {
        build_system_prompt_minimal_runtime_details(
            project_context,
            Some(&persona.identity),
            user,
            soul_text,
            boot_text,
            agents_text,
            tools_text,
            prompt_runtime_context,
            effective_memory_text,
            prompt_limits,
            guidelines_text,
        )
        .prompt
    };

    // Layer 1: instruct the LLM to write speech-friendly output when voice is active.
    let system_prompt = apply_voice_reply_suffix(system_prompt, desired_reply_medium);

    // Apply per-agent sandbox mode override, then determine sandbox mode.
    let session_is_sandboxed = if let Some(router) = state.sandbox_router() {
        // If the agent preset has a sandbox mode override, apply it as an
        // agent-scoped override so explicit session/cron policy still wins.
        // - "all"      → force sandbox on
        // - "off"      → force sandbox off
        // - "non-main" → remove override, let the router's global NonMain
        //                 logic decide (sandboxes non-main sessions only)
        // - absent     → remove any stale override from a previous agent
        if let Some(preset) = persona.config.agents.get_preset(agent_id) {
            match preset.sandbox.mode {
                Some(moltis_config::schema::PresetSandboxMode::All) => {
                    router.set_agent_override(session_key, true).await
                },
                Some(moltis_config::schema::PresetSandboxMode::Off) => {
                    router.set_agent_override(session_key, false).await
                },
                _ => router.remove_agent_override(session_key).await,
            }
        } else {
            // No preset for this agent — clear only stale agent policy. Explicit
            // session/cron overrides still control this session.
            router.remove_agent_override(session_key).await;
        }
        router.is_sandboxed(session_key).await
    } else {
        false
    };

    // Broadcast tool events to the UI in the order emitted by the runner.
    let state_for_events = Arc::clone(state);
    let run_id_for_events = run_id.to_string();
    let session_key_for_events = session_key.to_string();
    let session_store_for_events = session_store.map(Arc::clone);
    let provider_name_for_events = provider_name.to_string();
    let active_partial_for_events = active_partial_assistant.as_ref().map(Arc::clone);
    let (on_event, mut event_rx, tool_history) = ordered_runner_event_callback(provider.clone());
    let buffer_text = crate::message_lifecycle::buffers_text(hook_registry.as_deref());
    let channel_stream_dispatcher = if buffer_text {
        None
    } else {
        ChannelStreamDispatcher::for_session(state, session_key, run_id)
            .await
            .map(|dispatcher| Arc::new(Mutex::new(dispatcher)))
    };
    let channel_stream_for_events = channel_stream_dispatcher.as_ref().map(Arc::clone);
    let channel_tool_names: HashSet<String> = tool_registry
        .read()
        .await
        .list_names()
        .into_iter()
        .collect();
    // A rejected tool call emits an event without appending a history
    // pair. Count writes in the forwarder instead of inferring them from
    // the number of proposed tools (or rescanning the entire JSONL).
    let tool_rows = Arc::new(AtomicUsize::new(0));
    let written = Arc::clone(&tool_rows);
    let event_forwarder_task = tokio::spawn(async move {
        // Track tool call arguments from ToolCallStart so they can be persisted in ToolCallEnd.
        let mut tool_args_map: HashMap<String, Value> = HashMap::new();
        let mut tool_metadata_map: HashMap<String, serde_json::Map<String, Value>> = HashMap::new();
        let mut delivery_tasks = JoinSet::new();
        // Track reasoning text that should be persisted with the first tool call after thinking.
        let mut tool_reasoning_map: HashMap<String, String> = HashMap::new();
        let mut latest_reasoning = String::new();
        while let Some((event, destination, scope)) = event_rx.recv().await {
            let state = Arc::clone(&state_for_events);
            let run_id = run_id_for_events.clone();
            let sk = session_key_for_events.clone();
            let store = session_store_for_events.clone();
            let seq = client_seq;
            if let Some(update) = channel_task_update(&event, &channel_tool_names)
                && let Some(dispatcher) = &channel_stream_for_events
            {
                dispatcher.lock().await.send_task_update(update).await;
            }
            let payload = match event {
                RunnerEvent::Thinking => serde_json::json!({
                    "runId": run_id,
                    "sessionKey": sk,
                    "state": "thinking",
                    "seq": seq,
                }),
                RunnerEvent::ThinkingDone => serde_json::json!({
                    "runId": run_id,
                    "sessionKey": sk,
                    "state": "thinking_done",
                    "seq": seq,
                }),
                RunnerEvent::ToolCallStart {
                    id,
                    name,
                    arguments,
                    metadata,
                } => {
                    tool_args_map.insert(id.clone(), arguments.clone());
                    if let Some(metadata) = metadata {
                        tool_metadata_map.insert(id.clone(), metadata);
                    }

                    // Track active tool call for chat.peek.
                    if let Some(ref map) = active_tool_calls {
                        map.write()
                            .await
                            .entry(sk.clone())
                            .or_default()
                            .push(ActiveToolCall {
                                id: id.clone(),
                                name: name.clone(),
                                arguments: arguments.clone(),
                                started_at: now_ms(),
                            });
                    }

                    // Attach reasoning to the first tool call after thinking.
                    if !latest_reasoning.is_empty() {
                        tool_reasoning_map
                            .insert(id.clone(), std::mem::take(&mut latest_reasoning));
                    }

                    // Send tool status to channels (Telegram, etc.)
                    let state_clone = Arc::clone(&state);
                    let sk_clone = sk.clone();
                    let activity_id = run_id.clone();
                    let name_clone = name.clone();
                    let args_clone = arguments.clone();
                    delivery_tasks.spawn(async move {
                        send_tool_status_to_channels(
                            &state_clone,
                            &activity_id,
                            &sk_clone,
                            &name_clone,
                            &args_clone,
                        )
                        .await;
                    });

                    let is_browser = name == "browser";
                    let mut payload = serde_json::json!({
                        "runId": run_id,
                        "sessionKey": sk,
                        "state": "tool_call_start",
                        "toolCallId": id,
                        "toolName": name,
                        "arguments": arguments,
                        "seq": seq,
                    });
                    if is_browser {
                        payload["executionMode"] = serde_json::json!(if session_is_sandboxed {
                            "sandbox"
                        } else {
                            "host"
                        });
                    }
                    payload
                },
                RunnerEvent::ToolCallEnd {
                    id,
                    name,
                    success,
                    error,
                    result,
                } => {
                    // Remove from active tool calls tracking.
                    if let Some(ref map) = active_tool_calls {
                        let mut guard = map.write().await;
                        if let Some(calls) = guard.get_mut(&sk) {
                            calls.retain(|tc| tc.id != id);
                            if calls.is_empty() {
                                guard.remove(&sk);
                            }
                        }
                    }

                    let mut payload = serde_json::json!({
                        "runId": run_id,
                        "sessionKey": sk,
                        "state": "tool_call_end",
                        "toolCallId": id,
                        "toolName": name,
                        "success": success,
                        "seq": seq,
                    });
                    if let Some(ref err) = error {
                        payload["error"] = serde_json::json!(parse_chat_error(err, None));
                    }
                    // Check for screenshot/image to send to channel (Telegram, etc.)
                    let screenshot_to_send = result
                        .as_ref()
                        .and_then(|r| r.get("screenshot"))
                        .and_then(|s| s.as_str())
                        .filter(|s| s.starts_with("data:image/"))
                        .map(String::from);

                    let image_caption = result
                        .as_ref()
                        .and_then(|r| r.get("caption"))
                        .and_then(|c| c.as_str())
                        .map(String::from);

                    // Check for document file to send to channel.
                    // New path: `document_ref` (lightweight media-dir reference).
                    // Legacy path: `document` with `data:` URI.
                    let document_ref_to_send = result
                        .as_ref()
                        .and_then(|r| r.get("document_ref"))
                        .and_then(|d| d.as_str())
                        .map(String::from);

                    let document_ref_mime = if document_ref_to_send.is_some() {
                        result
                            .as_ref()
                            .and_then(|r| r.get("mime_type"))
                            .and_then(|m| m.as_str())
                            .map(String::from)
                    } else {
                        None
                    };

                    let document_to_send = if document_ref_to_send.is_none() {
                        result
                            .as_ref()
                            .and_then(|r| r.get("document"))
                            .and_then(|d| d.as_str())
                            .filter(|d| d.starts_with("data:"))
                            .map(String::from)
                    } else {
                        None
                    };

                    let has_document = document_ref_to_send.is_some() || document_to_send.is_some();

                    let document_filename = if has_document {
                        result
                            .as_ref()
                            .and_then(|r| r.get("filename"))
                            .and_then(|f| f.as_str())
                            .map(String::from)
                    } else {
                        None
                    };

                    let document_caption = if has_document {
                        result
                            .as_ref()
                            .and_then(|r| r.get("caption"))
                            .and_then(|c| c.as_str())
                            .map(String::from)
                    } else {
                        None
                    };

                    // Extract location from show_map results for native pin
                    let location_to_send = if name == "show_map" {
                        result.as_ref().and_then(|r| {
                            let lat = r.get("latitude")?.as_f64()?;
                            let lon = r.get("longitude")?.as_f64()?;
                            let label = r.get("label").and_then(|l| l.as_str()).map(String::from);
                            Some((lat, lon, label))
                        })
                    } else {
                        None
                    };

                    if let Some(ref res) = result {
                        // Cap output sent to the UI to avoid huge WS frames.
                        let mut capped = res.clone();
                        for field in &["stdout", "stderr"] {
                            if let Some(s) = capped.get(*field).and_then(|v| v.as_str())
                                && s.len() > 10_000
                            {
                                let truncated = format!(
                                    "{}\n\n... [truncated — {} bytes total]",
                                    truncate_at_char_boundary(s, 10_000),
                                    s.len()
                                );
                                capped[*field] = Value::String(truncated);
                            }
                        }
                        // Cap legacy document data URIs — the LLM never sees
                        // these and the UI doesn't render them.
                        if let Some(doc) = capped.get("document").and_then(|v| v.as_str())
                            && doc.starts_with("data:")
                            && doc.len() > 200
                        {
                            capped["document"] =
                                Value::String("[document data omitted]".to_string());
                        }
                        payload["result"] = capped;
                    }

                    // Send native location pin to channels before the screenshot.
                    if let Some((lat, lon, label)) = location_to_send {
                        let state_clone = Arc::clone(&state);
                        let sk_clone = sk.clone();
                        let activity_id = run_id.clone();
                        delivery_tasks.spawn(async move {
                            send_location_to_channels(
                                &state_clone,
                                &activity_id,
                                &sk_clone,
                                lat,
                                lon,
                                label.as_deref(),
                            )
                            .await;
                        });
                    }

                    // Send screenshot/image to channel targets (Telegram) if present.
                    if let Some(screenshot_data) = screenshot_to_send {
                        let state_clone = Arc::clone(&state);
                        let sk_clone = sk.clone();
                        let activity_id = run_id.clone();
                        delivery_tasks.spawn(async move {
                            send_screenshot_to_channels(
                                &state_clone,
                                &activity_id,
                                &sk_clone,
                                &screenshot_data,
                                image_caption.as_deref(),
                            )
                            .await;
                        });
                    }

                    // Send document to channel targets if present.
                    if let Some(media_ref) = document_ref_to_send {
                        // New path: read from media dir at upload time.
                        let state_clone = Arc::clone(&state);
                        let sk_clone = sk.clone();
                        let activity_id = run_id.clone();
                        let store_clone = store.clone();
                        let mime = document_ref_mime
                            .unwrap_or_else(|| "application/octet-stream".to_string());
                        delivery_tasks.spawn(async move {
                            if let Some(payload) = document_payload_from_ref(
                                store_clone.as_ref(),
                                &sk_clone,
                                &media_ref,
                                &mime,
                                document_filename.as_deref(),
                                document_caption.as_deref(),
                            )
                            .await
                            {
                                dispatch_document_to_channels(
                                    &state_clone,
                                    &activity_id,
                                    &sk_clone,
                                    payload,
                                )
                                .await;
                            } else {
                                crate::channel_acks::note_delivery_failed(
                                    &state_clone,
                                    &activity_id,
                                )
                                .await;
                            }
                        });
                    } else if let Some(document_data) = document_to_send {
                        // Legacy fallback: data URI.
                        let state_clone = Arc::clone(&state);
                        let sk_clone = sk.clone();
                        let activity_id = run_id.clone();
                        let payload = document_payload_from_data_uri(
                            &document_data,
                            document_filename.as_deref(),
                            document_caption.as_deref(),
                        );
                        delivery_tasks.spawn(async move {
                            dispatch_document_to_channels(
                                &state_clone,
                                &activity_id,
                                &sk_clone,
                                payload,
                            )
                            .await;
                        });
                    }

                    // Buffer tool error result for the channel logbook.
                    if !success {
                        send_tool_result_to_channels(&state, &sk, &name, success, &error, &result)
                            .await;
                    }

                    // Persist tool result to the session JSONL file.
                    if let Some(ref store) = store {
                        let tracked_args = tool_args_map.remove(&id);
                        // Save screenshot to media dir (if present) and replace
                        // with a lightweight path reference. Strip screenshot_scale
                        // (only needed for live rendering). Cap stdout/stderr at
                        // 10 KB, matching the WS broadcast cap.
                        let store_media = Arc::clone(store);
                        let sk_media = sk.clone();
                        let tool_call_id = id.clone();
                        let persisted_result = if let Some(res) = result.as_ref() {
                            let mut r = res.clone();
                            // Try to decode and persist the screenshot to the media
                            // directory. Extract base64 into an owned Vec first to
                            // release the borrow on `r`.
                            let decoded_screenshot = r
                                .get("screenshot")
                                .and_then(|v| v.as_str())
                                .filter(|s| s.starts_with("data:image/"))
                                .and_then(|uri| uri.split(',').nth(1))
                                .and_then(|b64| {
                                    use base64::Engine;
                                    base64::engine::general_purpose::STANDARD.decode(b64).ok()
                                });
                            if let Some(bytes) = decoded_screenshot {
                                let filename = format!("{tool_call_id}.png");
                                match store_media.save_media(&sk_media, &filename, &bytes).await {
                                    Ok(media_ref) => {
                                        r["screenshot"] = Value::String(media_ref);
                                    },
                                    Err(e) => {
                                        warn!("failed to save screenshot media: {e}");
                                    },
                                }
                            }
                            // If screenshot is still a data URI (decode failed), strip it.
                            let strip_screenshot = r
                                .get("screenshot")
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| s.starts_with("data:"));
                            // Strip legacy document data URIs — they are only
                            // needed by the channel dispatch (already extracted
                            // above) and should not be persisted.
                            let strip_document = r
                                .get("document")
                                .and_then(|v| v.as_str())
                                .is_some_and(|s| s.starts_with("data:"));
                            if let Some(obj) = r.as_object_mut() {
                                if strip_screenshot {
                                    obj.remove("screenshot");
                                }
                                if strip_document {
                                    obj.remove("document");
                                }
                                obj.remove("screenshot_scale");
                            }
                            for field in &["stdout", "stderr"] {
                                if let Some(s) = r.get(*field).and_then(|v| v.as_str())
                                    && s.len() > 10_000
                                {
                                    let truncated = format!(
                                        "{}\n\n... [truncated — {} bytes total]",
                                        truncate_at_char_boundary(s, 10_000),
                                        s.len()
                                    );
                                    r[*field] = Value::String(truncated);
                                }
                            }
                            Some(r)
                        } else {
                            None
                        };
                        let tracked_reasoning = tool_reasoning_map.remove(&id);
                        let tracked_metadata = tool_metadata_map.remove(&id);
                        let mut assistant_tool_call_msg = build_tool_call_assistant_message(
                            id.clone(),
                            name.clone(),
                            tracked_args.clone(),
                            tracked_metadata,
                            seq,
                            Some(run_id.as_str()),
                        );
                        if let (
                            Some(id),
                            PersistedMessage::Assistant {
                                model, provider, ..
                            },
                        ) = (destination, &mut assistant_tool_call_msg)
                        {
                            *model = Some(id.model);
                            *provider = Some(id.provider);
                        }
                        let tool_result_msg = PersistedMessage::ToolResult {
                            tool_call_id: id,
                            tool_name: name,
                            arguments: tracked_args,
                            success,
                            result: persisted_result,
                            error,
                            reasoning: tracked_reasoning,
                            created_at: Some(now_ms()),
                            run_id: Some(run_id.clone()),
                        };
                        let added = persist_tool_history_pair(
                            store,
                            &sk,
                            assistant_tool_call_msg,
                            tool_result_msg,
                            scope,
                            "failed to persist assistant tool call",
                            "failed to persist tool result",
                        )
                        .await;
                        written.fetch_add(added, Ordering::Relaxed);
                    }

                    payload
                },
                RunnerEvent::ThinkingText(text) => {
                    latest_reasoning = text.clone();
                    if buffer_text {
                        continue;
                    }
                    if let Some(ref map) = active_thinking_text {
                        map.write().await.insert(sk.clone(), text.clone());
                    }
                    if let Some(ref map) = active_partial_for_events
                        && let Some(draft) = map.write().await.get_mut(&sk)
                    {
                        if let Some(id) = &destination {
                            draft.set_destination(&id.provider, &id.model);
                        }
                        draft.set_reasoning(&text);
                    }
                    serde_json::json!({
                        "runId": run_id,
                        "sessionKey": sk,
                        "state": "thinking_text",
                        "text": text,
                        "seq": seq,
                    })
                },
                RunnerEvent::TextDelta(text) => {
                    if buffer_text {
                        continue;
                    }
                    if let Some(ref map) = active_partial_for_events
                        && let Some(draft) = map.write().await.get_mut(&sk)
                    {
                        if let Some(id) = &destination {
                            draft.set_destination(&id.provider, &id.model);
                        }
                        draft.append_text(&text);
                    }
                    serde_json::json!({
                        "runId": run_id,
                        "sessionKey": sk,
                        "state": "delta",
                        "text": text,
                        "seq": seq,
                    })
                },
                RunnerEvent::ProgressText(text) => {
                    if let Some(ref dispatcher) = channel_stream_for_events {
                        dispatcher.lock().await.send_progress_delta(&text).await;
                    }
                    continue;
                },
                RunnerEvent::FinalText(text) => {
                    if let Some(ref dispatcher) = channel_stream_for_events {
                        dispatcher.lock().await.send_delta(&text).await;
                    }
                    continue;
                },
                RunnerEvent::Iteration(n) => serde_json::json!({
                    "runId": run_id,
                    "sessionKey": sk,
                    "state": "iteration",
                    "iteration": n,
                    "seq": seq,
                }),
                RunnerEvent::SubAgentStart { task, model, depth } => serde_json::json!({
                    "runId": run_id,
                    "sessionKey": sk,
                    "state": "sub_agent_start",
                    "task": task,
                    "model": model,
                    "depth": depth,
                    "seq": seq,
                }),
                RunnerEvent::SubAgentEnd {
                    task,
                    model,
                    depth,
                    iterations,
                    tool_calls_made,
                } => serde_json::json!({
                    "runId": run_id,
                    "sessionKey": sk,
                    "state": "sub_agent_end",
                    "task": task,
                    "model": model,
                    "depth": depth,
                    "iterations": iterations,
                    "toolCallsMade": tool_calls_made,
                    "seq": seq,
                }),
                RunnerEvent::AutoContinue {
                    iteration,
                    max_iterations,
                } => serde_json::json!({
                    "runId": run_id,
                    "sessionKey": sk,
                    "state": "notice",
                    "title": "Auto-continue",
                    "message": format!(
                        "Model paused at iteration {}/{}. Asking it to continue...",
                        iteration, max_iterations
                    ),
                    "seq": seq,
                }),
                RunnerEvent::RetryingAfterError { error, delay_ms } => {
                    let error_obj =
                        parse_chat_error(&error, Some(provider_name_for_events.as_str()));
                    if error_obj.get("type").and_then(|v| v.as_str()) == Some("rate_limit_exceeded")
                    {
                        let state_clone = Arc::clone(&state);
                        let sk_clone = sk.clone();
                        let error_clone = error_obj.clone();
                        delivery_tasks.spawn(async move {
                            send_retry_status_to_channels(
                                &state_clone,
                                &sk_clone,
                                &error_clone,
                                Duration::from_millis(delay_ms),
                            )
                            .await;
                        });
                    }
                    serde_json::json!({
                        "runId": run_id,
                        "sessionKey": sk,
                        "state": "retrying",
                        "error": error_obj,
                        "retryAfterMs": delay_ms,
                        "seq": seq,
                    })
                },
                RunnerEvent::ToolCallRejected {
                    id,
                    name,
                    arguments,
                    error,
                } => {
                    // Pre-dispatch validation failure — the tool's `execute`
                    // method never ran. Emit as a terminal tool_call_end with
                    // a `rejected: true` marker so the UI can render it
                    // distinctly from a normal execution failure (issue #658).
                    if let Some(ref map) = active_tool_calls {
                        let mut guard = map.write().await;
                        if let Some(calls) = guard.get_mut(&sk) {
                            calls.retain(|tc| tc.id != id);
                            if calls.is_empty() {
                                guard.remove(&sk);
                            }
                        }
                    }
                    serde_json::json!({
                        "runId": run_id,
                        "sessionKey": sk,
                        "state": "tool_call_end",
                        "toolCallId": id,
                        "toolName": name,
                        "arguments": arguments,
                        "success": false,
                        "rejected": true,
                        "error": parse_chat_error(&error, None),
                        "seq": seq,
                    })
                },
                RunnerEvent::LoopInterventionFired { stage, tool_name } => {
                    serde_json::json!({
                        "runId": run_id,
                        "sessionKey": sk,
                        "state": "notice",
                        "title": "Loop detected",
                        "message": format!(
                            "Detected repeated failed calls to `{}`. \
                             Intervening (stage {}) to break the loop.",
                            tool_name, stage
                        ),
                        "loopInterventionStage": stage,
                        "stuckTool": tool_name,
                        "seq": seq,
                    })
                },
            };
            broadcast(&state, "chat", payload, BroadcastOpts::default()).await;
        }
        if !join_channel_delivery_tasks(&mut delivery_tasks).await {
            crate::channel_acks::note_delivery_failed(&state_for_events, &run_id_for_events).await;
        }
        latest_reasoning
    });
    let event_forwarder = EventForwarder::new(event_forwarder_task, session_key.to_string());
    active_event_forwarders
        .write()
        .await
        .insert(run_id.to_string(), event_forwarder);

    let chat_history = destination_history(
        provider.as_ref(),
        history_raw,
        persona.config.tools.max_tool_result_bytes,
    );

    let hist = (!chat_history.is_empty()).then_some(chat_history);

    // Put the date on the new message to preserve the cached prompt prefix.
    let effective_user_content = moltis_agents::prompt::prepend_datetime_to_user_content(
        user_content,
        prompt_runtime_context,
    )
    .unwrap_or_else(|| user_content.clone());

    // Inject session key and accept-language into tool call params so tools can
    // resolve per-session state and forward the user's locale to web requests.
    let mut tool_context = build_tool_context(
        session_key,
        accept_language.as_deref(),
        conn_id.as_deref(),
        prompt_runtime_context,
    );
    tool_context["_trace_correlation_key"] = serde_json::json!(run_id);
    tool_context["_allowed_mcp_tools"] = serde_json::json!(allowed_mcp_tools);
    if let Some(controls) = tool_controls {
        if let Some(active_tools) = controls.active_tools {
            tool_context["active_tools"] = serde_json::json!(active_tools);
        }
        if let Some(tool_choice) = controls.tool_choice {
            match serde_json::to_value(tool_choice) {
                Ok(value) => tool_context["tool_choice"] = value,
                Err(error) => warn!(%error, "failed to serialize tool_choice control"),
            }
        }
    }

    // A different sender's steering must never inherit an isolated grant.
    let steer_task = allow_steering.then(|| steering::start(state, session_key));
    let steer_inbox = steer_task.as_ref().map(|(inbox, _)| inbox.clone());

    let provider_ref = provider.clone();
    let first_agent_future = run_agent_loop_streaming_for_session(
        provider,
        &filtered_registry,
        &system_prompt,
        &effective_user_content,
        Some(&on_event),
        hist,
        Some(tool_context.clone()),
        hook_registry.clone(),
        sender_name.clone(),
        steer_inbox.clone(),
        AgentLoopLimits {
            max_iterations: Some(runtime_limits.max_iterations),
        },
        Some(tool_history.clone()),
    );
    let first_result =
        await_with_agent_timeout(runtime_limits.timeout_secs, run_started, first_agent_future)
            .await;

    // On context-window overflow, compact the session and retry once.
    let result = match first_result {
        Err(AgentRunError::ContextWindowExceeded(ref msg))
            if private_context && session_store.is_some() =>
        {
            let store = session_store?;
            info!(
                run_id,
                session = session_key,
                error = %msg,
                "context window exceeded — compacting and retrying"
            );

            broadcast(
                state,
                "chat",
                serde_json::json!({
                    "runId": run_id,
                    "sessionKey": session_key,
                    "state": "auto_compact",
                    "phase": "start",
                    "reason": "context_window_exceeded",
                }),
                BroadcastOpts::default(),
            )
            .await;

            // Inline compaction: run the configured strategy, replace in store.
            // Forward the session provider so LLM-backed modes (llm_replace
            // / structured) have a client to summarise with.
            match compact_session(
                store,
                session_key,
                run_id,
                &persona.config.chat.compaction,
                Some(&*provider_ref),
                persona.config.tools.max_tool_result_bytes,
            )
            .await
            {
                Ok(outcome) => {
                    // Merge the compaction metadata (mode, tokens, settings
                    // hint) into the broadcast so the UI can show a toast
                    // like "Compacted via Structured mode (1,234 tokens)".
                    // Respect chat.compaction.show_settings_hint so the
                    // hint is omitted when the user has opted out.
                    //
                    // `compactBroadcastPath: "wrapper"` marks this as
                    // the self-contained auto_compact event with the
                    // metadata inline. The parallel pre-emptive path
                    // in `send()` emits `compactBroadcastPath: "inner"`
                    // instead, where the metadata lives on the separate
                    // `chat.compact done` event fired from within
                    // `self.compact()`. Hook consumers that only care
                    // about metadata can subscribe to whichever path
                    // matches their use case.
                    let show_hint = persona.config.chat.compaction.show_settings_hint;
                    let mut payload = serde_json::json!({
                        "runId": run_id,
                        "sessionKey": session_key,
                        "state": "auto_compact",
                        "phase": "done",
                        "reason": "context_window_exceeded",
                        "compactBroadcastPath": "wrapper",
                    });
                    if let (Some(obj), Some(meta)) = (
                        payload.as_object_mut(),
                        outcome.broadcast_metadata(show_hint).as_object().cloned(),
                    ) {
                        obj.extend(meta);
                    }
                    broadcast(state, "chat", payload, BroadcastOpts::default()).await;

                    // Give pending channel replies the same compaction details as the web UI.
                    notify_channels_of_compaction(state, session_key, &outcome, show_hint).await;

                    // The stored tail includes the user input that the loop
                    // appends below. Only pass the compacted prior turns.
                    user_message_index = outcome.history.len();
                    let compacted_chat = destination_history(
                        provider_ref.as_ref(),
                        &outcome.history,
                        persona.config.tools.max_tool_result_bytes,
                    );
                    let retry_hist = (!compacted_chat.is_empty()).then_some(compacted_chat);

                    // effective_user_content already carries datetime context.
                    let retry_agent_future = run_agent_loop_streaming_for_session(
                        provider_ref.clone(),
                        &filtered_registry,
                        &system_prompt,
                        &effective_user_content,
                        Some(&on_event),
                        retry_hist,
                        Some(tool_context),
                        hook_registry.clone(),
                        sender_name,
                        steer_inbox.clone(),
                        AgentLoopLimits {
                            max_iterations: Some(runtime_limits.max_iterations),
                        },
                        Some(tool_history),
                    );
                    await_with_agent_timeout(
                        runtime_limits.timeout_secs,
                        run_started,
                        retry_agent_future,
                    )
                    .await
                },
                Err(e) => {
                    warn!(run_id, error = %e, "retry compaction failed");
                    broadcast(
                        state,
                        "chat",
                        serde_json::json!({
                            "runId": run_id,
                            "sessionKey": session_key,
                            "state": "auto_compact",
                            "phase": "error",
                            "error": e.to_string(),
                        }),
                        BroadcastOpts::default(),
                    )
                    .await;
                    // Return the original error.
                    first_result
                },
            }
        },
        other => other,
    };
    drop(steer_task);

    // Ensure all runner events (including deltas) are broadcast in order before
    // emitting terminal final/error frames.
    drop(on_event);
    let reasoning_text =
        LiveChatService::wait_for_event_forwarder(active_event_forwarders, run_id).await;
    let reasoning = {
        let trimmed = reasoning_text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    };
    let (provider_name, model_id) = provider_ref.active_destination();
    match result {
        Ok(result) => {
            clear_unsupported_model(state, model_store, model_id).await;

            let iterations = result.iterations;
            let tool_calls_made = result.tool_calls_made;
            let usage = result.usage;
            let request_usage = result.request_usage;
            let llm_api_response = (!result.raw_llm_responses.is_empty())
                .then_some(Value::Array(result.raw_llm_responses));
            let display_text = result.text;
            let is_silent = display_text.trim().is_empty();

            info!(
                run_id,
                iterations,
                tool_calls = tool_calls_made,
                response_bytes = display_text.len(),
                silent = is_silent,
                "agent run complete"
            );

            // A zero-token empty response means the provider never processed the request.
            if is_silent && usage.output_tokens == 0 && tool_calls_made == 0 {
                warn!(
                    run_id,
                    "empty response with zero tokens — treating as provider error"
                );
                let error_obj = parse_chat_error(
                    "The provider returned an empty response (possible network error). Please try again.",
                    Some(provider_name),
                );
                let error_payload = ChatErrorBroadcast {
                    run_id: run_id.to_string(),
                    session_key: session_key.to_string(),
                    state: "error",
                    error: error_obj.clone(),
                    seq: client_seq,
                };
                #[allow(clippy::unwrap_used)] // serializing known-valid struct
                let payload_val = serde_json::to_value(&error_payload).unwrap();
                if let Some(ref dispatcher) = channel_stream_dispatcher {
                    let mut dispatcher = dispatcher.lock().await;
                    commit_terminal_and_finish_channel_stream(
                        terminal_runs,
                        run_id,
                        Some(&mut dispatcher),
                    )
                    .await;
                } else {
                    commit_terminal_and_finish_channel_stream(terminal_runs, run_id, None).await;
                }
                deliver_channel_error(state, session_key, &error_obj).await;
                broadcast(state, "chat", payload_val, BroadcastOpts::default()).await;
                return None;
            }

            let display_text = crate::message_lifecycle::prepare(
                hook_registry.as_deref(),
                state,
                session_key,
                run_id,
                display_text,
                client_seq,
                terminal_runs,
            )
            .await?;
            let is_silent = display_text.trim().is_empty();
            let tool_message_count = if session_store.is_some() {
                tool_rows.load(Ordering::Relaxed)
            } else {
                tool_calls_made * 2
            };
            let assistant_message_index = user_message_index + 1 + tool_message_count;

            // Generate & persist TTS audio for voice-medium web UI replies.
            let mut audio_warning: Option<String> = None;
            let audio_path = if !is_silent && desired_reply_medium == ReplyMedium::Voice {
                match generate_tts_audio(state, session_key, &display_text).await {
                    Ok(bytes) => {
                        let filename = format!("{run_id}.ogg");
                        if let Some(store) = session_store {
                            match store.save_media(session_key, &filename, &bytes).await {
                                Ok(path) => Some(path),
                                Err(e) => {
                                    let warning =
                                        format!("TTS audio generated but failed to save: {e}");
                                    warn!(run_id, error = %warning, "failed to save TTS audio to media dir");
                                    audio_warning = Some(warning);
                                    None
                                },
                            }
                        } else {
                            audio_warning = Some(
                                "TTS audio generated but session media storage is unavailable"
                                    .to_string(),
                            );
                            None
                        }
                    },
                    Err(error) => {
                        let error = error.to_string();
                        warn!(run_id, error = %error, "voice reply generation skipped");
                        audio_warning = Some(error);
                        None
                    },
                }
            } else {
                None
            };

            let final_payload = build_chat_final_broadcast(
                run_id,
                session_key,
                display_text.clone(),
                model_id.to_string(),
                provider_name.to_string(),
                UsageSnapshot::new(usage.clone(), Some(request_usage.clone())),
                run_started.elapsed().as_millis() as u64,
                assistant_message_index,
                desired_reply_medium,
                Some(iterations),
                Some(tool_calls_made),
                audio_path.clone(),
                audio_warning,
                reasoning.clone(),
                client_seq,
            );
            #[allow(clippy::unwrap_used)] // serializing known-valid struct
            let payload_val = serde_json::to_value(&final_payload).unwrap();

            // From this point abort must lose: Done or a fallback reply can be
            // accepted by a channel immediately and cannot be rolled back.
            let streamed_target_keys = if let Some(ref dispatcher) = channel_stream_dispatcher {
                let mut dispatcher = dispatcher.lock().await;
                commit_terminal_and_finish_channel_stream(
                    terminal_runs,
                    run_id,
                    Some(&mut dispatcher),
                )
                .await
            } else {
                commit_terminal_and_finish_channel_stream(terminal_runs, run_id, None).await
            };

            if !is_silent {
                #[cfg(feature = "push-notifications")]
                {
                    tracing::info!("push: checking push notification (agent mode)");
                    let push_state = Arc::clone(state);
                    let push_session_key = session_key.to_string();
                    let push_text = display_text.clone();
                    let push_order = crate::channel_push::next_push_notification_order();
                    tokio::spawn(async move {
                        send_chat_push_notification(
                            &push_state,
                            &push_session_key,
                            &push_text,
                            push_order,
                        )
                        .await;
                    });
                }
                deliver_channel_replies(
                    state,
                    run_id,
                    session_key,
                    &display_text,
                    desired_reply_medium,
                    &streamed_target_keys,
                )
                .await;
            }
            let mut output = build_assistant_turn_output(
                display_text,
                UsageSnapshot::new(usage, Some(request_usage)),
                run_started.elapsed().as_millis() as u64,
                audio_path,
                reasoning,
                llm_api_response,
            );
            output.final_broadcast = Some(payload_val);
            Some(output)
        },
        Err(e) => {
            let error_str = e.to_string();
            warn!(run_id, error = %error_str, "agent run error");
            state.set_run_error(run_id, error_str.clone()).await;
            let error_obj = parse_chat_error(&error_str, Some(provider_name));
            mark_unsupported_model(state, model_store, model_id, provider_name, &error_obj).await;
            let error_payload = ChatErrorBroadcast {
                run_id: run_id.to_string(),
                session_key: session_key.to_string(),
                state: "error",
                error: error_obj.clone(),
                seq: client_seq,
            };
            #[allow(clippy::unwrap_used)] // serializing known-valid struct
            let payload_val = serde_json::to_value(&error_payload).unwrap();
            if let Some(ref dispatcher) = channel_stream_dispatcher {
                let mut dispatcher = dispatcher.lock().await;
                commit_terminal_and_finish_channel_stream(
                    terminal_runs,
                    run_id,
                    Some(&mut dispatcher),
                )
                .await;
            } else {
                commit_terminal_and_finish_channel_stream(terminal_runs, run_id, None).await;
            }
            deliver_channel_error(state, session_key, &error_obj).await;
            broadcast(state, "chat", payload_val, BroadcastOpts::default()).await;
            None
        },
    }
}

async fn join_channel_delivery_tasks(tasks: &mut JoinSet<()>) -> bool {
    let mut completed = true;
    while let Some(result) = tasks.join_next().await {
        if let Err(error) = result {
            warn!(%error, "run-scoped channel delivery task failed");
            completed = false;
        }
    }
    completed
}

async fn await_with_agent_timeout<F>(
    timeout_secs: u64,
    started: Instant,
    future: F,
) -> Result<AgentRunResult, AgentRunError>
where
    F: Future<Output = Result<AgentRunResult, AgentRunError>>,
{
    if timeout_secs == 0 {
        return future.await;
    }

    let timeout = Duration::from_secs(timeout_secs);
    let Some(remaining) = timeout.checked_sub(started.elapsed()) else {
        return Err(AgentRunError::Other(anyhow::anyhow!(
            "agent run timed out after {timeout_secs}s"
        )));
    };

    match tokio::time::timeout(remaining, future).await {
        Ok(result) => result,
        Err(_) => Err(AgentRunError::Other(anyhow::anyhow!(
            "agent run timed out after {timeout_secs}s"
        ))),
    }
}

/// Format recalled context, escaping XML metacharacters to prevent prompt injection.
pub(crate) fn format_recalled_context(results: &[moltis_memory::search::SearchResult]) -> String {
    if results.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "<recalled_context>\nRecalled from long-term memory as potentially relevant:\n\n",
    );
    for r in results {
        // Truncate long chunks to avoid prompt bloat.
        let text = if r.text.len() > 300 {
            format!("{}…", &r.text[..r.text.floor_char_boundary(300)])
        } else {
            r.text.clone()
        };
        // Escape XML metacharacters to prevent injection through memory content.
        let safe_path = escape_xml(&r.path);
        let safe_text = escape_xml(&text.replace('\n', " "));
        out.push_str(&format!("- [{safe_path}] {safe_text}\n"));
    }
    out.push_str("</recalled_context>");
    out
}

#[cfg(feature = "metrics")]
fn record_prefetch_metric(status: &'static str, start: Instant) {
    use moltis_metrics::{counter, histogram, labels, memory as mem_metrics};
    counter!(mem_metrics::PREFETCH_TOTAL, labels::STATUS => status).increment(1);
    histogram!(mem_metrics::PREFETCH_DURATION_SECONDS).record(start.elapsed().as_secs_f64());
}

/// Escape XML metacharacters that could break prompt structure.
fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
#[path = "run_with_tools/run_scope_tests.rs"]
mod run_scope_tests;

#[cfg(test)]
#[path = "run_with_tools/tests.rs"]
mod tests;
