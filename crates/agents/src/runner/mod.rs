//! Agent runner: LLM call loop with tool execution, retry, and streaming support.
//!
//! The optional `moonkit-runner` feature selects Lumen, the shared agent
//! harness implemented in Moonkit, for compatible streams and callback-free
//! plain Chat Completions. Sampled tool turns retain Moltis tool and
//! retriever spans.
//! Unsupported turns keep the original implementation. The choice is final
//! before the first request, including when a tool or the provider fails.

mod helpers;
pub mod instrumentation;
#[cfg(feature = "moonkit-runner")]
mod moonkit;
mod non_streaming;
pub mod retry;
mod streaming;
mod tool_history;
mod tool_messages;
pub mod tool_result;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[allow(dead_code, clippy::all)]
mod tests_legacy;

// ── Re-exports (preserve public API) ────────────────────────────────────

pub use {
    helpers::{
        AgentLoopLimits, AgentRunError, AgentRunResult, OnEvent, RunnerEvent,
        explicit_shell_command,
    },
    non_streaming::{
        run_agent, run_agent_loop, run_agent_loop_with_context,
        run_agent_loop_with_context_and_limits,
    },
    streaming::{
        run_agent_loop_streaming, run_agent_loop_streaming_for_session,
        run_agent_loop_streaming_with_limits,
    },
    tool_history::ToolHistory,
    tool_result::{ExtractedImage, sanitize_tool_result, tool_result_to_content},
};

/// Shared inbox for mid-flight steering text (populated by `/steer` command).
///
/// The agent loop drains this between iterations and injects the text as a
/// system notice so the LLM sees the guidance on its next call.
pub type SteerInbox = std::sync::Arc<tokio::sync::Mutex<Vec<String>>>;

// Re-export helpers at the module level so that sibling submodules
// (`non_streaming`, `streaming`) can continue to import via `super::item_name`.
pub(crate) use helpers::{
    AUTO_CONTINUE_NUDGE, MALFORMED_TOOL_RETRY_PROMPT, UsageAccumulator,
    apply_before_llm_call_modify_payload, apply_loop_detector_intervention,
    channel_binding_from_tool_context, dispatch_after_llm_call_hook,
    dispatch_before_agent_start_hook, empty_tool_name_retry_prompt,
    enforce_tool_result_context_budget, explicit_shell_command_from_user_content,
    find_empty_tool_name_call, finish_agent_run, has_named_tool_call, is_substantive_answer_text,
    log_tool_argument_diagnostic, record_answer_text, resolve_tool_lookup, sanitize_tool_name,
    streaming_tool_call_message_content,
};

// Items only consumed by test submodules (`tests`, `tests_legacy`).
#[cfg(test)]
pub(crate) use helpers::{
    TOOL_RESULT_COMPACTION_PLACEHOLDER, compact_tool_results_oldest_first_in_place,
    legacy_public_tool_alias,
};
