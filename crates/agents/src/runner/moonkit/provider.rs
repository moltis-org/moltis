//! Keep the concrete Moltis client, authentication, session affinity, and
//! transport. Pull directly from its stream so cancellation propagates by drop.
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use {futures::StreamExt, moonkit_llm as llm, serde_json::Value};

use crate::{model, runner::retry};

pub(super) struct Provider {
    pub inner: Arc<dyn model::LlmProvider>,
    pub raw: Mutex<Vec<Value>>,
    pub recording: Option<Arc<super::observation::Recording>>,
    pub tool_history: Option<crate::runner::ToolHistory>,
    pub selection: Option<crate::provider_chain::Selection>,
}

fn classify(message: &str) -> llm::Error {
    match retry::http_status(message) {
        Some(408 | 500..=599) => return llm::Error::DeliveryUnknown,
        Some(402) => return llm::Error::QuotaExceeded,
        Some(401) => return llm::Error::Authentication,
        Some(403) => return llm::Error::PermissionDenied,
        Some(400 | 413 | 422) if retry::is_context_window_error(message) => {
            return llm::Error::ContextLengthExceeded;
        },
        Some(429) if retry::is_billing_quota_error(message) => return llm::Error::QuotaExceeded,
        Some(429) => {
            return llm::Error::RateLimited {
                retry_after: retry::extract_retry_after_ms(message, 86_400_000)
                    .map(Duration::from_millis),
            };
        },
        None if retry::is_context_window_error(message) => {
            return llm::Error::ContextLengthInterrupted;
        },
        _ => {},
    }
    // Never propagate an unfiltered provider body into the shared event bus.
    llm::Error::Protocol("Moltis provider request failed".into())
}

fn controls(value: llm::AgentToolControls) -> model::AgentToolControls {
    model::AgentToolControls {
        active_tools: value.active_tools,
        session_key: value.session_key,
        tool_choice: value.tool_choice.map(|choice| match choice {
            llm::ToolChoice::None => model::ToolChoice::None,
            llm::ToolChoice::Auto => model::ToolChoice::Auto,
            llm::ToolChoice::Any => model::ToolChoice::Any,
            llm::ToolChoice::Tool { name } => model::ToolChoice::Tool { name },
        }),
    }
}

impl Provider {
    fn start(&self) -> llm::Result<()> {
        if let Some(history) = &self.tool_history {
            history.begin_request();
        }
        if let Some(retry_after) = self.selection.as_ref().and_then(|s| s.start()) {
            return Err(llm::Error::RateLimited {
                retry_after: Some(retry_after),
            });
        }
        Ok(())
    }

    fn event(&self, event: model::StreamEvent) -> llm::StreamEvent {
        use {llm::StreamEvent as To, model::StreamEvent as From};
        if let Some(recording) = &self.recording {
            recording.observe(&event);
        }
        match event {
            From::Delta(text) => To::Delta(text),
            From::ReasoningDelta(text) => To::ReasoningDelta(text),
            From::ProviderRaw(value) => {
                model::push_capped_provider_raw_event(
                    &mut self
                        .raw
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                    value,
                );
                // Moonkit only counts these. Keep the original private to Moltis.
                To::ProviderRaw(Value::Null)
            },
            From::ToolCallStart {
                id,
                name,
                index,
                metadata,
            } => {
                if let (Some(history), Some(scope), Some(fields)) = (
                    &self.tool_history,
                    self.inner.history_scope(),
                    metadata.as_ref(),
                ) {
                    history.record(scope, &id, &name, fields);
                }
                To::ToolCallStart {
                    id,
                    name,
                    index,
                    metadata,
                }
            },
            From::ToolCallArgumentsDelta { index, delta } => {
                To::ToolCallArgumentsDelta { index, delta }
            },
            From::ToolCallComplete { index } => To::ToolCallComplete { index },
            From::Done(usage) => {
                if let Some(selection) = &self.selection {
                    selection.done();
                }
                To::Done(usage)
            },
            From::Error(message) => {
                if let Some(selection) = &self.selection {
                    selection.failed(&message);
                }
                To::Error(classify(&message))
            },
        }
    }
}

#[async_trait::async_trait]
impl llm::LlmProvider for Provider {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn id(&self) -> &str {
        self.inner.id()
    }

    fn history_scope(&self) -> Option<String> {
        self.selection.as_ref().map(|selection| selection.scope())
    }

    fn supports_tools(&self) -> bool {
        self.inner.supports_tools()
    }

    fn supports_vision(&self) -> bool {
        self.inner.supports_vision()
    }

    fn context_window(&self) -> u32 {
        self.inner.context_window()
    }

    fn tool_mode(&self) -> Option<llm::ToolMode> {
        self.inner.tool_mode()
    }

    async fn complete(
        &self,
        messages: &[llm::ChatMessage],
        tools: &[Value],
    ) -> llm::Result<llm::CompletionResponse> {
        self.complete_with_options(messages, tools, &Default::default())
            .await
    }

    async fn complete_with_options(
        &self,
        messages: &[llm::ChatMessage],
        tools: &[Value],
        options: &llm::AgentToolControls,
    ) -> llm::Result<llm::CompletionResponse> {
        self.start()?;
        let controls = controls(options.clone());
        if let Some(recording) = &self.recording {
            recording.begin(self.inner.as_ref(), &controls, messages, tools.len());
        }
        match self
            .inner
            .complete_with_options(messages, tools, &controls)
            .await
        {
            Ok(response) => {
                if let Some(selection) = &self.selection {
                    selection.done();
                }
                Ok(response)
            },
            Err(error) => {
                let message = error.to_string();
                if let Some(recording) = &self.recording {
                    recording.finish(Err(&message));
                }
                if let Some(selection) = &self.selection {
                    selection.failed(&message);
                }
                Err(classify(&message))
            },
        }
    }

    fn stream(&self, messages: Vec<llm::ChatMessage>) -> llm::EventStream<'_> {
        if let Err(error) = self.start() {
            return Box::pin(futures::stream::iter([llm::StreamEvent::Error(error)]));
        }
        Box::pin(self.inner.stream(messages).map(|event| self.event(event)))
    }

    fn stream_with_tools_and_options_tracked(
        &self,
        messages: Vec<llm::ChatMessage>,
        tools: Vec<Value>,
        options: llm::AgentToolControls,
    ) -> llm::TrackedEventStream<'_> {
        use {llm::TrackedStreamEvent as To, model::TrackedStreamEvent as From};
        if let Err(error) = self.start() {
            return Box::pin(futures::stream::iter([To::Event(llm::StreamEvent::Error(
                error,
            ))]));
        }
        let options = controls(options);
        if let Some(recording) = &self.recording {
            recording.begin(self.inner.as_ref(), &options, &messages, tools.len());
        }
        let stream = self
            .inner
            .stream_with_tools_and_options_tracked(messages, tools, options);
        Box::pin(stream.map(|item| match item {
            From::Event(event) => To::Event(self.event(event)),
            From::Attempt(model::ProviderAttemptEvent::Started(identity)) => {
                To::Attempt(llm::ProviderAttemptEvent::Started(identity))
            },
            From::Attempt(model::ProviderAttemptEvent::Failed { identity, error }) => {
                To::Attempt(llm::ProviderAttemptEvent::Failed {
                    identity,
                    error: classify(&error),
                })
            },
        }))
    }
}
