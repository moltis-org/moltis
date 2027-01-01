//! The caller owns the root trace. A sampled turn opens one Moltis
//! generation per actual transport attempt, after hooks have edited the input.
//! Dropping the future drops an unfinished StepGuard as cancelled.
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use {
    moltis_observability::{StepGuard, TurnRecorder},
    moonkit_harness::ToolHookAction,
    moonkit_llm::{
        ChatMessage, CompletionResponse, ProviderIdentity, ToolCall, sanitize_tool_result,
    },
    serde_json::{Value, json},
};

use crate::{
    model::{AgentToolControls, LlmProvider, StreamEvent},
    runner::instrumentation,
};

struct Generation {
    step: StepGuard,
    reasoning_tokens: u32,
    finish_reason: Option<String>,
}

struct Tool {
    step: StepGuard,
    success: bool,
}

pub(super) struct Recording {
    // Sibling calls may overlap or complete out of order. IDs only index
    // this turn's pending guards and are never sent to an observation sink.
    tools: Mutex<HashMap<String, Tool>>,
    max_bytes: usize,
    current: Mutex<Option<Generation>>,
    iteration: AtomicUsize,
    turn: Arc<Option<TurnRecorder>>,
}

impl Recording {
    pub(super) fn new(turn: Arc<Option<TurnRecorder>>, max_bytes: usize) -> Option<Arc<Self>> {
        turn.as_ref()
            .as_ref()?
            .set_metadata("runner", json!("moonkit"));
        Some(Arc::new(Self {
            current: Mutex::default(),
            tools: Mutex::default(),
            max_bytes,
            iteration: AtomicUsize::new(1),
            turn,
        }))
    }

    pub(super) fn iteration(&self, iteration: usize) {
        self.iteration.store(iteration, Ordering::Relaxed);
    }

    pub(super) fn begin(
        &self,
        provider: &dyn LlmProvider,
        controls: &AgentToolControls,
        messages: &[ChatMessage],
        tool_count: usize,
    ) {
        let Some(turn) = self.turn.as_ref() else {
            return;
        };
        turn.set_metadata("provider", json!(provider.name()));
        turn.set_metadata("model", json!(provider.id()));
        let step = instrumentation::begin_generation_step(
            Some(turn),
            &ProviderIdentity::new(provider.name(), provider.id()),
            provider,
            controls,
            self.iteration.load(Ordering::Relaxed),
            tool_count,
            messages,
        );
        *self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = step.map(|step| Generation {
            step,
            reasoning_tokens: 0,
            finish_reason: None,
        });
    }

    pub(super) fn observe(&self, event: &StreamEvent) {
        if let StreamEvent::Error(message) = event {
            self.finish(Err(message));
            return;
        }
        let mut lock = self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(current) = lock.as_mut() else {
            return;
        };
        match event {
            StreamEvent::Delta(_)
            | StreamEvent::ReasoningDelta(_)
            | StreamEvent::ToolCallStart { .. }
            | StreamEvent::ToolCallArgumentsDelta { .. } => current.step.mark_first_token(),
            StreamEvent::ProviderRaw(raw) => {
                if let Some(reason) = instrumentation::finish_reason(raw) {
                    current.finish_reason = Some(reason);
                }
                if let Some(tokens) = instrumentation::reasoning_tokens(raw) {
                    current.reasoning_tokens = tokens;
                }
            },
            _ => {},
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashMap<String, Tool>> {
        self.tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn begin_tool(&self, call: &ToolCall) {
        let Some(turn) = self.turn.as_ref() else {
            return;
        };
        let step = turn.step(
            instrumentation::tool_observation_kind(&call.name),
            &call.name,
        );
        self.pending().insert(call.id.clone(), Tool {
            step,
            success: false,
        });
    }

    pub(super) fn dispatch(&self, call: &ToolCall, context: Option<&Value>) {
        if let Some(tool) = self.pending().get_mut(&call.id) {
            instrumentation::tool_input(&mut tool.step, &call.arguments, context);
        }
    }

    pub(super) fn outcome(&self, id: &str, success: bool) {
        if let Some(tool) = self.pending().get_mut(id) {
            tool.success = success;
        }
    }

    pub(super) fn persist(
        &self,
        call: &ToolCall,
        name: &str,
        result: &Value,
        action: &ToolHookAction,
    ) {
        let pending = self.pending().remove(&call.id);
        let Some(Tool { step, success }) = pending else {
            // Pre-validation rejection, before BeforeToolCall. Never export
            // unsolicited arguments, decoder diagnostics or unknown names.
            if let Some(turn) = self.turn.as_ref() {
                let mut step = turn.step(instrumentation::tool_observation_kind(name), name);
                step.fail("tool rejected before execution");
                step.finish();
            }
            return;
        };
        // Mirror the shared runner's final envelope. No original output or
        // error may bypass a persistence hook through the observer.
        let blocked;
        let persisted = match action {
            ToolHookAction::Continue => result,
            ToolHookAction::ModifyPayload(value) => value,
            ToolHookAction::Block(reason) => {
                blocked = json!({"error":format!("blocked by hook: {reason}")});
                &blocked
            },
        };
        let output = sanitize_tool_result(&persisted.to_string(), self.max_bytes);
        instrumentation::finish_tool_step(Some(step), &output, success, None, persisted);
    }

    pub(super) fn finish(&self, response: Result<&CompletionResponse, &str>) {
        let current = self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let Some(Generation {
            mut step,
            reasoning_tokens,
            finish_reason,
        }) = current
        else {
            return;
        };
        let mut usage = response
            .map(|r| instrumentation::to_token_usage(&r.usage))
            .unwrap_or_default();
        usage.reasoning = reasoning_tokens;
        step.set_usage(usage);
        match response {
            Ok(response) => {
                instrumentation::generation_output(
                    &mut step,
                    response.text.as_deref(),
                    &response.tool_calls,
                    finish_reason,
                );
            },
            Err(message) => step.fail(instrumentation::request_failure(message)),
        }
        step.finish();
    }
}
