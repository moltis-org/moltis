use std::{pin::Pin, sync::Arc, time::Duration};

use {async_trait::async_trait, futures::StreamExt, tokio_stream::Stream};

use super::{
    AgentToolControls, ChatMessage, CompletionResponse, ModelMetadata, ReasoningEffort, ToolChoice,
    Usage,
};

pub use moonkit_llm::ProviderIdentity;

/// Lifecycle events for attempts made by a provider wrapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderAttemptEvent {
    Started(ProviderIdentity),
    Failed {
        identity: ProviderIdentity,
        error: String,
    },
}

/// Event returned by the runner-facing tracked streaming API.
#[derive(Debug, Clone)]
pub enum TrackedStreamEvent {
    Attempt(ProviderAttemptEvent),
    Event(StreamEvent),
}

// ── Stream events ───────────────────────────────────────────────────────────

/// Events emitted during streaming LLM completion.
#[derive(Debug, Clone)]
pub enum StreamEvent {
    /// Text content delta.
    Delta(String),
    /// Raw provider event payload (for debugging API responses).
    ProviderRaw(serde_json::Value),
    /// Reasoning/planning text delta (not user-visible final answer text).
    ReasoningDelta(String),
    /// A tool call has started (content_block_start with tool_use).
    ToolCallStart {
        /// Tool call ID from the provider.
        id: String,
        /// Tool name being called.
        name: String,
        /// Index of this tool call in the response (0-based).
        index: usize,
        /// Provider-specific metadata (e.g. Gemini `thought_signature`).
        metadata: Option<serde_json::Map<String, serde_json::Value>>,
    },
    /// Streaming delta for tool call arguments (JSON fragment).
    ToolCallArgumentsDelta {
        /// Index of the tool call this delta belongs to.
        index: usize,
        /// JSON fragment to append to the arguments.
        delta: String,
    },
    /// A tool call's arguments are complete.
    ToolCallComplete {
        /// Index of the completed tool call.
        index: usize,
    },
    /// Stream completed successfully.
    Done(Usage),
    /// An error occurred.
    Error(String),
}

/// LLM provider trait (Anthropic, OpenAI, Google, etc.).
#[async_trait]
pub trait LlmProvider: Send + Sync {
    fn name(&self) -> &str;

    /// Model identifier (e.g. "claude-sonnet-4-20250514", "gpt-4o").
    fn id(&self) -> &str;

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse>;

    async fn complete_with_options(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
    ) -> anyhow::Result<CompletionResponse> {
        reject_unsupported_tool_choice(self.name(), options)?;
        self.complete(messages, tools).await
    }

    /// Complete while reporting each concrete provider attempt.
    async fn complete_with_options_tracked(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
        on_attempt: &mut (dyn FnMut(ProviderAttemptEvent) + Send),
    ) -> anyhow::Result<CompletionResponse> {
        let identity = ProviderIdentity::new(self.name(), self.id());
        on_attempt(ProviderAttemptEvent::Started(identity.clone()));
        let result = self.complete_with_options(messages, tools, options).await;
        if let Err(error) = &result {
            on_attempt(ProviderAttemptEvent::Failed {
                identity,
                error: error.to_string(),
            });
        }
        result
    }

    /// An explicit, ordered set of permitted clients for this turn.
    fn provider_chain(&self) -> Option<&crate::provider_chain::ProviderChain> {
        None
    }

    /// Reasoning variants share their original registry client's cooldown.
    /// A new registration starts a fresh circuit even for the same model ID.
    fn circuit_owner(&self) -> Option<&Arc<dyn LlmProvider>> {
        None
    }

    /// Only immutable clients that can prove a stable account and endpoint
    /// should opt in to replaying private fields from persisted history.
    fn history_scope(&self) -> Option<super::HistoryScope> {
        None
    }

    /// Scope of the client that actually emitted the current event.
    fn active_history_scope(&self) -> Option<super::HistoryScope> {
        self.history_scope()
    }

    /// Concrete provider and model for the current request, including fallback.
    fn active_destination(&self) -> (&str, &str) {
        (self.name(), self.id())
    }

    /// Opt into Lumen only for single-destination clients with complete
    /// streaming events. Wrappers that choose a fallback independently must
    /// stay on the Moltis loop until the host authorizes each destination.
    fn supports_moonkit_streaming(&self) -> bool {
        false
    }

    /// Supports Lumen's explicit, nonstreaming completion path.
    fn supports_moonkit_completion(&self) -> bool {
        false
    }

    /// Whether this provider supports tool/function calling.
    /// Defaults to false; providers that handle the `tools` parameter
    /// in `complete()` should override this to return true.
    fn supports_tools(&self) -> bool {
        false
    }

    /// Context window size in tokens for this model.
    /// Used to detect when conversation approaches the limit and trigger auto-compact.
    fn context_window(&self) -> u32 {
        200_000
    }

    /// Whether this provider supports vision (image inputs).
    /// When true, tool results containing images will be sent as multimodal
    /// content blocks instead of stripping the image data.
    fn supports_vision(&self) -> bool {
        false
    }

    /// Configured tool mode for this provider, if any.
    ///
    /// Returns `None` when the provider has no explicit tool mode override
    /// (the caller should fall back to `Auto` behavior based on `supports_tools()`).
    fn tool_mode(&self) -> Option<moltis_config::ToolMode> {
        None
    }

    /// Stream a completion, yielding delta/done/error events.
    fn stream(
        &self,
        messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>>;

    /// Stream a completion with tool support.
    ///
    /// Like `stream()`, but accepts tool schemas and can emit `ToolCallStart`,
    /// `ToolCallArgumentsDelta`, and `ToolCallComplete` events in addition to
    /// text deltas.
    ///
    /// Default implementation falls back to `stream()` (ignoring tools).
    /// Providers with native streaming tool support should override this.
    fn stream_with_tools(
        &self,
        messages: Vec<ChatMessage>,
        _tools: Vec<serde_json::Value>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.stream(messages)
    }

    fn stream_with_tools_and_options(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        if let Err(error) = reject_unsupported_tool_choice(self.name(), &options) {
            return Box::pin(tokio_stream::once(StreamEvent::Error(error.to_string())));
        }
        self.stream_with_tools(messages, tools)
    }

    /// Stream while reporting the concrete provider/model selected for the attempt.
    fn stream_with_tools_and_options_tracked(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + '_>> {
        let attempt = TrackedStreamEvent::Attempt(ProviderAttemptEvent::Started(
            ProviderIdentity::new(self.name(), self.id()),
        ));
        Box::pin(
            tokio_stream::once(attempt).chain(
                self.stream_with_tools_and_options(messages, tools, options)
                    .map(TrackedStreamEvent::Event),
            ),
        )
    }

    /// Configured reasoning effort for this provider instance, if any.
    ///
    /// Providers that support extended thinking (Anthropic, OpenAI o-series)
    /// use this value when building API requests.
    fn reasoning_effort(&self) -> Option<ReasoningEffort> {
        None
    }

    /// Return a new provider with reasoning effort set, if supported.
    ///
    /// Returns `None` for providers that don't support reasoning effort.
    /// Used by sub-agent spawning to apply per-agent reasoning settings
    /// without mutating the shared registry provider.
    fn with_reasoning_effort(
        self: Arc<Self>,
        _effort: ReasoningEffort,
    ) -> Option<Arc<dyn LlmProvider>> {
        None
    }

    /// Send the cheapest request available that proves the model can answer.
    ///
    /// The default implementation streams a tiny prompt and returns as soon as
    /// the first text delta or terminal event arrives. Providers can override
    /// this to use provider-specific low-cost probe requests.
    async fn probe(&self) -> anyhow::Result<()> {
        let timeout = self.probe_timeout();
        let probe = vec![ChatMessage::user("ping")];
        let mut stream = self.stream(probe);

        let result = tokio::time::timeout(timeout, async {
            while let Some(event) = stream.next().await {
                match event {
                    StreamEvent::Delta(_) | StreamEvent::Done(_) => return Ok(()),
                    StreamEvent::Error(err) => return Err(anyhow::anyhow!(err)),
                    _ => continue,
                }
            }
            Err(anyhow::anyhow!("stream ended without producing any output"))
        })
        .await;

        drop(stream);

        match result {
            Ok(inner) => inner,
            Err(_) => Err(anyhow::anyhow!(
                "Connection timed out after {} seconds",
                timeout.as_secs()
            )),
        }
    }

    /// Timeout for the completion-based `probe()` fallback.
    ///
    /// Providers with slow model loading (e.g. local LLM servers) should
    /// override this with a longer duration. The default is 30 seconds.
    fn probe_timeout(&self) -> Duration {
        Duration::from_secs(30)
    }

    /// Check whether the provider is reachable and knows about this model.
    ///
    /// Unlike [`probe()`](Self::probe), this does **not** require the model to
    /// generate output. It uses lightweight endpoints such as `GET /v1/models`
    /// or `POST /api/show` to verify model availability without triggering
    /// model loading.
    ///
    /// The default implementation falls back to [`probe()`](Self::probe).
    /// Providers should override this with a catalog/listing check whenever
    /// the server supports one.
    async fn check_availability(&self) -> anyhow::Result<()> {
        self.probe().await
    }

    /// Fetch runtime model metadata from the provider API.
    ///
    /// The default implementation returns a `ModelMetadata` derived from the
    /// static `context_window()` value. Providers that support a `/models`
    /// endpoint can override this to fetch the actual context length at runtime.
    async fn model_metadata(&self) -> anyhow::Result<ModelMetadata> {
        Ok(ModelMetadata {
            id: self.id().to_string(),
            context_length: self.context_window(),
        })
    }
}

fn reject_unsupported_tool_choice(
    provider_name: &str,
    options: &AgentToolControls,
) -> anyhow::Result<()> {
    if matches!(
        options.tool_choice,
        Some(ToolChoice::Tool { .. } | ToolChoice::Any)
    ) {
        anyhow::bail!("provider {provider_name} does not support forced tool_choice");
    }
    Ok(())
}
