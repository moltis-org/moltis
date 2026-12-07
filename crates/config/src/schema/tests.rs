use secrecy::{ExposeSecret, Secret};

use super::*;

#[test]
fn chat_reasoning_default_omitted_is_none() {
    assert_eq!(ChatConfig::default().reasoning_default, None);
    for source in ["", "[chat]"] {
        let config: MoltisConfig = toml::from_str(source).unwrap();
        assert_eq!(config.chat.reasoning_default, None);
        let serialized = toml::to_string(&config).unwrap();
        assert!(!serialized.contains("reasoning_default"));
        let restored: MoltisConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(restored.chat.reasoning_default, None);
    }
}

#[test]
fn chat_reasoning_default_deserialize_and_roundtrip() {
    for (value, expected) in [
        ("minimal", ReasoningEffort::Minimal),
        ("low", ReasoningEffort::Low),
        ("medium", ReasoningEffort::Medium),
        ("high", ReasoningEffort::High),
        ("xhigh", ReasoningEffort::ExtraHigh),
        ("extra-high", ReasoningEffort::ExtraHigh),
        ("max", ReasoningEffort::Max),
    ] {
        let config: MoltisConfig =
            toml::from_str(&format!("[chat]\nreasoning_default = {value:?}")).unwrap();
        assert_eq!(config.chat.reasoning_default, Some(expected));
        assert_eq!(ReasoningEffort::try_from(value), Ok(expected));
        let serialized = toml::to_string(&config).unwrap();
        assert!(serialized.contains(&format!("reasoning_default = {:?}", expected.as_str())));
        let restored: MoltisConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(restored.chat.reasoning_default, Some(expected));
        let json = serde_json::to_string(&expected).unwrap();
        assert_eq!(json, format!("{:?}", expected.as_str()));
        assert_eq!(
            serde_json::from_str::<ReasoningEffort>(&format!("{value:?}")).unwrap(),
            expected
        );
    }
}

#[test]
fn chat_reasoning_default_rejects_invalid_values() {
    for value in ["off", "extreme", "", "HIGH"] {
        assert!(ReasoningEffort::try_from(value).is_err());
        assert!(serde_json::from_str::<ReasoningEffort>(&format!("{value:?}")).is_err());
        assert!(
            toml::from_str::<MoltisConfig>(&format!("[chat]\nreasoning_default = {value:?}"))
                .is_err()
        );
    }
    for value in ["true", "42", "[]", "{}"] {
        assert!(
            toml::from_str::<MoltisConfig>(&format!("[chat]\nreasoning_default = {value}"))
                .is_err()
        );
    }
}

#[test]
fn geolocation_display_with_place() {
    let loc = GeoLocation {
        latitude: 37.759,
        longitude: -122.433,
        place: Some("Noe Valley, San Francisco, CA".to_string()),
        updated_at: None,
    };
    assert_eq!(loc.to_string(), "Noe Valley, San Francisco, CA");
}

#[test]
fn geolocation_display_without_place() {
    let loc = GeoLocation {
        latitude: 37.759,
        longitude: -122.433,
        place: None,
        updated_at: None,
    };
    assert_eq!(loc.to_string(), "37.759,-122.433");
}

#[test]
fn geolocation_serde_backward_compat() {
    // Old JSON without `place` field should deserialize fine.
    let json = r#"{"latitude":48.8566,"longitude":2.3522,"updated_at":1700000000}"#;
    let loc: GeoLocation = serde_json::from_str(json).unwrap();
    assert!((loc.latitude - 48.8566).abs() < 1e-6);
    assert!(loc.place.is_none());
}

#[test]
fn geolocation_serde_with_place() {
    let loc = GeoLocation {
        latitude: 48.8566,
        longitude: 2.3522,
        place: Some("Paris, France".to_string()),
        updated_at: Some(1_700_000_000),
    };
    let json = serde_json::to_string(&loc).unwrap();
    let parsed: GeoLocation = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.place.as_deref(), Some("Paris, France"));
}

#[test]
fn geolocation_now_stores_place() {
    let loc = GeoLocation::now(37.0, -122.0, Some("San Francisco".to_string()));
    assert_eq!(loc.place.as_deref(), Some("San Francisco"));
    assert!(loc.updated_at.is_some());
}

#[test]
fn skills_config_sidecar_files_default_disabled() {
    let toml = r#"
[skills]
enabled = true
"#;
    let parsed: MoltisConfig = toml::from_str(toml).unwrap();
    assert!(!parsed.skills.enable_agent_sidecar_files);
}

#[test]
fn tools_loop_detector_window_defaults_to_two() {
    let config: MoltisConfig = toml::from_str("").unwrap();
    assert_eq!(config.tools.agent_loop_detector_window, 2);
}

#[test]
fn cloudflare_tunnel_config_defaults_to_disabled() {
    let config: MoltisConfig = toml::from_str("").unwrap();
    assert!(!config.cloudflare_tunnel.enabled);
    assert!(config.cloudflare_tunnel.token.is_none());
    assert!(config.cloudflare_tunnel.hostname.is_none());
}

#[test]
fn cloudflare_tunnel_config_parses_token_and_hostname() {
    let config: MoltisConfig = toml::from_str(
        r#"
[cloudflare_tunnel]
enabled = true
token = "cf-token"
hostname = "moltis.example.com"
"#,
    )
    .unwrap();

    assert!(config.cloudflare_tunnel.enabled);
    assert_eq!(
        config
            .cloudflare_tunnel
            .token
            .as_ref()
            .map(Secret::expose_secret),
        Some(&"cf-token".to_string())
    );
    assert_eq!(
        config.cloudflare_tunnel.hostname.as_deref(),
        Some("moltis.example.com")
    );
}

#[test]
fn netbird_config_defaults_to_off() {
    let config: MoltisConfig = toml::from_str("").unwrap();
    assert_eq!(config.netbird.mode, "off");
}

#[test]
fn netbird_config_parses_serve_mode() {
    let config: MoltisConfig = toml::from_str(
        r#"
[netbird]
mode = "serve"
"#,
    )
    .unwrap();

    assert_eq!(config.netbird.mode, "serve");
}

#[test]
fn env_section_parses() {
    let toml = r#"
[env]
BRAVE_API_KEY = "test-key"
OPENROUTER_API_KEY = "sk-or-test"
"#;
    let config: MoltisConfig = toml::from_str(toml).unwrap();
    assert_eq!(config.env.len(), 2);
    assert_eq!(config.env.get("BRAVE_API_KEY").unwrap(), "test-key");
    assert_eq!(config.env.get("OPENROUTER_API_KEY").unwrap(), "sk-or-test");
}

#[test]
fn env_section_defaults_to_empty() {
    let config: MoltisConfig = toml::from_str("").unwrap();
    assert!(config.env.is_empty());
}

#[test]
fn agents_config_defaults_include_builtin_presets() {
    let config: MoltisConfig = toml::from_str("").unwrap();
    assert_eq!(config.agents.default_preset.as_deref(), Some("research"));
    for name in [
        "research",
        "coder",
        "reviewer",
        "qa",
        "ux",
        "docs",
        "coordinator",
    ] {
        assert!(
            config.agents.presets.contains_key(name),
            "missing builtin preset {name}"
        );
    }
    assert!(
        config
            .agents
            .presets
            .get("coordinator")
            .is_some_and(|preset| preset.delegate_only),
        "coordinator should be delegation-only"
    );
}

#[test]
fn modes_config_defaults_include_builtin_presets() {
    let config: MoltisConfig = toml::from_str("").unwrap();
    for name in [
        "concise",
        "technical",
        "creative",
        "teacher",
        "plan",
        "build",
        "review",
        "research",
        "elevated",
    ] {
        assert!(
            config.modes.presets.contains_key(name),
            "missing builtin mode {name}"
        );
    }
}

#[test]
fn modes_config_parses_and_overrides_presets() {
    let config: MoltisConfig = toml::from_str(
        r#"
[modes.presets.concise]
name = "Tiny"
description = "short replies"
prompt = "Answer in one sentence."

[modes.presets.custom]
name = "Custom"
description = "custom mode"
prompt = "Use the custom overlay."
"#,
    )
    .unwrap();

    let concise = config.modes.get_preset("concise").unwrap();
    assert_eq!(concise.name.as_deref(), Some("Tiny"));
    assert_eq!(concise.prompt, "Answer in one sentence.");
    assert!(config.modes.presets.contains_key("technical"));
    assert_eq!(
        config
            .modes
            .get_preset("custom")
            .map(|mode| mode.prompt.as_str()),
        Some("Use the custom overlay.")
    );
}

#[test]
fn mcp_config_defaults_request_timeout() {
    let config: MoltisConfig = toml::from_str("").unwrap();
    assert_eq!(config.mcp.request_timeout_secs, 30);
}

#[test]
fn mcp_server_entry_maps_transport_aliases_to_shared_type() {
    for transport in ["streamable-http", "streamable_http", "http"] {
        let entry = McpServerEntry {
            command: String::new(),
            args: Vec::new(),
            env: HashMap::new(),
            enabled: true,
            request_timeout_secs: None,
            transport: transport.to_string(),
            url: None,
            headers: HashMap::new(),
            oauth: None,
            display_name: None,
        };

        assert_eq!(entry.transport_type(), McpTransport::StreamableHttp);
    }
}

#[test]
fn mcp_server_entry_parses_request_timeout_override() {
    let config: MoltisConfig = toml::from_str(
        r#"
[mcp.servers.memory]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-memory"]
request_timeout_secs = 75
"#,
    )
    .unwrap();
    assert_eq!(
        config
            .mcp
            .servers
            .get("memory")
            .and_then(|entry| entry.request_timeout_secs),
        Some(75)
    );
}

#[test]
fn mcp_server_entry_parses_env_values_as_secrets() {
    let config: MoltisConfig = toml::from_str(
        r#"
[mcp.servers.github]
command = "npx"

[mcp.servers.github.env]
GITHUB_PERSONAL_ACCESS_TOKEN = "ghp-secret"
"#,
    )
    .unwrap();

    let secret = config
        .mcp
        .servers
        .get("github")
        .and_then(|entry| entry.env.get("GITHUB_PERSONAL_ACCESS_TOKEN"))
        .map(ExposeSecret::expose_secret);
    assert_eq!(secret.map(String::as_str), Some("ghp-secret"));

    let debug = format!("{:?}", config.mcp.servers.get("github").unwrap().env);
    assert!(!debug.contains("ghp-secret"));
}

#[test]
fn mcp_oauth_override_parses_client_secret_as_secret() {
    let config: MoltisConfig = toml::from_str(
        r#"
[mcp.servers.hubspot]
url = "https://mcp.hubspot.com"
transport = "streamable-http"

[mcp.servers.hubspot.oauth]
client_id = "client-id"
client_secret = "client-secret"
auth_url = "https://mcp.hubspot.com/oauth/authorize/user"
token_url = "https://mcp.hubspot.com/oauth/v3/token"
"#,
    )
    .unwrap();

    let secret = config
        .mcp
        .servers
        .get("hubspot")
        .and_then(|entry| entry.oauth.as_ref())
        .and_then(|oauth| oauth.client_secret.as_ref())
        .map(ExposeSecret::expose_secret);
    assert_eq!(secret.map(String::as_str), Some("client-secret"));
}

#[test]
fn agents_config_parses_presets() {
    let toml = r#"
[agents]
default_preset = "research"

[agents.presets.research]
model = "openai/gpt-5.2"
delegate_only = false
system_prompt_suffix = "Focus on evidence."
max_iterations = 10
timeout_secs = 120

[agents.presets.research.identity]
name = "scout"
emoji = "🔍"
theme = "thorough"

[agents.presets.research.tools]
allow = ["web_search", "web_fetch"]
deny = ["exec"]
"#;
    let config: MoltisConfig = toml::from_str(toml).unwrap();
    assert_eq!(config.agents.default_preset.as_deref(), Some("research"));
    let preset = config.agents.get_preset("research").unwrap();
    assert_eq!(preset.model.as_deref(), Some("openai/gpt-5.2"));
    assert_eq!(preset.tools.allow.len(), 2);
    assert_eq!(preset.tools.deny, vec!["exec".to_string()]);
    assert!(!preset.delegate_only);
    assert_eq!(
        preset.system_prompt_suffix.as_deref(),
        Some("Focus on evidence.")
    );
    assert_eq!(preset.identity.name.as_deref(), Some("scout"));
    assert_eq!(preset.identity.emoji.as_deref(), Some("🔍"));
    assert_eq!(preset.identity.theme.as_deref(), Some("thorough"));
    assert_eq!(preset.max_iterations, Some(10));
    assert_eq!(preset.timeout_secs, Some(120));
}

#[test]
fn agents_config_merges_builtin_presets_with_user_presets() {
    let toml = r#"
[agents]
default_preset = "custom"

[agents.presets.custom]
system_prompt_suffix = "Custom work."

[agents.presets.custom.identity]
name = "Custom"

[agents.presets.research]
system_prompt_suffix = "User research override."

[agents.presets.research.identity]
name = "Scout"
"#;
    let config: MoltisConfig = toml::from_str(toml).unwrap();

    assert_eq!(config.agents.default_preset.as_deref(), Some("custom"));
    assert!(config.agents.presets.contains_key("coder"));
    assert_eq!(
        config
            .agents
            .presets
            .get("custom")
            .and_then(|preset| preset.identity.name.as_deref()),
        Some("Custom")
    );
    let research = config.agents.presets.get("research").unwrap();
    assert_eq!(research.identity.name.as_deref(), Some("Scout"));
    assert_eq!(
        research.system_prompt_suffix.as_deref(),
        Some("User research override.")
    );
}

#[test]
fn chat_config_default_queue_mode_is_followup() {
    let cfg = ChatConfig::default();
    assert_eq!(cfg.message_queue_mode, MessageQueueMode::Followup);
}

#[test]
fn chat_config_toml_missing_queue_mode_defaults_to_followup() {
    let cfg: ChatConfig = toml::from_str("").unwrap();
    assert_eq!(cfg.message_queue_mode, MessageQueueMode::Followup);
}

#[test]
fn chat_config_default_prompt_memory_mode_is_live_reload() {
    let cfg = ChatConfig::default();
    assert_eq!(cfg.prompt_memory_mode, PromptMemoryMode::LiveReload);
}

#[test]
fn memory_config_default_style_is_hybrid() {
    let cfg = MemoryEmbeddingConfig::default();
    assert_eq!(cfg.style, MemoryStyle::Hybrid);
}

#[test]
fn memory_config_default_agent_write_mode_is_hybrid() {
    let cfg = MemoryEmbeddingConfig::default();
    assert_eq!(cfg.agent_write_mode, AgentMemoryWriteMode::Hybrid);
}

#[test]
fn memory_config_default_user_profile_write_mode_is_explicit_and_auto() {
    let cfg = MemoryEmbeddingConfig::default();
    assert_eq!(
        cfg.user_profile_write_mode,
        UserProfileWriteMode::ExplicitAndAuto
    );
}

#[test]
fn memory_config_default_backend_is_builtin() {
    let cfg = MemoryEmbeddingConfig::default();
    assert_eq!(cfg.backend, MemoryBackend::Builtin);
}

#[test]
fn memory_config_default_citations_is_auto() {
    let cfg = MemoryEmbeddingConfig::default();
    assert_eq!(cfg.citations, MemoryCitationsMode::Auto);
}

#[test]
fn memory_config_default_search_merge_strategy_is_rrf() {
    let cfg = MemoryEmbeddingConfig::default();
    assert_eq!(cfg.search_merge_strategy, MemorySearchMergeStrategy::Rrf);
}

#[test]
fn memory_config_default_session_export_mode_is_on_new_or_reset() {
    let cfg = MemoryEmbeddingConfig::default();
    assert_eq!(cfg.session_export, SessionExportMode::OnNewOrReset);
}

#[test]
fn memory_config_toml_parses_style() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("style = \"search-only\"").unwrap();
    assert_eq!(cfg.style, MemoryStyle::SearchOnly);
}

#[test]
fn memory_config_toml_parses_agent_write_mode() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("agent_write_mode = \"prompt-only\"").unwrap();
    assert_eq!(cfg.agent_write_mode, AgentMemoryWriteMode::PromptOnly);
}

#[test]
fn memory_config_toml_parses_user_profile_write_mode() {
    let cfg: MemoryEmbeddingConfig =
        toml::from_str("user_profile_write_mode = \"explicit-only\"").unwrap();
    assert_eq!(
        cfg.user_profile_write_mode,
        UserProfileWriteMode::ExplicitOnly
    );
}

#[test]
fn memory_config_toml_parses_backend() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("backend = \"qmd\"").unwrap();
    assert_eq!(cfg.backend, MemoryBackend::Qmd);
}

#[test]
fn memory_config_toml_parses_provider() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("provider = \"openai\"").unwrap();
    assert_eq!(cfg.provider, Some(MemoryProvider::OpenAi));
}

#[test]
fn memory_config_toml_parses_citations() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("citations = \"on\"").unwrap();
    assert_eq!(cfg.citations, MemoryCitationsMode::On);
}

#[test]
fn memory_config_toml_parses_search_merge_strategy() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("search_merge_strategy = \"linear\"").unwrap();
    assert_eq!(cfg.search_merge_strategy, MemorySearchMergeStrategy::Linear);
}

#[test]
fn memory_config_toml_parses_session_export_mode() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("session_export = \"off\"").unwrap();
    assert_eq!(cfg.session_export, SessionExportMode::Off);
}

#[test]
fn memory_config_toml_accepts_legacy_bool_session_export() {
    let cfg: MemoryEmbeddingConfig = toml::from_str("session_export = false").unwrap();
    assert_eq!(cfg.session_export, SessionExportMode::Off);

    let cfg: MemoryEmbeddingConfig = toml::from_str("session_export = true").unwrap();
    assert_eq!(cfg.session_export, SessionExportMode::OnNewOrReset);
}

#[test]
fn chat_config_toml_parses_prompt_memory_mode() {
    let cfg: ChatConfig =
        toml::from_str("prompt_memory_mode = \"frozen-at-session-start\"").unwrap();
    assert_eq!(
        cfg.prompt_memory_mode,
        PromptMemoryMode::FrozenAtSessionStart
    );
}

#[test]
fn chat_config_workspace_file_limit_defaults_to_32000() {
    let cfg = ChatConfig::default();
    assert_eq!(cfg.workspace_file_max_chars, 32_000);
}

#[test]
fn chat_config_toml_parses_workspace_file_limit() {
    let cfg: ChatConfig = toml::from_str("workspace_file_max_chars = 12345").unwrap();
    assert_eq!(cfg.workspace_file_max_chars, 12_345);
}

#[test]
fn chat_config_toml_parses_context_command() {
    let cfg: ChatConfig = toml::from_str(r#"context_command = "thomas context""#).unwrap();
    assert_eq!(cfg.context_command.as_deref(), Some("thomas context"));
}

#[test]
fn providers_config_local_alias_maps_local_llm_to_local() {
    let mut config = ProvidersConfig::default();
    config.providers.insert("local-llm".into(), ProviderEntry {
        enabled: false,
        ..ProviderEntry::default()
    });

    assert!(!config.is_enabled("local"));
    assert!(!config.is_enabled("local-llm"));
    assert!(config.get("local").is_some());
}

#[test]
fn providers_config_local_alias_prefers_exact_key() {
    let mut config = ProvidersConfig::default();
    config.providers.insert("local".into(), ProviderEntry {
        enabled: false,
        ..ProviderEntry::default()
    });
    config.providers.insert("local-llm".into(), ProviderEntry {
        enabled: true,
        ..ProviderEntry::default()
    });

    assert!(!config.is_enabled("local"));
    assert!(config.is_enabled("local-llm"));
}

#[test]
fn providers_config_offered_controls_enablement() {
    let config = ProvidersConfig {
        offered: vec!["openai".into()],
        ..ProvidersConfig::default()
    };
    assert!(config.is_enabled("openai"));
    assert!(!config.is_enabled("anthropic"));
}

#[test]
fn providers_config_offered_handles_local_alias() {
    let config = ProvidersConfig {
        offered: vec!["local-llm".into()],
        ..ProvidersConfig::default()
    };
    assert!(config.is_enabled("local"));
    assert!(config.is_enabled("local-llm"));
}

#[test]
fn providers_config_enabled_flag_still_applies_with_offered_allowlist() {
    let mut config = ProvidersConfig {
        offered: vec!["openai".into()],
        ..ProvidersConfig::default()
    };
    config.providers.insert("openai".into(), ProviderEntry {
        enabled: false,
        ..ProviderEntry::default()
    });
    assert!(!config.is_enabled("openai"));
}

#[test]
fn provider_entry_defaults_fetch_models_enabled() {
    let entry = ProviderEntry::default();
    assert!(entry.fetch_models);
    assert!(entry.models.is_empty());
}

#[test]
fn channels_config_defaults_offered() {
    let config = ChannelsConfig::default();
    assert_eq!(config.offered, vec![
        "telegram".to_string(),
        "whatsapp".to_string(),
        "msteams".to_string(),
        "discord".to_string(),
        "slack".to_string(),
        "matrix".to_string(),
        "nostr".to_string(),
        "signal".to_string(),
    ]);
}

#[test]
fn channels_config_empty_toml_defaults_offered() {
    let config: ChannelsConfig = toml::from_str("").unwrap();
    assert_eq!(config.offered, vec![
        "telegram".to_string(),
        "whatsapp".to_string(),
        "msteams".to_string(),
        "discord".to_string(),
        "slack".to_string(),
        "matrix".to_string(),
        "nostr".to_string(),
        "signal".to_string(),
    ]);
}

#[test]
fn channels_config_explicit_offered() {
    let config: ChannelsConfig = toml::from_str(r#"offered = ["telegram", "msteams"]"#).unwrap();
    assert_eq!(config.offered, vec![
        "telegram".to_string(),
        "msteams".to_string()
    ]);
}

#[test]
fn channels_slack_is_named_field_not_extra() {
    let toml_str = r#"
[slack.my-bot]
token = "xoxb-test"
"#;
    let config: ChannelsConfig = toml::from_str(toml_str).unwrap();
    assert!(
        config.slack.contains_key("my-bot"),
        "slack should be in named field"
    );
    assert!(
        !config.extra.contains_key("slack"),
        "slack should not appear in extra"
    );
}

#[test]
fn channels_all_channel_configs_includes_slack() {
    let mut config = ChannelsConfig::default();
    config
        .slack
        .insert("bot1".into(), serde_json::json!({"token": "xoxb-test"}));
    let all = config.all_channel_configs();
    let slack_entry = all.iter().find(|(ct, _)| *ct == "slack");
    assert!(
        slack_entry.is_some(),
        "all_channel_configs should include slack"
    );
    assert!(slack_entry.unwrap().1.contains_key("bot1"));
}

#[test]
fn sandbox_defaults_include_go_runtime() {
    let sandbox = SandboxConfig::default();
    assert!(sandbox.packages.iter().any(|pkg| pkg == "golang-go"));
    assert_eq!(sandbox.home_persistence, HomePersistenceConfig::Shared);
    assert_eq!(sandbox.managed_files_mount, ManagedFilesMountConfig::Ro);
    assert!(sandbox.host_data_dir.is_none());
    assert!(sandbox.wasm_tool_limits.is_none());
}

#[test]
fn sandbox_managed_files_mount_deserializes_all_modes() {
    for (value, expected) in [
        ("none", ManagedFilesMountConfig::None),
        ("ro", ManagedFilesMountConfig::Ro),
        ("rw", ManagedFilesMountConfig::Rw),
    ] {
        let config: SandboxConfig =
            toml::from_str(&format!("managed_files_mount = \"{value}\"")).unwrap();
        assert_eq!(config.managed_files_mount, expected);
    }
}

#[test]
fn sandbox_managed_files_mount_rejects_unknown_mode() {
    let result = toml::from_str::<SandboxConfig>("managed_files_mount = \"write\"");
    assert!(result.is_err());
}

#[test]
fn sandbox_config_debug_redacts_remote_backend_credentials() {
    let sandbox = SandboxConfig {
        vercel_token: Some(Secret::new("vercel-secret-value".into())),
        daytona_api_key: Some(Secret::new("daytona-secret-value".into())),
        ..SandboxConfig::default()
    };

    let debug = format!("{sandbox:?}");

    assert!(!debug.contains("vercel-secret-value"));
    assert!(!debug.contains("daytona-secret-value"));
    assert!(debug.contains("vercel_token"));
    assert!(debug.contains("daytona_api_key"));
}

#[test]
fn sandbox_config_deserializes_remote_backend_credentials_as_secrets() {
    let sandbox: SandboxConfig = toml::from_str(
        r#"
vercel_token = "vercel-secret-value"
daytona_api_key = "daytona-secret-value"
"#,
    )
    .unwrap();

    assert_eq!(
        sandbox
            .vercel_token
            .as_ref()
            .map(ExposeSecret::expose_secret)
            .map(String::as_str),
        Some("vercel-secret-value")
    );
    assert_eq!(
        sandbox
            .daytona_api_key
            .as_ref()
            .map(ExposeSecret::expose_secret)
            .map(String::as_str),
        Some("daytona-secret-value")
    );
}

#[test]
fn wasm_tool_limits_config_defaults() {
    let limits = WasmToolLimitsConfig::default();
    assert_eq!(limits.default_memory, 16 * 1024 * 1024);
    assert_eq!(limits.default_fuel, 1_000_000);
    assert!(limits.tool_overrides.contains_key("calc"));
}

#[test]
fn sandbox_wasm_tool_limits_deserialize() {
    let config: SandboxConfig = toml::from_str(
        r#"
mode = "all"
scope = "session"
workspace_mount = "ro"
host_data_dir = "/host/moltis-data"

[wasm_tool_limits]
default_memory = 2048
default_fuel = 5000

[wasm_tool_limits.tool_overrides.calc]
fuel = 100
memory = 300
"#,
    )
    .unwrap();

    assert_eq!(config.host_data_dir.as_deref(), Some("/host/moltis-data"));
    let limits = config.wasm_tool_limits.unwrap();
    assert_eq!(limits.default_memory, 2048);
    assert_eq!(limits.default_fuel, 5000);
    assert_eq!(
        limits
            .tool_overrides
            .get("calc")
            .and_then(|override_cfg| override_cfg.fuel),
        Some(100)
    );
}

#[test]
fn browserless_api_version_deserialize_v2() {
    let config: BrowserConfig = toml::from_str(
        r#"
browserless_api_version = "v2"
"#,
    )
    .unwrap();
    assert_eq!(config.browserless_api_version, BrowserlessApiVersion::V2);
}

#[test]
fn obscura_stealth_defaults_enabled_and_can_be_disabled() {
    let defaults: BrowserConfig = toml::from_str("").unwrap();
    assert!(defaults.obscura_stealth);

    let disabled: BrowserConfig = toml::from_str("obscura_stealth = false").unwrap();
    assert!(!disabled.obscura_stealth);
}

#[test]
fn browserless_api_version_rejects_non_lowercase_variants() {
    let parsed: Result<BrowserConfig, _> = toml::from_str(
        r#"
browserless_api_version = "V2"
"#,
    );
    assert!(
        parsed.is_err(),
        "uppercase value should fail serde enum deserialization"
    );
}

#[test]
fn tool_mode_serde_round_trip() {
    for (variant, expected_str) in [
        (ToolMode::Auto, r#""auto""#),
        (ToolMode::Native, r#""native""#),
        (ToolMode::Text, r#""text""#),
        (ToolMode::Off, r#""off""#),
    ] {
        let json = serde_json::to_string(&variant).unwrap();
        assert_eq!(json, expected_str, "serialize {variant:?}");
        let parsed: ToolMode = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, variant, "deserialize {expected_str}");
    }
}

#[test]
fn tool_mode_toml_round_trip() {
    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    struct Wrapper {
        mode: ToolMode,
    }

    for variant in [
        ToolMode::Auto,
        ToolMode::Native,
        ToolMode::Text,
        ToolMode::Off,
    ] {
        let w = Wrapper { mode: variant };
        let toml_str = toml::to_string(&w).unwrap();
        let parsed: Wrapper = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed.mode, variant, "toml round-trip {variant:?}");
    }
}

#[test]
fn tool_mode_default_is_auto() {
    assert_eq!(ToolMode::default(), ToolMode::Auto);
}

#[test]
fn provider_entry_tool_mode_defaults_to_auto() {
    let entry = ProviderEntry::default();
    assert_eq!(entry.tool_mode, ToolMode::Auto);
}

#[test]
fn provider_entry_tool_mode_skipped_when_default() {
    let entry = ProviderEntry::default();
    let toml_str = toml::to_string(&entry).unwrap();
    assert!(
        !toml_str.contains("tool_mode"),
        "tool_mode should be skipped when default: {toml_str}"
    );
}

#[test]
fn provider_entry_tool_mode_persisted_when_non_default() {
    let entry = ProviderEntry {
        tool_mode: ToolMode::Text,
        ..ProviderEntry::default()
    };
    let toml_str = toml::to_string(&entry).unwrap();
    assert!(
        toml_str.contains("tool_mode"),
        "tool_mode should be present when non-default: {toml_str}"
    );
    let parsed: ProviderEntry = toml::from_str(&toml_str).unwrap();
    assert_eq!(parsed.tool_mode, ToolMode::Text);
}

#[test]
fn provider_entry_url_alias_maps_to_base_url() {
    let entry: ProviderEntry = toml::from_str(
        r#"
enabled = true
url = "http://192.168.0.9:11434"
"#,
    )
    .unwrap();

    assert_eq!(entry.base_url.as_deref(), Some("http://192.168.0.9:11434"));
}

#[test]
fn memory_embedding_legacy_aliases_map_to_current_fields() {
    let config: MoltisConfig = toml::from_str(
        r#"
[memory]
embedding_provider = "custom"
embedding_base_url = "http://moltis-embeddings:7997/v1"
embedding_model = "intfloat/multilingual-e5-small"
embedding_api_key = "secret-key"
"#,
    )
    .unwrap();

    assert_eq!(config.memory.provider, Some(MemoryProvider::Custom));
    assert_eq!(
        config.memory.base_url.as_deref(),
        Some("http://moltis-embeddings:7997/v1")
    );
    assert_eq!(
        config.memory.model.as_deref(),
        Some("intfloat/multilingual-e5-small")
    );
    assert_eq!(
        config
            .memory
            .api_key
            .as_ref()
            .map(ExposeSecret::expose_secret)
            .map(String::as_str),
        Some("secret-key")
    );
}

#[test]
fn full_config_with_tool_mode() {
    let toml_str = r#"
[providers.ollama]
enabled = true
tool_mode = "text"

[providers.anthropic]
enabled = true
tool_mode = "native"
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();
    assert_eq!(
        config.providers.get("ollama").unwrap().tool_mode,
        ToolMode::Text
    );
    assert_eq!(
        config.providers.get("anthropic").unwrap().tool_mode,
        ToolMode::Native
    );
}

#[test]
fn wire_api_serde_roundtrip() {
    assert_eq!(
        serde_json::to_string(&WireApi::ChatCompletions).unwrap(),
        "\"chat-completions\""
    );
    assert_eq!(
        serde_json::to_string(&WireApi::Responses).unwrap(),
        "\"responses\""
    );
    assert_eq!(
        serde_json::from_str::<WireApi>("\"chat-completions\"").unwrap(),
        WireApi::ChatCompletions
    );
    assert_eq!(
        serde_json::from_str::<WireApi>("\"responses\"").unwrap(),
        WireApi::Responses
    );
}

#[test]
fn wire_api_default_is_chat_completions() {
    assert_eq!(WireApi::default(), WireApi::ChatCompletions);
}

#[test]
fn provider_entry_wire_api_from_toml() {
    let toml_str = r#"
[providers.custom-mn]
enabled = true
base_url = "https://gmn.example.com/v1"
wire_api = "responses"
models = ["gpt-5.3-codex"]
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();
    let entry = config.providers.get("custom-mn").unwrap();
    assert_eq!(entry.wire_api, WireApi::Responses);
}

#[test]
fn provider_entry_wire_api_defaults_to_chat_completions() {
    let toml_str = r#"
[providers.openai]
enabled = true
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();
    let entry = config.providers.get("openai").unwrap();
    assert_eq!(entry.wire_api, WireApi::ChatCompletions);
}

#[test]
fn external_agent_models_from_toml() {
    let toml_str = r#"
[external_agents]
enabled = true

[external_agents.agents.claude-code]
binary = "claude"
models = ["claude-opus-4-8", "claude-sonnet-4-6"]
efforts = ["high", "xhigh"]
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();
    let entry = config.external_agents.agents.get("claude-code").unwrap();
    assert_eq!(entry.models, vec!["claude-opus-4-8", "claude-sonnet-4-6"]);
    assert_eq!(entry.efforts, vec!["high", "xhigh"]);
}

#[test]
fn provider_entry_wire_api_skip_serializing_default() {
    let entry = ProviderEntry::default();
    let serialized = toml::to_string(&entry).unwrap();
    assert!(
        !serialized.contains("wire_api"),
        "default wire_api should be skipped in serialization"
    );
}

#[test]
fn provider_entry_wire_api_serializes_responses() {
    let entry = ProviderEntry {
        wire_api: WireApi::Responses,
        ..Default::default()
    };
    let serialized = toml::to_string(&entry).unwrap();
    assert!(
        serialized.contains("wire_api = \"responses\""),
        "non-default wire_api should be serialized"
    );
}

#[test]
fn terminal_enabled_defaults_to_true() {
    let cfg: MoltisConfig = toml::from_str("").unwrap();
    assert!(cfg.server.terminal_enabled);
    // Note: is_terminal_enabled() is NOT tested here because it reads
    // the MOLTIS_TERMINAL_DISABLED env var, which may be set in CI.
}

#[test]
fn terminal_enabled_parsed_from_config() {
    let cfg: MoltisConfig = toml::from_str("[server]\nterminal_enabled = false\n").unwrap();
    assert!(!cfg.server.terminal_enabled);
}

#[test]
fn terminal_disabled_via_config_reflects_in_helper() {
    let cfg: MoltisConfig = toml::from_str("[server]\nterminal_enabled = false\n").unwrap();
    // When the env var is not set, the helper returns the config value.
    // (We cannot test the env-var override here because workspace lints
    // deny unsafe code, and `std::env::set_var` is unsafe.)
    assert!(!cfg.server.is_terminal_enabled());
}

#[test]
fn rpc_timeout_ms_defaults_to_5000() {
    let cfg: MoltisConfig = toml::from_str("").unwrap();
    assert_eq!(cfg.server.rpc_timeout_ms, 5000);
}

#[test]
fn rpc_timeout_ms_parsed_from_config() {
    let cfg: MoltisConfig = toml::from_str("[server]\nrpc_timeout_ms = 8000\n").unwrap();
    assert_eq!(cfg.server.rpc_timeout_ms, 8000);
}

#[test]
fn voice_openai_and_whisper_base_url_parse_from_toml() {
    let toml_str = r#"
[voice.tts.openai]
base_url = "http://127.0.0.1:8003/v1"

[voice.stt.whisper]
base_url = "http://127.0.0.1:8001/v1"
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();

    assert_eq!(
        config.voice.tts.openai.base_url.as_deref(),
        Some("http://127.0.0.1:8003/v1")
    );
    assert_eq!(
        config.voice.stt.whisper.base_url.as_deref(),
        Some("http://127.0.0.1:8001/v1")
    );
}

#[test]
fn external_url_defaults_to_none() {
    let cfg: MoltisConfig = toml::from_str("").unwrap();
    assert!(cfg.server.external_url.is_none());
}

#[test]
fn external_url_parses_from_toml() {
    let cfg: MoltisConfig =
        toml::from_str("[server]\nexternal_url = \"https://moltis.example.com\"\n").unwrap();
    assert_eq!(
        cfg.server.external_url.as_deref(),
        Some("https://moltis.example.com")
    );
}

#[test]
fn effective_external_url_returns_config_value() {
    let cfg: MoltisConfig =
        toml::from_str("[server]\nexternal_url = \"https://from-config.example.com\"\n").unwrap();
    // When MOLTIS_EXTERNAL_URL is not set, the config value is returned.
    // (We cannot test the env-var override here because set_var is unsafe.)
    let effective = cfg.server.effective_external_url();
    assert!(effective.is_some());
    assert_eq!(effective.unwrap(), "https://from-config.example.com");
}

#[test]
fn effective_external_url_strips_trailing_slash() {
    let cfg: MoltisConfig =
        toml::from_str("[server]\nexternal_url = \"https://example.com/\"\n").unwrap();
    assert_eq!(
        cfg.server.effective_external_url().as_deref(),
        Some("https://example.com")
    );
}

#[test]
fn effective_external_url_returns_none_when_unset() {
    let cfg: MoltisConfig = toml::from_str("").unwrap();
    assert!(cfg.server.effective_external_url().is_none());
}

// ── resolve_external_url (pure helper, testable without env mutation) ──

#[test]
fn resolve_external_url_env_takes_precedence_over_config() {
    let result = ServerConfig::resolve_external_url(
        Some("https://from-env.example.com"),
        Some("https://from-config.example.com"),
    );
    assert_eq!(result.as_deref(), Some("https://from-env.example.com"));
}

#[test]
fn resolve_external_url_empty_env_falls_back_to_config() {
    // effective_external_url filters empty env values before calling
    // resolve_external_url, so an empty env var becomes None here.
    let result = ServerConfig::resolve_external_url(None, Some("https://from-config.example.com"));
    assert_eq!(result.as_deref(), Some("https://from-config.example.com"));
}

#[test]
fn resolve_external_url_strips_trailing_slash_from_env() {
    let result = ServerConfig::resolve_external_url(Some("https://env.example.com/"), None);
    assert_eq!(result.as_deref(), Some("https://env.example.com"));
}

#[test]
fn resolve_external_url_strips_trailing_slash_from_config() {
    let result = ServerConfig::resolve_external_url(None, Some("https://config.example.com/"));
    assert_eq!(result.as_deref(), Some("https://config.example.com"));
}

#[test]
fn resolve_external_url_returns_none_when_both_unset() {
    let result = ServerConfig::resolve_external_url(None, None);
    assert!(result.is_none());
}

#[test]
fn mcp_policy_empty_toml_is_all() {
    let toml_str = r#"
[agents.presets.test]
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();
    let preset = config.agents.presets.get("test").unwrap();
    assert!(preset.mcp.is_all());
}

#[test]
fn mcp_policy_empty_allow_is_not_all() {
    // allow_servers = [] should parse as Allow(vec![]), NOT as All.
    let toml_str = r#"
[agents.presets.test.mcp]
allow_servers = []
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();
    let preset = config.agents.presets.get("test").unwrap();
    assert!(!preset.mcp.is_all());
    assert_eq!(preset.mcp, PresetMcpPolicy::Allow(vec![]));
}

#[test]
fn mcp_policy_both_fields_is_error() {
    let toml_str = r#"
[agents.presets.test.mcp]
allow_servers = ["github"]
deny_servers = ["home-assistant"]
"#;
    let result: Result<MoltisConfig, _> = toml::from_str(toml_str);
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("mutually exclusive"),
        "expected mutual exclusivity error, got: {err}"
    );
}

#[test]
fn mcp_policy_roundtrip_allow() {
    let policy = PresetMcpPolicy::Allow(vec!["github".into(), "memory".into()]);
    let toml_str = toml::to_string_pretty(&policy).unwrap();
    let parsed: PresetMcpPolicy = toml::from_str(&toml_str).unwrap();
    assert_eq!(parsed, policy);
}

#[test]
fn mcp_policy_roundtrip_deny() {
    let policy = PresetMcpPolicy::Deny(vec!["home-assistant".into()]);
    let toml_str = toml::to_string_pretty(&policy).unwrap();
    let parsed: PresetMcpPolicy = toml::from_str(&toml_str).unwrap();
    assert_eq!(parsed, policy);
}

#[test]
fn mcp_policy_roundtrip_all() {
    let policy = PresetMcpPolicy::All;
    let toml_str = toml::to_string_pretty(&policy).unwrap();
    let parsed: PresetMcpPolicy = toml::from_str(&toml_str).unwrap();
    assert!(parsed.is_all());
}

#[test]
fn preset_sandbox_mode_parses_typed_values() {
    let toml_str = r#"
[agents.presets.test.sandbox]
mode = "non-main"
"#;
    let config: MoltisConfig = toml::from_str(toml_str).unwrap();
    let preset = config.agents.presets.get("test").unwrap();
    assert_eq!(preset.sandbox.mode, Some(PresetSandboxMode::NonMain));
}

#[test]
fn preset_sandbox_mode_rejects_unknown_values() {
    let toml_str = r#"
[agents.presets.test.sandbox]
mode = "sometimes"
"#;
    let result: Result<MoltisConfig, _> = toml::from_str(toml_str);
    assert!(result.is_err());
}
#[test]
fn external_agents_default_to_enabled_for_detection() {
    let config = MoltisConfig::default();

    assert!(config.external_agents.enabled);
    assert!(config.external_agents.agents.is_empty());
}

#[test]
fn tls_loopback_http_missing_from_legacy_config_keeps_https() {
    let config: MoltisConfig = toml::from_str("[tls]\nenabled = true\n").unwrap();
    assert!(!config.tls.loopback_http);
    assert!(config.tls_active());
}

#[test]
fn tls_loopback_http_serves_plain_http_only_on_loopback() {
    let mut tls = TlsConfig {
        loopback_http: true,
        ..TlsConfig::default()
    };
    assert!(!tls.active_for_bind("127.0.0.1"));
    assert!(!tls.active_for_bind("::1"));
    assert!(!tls.active_for_bind("localhost"));
    assert!(tls.active_for_bind("0.0.0.0"));
    assert!(tls.active_for_bind("192.168.1.10"));

    tls.enabled = false;
    assert!(!tls.active_for_bind("0.0.0.0"));
}

#[test]
fn new_install_template_opts_into_loopback_http() {
    let config: MoltisConfig =
        toml::from_str(&crate::template::default_config_template(18789)).unwrap();
    assert!(config.tls.loopback_http);
    assert!(config.tls.enabled);
    assert!(!config.tls_active(), "default bind is loopback");
}

#[test]
fn open_browser_parses_kebab_case_and_defaults_to_first_run() {
    assert_eq!(ServerConfig::default().open_browser, OpenBrowser::FirstRun);
    for (raw, expected) in [
        ("first-run", OpenBrowser::FirstRun),
        ("always", OpenBrowser::Always),
        ("never", OpenBrowser::Never),
    ] {
        let config: MoltisConfig =
            toml::from_str(&format!("[server]\nopen_browser = \"{raw}\"\n")).unwrap();
        assert_eq!(config.server.open_browser, expected);
    }
    assert!(toml::from_str::<MoltisConfig>("[server]\nopen_browser = \"sometimes\"\n").is_err());
}

#[test]
fn trusted_proxies_parses_from_toml_and_env() {
    use std::net::IpAddr;

    // Unset config & env uses DefaultLoopback.
    assert_eq!(
        ServerConfig::resolve_trusted_proxies(None, &[]),
        TrustedProxyPolicy::DefaultLoopback
    );

    let config: MoltisConfig = toml::from_str(
        "[server]\ntrusted_proxies = [\"127.0.0.1\", \"10.0.0.0/8\", \"invalid\", \"::1\"]\n",
    )
    .unwrap();
    let TrustedProxyPolicy::Explicit(from_cfg) =
        ServerConfig::resolve_trusted_proxies(None, &config.server.trusted_proxies)
    else {
        panic!("expected explicit trusted proxy policy");
    };
    assert_eq!(from_cfg.len(), 3);
    assert!(from_cfg[0].contains(&"127.0.0.1".parse::<IpAddr>().unwrap()));
    assert!(from_cfg[1].contains(&"10.1.2.3".parse::<IpAddr>().unwrap()));
    assert!(from_cfg[2].contains(&"::1".parse::<IpAddr>().unwrap()));

    let TrustedProxyPolicy::Explicit(from_env) = ServerConfig::resolve_trusted_proxies(
        Some("172.16.0.0/12, 127.0.0.1"),
        &config.server.trusted_proxies,
    ) else {
        panic!("expected explicit trusted proxy policy from env");
    };
    assert_eq!(from_env.len(), 2);
    assert!(from_env[0].contains(&"172.17.0.1".parse::<IpAddr>().unwrap()));
    assert!(from_env[1].contains(&"127.0.0.1".parse::<IpAddr>().unwrap()));

    // All-invalid explicit configuration must fail closed to Explicit([]) rather
    // than falling back to DefaultLoopback.
    assert_eq!(
        ServerConfig::resolve_trusted_proxies(Some("not-an-ip, bad/cidr"), &[]),
        TrustedProxyPolicy::Explicit(Vec::new())
    );
    assert_eq!(
        ServerConfig::resolve_trusted_proxies(None, &["typo".to_string()]),
        TrustedProxyPolicy::Explicit(Vec::new())
    );
}
