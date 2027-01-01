//! Moltis adapter for Lumen, Moonkit's shared agent harness. Moltis selects
//! the loop after history, instrumentation and BeforeAgentStart setup, before
//! the first model request.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use {
    moltis_common::hooks::{ChannelBinding, HookAction, HookPayload, HookRegistry},
    moltis_config::{ToolRegistryMode, schema::ToolsConfig},
    moonkit_harness::{self as shared, Approval, ToolExecution, ToolHookAction, ToolOutcome},
    moonkit_llm::{self as llm, ChatMessage, CompletionResponse, ProviderIdentity, ToolCall},
    serde_json::Value,
    tracing::warn,
};

use {
    super::{AgentRunError, AgentRunResult, OnEvent},
    crate::{model::LlmProvider, tool_registry::ToolRegistry},
};

mod events;
mod observation;
mod provider;

/// Non-streaming execution with available tools still uses the Moltis loop.
pub(super) fn plain(tools: &ToolRegistry, context: Option<&Value>) -> bool {
    if tools.is_empty() {
        return true;
    }
    let controls = llm::AgentToolControls::from_tool_context(context);
    controls.tool_choice == Some(llm::ToolChoice::None)
        || controls.active_tools.as_ref().is_some_and(Vec::is_empty)
}

pub(super) fn completion_supported(provider: &dyn LlmProvider) -> bool {
    if let Some(chain) = provider.provider_chain() {
        return chain
            .destinations()
            .all(|p| p.supports_moonkit_completion());
    }
    provider.supports_moonkit_completion()
}

pub(super) fn eligible(
    provider: &dyn LlmProvider,
    tools: &ToolRegistry,
    messages: &[ChatMessage],
    config: &ToolsConfig,
    context: Option<&Value>,
) -> bool {
    // A chain is a list of explicitly resolved clients, never an opaque
    // retrying wrapper. Preserve mixed wire/tool-mode chains on the old path.
    if let Some(chain) = provider.provider_chain() {
        return chain.destinations().all(|p| {
            p.supports_moonkit_streaming()
                && p.tool_mode() == provider.tool_mode()
                && p.supports_tools() == provider.supports_tools()
                && eligible(p.as_ref(), tools, messages, config, context)
        });
    }
    if !provider.supports_moonkit_streaming()
        || config.registry_mode != ToolRegistryMode::Full
        // The gateway can apply a persona-specific lazy wrapper even when
        // global config says Full. Its schema changes after tool_search.
        || tools.get("tool_search").is_some()
        || !config.agent_loop_detector_strip_tools_on_second_fire
        || config.tool_result_compaction_ratio != 75
        || config.preemptive_overflow_ratio != 90
        || config.compaction_min_iterations != 3
    {
        return false;
    }
    // The chat layer resolves document references before this point.
    // Text-only content arrays never require a vision-capable endpoint.
    if messages.iter().any(|m| {
        let ChatMessage::User {
            content: llm::UserContent::Multimodal(parts),
            ..
        } = m
        else {
            return false;
        };
        parts.iter().any(|part| match part {
            llm::ContentPart::Text(_) => false,
            llm::ContentPart::Image { .. } => !provider.supports_vision(),
        })
    }) {
        return false;
    }
    if tools.is_empty() {
        return true;
    }
    if provider.supports_tools() && tools.get("virtual_mac").is_none() {
        return true;
    }
    let controls = llm::AgentToolControls::from_tool_context(context);
    // With an empty explicit subset there is no need for text tool
    // recovery. The shared registry still rejects unsolicited calls.
    if controls.tool_choice == Some(llm::ToolChoice::None)
        || controls.active_tools.as_ref().is_some_and(Vec::is_empty)
    {
        return true;
    }
    // A guest tool outside this turn's explicit subset cannot produce a
    // frame. Exclude it from the shared schemas as well as the host call.
    provider.supports_tools()
        && controls
            .active_tools
            .as_ref()
            .is_some_and(|names| !names.iter().any(|name| name == "virtual_mac"))
}

struct MoltisHost<'a> {
    tools: &'a ToolRegistry,
    context: Option<&'a Value>,
    hooks: Option<&'a Arc<HookRegistry>>,
    session: &'a str,
    channel: Option<ChannelBinding>,
    callback: Option<&'a OnEvent>,
    events: Mutex<events::State>,
    recording: Option<Arc<observation::Recording>>,
    inbox: Option<super::SteerInbox>,
    steering: Mutex<Option<String>>,
    // Lumen edits a request copy. Preserve Moltis hook edits on later
    // requests and retries without putting host-only context in history.
    replacement: Mutex<Option<(ProviderIdentity, usize, Vec<ChatMessage>)>>,
}

impl MoltisHost<'_> {
    async fn dispatch(&self, payload: HookPayload) -> HookAction {
        let Some(hooks) = self.hooks else {
            return HookAction::Continue;
        };
        match hooks.dispatch(&payload).await {
            Ok(action) => action,
            Err(error) => {
                warn!(%error, event = ?payload.event(), "Moltis hook dispatch failed");
                HookAction::Continue
            },
        }
    }

    fn arguments(&self, call: &ToolCall) -> Value {
        let mut arguments = call.arguments.clone();
        if let (Some(args), Some(context)) = (
            arguments.as_object_mut(),
            self.context.and_then(Value::as_object),
        ) {
            args.extend(context.clone());
        }
        arguments
    }
}

#[async_trait::async_trait]
impl shared::Host for MoltisHost<'_> {
    fn event(&self, event: shared::RunnerEvent) {
        if let Some(recording) = &self.recording {
            match &event {
                shared::RunnerEvent::Iteration(n) => recording.iteration(*n),
                shared::RunnerEvent::ToolCallEnd { id, success, .. } => {
                    recording.outcome(id, *success);
                },
                shared::RunnerEvent::Attempt(llm::ProviderAttemptEvent::Failed { .. })
                | shared::RunnerEvent::Finished(Err(_)) => recording.finish(Err("")),
                _ => {},
            }
        }
        self.forward(event);
    }

    async fn sleep(&self, delay: Duration) {
        tokio::time::sleep(delay).await;
    }

    async fn steer(&self) -> Vec<String> {
        let Some(inbox) = &self.inbox else {
            return Vec::new();
        };
        let notes = std::mem::take(&mut *inbox.lock().await);
        if !notes.is_empty() {
            *self
                .steering
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(notes.join("\n"));
        }
        // Add one system message in before_llm_call, preserving Moltis's
        // role and hook order. The shared default would add user messages.
        Vec::new()
    }

    async fn compact(&self, _: &[ChatMessage], _: u32) -> shared::Result<Option<Vec<ChatMessage>>> {
        // Moltis's caller owns context recovery. Never launch a summary request.
        Err(llm::Error::ContextLengthExceeded.into())
    }

    async fn before_llm_call(
        &self,
        id: &ProviderIdentity,
        messages: &mut Vec<ChatMessage>,
        tools: &[Value],
    ) -> shared::Result<()> {
        if self.hooks.is_none() && self.inbox.is_none() {
            return Ok(());
        }
        let original_len = messages.len();
        {
            let mut replacement = self
                .replacement
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((owner, len, prefix)) = replacement.as_ref() {
                // Never splice a private request prefix back into the portable
                // history Lumen prepared for another destination.
                if owner != id {
                    return Err(shared::Error::Blocked(
                        "edited history cannot cross destinations".into(),
                    ));
                }
                if *len > original_len {
                    return Err(shared::Error::Blocked("hook history changed".into()));
                }
                messages.splice(..*len, prefix.iter().cloned());
            }
            if let Some(notes) = self
                .steering
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                messages.push(ChatMessage::system(format!(
                    "[Steering note from the user — adjust your approach accordingly]: {notes}"
                )));
                *replacement = Some((id.clone(), original_len, messages.clone()));
            }
        }
        if self.hooks.is_none() {
            return Ok(());
        }
        let action = self
            .dispatch(HookPayload::BeforeLLMCall {
                session_key: self.session.into(),
                provider: id.provider.clone(),
                model: id.model.clone(),
                messages: Value::Array(messages.iter().map(ChatMessage::to_openai_value).collect()),
                tool_count: tools.len(),
                iteration: self.iteration(),
            })
            .await;
        match action {
            HookAction::Block(reason) => {
                return Err(shared::Error::Blocked(format!(
                    "blocked by BeforeLLMCall hook: {reason}"
                )));
            },
            HookAction::ModifyPayload(payload) => {
                super::apply_before_llm_call_modify_payload(messages, payload);
                super::helpers::enforce_image_budget(messages)
                    .map_err(|e| shared::Error::Blocked(e.to_string()))?;
                *self
                    .replacement
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some((id.clone(), original_len, messages.clone()));
            },
            HookAction::Continue => {},
        }
        Ok(())
    }

    async fn after_llm_call(
        &self,
        id: &ProviderIdentity,
        response: &CompletionResponse,
    ) -> shared::Result<()> {
        if let Some(recording) = &self.recording {
            recording.finish(Ok(response));
        }
        super::dispatch_after_llm_call_hook(
            self.hooks,
            self.session,
            &id.provider,
            &id.model,
            response.text.clone(),
            &response.tool_calls,
            &response.usage,
            self.iteration(),
        )
        .await
        .map_err(|e| shared::Error::Blocked(e.to_string()))
    }

    async fn before_tool_call(&self, call: &ToolCall) -> ToolHookAction {
        if let Some(recording) = &self.recording {
            recording.begin_tool(call);
        }
        if self.hooks.is_none() {
            return ToolHookAction::Continue;
        }
        let action = self
            .dispatch(HookPayload::BeforeToolCall {
                session_key: self.session.into(),
                tool_name: call.name.clone(),
                arguments: self.arguments(call),
                channel: self.channel.clone(),
            })
            .await;
        match action {
            HookAction::Continue => ToolHookAction::Continue,
            HookAction::Block(reason) => ToolHookAction::Block(reason),
            HookAction::ModifyPayload(mut args) => {
                // Context is host-owned. Never copy credentials or routing fields
                // from a hook payload into model history or public events.
                if let (Some(args), Some(ctx)) = (
                    args.as_object_mut(),
                    self.context.and_then(Value::as_object),
                ) {
                    args.retain(|key, _| !ctx.contains_key(key));
                }
                ToolHookAction::ModifyPayload(args)
            },
        }
    }

    async fn approve(&self, call: &ToolCall) -> Approval {
        // The runner enforces this turn's visible schemas/choice, then the
        // actual audience- and policy-filtered Moltis registry is authoritative.
        if call.name == "virtual_mac" {
            return Approval::Deny("guest frames require the Moltis runner".into());
        }
        let Some(tool) = self.tools.get(&call.name) else {
            return Approval::Deny("tool unavailable in this session".into());
        };
        if let Err(err) = crate::tool_arg_validator::validate_tool_args(
            &tool.parameters_schema(),
            &self.arguments(call),
        ) {
            return Approval::Deny(err.to_llm_error_message(&call.name));
        }
        Approval::Allow
    }

    async fn execute(&self, call: &ToolCall) -> ToolOutcome {
        let Some(tool) = self.tools.get(&call.name) else {
            return ToolOutcome::Failure("tool unavailable in this session".into());
        };
        if let Some(recording) = &self.recording {
            recording.dispatch(call, self.context);
        }
        match tool.execute(self.arguments(call)).await {
            Ok(value) => ToolOutcome::Success(value),
            Err(error) => ToolOutcome::Failure(error.to_string()),
        }
    }

    async fn after_tool_call(&self, call: &ToolCall, execution: ToolExecution<'_>) {
        if self.hooks.is_none() {
            return;
        }
        let (success, result) = match execution {
            ToolExecution::Success(value) => (true, Some(value.clone())),
            ToolExecution::LogicalFailure(value) => (false, Some(value.clone())),
            ToolExecution::Error(_) => (false, None),
        };
        self.dispatch(HookPayload::AfterToolCall {
            session_key: self.session.into(),
            tool_name: call.name.clone(),
            success,
            result,
            channel: self.channel.clone(),
        })
        .await;
    }

    async fn tool_result_persist(&self, call: &ToolCall, result: &Value) -> ToolHookAction {
        let action = if self.hooks.is_none() {
            ToolHookAction::Continue
        } else {
            match self
                .dispatch(HookPayload::ToolResultPersist {
                    session_key: self.session.into(),
                    tool_name: call.name.clone(),
                    result: result.clone(),
                    channel: self.channel.clone(),
                })
                .await
            {
                HookAction::Block(reason) => ToolHookAction::Block(reason),
                HookAction::ModifyPayload(value) => ToolHookAction::ModifyPayload(value),
                HookAction::Continue => ToolHookAction::Continue,
            }
        };
        if let Some(recording) = &self.recording {
            let trusted = self
                .tools
                .get(&call.name)
                .map_or("unavailable", |_| call.name.as_str());
            recording.persist(call, trusted, result, &action);
        }
        action
    }

    async fn agent_end(&self, result: &shared::AgentRunResult) {
        if self.hooks.is_none() {
            return;
        }
        self.dispatch(HookPayload::AgentEnd {
            session_key: self.session.into(),
            text: result.text.clone(),
            iterations: result.iterations,
            tool_calls: result.tool_calls_made,
        })
        .await;
    }
}

pub(super) async fn run(
    inner: Arc<dyn LlmProvider>,
    tools: &ToolRegistry,
    messages: Vec<ChatMessage>,
    context: Option<&Value>,
    hooks: Option<&Arc<HookRegistry>>,
    session: &str,
    channel: Option<ChannelBinding>,
    callback: Option<&OnEvent>,
    inbox: Option<super::SteerInbox>,
    config: &ToolsConfig,
    max_iterations: usize,
    tool_history: Option<super::ToolHistory>,
    delivery: shared::Delivery,
    recorder: Arc<Option<moltis_observability::TurnRecorder>>,
) -> Result<AgentRunResult, AgentRunError> {
    let recording = observation::Recording::new(recorder, config.max_tool_result_bytes);
    let chain = inner.provider_chain();
    let destinations: Vec<_> = if let Some(chain) = chain {
        chain.destinations().cloned().collect()
    } else {
        vec![inner.clone()]
    };
    let clients: Vec<_> = destinations
        .into_iter()
        .enumerate()
        .map(|(index, inner)| {
            Arc::new(provider::Provider {
                inner,
                selection: chain.map(|c| c.selection(index)),
                raw: Mutex::default(),
                tool_history: tool_history.clone(),
                recording: recording.clone(),
            })
        })
        .collect();
    let mut turn = shared::Turn::new(clients[0].clone(), messages);
    if let Some(chain) = chain {
        turn.circuits = chain.shared.clone();
        for client in &clients[1..] {
            turn.fallbacks.push(client.clone());
        }
    }
    turn.delivery = delivery;
    turn.tools = tools.list_schemas_allowed_by(|name| name != "virtual_mac");
    turn.controls = llm::AgentToolControls::from_tool_context(context);
    turn.compaction.threshold_percent = 0.9;
    turn.limits = shared::AgentLoopLimits {
        max_iterations,
        max_tool_result_bytes: config.max_tool_result_bytes,
        max_auto_continues: config.agent_max_auto_continues,
        auto_continue_min_tool_calls: config.agent_auto_continue_min_tool_calls,
        loop_detector_window: config.agent_loop_detector_window,
        max_rate_limit_retries: super::retry::RATE_LIMIT_MAX_RETRIES,
        ..Default::default()
    };
    let host = MoltisHost {
        tools,
        context,
        hooks,
        session,
        channel,
        callback,
        events: Mutex::default(),
        recording,
        inbox,
        steering: Mutex::default(),
        replacement: Mutex::default(),
    };
    let result = shared::run(turn, &host)
        .await
        .map_err(|error| match error {
            // The gateway replays the whole turn on ContextWindowExceeded.
            // A later iteration may already have committed a tool effect.
            // A first request interrupted after output is Interrupted instead.
            shared::Error::Provider(llm::Error::ContextLengthExceeded) if host.iteration() == 1 => {
                AgentRunError::ContextWindowExceeded(error.to_string())
            },
            _ => AgentRunError::Other(error.into()),
        })?;
    let (provider_name, model) = inner.active_destination();
    let provider = clients
        .iter()
        .find(|client| client.inner.name() == provider_name && client.inner.id() == model)
        .ok_or_else(|| AgentRunError::Other(anyhow::anyhow!("unknown answering destination")))?;
    let raw_llm_responses = std::mem::take(
        &mut *provider
            .raw
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    Ok(AgentRunResult {
        text: result.text,
        iterations: result.iterations,
        tool_calls_made: result.tool_calls_made,
        usage: result.usage,
        request_usage: result.request_usage,
        raw_llm_responses,
    })
}
