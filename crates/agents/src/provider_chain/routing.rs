//! Circuit lifetime is the concrete registry client. Replacing a
//! client (including a credential or endpoint edit) starts a fresh budget.
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use {
    super::{ProviderErrorKind, ProviderState},
    crate::{
        model::{ChatMessage, ContentPart, LlmProvider, UserContent},
        runner::retry,
    },
};

struct Client {
    provider: Weak<dyn LlmProvider>,
    state: Arc<ProviderState>,
}

/// Service-local cache. Never retain a credential-bearing provider or share
/// the active selection of a concurrent turn.
#[derive(Default)]
pub struct ProviderCircuits {
    clients: Mutex<std::collections::HashMap<usize, Client>>,
    #[cfg(feature = "moonkit-runner")]
    shared: moonkit_harness::CircuitBreakers,
}

impl ProviderCircuits {
    pub fn chain(&self, providers: Vec<Arc<dyn LlmProvider>>) -> super::ProviderChain {
        let mut seen = std::collections::HashSet::new();
        let mut clients = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        clients.retain(|_, client| client.provider.strong_count() != 0);
        let mut chain = Vec::new();
        for provider in providers {
            if !seen.insert((provider.name().to_owned(), provider.id().to_owned())) {
                continue;
            }
            // A Weak reference keeps the allocation unique until removal.
            // Never expose an address to logs, wire messages or the runner.
            let owner = provider.circuit_owner().unwrap_or(&provider);
            let key = Arc::as_ptr(owner).cast::<()>().addr();
            let client = clients.entry(key).or_insert_with(|| Client {
                provider: Arc::downgrade(owner),
                state: Arc::new(ProviderState::new()),
            });
            chain.push(super::ChainEntry {
                provider,
                state: client.state.clone(),
            });
        }
        super::ProviderChain {
            chain,
            selected: Default::default(),
            mixed_history: Default::default(),
            last_succeeded_index: Default::default(),
            #[cfg(feature = "moonkit-runner")]
            shared: self.shared.clone(),
        }
    }
}

impl ProviderState {
    pub(super) fn failed_request(&self, kind: ProviderErrorKind, msg: &str) {
        if matches!(
            kind,
            ProviderErrorKind::InvalidRequest | ProviderErrorKind::ContextWindow
        ) {
            return;
        }
        self.record_failure();
        if kind == ProviderErrorKind::RateLimit
            && let Some(ms) = retry::extract_retry_after_ms(msg, 86_400_000)
        {
            let mut until = self
                .retry_at
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *until = (*until).max(Some(Instant::now() + Duration::from_millis(ms)));
        }
    }

    pub(super) fn remaining(&self) -> Option<Duration> {
        self.retry_at
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .and_then(|until| until.checked_duration_since(Instant::now()))
    }
}

// Only the status envelope may authorize an automatic destination change.
// Provider bodies and transport diagnostics can quote arbitrary HTTP errors.
pub(super) fn rejection(message: &str) -> ProviderErrorKind {
    match retry::http_status(message) {
        Some(401 | 403) => ProviderErrorKind::AuthError,
        Some(402) => ProviderErrorKind::BillingExhausted,
        Some(429) => ProviderErrorKind::RateLimit,
        Some(408 | 500..=599) => ProviderErrorKind::ServerError,
        Some(400 | 413 | 422) if retry::is_context_window_error(message) => {
            ProviderErrorKind::ContextWindow
        },
        Some(_) => ProviderErrorKind::InvalidRequest,
        None => ProviderErrorKind::Unknown,
    }
}

pub(super) fn compatible(
    provider: &dyn LlmProvider,
    messages: &[ChatMessage],
    has_tools: bool,
) -> bool {
    if has_tools && !provider.supports_tools() {
        return false;
    }
    provider.supports_vision()
        || !messages.iter().any(|m| {
            matches!(m, ChatMessage::User { content: UserContent::Multimodal(parts), .. }
            if parts.iter().any(|p| matches!(p, ContentPart::Image {..})))
        })
}

/// Keep the visible conversation and call/result pairing. Opaque model
/// state, private reasoning and session affinity belong to one destination.
pub(crate) fn portable(messages: &mut [ChatMessage]) {
    let mut ids = std::collections::HashMap::new();
    let mut serial = 0usize;
    let mut fresh = || {
        serial += 1;
        format!("call_moltis_{serial}")
    };
    for message in messages {
        match message {
            ChatMessage::Assistant {
                tool_calls,
                reasoning,
                ..
            } => {
                *reasoning = None;
                for call in tool_calls {
                    call.metadata = None;
                    call.argument_diagnostic = None;
                    let replacement = fresh();
                    ids.insert(
                        std::mem::replace(&mut call.id, replacement.clone()),
                        replacement,
                    );
                }
            },
            ChatMessage::Tool { tool_call_id, .. } => {
                *tool_call_id = ids.remove(tool_call_id).unwrap_or_else(&mut fresh);
            },
            _ => {},
        }
    }
}
