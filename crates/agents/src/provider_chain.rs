//! Provider failover chain with per-provider circuit breakers.
//!
//! `ProviderChain` wraps a primary `LlmProvider` with a list of fallbacks.
//! When the primary fails with a confirmed rejection (rate limit, auth),
//! it automatically tries the next provider in the chain, skipping any that have
//! their circuit breaker tripped.

use std::{
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use {
    async_trait::async_trait,
    tokio_stream::{Stream, StreamExt},
    tracing::warn,
};

#[cfg(feature = "metrics")]
use moltis_metrics::{counter, histogram, labels, llm as llm_metrics};

use crate::model::{
    AgentToolControls, ChatMessage, CompletionResponse, LlmProvider, ProviderAttemptEvent,
    ProviderIdentity, StreamEvent, TrackedStreamEvent,
};

pub(crate) mod routing;
pub use routing::ProviderCircuits;

pub use crate::model::destination_history;

/// How a provider error should be handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderErrorKind {
    /// 429 — rotate to next provider.
    RateLimit,
    /// 401/403 — rotate (bad key or permissions).
    AuthError,
    /// 5xx — delivery is ambiguous.
    ServerError,
    /// Billing/usage limit exhausted — rotate.
    BillingExhausted,
    /// Context window exceeded — don't rotate, caller should compact.
    ContextWindow,
    /// 400, bad format — don't rotate, it'll fail everywhere.
    InvalidRequest,
    /// Unrecognised error — delivery is ambiguous.
    Unknown,
}

impl ProviderErrorKind {
    /// Whether this error kind should trigger failover to the next provider.
    #[must_use]
    pub fn should_failover(self) -> bool {
        matches!(
            self,
            Self::RateLimit | Self::AuthError | Self::BillingExhausted
        )
    }
}

/// Error patterns for context window overflow (reused from runner.rs).
const CONTEXT_WINDOW_PATTERNS: &[&str] = &[
    "context_length_exceeded",
    "context_window_exceeded",
    "model_context_window_exceeded",
    "max_tokens",
    "too many tokens",
    "request too large",
    "maximum context length",
    "context window",
    "token limit",
    "input too long",
    "input_too_long",
    "content_too_large",
    "request_too_large",
];

/// Classify an error into a `ProviderErrorKind` based on the error message.
#[must_use]
pub fn classify_error(err: &anyhow::Error) -> ProviderErrorKind {
    let raw = err.to_string();
    let status = routing::rejection(&raw);
    if status != ProviderErrorKind::Unknown {
        return status;
    }
    // Best-effort diagnostic classification only. The routing path requires
    // an actual status envelope before contacting another destination.
    let msg = raw.to_lowercase();

    // Context window — must check first since "request too large" overlaps.
    if CONTEXT_WINDOW_PATTERNS.iter().any(|p| msg.contains(p)) {
        return ProviderErrorKind::ContextWindow;
    }

    // Rate limiting.
    if msg.contains("429")
        || msg.contains("rate limit")
        || msg.contains("rate_limit")
        || msg.contains("too many requests")
    {
        return ProviderErrorKind::RateLimit;
    }

    // Auth errors.
    if msg.contains("401")
        || msg.contains("403")
        || msg.contains("unauthorized")
        || msg.contains("forbidden")
        || msg.contains("invalid api key")
        || msg.contains("invalid_api_key")
        || msg.contains("authentication")
    {
        return ProviderErrorKind::AuthError;
    }

    // Billing / quota exhaustion.
    if msg.contains("billing")
        || msg.contains("quota")
        || msg.contains("insufficient_quota")
        || msg.contains("usage limit")
        || msg.contains("credit")
    {
        return ProviderErrorKind::BillingExhausted;
    }

    // Server errors.
    if msg.contains("500")
        || msg.contains("502")
        || msg.contains("503")
        || msg.contains("504")
        || msg.contains("internal server error")
        || msg.contains("bad gateway")
        || msg.contains("service unavailable")
        || msg.contains("overloaded")
    {
        return ProviderErrorKind::ServerError;
    }

    // Invalid request (400-level, non-auth, non-rate-limit).
    if msg.contains("400") || msg.contains("bad request") || msg.contains("invalid_request") {
        return ProviderErrorKind::InvalidRequest;
    }

    ProviderErrorKind::Unknown
}

// ── Circuit breaker (same pattern as embeddings_fallback.rs) ─────────────

/// Circuit breaker state for a single provider.
struct ProviderState {
    consecutive_failures: AtomicUsize,
    last_failure: Mutex<Option<Instant>>,
    retry_at: Mutex<Option<Instant>>,
    #[cfg(feature = "moonkit-runner")]
    scope: String,
}

impl ProviderState {
    fn new() -> Self {
        Self {
            consecutive_failures: AtomicUsize::new(0),
            last_failure: Mutex::new(None),
            retry_at: Mutex::new(None),
            #[cfg(feature = "moonkit-runner")]
            scope: uuid::Uuid::new_v4().to_string(),
        }
    }

    fn record_success(&self) {
        self.consecutive_failures.store(0, Ordering::SeqCst);
    }

    fn record_failure(&self) {
        self.consecutive_failures.fetch_add(1, Ordering::SeqCst);
        *self.last_failure.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    /// Returns `true` when the circuit is open (provider should be skipped).
    /// Trips after 3 consecutive failures; resets after 60s cooldown.
    fn is_tripped(&self) -> bool {
        let failures = self.consecutive_failures.load(Ordering::SeqCst);
        if failures < 3 {
            return false;
        }
        let last = self.last_failure.lock().unwrap_or_else(|e| e.into_inner());
        match *last {
            Some(t) if t.elapsed() < Duration::from_secs(60) => true,
            _ => {
                drop(last);
                self.consecutive_failures.store(0, Ordering::SeqCst);
                false
            },
        }
    }
}

/// A provider entry in the failover chain.
struct ChainEntry {
    provider: Arc<dyn LlmProvider>,
    state: Arc<ProviderState>,
}

/// Failover chain that tries providers in order, with circuit breakers.
///
/// Implements `LlmProvider` itself so callers don't need to know about failover.
pub struct ProviderChain {
    chain: Vec<ChainEntry>,
    selected: Arc<AtomicUsize>,
    last_succeeded_index: Arc<AtomicUsize>,
    // The original message list can still contain a fallback's private tool
    // data several iterations after the primary starts answering again.
    mixed_history: Arc<AtomicBool>,
    #[cfg(feature = "moonkit-runner")]
    pub(crate) shared: moonkit_harness::CircuitBreakers,
}

/// Per-destination feedback from Lumen. The default Moltis loop and
/// stream-only requests must honor the same cooldowns.
#[cfg(feature = "moonkit-runner")]
pub(crate) struct Selection {
    active: Arc<AtomicUsize>,
    success: Arc<AtomicUsize>,
    mixed_history: Arc<AtomicBool>,
    state: Arc<ProviderState>,
    index: usize,
}

#[cfg(feature = "moonkit-runner")]
impl Selection {
    pub(crate) fn scope(&self) -> String {
        self.state.scope.clone()
    }

    pub(crate) fn start(&self) -> Option<Duration> {
        self.active.store(self.index, Ordering::Relaxed);
        self.state.remaining()
    }

    pub(crate) fn done(&self) {
        if self.index != 0 {
            self.mixed_history.store(true, Ordering::Relaxed);
        }
        self.success.store(self.index, Ordering::Relaxed);
        self.state.record_success();
    }

    pub(crate) fn failed(&self, message: &str) {
        let kind = routing::rejection(message);
        if kind.should_failover() {
            self.state.failed_request(kind, message);
        }
    }
}

impl ProviderChain {
    /// Build a chain from a list of providers (primary first, then fallbacks).
    pub fn new(providers: Vec<Arc<dyn LlmProvider>>) -> Self {
        ProviderCircuits::default().chain(providers)
    }

    #[cfg(feature = "moonkit-runner")]
    pub(crate) fn destinations(&self) -> impl Iterator<Item = &Arc<dyn LlmProvider>> {
        self.chain.iter().map(|entry| &entry.provider)
    }

    #[cfg(feature = "moonkit-runner")]
    pub(crate) fn selection(&self, index: usize) -> Selection {
        Selection {
            active: self.selected.clone(),
            success: self.last_succeeded_index.clone(),
            mixed_history: self.mixed_history.clone(),
            state: self.chain[index].state.clone(),
            index,
        }
    }

    /// Build a chain with one provider (no failover). Useful as a passthrough.
    pub fn single(provider: Arc<dyn LlmProvider>) -> Self {
        Self::new(vec![provider])
    }

    /// Model ID of the provider that most recently succeeded in this chain
    /// (defaults to the primary provider before any completion succeeds).
    #[must_use]
    pub fn last_used_model(&self) -> &str {
        let idx = self.last_succeeded_index.load(Ordering::SeqCst);
        self.chain
            .get(idx)
            .unwrap_or_else(|| self.primary())
            .provider
            .id()
    }

    fn record_destination(&self, index: usize) {
        if index != 0 {
            self.mixed_history.store(true, Ordering::Relaxed);
        }
        self.last_succeeded_index.store(index, Ordering::SeqCst);
    }

    fn primary(&self) -> &ChainEntry {
        &self.chain[0]
    }

    fn failover_stream(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + '_>> {
        Box::pin(async_stream::stream! {
            let mut errors = Vec::new();
            let force_primary = self.chain.iter().all(|entry| entry.state.is_tripped());

            for (index, entry) in self.chain.iter().enumerate() {
                if entry.state.remaining().is_some()
                || (entry.state.is_tripped() && !(force_primary && index == 0))
                || (index != 0 && !routing::compatible(entry.provider.as_ref(), &messages, !tools.is_empty())) {
                    continue;
                }

                self.selected.store(index, Ordering::Relaxed);
                let identity = ProviderIdentity::new(entry.provider.name(), entry.provider.id());
                yield TrackedStreamEvent::Attempt(ProviderAttemptEvent::Started(
                    identity.clone(),
                ));

                let mut request = messages.clone();
                let mut controls = options.clone();
                if index != 0 || self.mixed_history.load(Ordering::Relaxed) {
                    controls.session_key = None;
                    routing::portable(&mut request);
                }
                let mut stream = entry.provider.stream_with_tools_and_options(
                    request, tools.clone(), controls,
                );
                let mut emitted_output = false;
                let mut retry_next = false;

                while let Some(event) = stream.next().await {
                    match event {
                        StreamEvent::Error(error) => {
                            let kind = routing::rejection(&error);
                            entry.state.failed_request(kind, &error);
                            yield TrackedStreamEvent::Attempt(ProviderAttemptEvent::Failed {
                                identity: identity.clone(),
                                error: error.clone(),
                            });

                            if kind.should_failover() && !emitted_output {
                                warn!(
                                    provider = entry.provider.id(),
                                    kind = ?kind,
                                    "provider stream failed, trying next in chain"
                                );
                                errors.push(format!("{}: {kind:?}", entry.provider.id()));
                                retry_next = true;
                                break;
                            }

                            yield TrackedStreamEvent::Event(StreamEvent::Error(error));
                            return;
                        },
                        StreamEvent::Done(usage) => {
                            entry.state.record_success();
                            self.record_destination(index);
                            yield TrackedStreamEvent::Event(StreamEvent::Done(usage));
                            return;
                        },
                        event => {
                            emitted_output = true;
                            yield TrackedStreamEvent::Event(event);
                        },
                    }
                }

                if retry_next {
                    continue;
                }

                let error = "provider stream ended without a terminal event".to_string();
                entry.state.record_failure();
                yield TrackedStreamEvent::Attempt(ProviderAttemptEvent::Failed {
                    identity: identity.clone(),
                    error: error.clone(),
                });
                yield TrackedStreamEvent::Event(StreamEvent::Error(error));
                return;
            }

            yield TrackedStreamEvent::Event(StreamEvent::Error(format!(
                "all providers in failover chain failed: {}",
                errors.join("; ")
            )));
        })
    }
}

#[async_trait]
impl LlmProvider for ProviderChain {
    fn provider_chain(&self) -> Option<&ProviderChain> {
        Some(self)
    }

    fn history_scope(&self) -> Option<crate::model::HistoryScope> {
        self.primary().provider.history_scope()
    }

    fn active_history_scope(&self) -> Option<crate::model::HistoryScope> {
        self.chain[self.selected.load(Ordering::Relaxed)]
            .provider
            .history_scope()
    }

    fn active_destination(&self) -> (&str, &str) {
        let provider = &self.chain[self.selected.load(Ordering::Relaxed)].provider;
        (provider.name(), provider.id())
    }

    fn supports_vision(&self) -> bool {
        self.primary().provider.supports_vision()
    }

    fn tool_mode(&self) -> Option<moltis_config::ToolMode> {
        self.primary().provider.tool_mode()
    }

    fn name(&self) -> &str {
        self.primary().provider.name()
    }

    fn id(&self) -> &str {
        self.primary().provider.id()
    }

    fn supports_tools(&self) -> bool {
        self.primary().provider.supports_tools()
    }

    fn context_window(&self) -> u32 {
        self.primary().provider.context_window()
    }

    async fn complete(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
    ) -> anyhow::Result<CompletionResponse> {
        self.complete_with_options(messages, tools, &AgentToolControls::default())
            .await
    }

    async fn complete_with_options(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
    ) -> anyhow::Result<CompletionResponse> {
        let mut ignore_attempt = |_: ProviderAttemptEvent| {};
        self.complete_with_options_tracked(messages, tools, options, &mut ignore_attempt)
            .await
    }

    async fn complete_with_options_tracked(
        &self,
        messages: &[ChatMessage],
        tools: &[serde_json::Value],
        options: &AgentToolControls,
        on_attempt: &mut (dyn FnMut(ProviderAttemptEvent) + Send),
    ) -> anyhow::Result<CompletionResponse> {
        let mut errors = Vec::new();
        let force_primary = self.chain.iter().all(|entry| entry.state.is_tripped());
        #[cfg(feature = "metrics")]
        let start = Instant::now();

        for (index, entry) in self.chain.iter().enumerate() {
            if entry.state.remaining().is_some()
                || (entry.state.is_tripped() && !(force_primary && index == 0))
                || (index != 0
                    && !routing::compatible(entry.provider.as_ref(), messages, !tools.is_empty()))
            {
                continue;
            }
            self.selected.store(index, Ordering::Relaxed);
            let mut request = std::borrow::Cow::Borrowed(messages);
            let mut controls = options.clone();
            if index != 0 || self.mixed_history.load(Ordering::Relaxed) {
                controls.session_key = None;
                routing::portable(request.to_mut());
            }

            #[cfg(feature = "metrics")]
            let provider_name = entry.provider.name().to_string();
            #[cfg(feature = "metrics")]
            let model_id = entry.provider.id().to_string();

            match entry
                .provider
                .complete_with_options_tracked(&request, tools, &controls, on_attempt)
                .await
            {
                Ok(resp) => {
                    entry.state.record_success();
                    self.record_destination(index);

                    // Record metrics on successful completion
                    #[cfg(feature = "metrics")]
                    {
                        let duration = start.elapsed().as_secs_f64();

                        counter!(
                            llm_metrics::COMPLETIONS_TOTAL,
                            labels::PROVIDER => provider_name.clone(),
                            labels::MODEL => model_id.clone()
                        )
                        .increment(1);

                        counter!(
                            llm_metrics::INPUT_TOKENS_TOTAL,
                            labels::PROVIDER => provider_name.clone(),
                            labels::MODEL => model_id.clone()
                        )
                        .increment(u64::from(resp.usage.input_tokens));

                        counter!(
                            llm_metrics::OUTPUT_TOKENS_TOTAL,
                            labels::PROVIDER => provider_name.clone(),
                            labels::MODEL => model_id.clone()
                        )
                        .increment(u64::from(resp.usage.output_tokens));

                        counter!(
                            llm_metrics::CACHE_READ_TOKENS_TOTAL,
                            labels::PROVIDER => provider_name.clone(),
                            labels::MODEL => model_id.clone()
                        )
                        .increment(u64::from(resp.usage.cache_read_tokens));

                        counter!(
                            llm_metrics::CACHE_WRITE_TOKENS_TOTAL,
                            labels::PROVIDER => provider_name.clone(),
                            labels::MODEL => model_id.clone()
                        )
                        .increment(u64::from(resp.usage.cache_write_tokens));

                        histogram!(
                            llm_metrics::COMPLETION_DURATION_SECONDS,
                            labels::PROVIDER => provider_name,
                            labels::MODEL => model_id
                        )
                        .record(duration);
                    }

                    return Ok(resp);
                },
                Err(e) => {
                    let msg = e.to_string();
                    let kind = routing::rejection(&msg);
                    entry.state.failed_request(kind, &msg);

                    // Record error metrics
                    #[cfg(feature = "metrics")]
                    {
                        counter!(
                            llm_metrics::COMPLETION_ERRORS_TOTAL,
                            labels::PROVIDER => provider_name.clone(),
                            labels::MODEL => model_id.clone(),
                            labels::ERROR_TYPE => format!("{kind:?}")
                        )
                        .increment(1);
                    }

                    if !kind.should_failover() {
                        // Non-retryable error — propagate immediately.
                        return Err(e);
                    }

                    warn!(
                        provider = entry.provider.id(),
                        kind = ?kind,
                        "provider failed, trying next in chain"
                    );
                    errors.push(format!("{}: {kind:?}", entry.provider.id()));
                },
            }
        }

        anyhow::bail!(
            "all providers in failover chain failed: {}",
            errors.join("; ")
        )
    }

    fn stream(
        &self,
        messages: Vec<ChatMessage>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        self.stream_with_tools(messages, vec![])
    }

    fn stream_with_tools(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(
            self.failover_stream(messages, tools, AgentToolControls::default())
                .filter_map(|event| match event {
                    TrackedStreamEvent::Attempt(_) => None,
                    TrackedStreamEvent::Event(event) => Some(event),
                }),
        )
    }

    fn stream_with_tools_and_options(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
        Box::pin(
            self.failover_stream(messages, tools, options)
                .filter_map(|event| match event {
                    TrackedStreamEvent::Attempt(_) => None,
                    TrackedStreamEvent::Event(event) => Some(event),
                }),
        )
    }

    fn stream_with_tools_and_options_tracked(
        &self,
        messages: Vec<ChatMessage>,
        tools: Vec<serde_json::Value>,
        options: AgentToolControls,
    ) -> Pin<Box<dyn Stream<Item = TrackedStreamEvent> + Send + '_>> {
        self.failover_stream(messages, tools, options)
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::model::{ChatMessage, StreamEvent, Usage},
        async_trait::async_trait,
        tokio_stream::StreamExt,
    };

    /// A mock provider that always succeeds.
    struct SuccessProvider {
        id: &'static str,
    }

    #[async_trait]
    impl LlmProvider for SuccessProvider {
        fn name(&self) -> &str {
            "success"
        }

        fn id(&self) -> &str {
            self.id
        }

        async fn complete(
            &self,
            _messages: &[ChatMessage],
            _tools: &[serde_json::Value],
        ) -> anyhow::Result<CompletionResponse> {
            Ok(CompletionResponse {
                reasoning: None,
                text: Some("ok".into()),
                tool_calls: vec![],
                usage: Usage {
                    input_tokens: 1,
                    output_tokens: 1,
                    ..Default::default()
                },
            })
        }

        fn stream(
            &self,
            _messages: Vec<ChatMessage>,
        ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
            Box::pin(tokio_stream::once(StreamEvent::Done(Usage {
                input_tokens: 1,
                output_tokens: 1,
                ..Default::default()
            })))
        }
    }

    /// A mock provider that always fails with a configurable error message.
    struct FailingProvider {
        id: &'static str,
        error_msg: &'static str,
    }

    #[async_trait]
    impl LlmProvider for FailingProvider {
        fn name(&self) -> &str {
            "failing"
        }

        fn id(&self) -> &str {
            self.id
        }

        async fn complete(
            &self,
            _messages: &[ChatMessage],
            _tools: &[serde_json::Value],
        ) -> anyhow::Result<CompletionResponse> {
            anyhow::bail!("{}", self.error_msg)
        }

        fn stream(
            &self,
            _messages: Vec<ChatMessage>,
        ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
            Box::pin(tokio_stream::once(StreamEvent::Error(
                self.error_msg.into(),
            )))
        }
    }

    struct EmptyStreamProvider;

    #[async_trait]
    impl LlmProvider for EmptyStreamProvider {
        fn name(&self) -> &str {
            "empty"
        }

        fn id(&self) -> &str {
            "empty"
        }

        async fn complete(
            &self,
            _messages: &[ChatMessage],
            _tools: &[serde_json::Value],
        ) -> anyhow::Result<CompletionResponse> {
            anyhow::bail!("not used")
        }

        fn stream(
            &self,
            _messages: Vec<ChatMessage>,
        ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
            Box::pin(tokio_stream::empty())
        }
    }

    #[tokio::test]
    async fn primary_succeeds_no_failover() {
        let chain = ProviderChain::new(vec![
            Arc::new(SuccessProvider { id: "primary" }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let resp = chain.complete(&[], &[]).await.unwrap();
        assert_eq!(resp.text.as_deref(), Some("ok"));
        assert_eq!(chain.id(), "primary");
    }

    #[tokio::test]
    async fn failover_on_rate_limit() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "primary",
                error_msg: "HTTP 429: rate limit exceeded",
            }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let resp = chain.complete(&[], &[]).await.unwrap();
        assert_eq!(resp.text.as_deref(), Some("ok"));
        assert_eq!(chain.id(), "primary");
        assert_eq!(chain.last_used_model(), "fallback");
    }

    #[tokio::test]
    async fn non_streaming_attempts_report_fallback_identity() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "primary",
                error_msg: "HTTP 429: rate limit exceeded",
            }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);
        let mut attempts = Vec::new();

        let response = chain
            .complete_with_options_tracked(
                &[],
                &[],
                &AgentToolControls::default(),
                &mut |attempt| attempts.push(attempt),
            )
            .await
            .unwrap();

        assert_eq!(response.text.as_deref(), Some("ok"));
        assert_eq!(attempts, vec![
            ProviderAttemptEvent::Started(ProviderIdentity::new("failing", "primary")),
            ProviderAttemptEvent::Failed {
                identity: ProviderIdentity::new("failing", "primary"),
                error: "HTTP 429: rate limit exceeded".into(),
            },
            ProviderAttemptEvent::Started(ProviderIdentity::new("success", "fallback")),
        ]);
    }

    #[tokio::test]
    async fn completion_failover_requires_a_known_rejection_envelope() {
        for (error_msg, fallback) in [
            ("Anthropic API error HTTP 429 Too Many Requests: busy", true),
            ("GitHub Copilot API error HTTP 401: unauthorized", true),
            ("GitHub Copilot Responses API error HTTP 402: quota", true),
            ("Kimi Code API error HTTP 429: busy", true),
            ("openai-codex API error HTTP 429: busy", true),
            ("diagnostic: Anthropic API error HTTP 429: busy", false),
            ("Unknown API error HTTP 429: busy", false),
            ("GitHub Copilot API error HTTP 503: HTTP 429: busy", false),
        ] {
            let chain = ProviderChain::new(vec![
                Arc::new(FailingProvider {
                    id: "primary",
                    error_msg,
                }),
                Arc::new(SuccessProvider { id: "fallback" }),
            ]);
            assert_eq!(
                chain.complete(&[], &[]).await.is_ok(),
                fallback,
                "{error_msg}"
            );
        }
    }

    #[tokio::test]
    async fn no_failover_on_server_error() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "primary",
                error_msg: "HTTP 500: rate limit",
            }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let error = chain.complete(&[], &[]).await.unwrap_err();
        assert_eq!(error.to_string(), "HTTP 500: rate limit");
        assert_eq!(chain.last_used_model(), "primary");
    }

    #[tokio::test]
    async fn failover_on_auth_error() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "primary",
                error_msg: "HTTP 401: unauthorized: invalid api key",
            }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let resp = chain.complete(&[], &[]).await.unwrap();
        assert_eq!(resp.text.as_deref(), Some("ok"));
        assert_eq!(chain.id(), "primary");
        assert_eq!(chain.last_used_model(), "fallback");
    }

    #[tokio::test]
    async fn no_failover_on_context_window() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "primary",
                error_msg: "context_length_exceeded: too many tokens",
            }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let err = chain.complete(&[], &[]).await.unwrap_err();
        assert!(err.to_string().contains("context_length_exceeded"));
    }

    #[tokio::test]
    async fn no_failover_on_invalid_request() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "primary",
                error_msg: "400 bad request: invalid_request",
            }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let err = chain.complete(&[], &[]).await.unwrap_err();
        assert!(err.to_string().contains("bad request"));
    }

    #[tokio::test]
    async fn all_providers_fail() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "a",
                error_msg: "HTTP 429: rate limit",
            }),
            Arc::new(FailingProvider {
                id: "b",
                error_msg: "HTTP 429: rejected",
            }),
        ]);

        let err = chain.complete(&[], &[]).await.unwrap_err();
        assert!(
            err.to_string()
                .contains("all providers in failover chain failed")
        );
    }

    #[tokio::test]
    async fn circuit_breaker_trips_after_three_failures() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "flaky",
                error_msg: "500 internal server error",
            }),
            Arc::new(SuccessProvider { id: "backup" }),
        ]);

        // Fail 3 times to trip the circuit breaker on the first provider.
        for _ in 0..3 {
            let _ = chain.complete(&[], &[]).await;
        }

        // After tripping, the flaky provider should be skipped.
        assert!(chain.chain[0].state.is_tripped());
    }

    #[tokio::test]
    async fn stream_uses_first_non_tripped() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "tripped",
                error_msg: "500 error",
            }),
            Arc::new(SuccessProvider { id: "backup" }),
        ]);

        // Trip the first provider through stream failures.
        for _ in 0..3 {
            chain.stream(vec![]).collect::<Vec<_>>().await;
        }
        assert!(chain.chain[0].state.is_tripped());

        // Stream should use backup.
        let mut stream = chain.stream_with_tools_and_options_tracked(
            vec![],
            vec![],
            AgentToolControls::default(),
        );
        let event = stream.next().await.unwrap();
        assert!(matches!(
            event,
            TrackedStreamEvent::Attempt(ProviderAttemptEvent::Started(identity))
                if identity == ProviderIdentity::new("success", "backup")
        ));
        assert!(matches!(
            stream.next().await,
            Some(TrackedStreamEvent::Event(StreamEvent::Done(_)))
        ));
    }

    #[tokio::test]
    async fn stream_error_fails_over_and_records_attempts() {
        let chain = ProviderChain::new(vec![
            Arc::new(FailingProvider {
                id: "primary",
                error_msg: "HTTP 429: rejected",
            }),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let events = chain
            .stream_with_tools_and_options_tracked(vec![], vec![], AgentToolControls::default())
            .collect::<Vec<_>>()
            .await;

        assert!(matches!(
            &events[0],
            TrackedStreamEvent::Attempt(ProviderAttemptEvent::Started(identity))
                if identity == &ProviderIdentity::new("failing", "primary")
        ));
        assert!(matches!(
            &events[1],
            TrackedStreamEvent::Attempt(ProviderAttemptEvent::Failed { identity, error })
                if identity == &ProviderIdentity::new("failing", "primary")
                    && error == "HTTP 429: rejected"
        ));
        assert!(matches!(
            &events[2],
            TrackedStreamEvent::Attempt(ProviderAttemptEvent::Started(identity))
                if identity == &ProviderIdentity::new("success", "fallback")
        ));
        assert!(matches!(
            events[3],
            TrackedStreamEvent::Event(StreamEvent::Done(_))
        ));
        assert_eq!(
            chain.chain[0]
                .state
                .consecutive_failures
                .load(Ordering::SeqCst),
            1
        );
        assert_eq!(
            chain.chain[1]
                .state
                .consecutive_failures
                .load(Ordering::SeqCst),
            0
        );
    }

    #[tokio::test]
    async fn empty_stream_is_terminal() {
        let chain = ProviderChain::new(vec![
            Arc::new(EmptyStreamProvider),
            Arc::new(SuccessProvider { id: "fallback" }),
        ]);

        let events = chain
            .stream_with_tools_and_options_tracked(vec![], vec![], AgentToolControls::default())
            .collect::<Vec<_>>()
            .await;

        assert_eq!(events.len(), 3);
        assert!(events.iter().any(|event| matches!(
            event,
            TrackedStreamEvent::Attempt(ProviderAttemptEvent::Failed { identity, error })
                if identity == &ProviderIdentity::new("empty", "empty")
                    && error.contains("without a terminal event")
        )));
        assert!(matches!(
            events.last(),
            Some(TrackedStreamEvent::Event(StreamEvent::Error(_)))
        ));
    }

    #[tokio::test]
    async fn all_tripped_streaming_chain_still_probes_primary() {
        let chain = ProviderChain::single(Arc::new(SuccessProvider { id: "primary" }));
        for _ in 0..3 {
            chain.chain[0].state.record_failure();
        }
        assert!(chain.chain[0].state.is_tripped());

        let events = chain
            .stream_with_tools_and_options_tracked(vec![], vec![], AgentToolControls::default())
            .collect::<Vec<_>>()
            .await;

        assert!(matches!(
            events.first(),
            Some(TrackedStreamEvent::Attempt(ProviderAttemptEvent::Started(identity)))
                if identity == &ProviderIdentity::new("success", "primary")
        ));
        assert!(matches!(
            events.last(),
            Some(TrackedStreamEvent::Event(StreamEvent::Done(_)))
        ));
    }

    #[tokio::test]
    async fn all_tripped_non_streaming_chain_still_probes_primary() {
        let chain = ProviderChain::single(Arc::new(SuccessProvider { id: "primary" }));
        for _ in 0..3 {
            chain.chain[0].state.record_failure();
        }
        assert!(chain.chain[0].state.is_tripped());

        let response = chain.complete(&[], &[]).await.unwrap();

        assert_eq!(response.text.as_deref(), Some("ok"));
    }

    #[test]
    fn classify_rate_limit() {
        let err = anyhow::anyhow!("429 Too Many Requests: rate limit exceeded");
        assert_eq!(classify_error(&err), ProviderErrorKind::RateLimit);
    }

    #[test]
    fn classify_auth() {
        let err = anyhow::anyhow!("401 Unauthorized");
        assert_eq!(classify_error(&err), ProviderErrorKind::AuthError);
    }

    #[test]
    fn classify_server() {
        let err = anyhow::anyhow!("502 Bad Gateway");
        assert_eq!(classify_error(&err), ProviderErrorKind::ServerError);
    }

    #[test]
    fn classify_context_window() {
        let err = anyhow::anyhow!("context_length_exceeded: maximum context length is 200000");
        assert_eq!(classify_error(&err), ProviderErrorKind::ContextWindow);
        // Z.AI / OpenAI-compat finish_reason
        let err = anyhow::anyhow!("model_context_window_exceeded");
        assert_eq!(classify_error(&err), ProviderErrorKind::ContextWindow);
        // Generic underscore variant
        let err = anyhow::anyhow!("context_window_exceeded");
        assert_eq!(classify_error(&err), ProviderErrorKind::ContextWindow);
        // Provider input-too-long
        let err = anyhow::anyhow!("input_too_long: your prompt exceeds the limit");
        assert_eq!(classify_error(&err), ProviderErrorKind::ContextWindow);
        // Space variant
        let err = anyhow::anyhow!("input too long");
        assert_eq!(classify_error(&err), ProviderErrorKind::ContextWindow);
    }

    #[test]
    fn classify_billing() {
        let err = anyhow::anyhow!("insufficient_quota: billing limit reached");
        assert_eq!(classify_error(&err), ProviderErrorKind::BillingExhausted);
    }

    #[test]
    fn classify_invalid_request() {
        let err = anyhow::anyhow!("400 Bad Request: invalid JSON");
        assert_eq!(classify_error(&err), ProviderErrorKind::InvalidRequest);
    }

    #[test]
    fn classify_unknown() {
        let err = anyhow::anyhow!("connection reset by peer");
        assert_eq!(classify_error(&err), ProviderErrorKind::Unknown);
    }

    #[test]
    fn should_failover_mapping() {
        assert!(ProviderErrorKind::RateLimit.should_failover());
        assert!(ProviderErrorKind::AuthError.should_failover());
        assert!(!ProviderErrorKind::ServerError.should_failover());
        assert!(ProviderErrorKind::BillingExhausted.should_failover());
        assert!(!ProviderErrorKind::Unknown.should_failover());
        assert!(!ProviderErrorKind::ContextWindow.should_failover());
        assert!(!ProviderErrorKind::InvalidRequest.should_failover());
    }

    #[test]
    fn single_provider_chain() {
        let chain = ProviderChain::single(Arc::new(SuccessProvider { id: "only" }));
        assert_eq!(chain.id(), "only");
        assert_eq!(chain.chain.len(), 1);
    }

    // ── Regression: stream_with_tools must forward tools to the provider ──

    /// A mock provider that records whether stream_with_tools received tools.
    struct ToolTrackingProvider {
        received_tools: Mutex<Option<Vec<serde_json::Value>>>,
    }

    impl ToolTrackingProvider {
        fn new() -> Self {
            Self {
                received_tools: Mutex::new(None),
            }
        }

        fn received_tools_count(&self) -> usize {
            self.received_tools
                .lock()
                .unwrap()
                .as_ref()
                .map_or(0, |t| t.len())
        }
    }

    #[async_trait]
    impl LlmProvider for ToolTrackingProvider {
        fn name(&self) -> &str {
            "tool-tracker"
        }

        fn id(&self) -> &str {
            "tool-tracker"
        }

        fn supports_tools(&self) -> bool {
            true
        }

        async fn complete(
            &self,
            _messages: &[ChatMessage],
            _tools: &[serde_json::Value],
        ) -> anyhow::Result<CompletionResponse> {
            Ok(CompletionResponse {
                reasoning: None,
                text: Some("ok".into()),
                tool_calls: vec![],
                usage: Usage {
                    input_tokens: 1,
                    output_tokens: 1,
                    ..Default::default()
                },
            })
        }

        fn stream(
            &self,
            _messages: Vec<ChatMessage>,
        ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
            Box::pin(tokio_stream::once(StreamEvent::Done(Usage {
                input_tokens: 1,
                output_tokens: 1,
                ..Default::default()
            })))
        }

        fn stream_with_tools(
            &self,
            _messages: Vec<ChatMessage>,
            tools: Vec<serde_json::Value>,
        ) -> Pin<Box<dyn Stream<Item = StreamEvent> + Send + '_>> {
            *self.received_tools.lock().unwrap() = Some(tools);
            Box::pin(tokio_stream::once(StreamEvent::Done(Usage {
                input_tokens: 1,
                output_tokens: 1,
                ..Default::default()
            })))
        }
    }

    #[tokio::test]
    async fn chain_stream_with_tools_forwards_tools() {
        // Regression test: before the fix, ProviderChain::stream_with_tools()
        // used the default trait impl which dropped tools and called stream().
        let tracker = Arc::new(ToolTrackingProvider::new());
        let chain = ProviderChain::single(tracker.clone());

        let tools = vec![serde_json::json!({
            "name": "test_tool",
            "description": "A test",
            "parameters": {"type": "object"}
        })];

        let mut stream = chain.stream_with_tools(vec![], tools);
        while stream.next().await.is_some() {}

        assert_eq!(
            tracker.received_tools_count(),
            1,
            "ProviderChain must forward tools to the underlying provider's stream_with_tools()"
        );
    }

    #[tokio::test]
    async fn chain_stream_with_tools_forwards_empty_tools() {
        let tracker = Arc::new(ToolTrackingProvider::new());
        let chain = ProviderChain::single(tracker.clone());

        let mut stream = chain.stream_with_tools(vec![], vec![]);
        while stream.next().await.is_some() {}

        assert_eq!(tracker.received_tools_count(), 0);
    }
}
