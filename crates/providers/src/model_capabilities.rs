//! Model capability heuristics: context window, tool support, vision, reasoning.

use {crate::model_id::capability_model_id, moltis_config::schema::ModelOverride};

/// Extract a `HashMap<String, u32>` of model ID → context window from
/// a `HashMap<String, ModelOverride>`, filtering out entries without a
/// `context_window` value.
#[must_use]
pub fn extract_cw_overrides(
    overrides: &std::collections::HashMap<String, ModelOverride>,
) -> std::collections::HashMap<String, u32> {
    overrides
        .iter()
        .filter_map(|(k, v)| v.context_window.map(|cw| (k.clone(), cw)))
        .collect()
}

/// Return the known context window size (in tokens) for a model ID.
/// Falls back to 200,000 for unknown models.
#[must_use]
pub fn context_window_for_model(model_id: &str) -> u32 {
    context_window_for_model_inner(model_id)
}

/// Return the context window size for a model ID, respecting config overrides.
///
/// Precedence (highest to lowest):
/// 1. Provider-scoped config override (`provider_overrides[model_id].context_window`)
/// 2. Global config override (`global_overrides[model_id].context_window`)
/// 3. Hardcoded heuristic ([`context_window_for_model_inner`])
///
/// Both override maps use the **normalized** model ID (after
/// [`capability_model_id`] processing) as the lookup key.
///
/// Note: This function accepts `HashMap<String, u32>` (not the config crate's
/// `ModelOverride`) to keep the providers crate independent of the config crate.
/// Callers are responsible for extracting the `u32` from `ModelOverride.context_window`.
///
/// When no config is provided, this is equivalent to [`context_window_for_model`].
#[must_use]
pub fn context_window_for_model_with_config(
    model_id: &str,
    global_overrides: &std::collections::HashMap<String, u32>,
    provider_overrides: &std::collections::HashMap<String, u32>,
) -> u32 {
    let normalized = capability_model_id(model_id);

    // 1. Provider-scoped override (highest precedence)
    if let Some(&cw) = provider_overrides.get(normalized) {
        return cw;
    }
    // 2. Global override
    if let Some(&cw) = global_overrides.get(normalized) {
        return cw;
    }
    // 3. Hardcoded heuristic
    context_window_for_model_inner(model_id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextWindowFallbackScope {
    Generic,
    OpenAiCodex,
    GitHubCopilot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContextWindowFallback {
    Exact(&'static str, u32),
    Prefix(&'static str, u32),
}

impl ContextWindowFallback {
    fn context_window_for(self, model_id: &str) -> Option<u32> {
        match self {
            Self::Exact(id, window) => (id == model_id).then_some(window),
            Self::Prefix(prefix, window) => model_id.starts_with(prefix).then_some(window),
        }
    }
}

const GENERIC_CONTEXT_WINDOW_FALLBACKS: &[ContextWindowFallback] = &[
    ContextWindowFallback::Exact("gpt-5.6", 1_050_000),
    ContextWindowFallback::Exact("gpt-5.6-luna", 1_050_000),
    ContextWindowFallback::Exact("gpt-5.6-sol", 1_050_000),
    ContextWindowFallback::Exact("gpt-5.6-terra", 1_050_000),
    ContextWindowFallback::Prefix("codestral", 256_000),
    ContextWindowFallback::Prefix("gemini-", 1_000_000),
    ContextWindowFallback::Exact("MiniMax-M4", 1_000_000),
    ContextWindowFallback::Exact("MiniMax-M3", 1_000_000),
    ContextWindowFallback::Exact("MiniMax-M3.1-Flash", 1_000_000),
    ContextWindowFallback::Prefix("MiniMax-", 204_800),
    ContextWindowFallback::Prefix("gpt-4", 128_000),
    ContextWindowFallback::Prefix("gpt-5", 128_000),
    ContextWindowFallback::Prefix("mistral-large", 128_000),
    ContextWindowFallback::Exact("kimi-k3", 1_000_000),
    ContextWindowFallback::Prefix("kimi-k2.7-code", 256_000),
    ContextWindowFallback::Exact("kimi-k2.6", 256_000),
    ContextWindowFallback::Prefix("kimi-", 128_000),
    ContextWindowFallback::Prefix("deepseek-flash", 1_000_000),
    ContextWindowFallback::Prefix("deepseek-v4", 1_000_000),
    ContextWindowFallback::Prefix("glm-5.3", 1_000_000),
    ContextWindowFallback::Exact("glm-5.2", 1_000_000),
    ContextWindowFallback::Prefix("glm-", 128_000),
    ContextWindowFallback::Prefix("qwen3", 128_000),
    ContextWindowFallback::Prefix("o3", 200_000),
    ContextWindowFallback::Prefix("o4-mini", 200_000),
];

const OPENAI_CODEX_CONTEXT_WINDOW_FALLBACKS: &[ContextWindowFallback] = &[
    ContextWindowFallback::Exact("gpt-5.6", 372_000),
    ContextWindowFallback::Exact("gpt-5.6-luna", 372_000),
    ContextWindowFallback::Exact("gpt-5.6-sol", 372_000),
    ContextWindowFallback::Exact("gpt-5.6-terra", 372_000),
    ContextWindowFallback::Prefix("gpt-5", 200_000),
];

const GITHUB_COPILOT_CONTEXT_WINDOW_FALLBACKS: &[ContextWindowFallback] = &[
    ContextWindowFallback::Exact("claude-fable-5", 1_000_000),
    ContextWindowFallback::Exact("claude-opus-4.6", 1_000_000),
    ContextWindowFallback::Exact("claude-opus-4.7", 1_000_000),
    ContextWindowFallback::Exact("claude-opus-4.8", 1_000_000),
    ContextWindowFallback::Exact("claude-sonnet-4.6", 1_000_000),
    ContextWindowFallback::Exact("claude-sonnet-5", 1_000_000),
];

pub(crate) fn context_window_fallback_for_model(
    scope: ContextWindowFallbackScope,
    model_id: &str,
) -> Option<u32> {
    let model_id = capability_model_id(model_id);
    let scoped = match scope {
        ContextWindowFallbackScope::Generic => &[][..],
        ContextWindowFallbackScope::OpenAiCodex => OPENAI_CODEX_CONTEXT_WINDOW_FALLBACKS,
        ContextWindowFallbackScope::GitHubCopilot => GITHUB_COPILOT_CONTEXT_WINDOW_FALLBACKS,
    };
    scoped
        .iter()
        .chain(GENERIC_CONTEXT_WINDOW_FALLBACKS.iter())
        .find_map(|fallback| fallback.context_window_for(model_id))
}

/// Inner heuristic — kept private so callers go through the public wrappers.
fn context_window_for_model_inner(model_id: &str) -> u32 {
    context_window_fallback_for_model(ContextWindowFallbackScope::Generic, model_id)
        .unwrap_or(200_000)
}

/// Returns `false` for model IDs that are clearly not chat-completion models
/// (image generators, TTS, speech-to-text, embeddings, moderation, etc.).
///
/// Provider APIs like OpenAI's `/v1/models` return every model in the account.
/// Since no capability metadata is exposed we filter by well-known prefixes and
/// patterns. This is applied both at discovery time and at display time so that
/// non-chat models never appear in the UI.
pub fn is_chat_capable_model(model_id: &str) -> bool {
    let id = capability_model_id(model_id);
    const NON_CHAT_PREFIXES: &[&str] = &[
        "dall-e",
        "gpt-image",
        "chatgpt-image",
        "gpt-audio",
        "tts-",
        "whisper",
        "text-embedding",
        "claude-embedding",
        "claude-embeddings",
        "omni-moderation",
        "moderation-",
        "sora",
        // Google Gemini non-chat models
        "imagen-",
        "gemini-embedding",
        "learnlm-",
        "gemma-3n-",
        // Z.AI non-chat models
        "glm-image",
        "glm-asr",
        "glm-ocr",
        "cogvideo",
        "cogview",
        "vidu",
        "autoglm-phone",
    ];
    for prefix in NON_CHAT_PREFIXES {
        if id.starts_with(prefix) {
            return false;
        }
    }
    // TTS / audio-only / realtime / transcription variants
    if id.contains("-tts") || id.contains("-audio-") || id.ends_with("-audio") {
        return false;
    }
    if id.contains("-realtime-") || id.ends_with("-realtime") {
        return false;
    }
    if id.contains("-transcribe") {
        return false;
    }
    // Gemini live (real-time dialogue) and image-generation variants
    if id.contains("-live-") || id.contains("-image-") {
        return false;
    }
    true
}

/// Check if a model supports tool/function calling.
///
/// Most modern chat models support tools, but legacy completions-only models
/// (e.g. `babbage-002`, `davinci-002`) and non-chat models do not.
/// This is checked per-model rather than per-provider so that providers
/// exposing mixed catalogs report accurate tool support.
pub fn supports_tools_for_model(model_id: &str) -> bool {
    let id = capability_model_id(model_id);
    if !is_chat_capable_model(model_id) {
        return false;
    }
    // Legacy completions-only models — no tool support
    if id.starts_with("babbage") || id.starts_with("davinci") {
        return false;
    }
    // Non-chat model families — never support tools
    if id.starts_with("dall-e")
        || id.starts_with("gpt-image")
        || id.starts_with("tts-")
        || id.starts_with("whisper")
        || id.starts_with("text-embedding")
        || id.starts_with("claude-embedding")
        || id.starts_with("claude-embeddings")
        || id.starts_with("omni-moderation")
    {
        return false;
    }
    // Default: assume tool support for modern chat models
    true
}

/// Check if a model supports vision (image inputs).
///
/// Vision-capable models can process images in tool results and user messages.
/// When true, the runner sends images as multimodal content blocks rather than
/// stripping them from the context.
///
/// Uses a deny-list approach: most modern LLMs support vision, so unknown
/// models default to `true`. The consequence of a false positive (sending
/// images to a text-only model) is an API error — visible and diagnosable.
/// The consequence of a false negative (stripping images from a capable model)
/// is a silent failure that confuses users.
pub fn supports_vision_for_model(model_id: &str) -> bool {
    let id = capability_model_id(model_id);

    // ── Known text-only models ──────────────────────────────────────
    if id.starts_with("glm-5.3-flash") {
        return true;
    }
    if id.starts_with("deepseek-v4-pro") {
        return false;
    }
    if id.starts_with("MiniMax-M2.7") {
        return false;
    }

    // Code-focused models
    if id.starts_with("codestral") {
        return false;
    }
    // Legacy OpenAI models without vision
    if id.starts_with("gpt-3.5") || id.starts_with("text-") || id.starts_with("gpt-4-") {
        // gpt-4-turbo and gpt-4-vision variants support vision
        if id.starts_with("gpt-4-turbo") || id.starts_with("gpt-4-vision") {
            return true;
        }
        return false;
    }
    // Z.AI GLM text-only models (vision variants contain 'v' suffix)
    if id.starts_with("glm-") && !id.contains('v') {
        return false;
    }

    // ── Default: assume vision support ──────────────────────────────
    true
}

/// Parse the `(major, minor)` version from an OpenAI `gpt-<major>[.<minor>]`
/// model ID after normalizing provider prefixes and reasoning suffixes.
fn parse_gpt_major_minor(model_id: &str) -> Option<(u32, u32)> {
    let id = capability_model_id(model_id);
    let rest = id.strip_prefix("gpt-")?;
    let major_end = rest.bytes().take_while(u8::is_ascii_digit).count();
    if major_end == 0 {
        return None;
    }
    let major: u32 = rest[..major_end].parse().ok()?;
    let after_major = &rest[major_end..];
    let minor = if let Some(after_dot) = after_major.strip_prefix('.') {
        let minor_end = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if minor_end == 0 {
            0
        } else {
            after_dot[..minor_end].parse().ok()?
        }
    } else {
        0
    };
    Some((major, minor))
}

/// Returns `true` for OpenAI GPT-6 and newer models (e.g. `gpt-6-luna`,
/// `gpt-6.2-sol`, `gpt-6.2-astra`).
#[must_use]
pub(crate) fn is_gpt6_or_newer(model_id: &str) -> bool {
    parse_gpt_major_minor(model_id).is_some_and(|(major, _)| major >= 6)
}

/// Returns `true` for OpenAI GPT-6.2+ models where top-level `instructions` in
/// Responses API requests are placed after `input` and billed uncached.
///
/// For these models, static system prompts must be sent as a leading
/// `developer` message in `input` to qualify for prompt caching.
#[must_use]
pub fn prefers_developer_message_for_instructions(model_id: &str) -> bool {
    parse_gpt_major_minor(model_id)
        .is_some_and(|(major, minor)| major > 6 || (major == 6 && minor >= 2))
}

/// Check if a model supports reasoning/extended thinking.
///
/// Reasoning-capable models can use the `reasoning_effort` configuration
/// to control the depth of extended thinking. This is used by the UI and
/// validation to inform users when reasoning_effort is set on a model
/// that doesn't support it.
pub fn supports_reasoning_for_model(model_id: &str) -> bool {
    let id = capability_model_id(model_id);
    if matches!(id, "MiniMax-M3.1-Flash" | "MiniMax-M4") {
        return true;
    }
    if id.starts_with("glm-5.3") || id == "glm-5.2" {
        return true;
    }
    // Anthropic Claude Opus 4.5+ and Sonnet 4.5+
    if id.starts_with("claude-opus-4-5")
        || id.starts_with("claude-sonnet-4-5")
        || id.starts_with("claude-opus-4-6")
        || id.starts_with("claude-sonnet-4-6")
    {
        return true;
    }
    // Claude 3.7 Sonnet supports extended thinking
    if id.starts_with("claude-3-7-sonnet") {
        return true;
    }
    // OpenAI o-series reasoning models
    if id.starts_with("o1") || id.starts_with("o3") || id.starts_with("o4") {
        return true;
    }
    // Gemini 2.5+ with thinking (2.5 Flash/Pro, 3 Flash, 3.1 Pro)
    if id.starts_with("gemini-2.5") || id.starts_with("gemini-3") {
        return true;
    }
    // OpenAI GPT-5+ (GPT-5.x, GPT-6.x, ...) models support reasoning_effort
    if parse_gpt_major_minor(model_id).is_some_and(|(major, _)| major >= 5) {
        return true;
    }
    // DeepSeek reasoning models and V4 thinking mode.
    // `deepseek-flash` is the current API id for DeepSeek-V4.1-Flash; the
    // legacy alias `deepseek-v4-flash` still resolves to the same model.
    let id_lower = id.to_ascii_lowercase();
    if id_lower.contains("deepseek-r1")
        || id_lower.contains("deepseek-reasoner")
        || id_lower.starts_with("deepseek-v4")
        || id_lower.starts_with("deepseek-flash")
    {
        return true;
    }
    // xAI Grok 3+ reasoning models (Grok 3, Grok 3 Mini, Grok 4 series)
    if id.starts_with("grok-3") || id.starts_with("grok-4") {
        return true;
    }
    // Kimi K3 uses the top-level reasoning_effort field; K2.7 Code also has thinking mode.
    if id == "kimi-k3" || id.starts_with("kimi-k2.7-code") {
        return true;
    }
    false
}

/// Capabilities that a model is known to support.
///
/// Populated at registration time from the pattern-matching heuristics.
/// Carried on `ModelInfo` so downstream code can check capabilities
/// without a provider instance or re-running the heuristic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ModelCapabilities {
    /// Maximum supported context window in tokens.
    pub context_window: u32,
    /// Supports chat/text-generation requests.
    pub text_generation: bool,
    /// Supports OpenAI-style function/tool calling.
    pub tools: bool,
    /// Supports image/vision inputs.
    pub vision: bool,
    /// Supports extended thinking / reasoning effort.
    pub reasoning: bool,
    /// Must be called through the OpenAI Responses API instead of Chat Completions.
    pub requires_responses_api: bool,
}

impl Default for ModelCapabilities {
    fn default() -> Self {
        Self {
            context_window: 200_000,
            text_generation: false,
            tools: false,
            vision: false,
            reasoning: false,
            requires_responses_api: false,
        }
    }
}

impl ModelCapabilities {
    /// Infer capabilities from the model ID using the pattern-matching heuristics.
    #[must_use]
    pub fn infer(model_id: &str) -> Self {
        Self {
            context_window: context_window_for_model(model_id),
            text_generation: is_chat_capable_model(model_id),
            tools: supports_tools_for_model(model_id),
            vision: supports_vision_for_model(model_id),
            reasoning: supports_reasoning_for_model(model_id),
            requires_responses_api: false,
        }
    }
}

/// Info about an available model.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub provider: String,
    pub display_name: String,
    /// Unix timestamp from the provider API (e.g. OpenAI `created` field).
    /// `None` for static catalog entries.
    pub created_at: Option<i64>,
    /// Flagged by the provider as a recommended/flagship model.
    pub recommended: bool,
    /// Model capabilities, resolved at registration time.
    pub capabilities: ModelCapabilities,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn current_deepseek_and_zai_capabilities_match_documented_models() {
        for model in [
            "deepseek-flash",
            "deepseek-v4-flash",
            "deepseek-v4-pro",
            "glm-5.3",
            "glm-5.3-flash",
            "glm-5.3-flashx",
            "glm-5.2",
        ] {
            let capabilities = ModelCapabilities::infer(model);
            assert_eq!(capabilities.context_window, 1_000_000, "{model}");
            assert!(capabilities.reasoning, "{model}");
            assert!(capabilities.tools, "{model}");
        }
        for model in ["deepseek-flash", "glm-5.3-flash", "glm-5.3-flashx"] {
            assert!(supports_vision_for_model(model), "{model}");
        }
        for model in ["deepseek-v4-pro", "glm-5.3", "glm-5.2", "glm-4.5-flash"] {
            assert!(!supports_vision_for_model(model), "{model}");
        }
    }

    #[test]
    fn minimax_flash_infers_context_vision_and_reasoning() {
        for id in ["MiniMax-M3.1-Flash", "minimax::MiniMax-M3.1-Flash"] {
            let capabilities = ModelCapabilities::infer(id);
            assert_eq!(capabilities.context_window, 1_000_000);
            assert!(capabilities.vision);
            assert!(capabilities.tools);
            assert!(capabilities.reasoning);
        }
        assert!(!supports_reasoning_for_model("MiniMax-M3"));
    }

    #[test]
    fn context_window_for_known_models() {
        assert_eq!(
            context_window_for_model("claude-sonnet-4-20250514"),
            200_000
        );
        assert_eq!(context_window_for_model("gpt-4o"), 128_000);
        assert_eq!(context_window_for_model("gpt-5.6-sol"), 1_050_000);
        assert_eq!(context_window_for_model("codestral-latest"), 256_000);
        assert_eq!(context_window_for_model("gemini-2.0-flash"), 1_000_000);
        assert_eq!(context_window_for_model("kimi-k3"), 1_000_000);
        assert_eq!(
            context_window_for_model("kimi-k2.7-code-highspeed"),
            256_000
        );
        assert_eq!(context_window_for_model("kimi-k2.6"), 256_000);
        assert_eq!(context_window_for_model("kimi-k2.5"), 128_000);
        assert_eq!(context_window_for_model("MiniMax-M4"), 1_000_000);
        assert!(supports_reasoning_for_model("MiniMax-M4"));
        assert!(supports_vision_for_model("MiniMax-M4"));
        assert_eq!(context_window_for_model("MiniMax-M3"), 1_000_000);
        assert_eq!(context_window_for_model("MiniMax-M2.7"), 204_800);
        // Z.AI GLM models
        assert_eq!(context_window_for_model("glm-5"), 128_000);
        assert_eq!(context_window_for_model("glm-4.7"), 128_000);
        assert_eq!(context_window_for_model("glm-4.7-flash"), 128_000);
        assert_eq!(context_window_for_model("glm-4.6"), 128_000);
        assert_eq!(context_window_for_model("glm-4.5"), 128_000);
        assert_eq!(context_window_for_model("glm-4-32b-0414-128k"), 128_000);
        assert_eq!(
            context_window_for_model("custom-openrouter::openai/gpt-5.2"),
            128_000
        );
    }

    #[test]
    fn context_window_preserves_family_fallbacks() {
        assert_eq!(context_window_for_model("codestral-2508"), 256_000);
        assert_eq!(context_window_for_model("gemini-1.5-pro"), 1_000_000);
        assert_eq!(context_window_for_model("gemini-2.5-pro"), 1_000_000);
        assert_eq!(context_window_for_model("MiniMax-M2.1"), 204_800);
        assert_eq!(context_window_for_model("gpt-4.1"), 128_000);
        assert_eq!(context_window_for_model("gpt-5.3"), 128_000);
        assert_eq!(context_window_for_model("mistral-large-2411"), 128_000);
        assert_eq!(context_window_for_model("kimi-k2.6-lite"), 128_000);
        assert_eq!(context_window_for_model("glm-5-turbo"), 128_000);
        assert_eq!(context_window_for_model("qwen3-next"), 128_000);
    }

    #[test]
    fn codex_context_window_scope_preserves_gpt5_fallbacks() {
        assert_eq!(
            context_window_fallback_for_model(
                ContextWindowFallbackScope::OpenAiCodex,
                "gpt-5.6-sol"
            ),
            Some(372_000)
        );
        assert_eq!(
            context_window_fallback_for_model(ContextWindowFallbackScope::OpenAiCodex, "gpt-5.4"),
            Some(200_000)
        );
        assert_eq!(
            context_window_fallback_for_model(
                ContextWindowFallbackScope::OpenAiCodex,
                "gpt-5.3-codex-spark",
            ),
            Some(200_000)
        );
        assert_eq!(context_window_for_model("gpt-5.4"), 128_000);
    }

    #[test]
    fn context_window_fallback_for_unknown_model() {
        assert_eq!(context_window_for_model("some-unknown-model"), 200_000);
    }

    #[test]
    fn qwen3_context_window() {
        assert_eq!(context_window_for_model("qwen3.6-plus"), 128_000);
        assert_eq!(context_window_for_model("qwen3.5-plus"), 128_000);
        assert_eq!(context_window_for_model("qwen3-max-2026-01-23"), 128_000);
        assert_eq!(context_window_for_model("qwen3-coder-next"), 128_000);
        assert_eq!(context_window_for_model("qwen3-coder-plus"), 128_000);
    }

    #[test]
    fn supports_vision_for_known_models() {
        // Claude models support vision
        assert!(supports_vision_for_model("claude-sonnet-4-20250514"));
        assert!(supports_vision_for_model("claude-opus-4-5-20251101"));
        assert!(supports_vision_for_model("claude-3-haiku-20240307"));

        // GPT-4o variants support vision
        assert!(supports_vision_for_model("gpt-4o"));
        assert!(supports_vision_for_model("gpt-4o-mini"));
        assert!(supports_vision_for_model("openrouter::openai/gpt-4o"));

        // GPT-4 turbo and vision variants support vision
        assert!(supports_vision_for_model("gpt-4-turbo"));
        assert!(supports_vision_for_model("gpt-4-vision-preview"));

        // GPT-5 supports vision
        assert!(supports_vision_for_model("gpt-5.2-codex"));
        // GPT-6 supports vision
        assert!(supports_vision_for_model("gpt-6-luna"));
        assert!(supports_vision_for_model("gpt-6.2-sol"));

        // MiniMax M3 supports image inputs.
        assert!(supports_vision_for_model("MiniMax-M3"));

        // o3/o4 series supports vision
        assert!(supports_vision_for_model("o3"));
        assert!(supports_vision_for_model("o3-mini"));
        assert!(supports_vision_for_model("o4-mini"));

        // Gemini supports vision
        assert!(supports_vision_for_model("gemini-2.0-flash"));
        assert!(supports_vision_for_model(
            "custom-openrouter::google/gemini-2.0-flash"
        ));

        // Z.AI vision models
        assert!(supports_vision_for_model("glm-4.6v"));
        assert!(supports_vision_for_model("glm-4.6v-flash"));
        assert!(supports_vision_for_model("glm-4.5v"));

        // Mistral vision-capable models
        assert!(supports_vision_for_model("mistral-large-latest"));
        assert!(supports_vision_for_model("mistral-medium-2505"));
        assert!(supports_vision_for_model("mistral-small-latest"));
        assert!(supports_vision_for_model("pixtral-large-latest"));
        assert!(supports_vision_for_model("pixtral-12b-2409"));

        // Qwen vision models
        assert!(supports_vision_for_model("qwen-vl-max"));
        assert!(supports_vision_for_model("qwen2.5-vl-72b"));
        assert!(supports_vision_for_model("qwen3-vl-8b"));

        // Unknown models default to vision support (better to try and fail
        // with an API error than to silently strip images)
        assert!(supports_vision_for_model("some-unknown-model"));
        assert!(supports_vision_for_model("kimi-k3"));
        assert!(supports_vision_for_model("kimi-k2.5"));
    }

    #[test]
    fn supports_vision_false_for_non_vision_models() {
        // Codestral is code-focused, no vision
        assert!(!supports_vision_for_model("codestral-latest"));

        // Legacy OpenAI models without vision
        assert!(!supports_vision_for_model("gpt-3.5-turbo"));
        assert!(!supports_vision_for_model("text-davinci-003"));
        assert!(!supports_vision_for_model("gpt-4-0613"));

        // Z.AI text-only models - no vision
        assert!(!supports_vision_for_model("glm-5"));
        assert!(!supports_vision_for_model("glm-4.7"));
        assert!(!supports_vision_for_model("glm-4.5"));

        // MiniMax M2.7 accepts text input only.
        assert!(!supports_vision_for_model("MiniMax-M2.7"));
        assert!(!supports_vision_for_model("MiniMax-M2.7-highspeed"));
    }

    #[test]
    fn is_chat_capable_filters_non_chat_models() {
        // Chat-capable models pass
        assert!(is_chat_capable_model("gpt-5.2"));
        assert!(is_chat_capable_model("gpt-4o"));
        assert!(is_chat_capable_model("o4-mini"));
        assert!(is_chat_capable_model("chatgpt-4o-latest"));

        // Non-chat models are rejected
        assert!(!is_chat_capable_model("dall-e-3"));
        assert!(!is_chat_capable_model("gpt-image-1-mini"));
        assert!(!is_chat_capable_model("chatgpt-image-latest"));
        assert!(!is_chat_capable_model("gpt-audio"));
        assert!(!is_chat_capable_model("tts-1"));
        assert!(!is_chat_capable_model("gpt-4o-mini-tts"));
        assert!(!is_chat_capable_model("gpt-4o-mini-tts-2025-12-15"));
        assert!(!is_chat_capable_model("gpt-4o-audio-preview"));
        assert!(!is_chat_capable_model("gpt-4o-realtime-preview"));
        assert!(!is_chat_capable_model("gpt-4o-mini-transcribe"));
        assert!(!is_chat_capable_model("sora"));
        assert!(!is_chat_capable_model("claude-embeddings-v1"));

        // Google Gemini non-chat models
        assert!(!is_chat_capable_model("imagen-3.0-generate-002"));
        assert!(!is_chat_capable_model("gemini-embedding-exp"));
        assert!(!is_chat_capable_model("learnlm-1.5-pro-experimental"));
        assert!(!is_chat_capable_model("gemma-3n-e4b-it"));
        // Gemma instruction-tuned models ARE chat-capable
        assert!(is_chat_capable_model("gemma-3-27b-it"));
        assert!(is_chat_capable_model("gemma-4"));
        // Gemini live/image variants are not chat models
        assert!(!is_chat_capable_model("gemini-3.1-flash-live-preview"));
        assert!(!is_chat_capable_model("gemini-3.1-flash-image-preview"));
        // Gemini chat models pass
        assert!(is_chat_capable_model("gemini-2.0-flash"));
        assert!(is_chat_capable_model("gemini-2.5-flash"));
        assert!(is_chat_capable_model("gemini-3-flash-preview"));
        assert!(is_chat_capable_model("gemini-3.1-pro-preview"));
        assert!(is_chat_capable_model("gemini-3.1-flash-lite"));

        // Z.AI non-chat models
        assert!(!is_chat_capable_model("glm-image"));
        assert!(!is_chat_capable_model("glm-asr-2512"));
        assert!(!is_chat_capable_model("glm-ocr"));
        assert!(!is_chat_capable_model("cogvideox-3"));
        assert!(!is_chat_capable_model("cogview-4"));
        assert!(!is_chat_capable_model("vidu"));
        assert!(!is_chat_capable_model("autoglm-phone-multilingual"));
        // Z.AI chat models pass
        assert!(is_chat_capable_model("glm-5"));
        assert!(is_chat_capable_model("glm-4.7"));
        assert!(is_chat_capable_model("glm-4.6v"));

        // Works with namespaced model IDs too
        assert!(is_chat_capable_model("openai::gpt-5.2"));
        assert!(is_chat_capable_model("custom-openrouter::openai/gpt-5.2"));
        assert!(is_chat_capable_model(
            "custom-openrouter::anthropic/claude-sonnet-4-20250514"
        ));
        assert!(!is_chat_capable_model("openai::dall-e-3"));
        assert!(!is_chat_capable_model("openai::gpt-image-1-mini"));
        assert!(!is_chat_capable_model("openai::gpt-4o-mini-tts"));
        assert!(!is_chat_capable_model(
            "custom-openrouter::openai/gpt-image-1-mini"
        ));
    }

    #[test]
    fn supports_tools_for_chat_models() {
        // Modern chat models support tools
        assert!(supports_tools_for_model("gpt-6-luna"));
        assert!(supports_tools_for_model("gpt-6.2-sol"));
        assert!(supports_tools_for_model("gpt-6.2-astra"));
        assert!(supports_tools_for_model("gpt-5.2"));
        assert!(supports_tools_for_model("gpt-4o"));
        assert!(supports_tools_for_model("gpt-4o-mini"));
        assert!(supports_tools_for_model("o3"));
        assert!(supports_tools_for_model("o4-mini"));
        assert!(supports_tools_for_model("chatgpt-4o-latest"));
        assert!(supports_tools_for_model("claude-sonnet-4-20250514"));
        assert!(supports_tools_for_model("gemini-2.0-flash"));
        assert!(supports_tools_for_model("codestral-latest"));
        assert!(supports_tools_for_model(
            "custom-openrouter::openai/gpt-5.2"
        ));
    }

    #[test]
    fn supports_tools_false_for_legacy_and_non_chat_models() {
        // Legacy completions-only models
        assert!(!supports_tools_for_model("babbage-002"));
        assert!(!supports_tools_for_model("davinci-002"));

        // Non-chat model families
        assert!(!supports_tools_for_model("dall-e-3"));
        assert!(!supports_tools_for_model("gpt-image-1"));
        assert!(!supports_tools_for_model("tts-1"));
        assert!(!supports_tools_for_model("tts-1-hd"));
        assert!(!supports_tools_for_model("whisper-1"));
        assert!(!supports_tools_for_model("chatgpt-image-latest"));
        assert!(!supports_tools_for_model("gpt-4o-audio-preview"));
        assert!(!supports_tools_for_model("gemini-3.1-flash-live-preview"));
        assert!(!supports_tools_for_model("gemini-3.1-flash-image-preview"));
        assert!(!supports_tools_for_model("text-embedding-3-large"));
        assert!(!supports_tools_for_model("claude-embeddings-v1"));
        assert!(!supports_tools_for_model("omni-moderation-latest"));
        assert!(!supports_tools_for_model(
            "custom-openrouter::openai/text-embedding-3-large"
        ));
    }

    #[test]
    fn supports_reasoning_for_known_models() {
        // Models that support reasoning
        assert!(supports_reasoning_for_model("claude-opus-4-5-20251101"));
        assert!(supports_reasoning_for_model("claude-sonnet-4-5-20250929"));
        assert!(supports_reasoning_for_model("claude-3-7-sonnet-20250219"));
        assert!(supports_reasoning_for_model("o3"));
        assert!(supports_reasoning_for_model("o3-mini"));
        assert!(supports_reasoning_for_model("o1"));
        assert!(supports_reasoning_for_model("o1-mini"));
        assert!(supports_reasoning_for_model("gemini-2.5-flash"));
        assert!(supports_reasoning_for_model("gemini-3-flash-preview"));
        assert!(supports_reasoning_for_model("gemini-3.1-pro-preview"));
        assert!(supports_reasoning_for_model("deepseek-r1"));
        assert!(supports_reasoning_for_model("deepseek-ai/DeepSeek-R1"));
        assert!(supports_reasoning_for_model("deepseek-reasoner"));
        assert!(supports_reasoning_for_model("deepseek-v4-flash"));
        assert!(supports_reasoning_for_model("deepseek-v4-pro"));
        // Current API id for DeepSeek-V4.1-Flash (see GET /models) and variants.
        assert!(supports_reasoning_for_model("deepseek-flash"));
        assert!(supports_reasoning_for_model("deepseek::deepseek-flash"));
        assert!(supports_reasoning_for_model("deepseek-flash-preview"));
        assert!(supports_reasoning_for_model("deepseek-v4.1-flash"));
        assert!(supports_reasoning_for_model("DeepSeek-V4.1-Flash"));
        assert!(supports_reasoning_for_model(
            "deepseek-ai/DeepSeek-V4.1-Flash"
        ));
        assert_eq!(
            context_window_for_model("deepseek-flash-preview"),
            1_000_000
        );
        assert!(!supports_reasoning_for_model("deepseek-chat"));
        assert!(!supports_reasoning_for_model("deepseek-v3"));
        assert!(supports_reasoning_for_model("gpt-5.4"));
        assert!(supports_reasoning_for_model("gpt-5.4-mini"));
        assert!(supports_reasoning_for_model("gpt-5"));
        assert!(supports_reasoning_for_model("gpt-5-mini"));
        assert!(supports_reasoning_for_model("gpt-5.2"));
        assert!(supports_reasoning_for_model("gpt-6"));
        assert!(supports_reasoning_for_model("gpt-6-luna"));
        assert!(supports_reasoning_for_model("gpt-6.2-sol"));
        assert!(supports_reasoning_for_model("gpt-6.2-astra"));
        assert!(supports_reasoning_for_model("openai::gpt-6-luna"));
        assert!(supports_reasoning_for_model(
            "openai-codex::gpt-6.2-sol@reasoning-high"
        ));
        assert!(supports_reasoning_for_model(
            "custom-openrouter::openai/gpt-6.2-astra"
        ));
        assert!(!supports_reasoning_for_model("gpt-oss-120b"));
        assert!(supports_reasoning_for_model("kimi-k3"));
        assert!(supports_reasoning_for_model("kimi-k2.7-code-highspeed"));
        // xAI Grok reasoning models
        assert!(supports_reasoning_for_model("grok-3"));
        assert!(supports_reasoning_for_model("grok-3-latest"));
        assert!(supports_reasoning_for_model("grok-3-mini"));
        assert!(supports_reasoning_for_model("grok-3-mini-latest"));
        assert!(supports_reasoning_for_model("grok-4-0420"));
        assert!(supports_reasoning_for_model("grok-4"));
        // OpenRouter-style namespaced Grok model IDs
        assert!(supports_reasoning_for_model(
            "custom-openrouter::xai/grok-4-0420"
        ));
        assert!(supports_reasoning_for_model(
            "custom-openrouter::xai/grok-3-mini"
        ));
        // Grok 2 does NOT support reasoning
        assert!(!supports_reasoning_for_model("grok-2"));
        assert!(!supports_reasoning_for_model("grok-2-latest"));

        // Models that don't support reasoning
        assert!(!supports_reasoning_for_model("gemini-2.0-flash"));
        assert!(!supports_reasoning_for_model("claude-sonnet-4-20250514"));
        assert!(!supports_reasoning_for_model("gpt-4o"));
        assert!(!supports_reasoning_for_model("claude-3-haiku-20240307"));
    }

    #[test]
    fn supports_vision_for_all_claude_variants() {
        let claude_models = [
            "claude-3-opus-20240229",
            "claude-3-sonnet-20240229",
            "claude-3-haiku-20240307",
            "claude-sonnet-4-20250514",
            "claude-opus-4-20250514",
            "claude-opus-4-5-20251101",
            "claude-sonnet-4-5-20250929",
            "claude-haiku-4-5-20251001",
            "claude-3-7-sonnet-20250219",
        ];
        for model in claude_models {
            assert!(
                supports_vision_for_model(model),
                "expected {} to support vision",
                model
            );
        }
    }

    #[test]
    fn supports_vision_for_all_gpt4o_variants() {
        let gpt4o_models = [
            "gpt-4o",
            "gpt-4o-mini",
            "gpt-4o-2024-05-13",
            "gpt-4o-2024-08-06",
            "gpt-4o-audio-preview",
            "gpt-4o-mini-2024-07-18",
        ];
        for model in gpt4o_models {
            assert!(
                supports_vision_for_model(model),
                "expected {} to support vision",
                model
            );
        }
    }

    #[test]
    fn supports_vision_for_gpt5_series() {
        let gpt5_models = [
            "gpt-5",
            "gpt-5-turbo",
            "gpt-5.2-codex",
            "gpt-5.2",
            "gpt-5-preview",
        ];
        for model in gpt5_models {
            assert!(
                supports_vision_for_model(model),
                "expected {} to support vision",
                model
            );
        }
    }

    #[test]
    fn supports_vision_for_o3_o4_series() {
        let reasoning_models = ["o3", "o3-mini", "o3-preview", "o4", "o4-mini", "o4-preview"];
        for model in reasoning_models {
            assert!(
                supports_vision_for_model(model),
                "expected {} to support vision",
                model
            );
        }
    }

    #[test]
    fn supports_vision_for_gemini_variants() {
        let gemini_models = [
            "gemini-1.0-pro-vision",
            "gemini-1.5-pro",
            "gemini-1.5-flash",
            "gemini-2.0-flash",
            "gemini-2.0-pro",
            "gemini-3-flash-preview",
            "gemini-3.1-pro-preview",
            "gemini-3.1-flash-lite",
            "gemini-ultra",
        ];
        for model in gemini_models {
            assert!(
                supports_vision_for_model(model),
                "expected {} to support vision",
                model
            );
        }
    }

    #[test]
    fn no_vision_for_text_only_models() {
        let text_only_models = [
            "codestral-latest",
            "gpt-3.5-turbo",
            "text-davinci-003",
            "gpt-4-0613",
            "glm-5",
            "glm-4.5",
        ];
        for model in text_only_models {
            assert!(
                !supports_vision_for_model(model),
                "expected {} to NOT support vision",
                model
            );
        }
    }

    #[test]
    fn vision_for_previously_excluded_models() {
        let now_vision = [
            "mistral-large-latest",
            "mistral-small-latest",
            "mistral-medium-2505",
            "pixtral-large-latest",
            "kimi-k2.5",
            "llama-4-scout-17b-16e-instruct",
            "MiniMax-M2.1",
            "qwen-vl-max",
            "qwen2.5-vl-72b",
            "deepseek-chat",
        ];
        for model in now_vision {
            assert!(
                supports_vision_for_model(model),
                "expected {} to support vision (default-allow)",
                model
            );
        }
    }

    #[test]
    fn vision_denylist_is_case_sensitive() {
        assert!(supports_vision_for_model("CODESTRAL-LATEST"));
        assert!(supports_vision_for_model("GPT-3.5-TURBO"));
    }

    #[test]
    fn vision_default_true_for_unknown_prefixes() {
        assert!(supports_vision_for_model("my-claude-model"));
        assert!(supports_vision_for_model("custom-gpt-4o-wrapper"));
        assert!(supports_vision_for_model("not-gemini-model"));
        assert!(supports_vision_for_model("totally-new-model-2026"));
    }

    // ── Config override tests ─────────────────────────────────────────────

    fn empty_map() -> std::collections::HashMap<String, u32> {
        std::collections::HashMap::new()
    }

    #[test]
    fn config_override_returns_heuristic_when_no_overrides() {
        // With empty overrides, should behave identically to the heuristic.
        assert_eq!(
            context_window_for_model_with_config(
                "claude-sonnet-4-20250514",
                &empty_map(),
                &empty_map()
            ),
            200_000,
        );
        assert_eq!(
            context_window_for_model_with_config("gpt-4o", &empty_map(), &empty_map()),
            128_000,
        );
        assert_eq!(
            context_window_for_model_with_config("some-unknown-model", &empty_map(), &empty_map()),
            200_000,
        );
    }

    #[test]
    fn global_override_takes_precedence_over_heuristic() {
        let mut global = empty_map();
        global.insert("claude-opus-4-6".into(), 1_000_000);
        assert_eq!(
            context_window_for_model_with_config("claude-opus-4-6", &global, &empty_map()),
            1_000_000,
        );
    }

    #[test]
    fn provider_override_takes_precedence_over_global() {
        let mut global = empty_map();
        global.insert("glm-5-turbo".into(), 150_000);
        let mut provider = empty_map();
        provider.insert("glm-5-turbo".into(), 200_000);
        assert_eq!(
            context_window_for_model_with_config("glm-5-turbo", &global, &provider),
            200_000, // provider-scoped wins
        );
    }

    #[test]
    fn config_override_uses_normalized_model_id() {
        let mut global = empty_map();
        // The override key should match the *normalized* ID
        global.insert("gpt-5.2".into(), 256_000);
        assert_eq!(
            context_window_for_model_with_config(
                "custom-openrouter::openai/gpt-5.2@reasoning-high",
                &global,
                &empty_map(),
            ),
            256_000,
        );
    }

    #[test]
    fn gpt6_capabilities_and_developer_message_detection() {
        for model in ["gpt-6", "gpt-6-luna", "gpt-6.2-sol", "gpt-6.2-astra"] {
            let caps = ModelCapabilities::infer(model);
            assert!(caps.text_generation, "{model}");
            assert!(caps.tools, "{model}");
            assert!(caps.vision, "{model}");
            assert!(caps.reasoning, "{model}");
        }

        for model in [
            "gpt-6.2",
            "gpt-6.2-sol",
            "gpt-6.2-astra",
            "gpt-6.3-codex",
            "gpt-6.10",
            "gpt-7",
            "gpt-7.0-mini",
            "openai::gpt-6.2-sol",
            "openai-codex::gpt-6.2-astra@reasoning-high",
            "custom-openrouter::openai/gpt-6.2-sol",
        ] {
            assert!(
                prefers_developer_message_for_instructions(model),
                "expected developer message instructions for {model}"
            );
        }

        for model in [
            "gpt-6",
            "gpt-6-luna",
            "gpt-6.0",
            "gpt-6.1-sol",
            "gpt-5.6-sol",
            "gpt-5.4",
            "gpt-4o",
            "gpt-oss-120b",
            "o3",
            "claude-opus-4-6",
        ] {
            assert!(
                !prefers_developer_message_for_instructions(model),
                "did not expect developer message instructions for {model}"
            );
        }
    }

    #[test]
    fn config_override_does_not_affect_other_models() {
        let mut global = empty_map();
        global.insert("claude-opus-4-6".into(), 1_000_000);
        // Claude Sonnet should still use heuristic
        assert_eq!(
            context_window_for_model_with_config("claude-sonnet-4-20250514", &global, &empty_map()),
            200_000,
        );
    }
}

#[cfg(test)]
mod tests_cw_overrides {
    use {super::*, std::collections::HashMap};

    /// Verify provider-scoped override wins over global and heuristic.
    #[test]
    fn provider_override_wins() {
        let global: HashMap<String, u32> = vec![("claude-sonnet-4-20250514".into(), 300_000)]
            .into_iter()
            .collect();
        let provider: HashMap<String, u32> = vec![("claude-sonnet-4-20250514".into(), 999_000)]
            .into_iter()
            .collect();

        let cw =
            context_window_for_model_with_config("claude-sonnet-4-20250514", &global, &provider);
        assert_eq!(cw, 999_000);
    }

    /// Verify global override wins over heuristic when no provider override.
    #[test]
    fn global_override_wins_over_heuristic() {
        let global: HashMap<String, u32> = vec![("claude-sonnet-4-20250514".into(), 500_000)]
            .into_iter()
            .collect();
        let provider: HashMap<String, u32> = HashMap::new();

        let cw =
            context_window_for_model_with_config("claude-sonnet-4-20250514", &global, &provider);
        assert_eq!(cw, 500_000);
    }

    /// Verify empty maps fall through to heuristic.
    #[test]
    fn empty_maps_use_heuristic() {
        let cw = context_window_for_model_with_config(
            "claude-sonnet-4-20250514",
            &HashMap::new(),
            &HashMap::new(),
        );
        // Heuristic for claude-* is 200_000
        assert_eq!(cw, 200_000);
    }

    /// Verify extract_cw_overrides filters out None entries.
    #[test]
    fn extract_cw_overrides_filters_none() {
        use moltis_config::schema::ModelOverride;

        let mut overrides = HashMap::new();
        overrides.insert("claude-opus-4-20250514".into(), ModelOverride {
            context_window: Some(1_000_000),
        });
        overrides.insert("gpt-4o".into(), ModelOverride {
            context_window: None,
        });

        let extracted = extract_cw_overrides(&overrides);
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted.get("claude-opus-4-20250514"), Some(&1_000_000));
    }

    /// Verify extract_cw_overrides returns empty map for empty input.
    #[test]
    fn extract_cw_overrides_empty() {
        let extracted = extract_cw_overrides(&HashMap::new());
        assert!(extracted.is_empty());
    }
}
