//! Moltis streams FinalText in fragments and ThinkingText as snapshots.
//! Never append the shared runner's final snapshot after its deltas.
use {
    super::MoltisHost, crate::runner::RunnerEvent as To, moonkit_harness::RunnerEvent as From,
    std::sync::MutexGuard,
};

#[derive(Default)]
pub(super) struct State {
    iteration: usize,
    thought: String,
    streamed: bool,
    #[cfg(feature = "metrics")]
    usage: Option<moonkit_llm::Usage>,
}

impl MoltisHost<'_> {
    fn state(&self) -> MutexGuard<'_, State> {
        self.events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn iteration(&self) -> usize {
        self.state().iteration
    }

    pub(super) fn forward(&self, event: From) {
        let mapped = match event {
            From::Iteration(iteration) => {
                *self.state() = State {
                    iteration,
                    ..State::default()
                };
                To::Iteration(iteration)
            },
            From::Thinking => To::Thinking,
            From::ThinkingDone => To::ThinkingDone,
            From::ThinkingText(delta) => {
                if self.callback.is_none() {
                    return;
                }
                let mut state = self.state();
                state.thought.push_str(&delta);
                To::ThinkingText(state.thought.clone())
            },
            From::TextDelta(text) => {
                if let Some(callback) = self.callback {
                    self.state().streamed = true;
                    callback(To::TextDelta(text.clone()));
                    callback(To::FinalText(text));
                }
                return;
            },
            From::ProgressText(text) => To::ProgressText(text),
            From::FinalText(text) if !self.state().streamed => To::FinalText(text),
            From::ToolCallStart {
                id,
                name,
                arguments,
                metadata,
            } => To::ToolCallStart {
                id,
                name,
                arguments,
                metadata,
            },
            From::ToolCallEnd {
                id,
                name,
                success,
                error,
                result,
            } => To::ToolCallEnd {
                id,
                name,
                success,
                error,
                result,
            },
            From::ToolCallRejected {
                id,
                name,
                arguments,
                error,
            } => To::ToolCallRejected {
                id,
                name,
                arguments,
                error,
            },
            From::RetryingAfterError { error, delay_ms } => To::RetryingAfterError {
                error: error.to_string(),
                delay_ms,
            },
            From::AutoContinue {
                iteration,
                max_iterations,
            } => To::AutoContinue {
                iteration,
                max_iterations,
            },
            From::LoopInterventionFired { stage, tool_name } => {
                To::LoopInterventionFired { stage, tool_name }
            },
            #[cfg(feature = "metrics")]
            From::Usage { usage, .. } => {
                self.state().usage = Some(usage);
                return;
            },
            #[cfg(feature = "metrics")]
            From::RequestTiming {
                provider, elapsed, ..
            } => {
                let usage = self.state().usage.take();
                if let Some(usage) = usage {
                    super::super::streaming::record_completion(
                        provider.provider,
                        provider.model,
                        &usage,
                        elapsed.as_secs_f64(),
                    );
                }
                return;
            },
            // Finished has no Moltis event counterpart. The sole terminal
            // outcome is the returned Result, including interrupted streams.
            _ => return,
        };
        if let Some(callback) = self.callback {
            callback(mapped);
        }
    }
}
