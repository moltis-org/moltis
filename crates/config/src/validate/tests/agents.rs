use {
    super::*,
    crate::{AgentRuntimeLimitSource, AgentRuntimeLimits},
};

#[test]
fn agent_runtime_limits_use_global_fallbacks() {
    let config: MoltisConfig = toml::from_str(
        r#"
[tools]
agent_timeout_secs = 120
agent_max_iterations = 11

[agents.presets.quick]
model = "openai/gpt-5.2"
"#,
    )
    .unwrap();

    let limits = config.agent_runtime_limits("quick");
    assert_eq!(limits.timeout_secs, 120);
    assert_eq!(limits.timeout_source, AgentRuntimeLimitSource::GlobalTools);
    assert_eq!(limits.max_iterations, 11);
    assert_eq!(
        limits.max_iterations_source,
        AgentRuntimeLimitSource::GlobalTools
    );
}

#[test]
fn agent_runtime_limits_use_partial_preset_overrides() {
    let config: MoltisConfig = toml::from_str(
        r#"
[tools]
agent_timeout_secs = 120
agent_max_iterations = 11

[agents.presets.quick]
timeout_secs = 5
"#,
    )
    .unwrap();

    let limits = config.agent_runtime_limits("quick");
    assert_eq!(limits.timeout_secs, 5);
    assert_eq!(limits.timeout_source, AgentRuntimeLimitSource::AgentPreset);
    assert_eq!(limits.max_iterations, 11);
    assert_eq!(
        limits.max_iterations_source,
        AgentRuntimeLimitSource::GlobalTools
    );
}

#[test]
fn spawned_agent_runtime_limits_preserve_default_no_timeout() {
    let config: MoltisConfig = toml::from_str(
        r#"
[agents.presets.quick]
max_iterations = 7
"#,
    )
    .unwrap();

    let preset = config.agents.get_preset("quick");
    let limits = AgentRuntimeLimits::resolve_for_spawned_agent(&config.tools, preset);
    assert_eq!(limits.timeout_secs, 0);
    assert_eq!(limits.max_iterations, 7);
}

#[test]
fn spawned_agent_runtime_limits_require_preset_timeout() {
    let config: MoltisConfig = toml::from_str(
        r#"
[tools]
agent_timeout_secs = 1800

[agents.presets.deep]
max_iterations = 80
"#,
    )
    .unwrap();

    let preset = config.agents.get_preset("deep");
    let limits = AgentRuntimeLimits::resolve_for_spawned_agent(&config.tools, preset);
    assert_eq!(limits.timeout_secs, 0);
    assert_eq!(limits.timeout_source, AgentRuntimeLimitSource::GlobalTools);
    assert_eq!(limits.max_iterations, 80);
}

#[test]
fn spawned_agent_runtime_limits_use_preset_timeout() {
    let config: MoltisConfig = toml::from_str(
        r#"
[tools]
agent_timeout_secs = 1800

[agents.presets.deep]
timeout_secs = 600
max_iterations = 80
"#,
    )
    .unwrap();

    let preset = config.agents.get_preset("deep");
    let limits = AgentRuntimeLimits::resolve_for_spawned_agent(&config.tools, preset);
    assert_eq!(limits.timeout_secs, 600);
    assert_eq!(limits.timeout_source, AgentRuntimeLimitSource::AgentPreset);
    assert_eq!(limits.max_iterations, 80);
}

#[test]
fn preset_max_iterations_must_be_positive() {
    let result = validate_toml_str(
        r#"
[agents.presets.quick]
max_iterations = 0
"#,
    );
    assert!(result.diagnostics.iter().any(|diagnostic| {
        diagnostic.severity == Severity::Error
            && diagnostic.category == "invalid-value"
            && diagnostic.path == "agents.presets.quick.max_iterations"
    }));
}

#[test]
fn reasoning_effort_valid_values_no_error() {
    for effort in &[
        "minimal",
        "low",
        "medium",
        "high",
        "xhigh",
        "extra-high",
        "max",
    ] {
        let toml = format!(
            r#"
            [agents.presets.thinker]
            model = "claude-opus-4-5-20251101"
            reasoning_effort = "{effort}"
            "#
        );
        let result = validate_toml_str(&toml);
        let errors: Vec<_> = result
            .diagnostics
            .iter()
            .filter(|d| d.path.contains("reasoning_effort") && d.severity == Severity::Error)
            .collect();
        assert!(
            errors.is_empty(),
            "effort={effort} should be valid: {errors:?}"
        );
    }
}

#[test]
fn reasoning_effort_invalid_value_reports_type_error() {
    let toml = r#"
    [agents.presets.thinker]
    model = "claude-opus-4-5-20251101"
    reasoning_effort = "extreme"
    "#;
    let result = validate_toml_str(toml);
    let error = result
        .diagnostics
        .iter()
        .find(|d| d.category == "type-error" && d.severity == Severity::Error);
    assert!(
        error.is_some(),
        "invalid reasoning_effort should produce type error: {:?}",
        result.diagnostics
    );
}

#[test]
fn reasoning_effort_recognized_in_schema() {
    let toml = r#"
    [agents.presets.thinker]
    reasoning_effort = "high"
    "#;
    let result = validate_toml_str(toml);
    let unknown = result
        .diagnostics
        .iter()
        .find(|d| d.category == "unknown-field" && d.message.contains("reasoning_effort"));
    assert!(
        unknown.is_none(),
        "reasoning_effort should be a recognized field, got: {:?}",
        result.diagnostics
    );
}

fn find_preset_silent_policy_warning(result: &ValidationResult) -> Option<&Diagnostic> {
    result.diagnostics.iter().find(|d| {
        d.category == "security" && d.path == "agents.presets" && d.message.contains("spawn_agent")
    })
}

#[test]
fn preset_tools_deny_without_main_policy_warns() {
    let toml = r#"
[agents]
default_preset = "full"

[agents.presets.full]
[agents.presets.full.tools]
deny = ["browser", "web_fetch"]
"#;
    let result = validate_toml_str(toml);
    let warning = find_preset_silent_policy_warning(&result).unwrap_or_else(|| {
        panic!(
            "expected silent-policy warning, got: {:?}",
            result.diagnostics
        )
    });
    assert_eq!(warning.severity, Severity::Warning);
    assert!(
        warning.message.contains("\"full\""),
        "expected preset name in message: {}",
        warning.message
    );
    assert!(
        warning.message.contains("[tools.policy]"),
        "expected pointer to [tools.policy] in message: {}",
        warning.message
    );
}

#[test]
fn preset_tools_allow_without_main_policy_also_warns() {
    let toml = r#"
[agents.presets.research]
[agents.presets.research.tools]
allow = ["web_search", "web_fetch"]
"#;
    let result = validate_toml_str(toml);
    let warning = find_preset_silent_policy_warning(&result).unwrap_or_else(|| {
        panic!(
            "expected silent-policy warning, got: {:?}",
            result.diagnostics
        )
    });
    assert!(warning.message.contains("\"research\""));
}

#[test]
fn preset_tools_deny_with_main_policy_deny_does_not_warn() {
    let toml = r#"
[tools.policy]
deny = ["exec"]

[agents.presets.full]
[agents.presets.full.tools]
deny = ["browser"]
"#;
    let result = validate_toml_str(toml);
    assert!(
        find_preset_silent_policy_warning(&result).is_none(),
        "should not warn when [tools.policy] is non-empty, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn preset_tools_deny_with_main_policy_allow_does_not_warn() {
    let toml = r#"
[tools.policy]
allow = ["web_search"]

[agents.presets.full]
[agents.presets.full.tools]
deny = ["browser"]
"#;
    let result = validate_toml_str(toml);
    assert!(
        find_preset_silent_policy_warning(&result).is_none(),
        "should not warn when [tools.policy] has allow list, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn preset_tools_deny_with_main_policy_profile_does_not_warn() {
    let toml = r#"
[tools.policy]
profile = "default"

[agents.presets.full]
[agents.presets.full.tools]
deny = ["browser"]
"#;
    let result = validate_toml_str(toml);
    assert!(
        find_preset_silent_policy_warning(&result).is_none(),
        "should not warn when [tools.policy.profile] is set, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn empty_preset_tools_does_not_warn() {
    let toml = r#"
[agents]
default_preset = "basic"

[agents.presets.basic]
model = "openai/gpt-5.2"
"#;
    let result = validate_toml_str(toml);
    assert!(
        find_preset_silent_policy_warning(&result).is_none(),
        "should not warn when presets declare no tool policy, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn multiple_offending_presets_are_rolled_up() {
    let toml = r#"
[agents.presets.full]
[agents.presets.full.tools]
deny = ["browser"]

[agents.presets.minimal]
[agents.presets.minimal.tools]
allow = ["web_search"]
"#;
    let result = validate_toml_str(toml);
    let warning = find_preset_silent_policy_warning(&result).unwrap_or_else(|| {
        panic!(
            "expected silent-policy warning, got: {:?}",
            result.diagnostics
        )
    });
    assert!(
        warning.message.contains("\"full\"") && warning.message.contains("\"minimal\""),
        "expected both preset names in single rolled-up warning: {}",
        warning.message
    );
    // And only one such diagnostic should be emitted.
    let count = result
        .diagnostics
        .iter()
        .filter(|d| d.category == "security" && d.path == "agents.presets")
        .count();
    assert_eq!(count, 1, "expected exactly one rolled-up warning");
}

#[test]
fn external_agents_known_kinds_not_warned() {
    let toml = r#"
[external_agents]
enabled = true

[external_agents.agents.claude-code]
binary = "claude"
models = ["claude-opus-4-8", "claude-sonnet-4-6"]
efforts = ["high", "xhigh"]

[external_agents.agents.codex]
binary = "codex"
models = ["gpt-5.5", "gpt-5.4"]
efforts = ["medium", "high", "xhigh"]

[external_agents.agents.acp]
binary = "/path/to/acp-agent"
args = ["--stdio"]

[external_agents.agents.acp-copilot]
binary = "copilot"
args = ["--acp"]

[external_agents.agents.acp-codex]
binary = "codex-acp"

[external_agents.agents.acp-claude]
binary = "claude-agent-acp"

[external_agents.agents.acp-pi]
binary = "pi-acp"

[external_agents.agents.acp-opencode]
binary = "opencode"
args = ["acp"]

[external_agents.agents.acp-gemini]
binary = "gemini"
args = ["--experimental-acp"]

[external_agents.agents.acp-augment]
binary = "auggie"
args = ["--acp"]

[external_agents.agents.acp-kiro]
binary = "kiro-cli"
args = ["acp"]

[external_agents.agents.acp-openclaw]
binary = "openclaw"
args = ["acp"]

[external_agents.agents.acp-openhands]
binary = "openhands"
args = ["acp"]

[external_agents.agents.acp-kimi]
binary = "kimi"
args = ["acp"]

[external_agents.agents.acp-minimax-code]
binary = "mcode"
args = ["acp"]

[external_agents.agents.acp-stakpak]
binary = "stakpak"
args = ["acp"]

[external_agents.agents.acp-fast-agent]
binary = "fast-agent-acp"

[external_agents.agents.acp-antigravity]
binary = "agy"
args = ["acp"]

[external_agents.agents.acp-muse]
binary = "muse"
args = ["acp"]
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.path.starts_with("external_agents.agents.") && d.category == "unknown-field");
    assert!(
        warning.is_none(),
        "known external agent kinds should not warn, got: {:?}",
        result.diagnostics
    );
}

#[test]
fn external_agents_unknown_kind_warned_with_suggestion() {
    let toml = r#"
[external_agents]
enabled = true

[external_agents.agents.claude_code]
binary = "claude"
"#;
    let result = validate_toml_str(toml);
    let warning = result
        .diagnostics
        .iter()
        .find(|d| d.path == "external_agents.agents.claude_code" && d.category == "unknown-field");
    assert!(
        warning.is_some(),
        "unknown external agent kind should produce warning, got: {:?}",
        result.diagnostics
    );
    let warning = match warning {
        Some(warning) => warning,
        None => unreachable!("assert above guarantees warning exists"),
    };
    assert!(
        warning.message.contains("Did you mean \"claude-code\"?"),
        "expected typo suggestion in warning, got: {:?}",
        warning
    );
}

#[test]
fn preset_fallback_models_recognized_in_schema() {
    let toml = r#"
[agents.presets.scout]
model = "openai-codex::gpt-5.4-mini"
fallback_models = [
    "github-copilot::gpt-5.4-mini",
    "openrouter::openai/gpt-4o-mini",
]
"#;
    let result = validate_toml_str(toml);
    let unexpected: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.path.contains("fallback_models"))
        .collect();
    assert!(
        unexpected.is_empty(),
        "fallback_models should be recognized with no errors/warnings, got: {unexpected:?}"
    );
}

#[test]
fn preset_fallback_models_rejects_empty_entry() {
    let toml = r#"
[agents.presets.scout]
model = "openai-codex::gpt-5.4-mini"
fallback_models = ["github-copilot::gpt-5.4-mini", "  "]
"#;
    let result = validate_toml_str(toml);
    assert!(result.diagnostics.iter().any(|d| {
        d.severity == Severity::Error
            && d.category == "invalid-value"
            && d.path == "agents.presets.scout.fallback_models[1]"
    }));
}

#[test]
fn preset_empty_active_tools_warns_and_still_rejects_forced_tool_choice() {
    let toml = r#"
[agents.presets.summarizer]
[agents.presets.summarizer.tool_controls]
active_tools = []
"#;
    let result = validate_toml_str(toml);
    assert!(result.diagnostics.iter().any(|d| {
        d.severity == Severity::Warning
            && d.path == "agents.presets.summarizer.tool_controls.active_tools"
            && d.message.contains("tool_choice")
    }));

    let forced = r#"
[agents.presets.router]
[agents.presets.router.tool_controls]
active_tools = []
[agents.presets.router.tool_controls.tool_choice]
type = "tool"
name = "classify_destination"
"#;
    let forced_result = validate_toml_str(forced);
    assert!(forced_result.diagnostics.iter().any(|d| {
        d.severity == Severity::Error
            && d.category == "invalid-value"
            && d.path == "agents.presets.router.tool_controls"
            && d.message.contains("classify_destination")
    }));
}
