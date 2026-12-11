use {
    super::*,
    crate::schema::{KNOWN_PROVIDER_NAMES, MoltisConfig},
    secrecy::ExposeSecret,
    std::path::Path,
};

const PROVIDERS_META_KEYS: &[&str] = &["offered", "show_legacy_models"];

pub(super) fn check_deprecated_fields(
    toml_value: &toml::Value,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<&'static str> {
    let Some(memory) = toml_value.get("memory").and_then(|value| value.as_table()) else {
        return Vec::new();
    };

    let mut conflicting_replacements = Vec::new();
    if check_deprecated_memory_field(memory, "embedding_provider", "provider", diagnostics) {
        conflicting_replacements.push("provider");
    }
    if check_deprecated_memory_field(memory, "embedding_base_url", "base_url", diagnostics) {
        conflicting_replacements.push("base_url");
    }
    if check_deprecated_memory_field(memory, "embedding_model", "model", diagnostics) {
        conflicting_replacements.push("model");
    }
    if check_deprecated_memory_field(memory, "embedding_api_key", "api_key", diagnostics) {
        conflicting_replacements.push("api_key");
    }
    check_deprecated_ignored_memory_field(
        memory,
        "embedding_dimensions",
        "deprecated field; ignored because embedding dimensions are determined by the provider response",
        diagnostics,
    );
    conflicting_replacements
}

pub(super) fn should_suppress_deprecated_conflict_type_error(
    message: &str,
    conflicting_replacements: &[&str],
) -> bool {
    conflicting_replacements
        .iter()
        .any(|replacement| message.contains(&format!("duplicate field `{replacement}`")))
}

fn check_deprecated_memory_field(
    memory: &toml::map::Map<String, toml::Value>,
    legacy: &str,
    replacement: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> bool {
    if !memory.contains_key(legacy) {
        return false;
    }

    if memory.contains_key(replacement) {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "deprecated-field",
            path: format!("memory.{legacy}"),
            message: format!(
                "deprecated field conflicts with \"memory.{replacement}\"; remove \"memory.{legacy}\""
            ),
        });
        return true;
    }

    diagnostics.push(Diagnostic {
        severity: Severity::Warning,
        category: "deprecated-field",
        path: format!("memory.{legacy}"),
        message: format!("deprecated field; use \"memory.{replacement}\" instead"),
    });
    false
}

fn check_deprecated_ignored_memory_field(
    memory: &toml::map::Map<String, toml::Value>,
    legacy: &str,
    message: &str,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if memory.contains_key(legacy) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "deprecated-field",
            path: format!("memory.{legacy}"),
            message: message.into(),
        });
    }
}

/// Check provider names under `[providers]` and warn about unknown ones.
pub(super) fn check_provider_names(
    providers: &toml::map::Map<String, toml::Value>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for name in providers.keys() {
        if PROVIDERS_META_KEYS.contains(&name.as_str()) {
            continue;
        }
        // Custom providers (user-added OpenAI-compatible endpoints) are valid.
        if name.starts_with("custom-") {
            continue;
        }
        if !KNOWN_PROVIDER_NAMES.contains(&name.as_str()) {
            let suggestion = suggest(name, KNOWN_PROVIDER_NAMES, 3);
            let msg = if let Some(s) = suggestion {
                format!("unknown provider name (did you mean \"{s}\"?)")
            } else {
                "unknown provider name (custom providers are valid, but check for typos)".into()
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-provider",
                path: format!("providers.{name}"),
                message: msg,
            });
        }
    }
}

/// Run semantic checks on a successfully parsed config.
pub(super) fn check_semantic_warnings(config: &MoltisConfig, diagnostics: &mut Vec<Diagnostic>) {
    let is_localhost = crate::is_loopback_bind(&config.server.bind);

    // auth.disabled + non-localhost
    if config.auth.disabled && !is_localhost {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "auth".into(),
            message: format!(
                "authentication is disabled while binding to {}",
                config.server.bind
            ),
        });
    }

    // TLS disabled + non-localhost
    if !config.tls.enabled && !is_localhost {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "tls".into(),
            message: format!("TLS is disabled while binding to {}", config.server.bind),
        });
    }

    // TLS cert without key or vice versa
    let has_cert = config.tls.cert_path.is_some();
    let has_key = config.tls.key_path.is_some();
    if has_cert && !has_key {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "security",
            path: "tls".into(),
            message: "tls.cert_path is set but tls.key_path is missing".into(),
        });
    }
    if has_key && !has_cert {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "security",
            path: "tls".into(),
            message: "tls.key_path is set but tls.cert_path is missing".into(),
        });
    }
    if let Some(public_ip) = config.tls.public_ip.as_deref() {
        match public_ip.parse::<std::net::IpAddr>() {
            Ok(ip) if ip.is_loopback() || ip.is_unspecified() => {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    category: "security",
                    path: "tls.public_ip".into(),
                    message: "tls.public_ip is a loopback or unspecified address and will not be useful as a public IP SAN".into(),
                });
            },
            Ok(_) => {},
            Err(_) => {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    category: "security",
                    path: "tls.public_ip".into(),
                    message: "tls.public_ip must be an IPv4 or IPv6 address".into(),
                });
            },
        }

        if has_cert && has_key {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "security",
                path: "tls.public_ip".into(),
                message: "tls.public_ip has no effect when tls.cert_path and tls.key_path are set"
                    .into(),
            });
        }
    }

    // Sandbox mode off
    if config.tools.exec.sandbox.mode == "off" {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "tools.exec.sandbox.mode".into(),
            message: "sandbox mode is disabled — commands run without isolation".into(),
        });
    }

    if config.tools.exec.sandbox.allow_host_podman {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "tools.exec.sandbox.allow_host_podman".into(),
            message: "allow_host_podman removes the sandbox boundary: commands can use the host Podman API to mount host paths and execute code with the Podman service user's access".into(),
        });
    }

    #[cfg(not(target_os = "linux"))]
    if config.tools.exec.sandbox.allow_host_podman {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "tools.exec.sandbox.allow_host_podman".into(),
            message: "allow_host_podman is supported only on Linux hosts".into(),
        });
    }

    if config.tools.exec.sandbox.allow_nested_podman {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "tools.exec.sandbox.allow_nested_podman".into(),
            message: "allow_nested_podman relaxes Podman sandbox hardening and starts the sandbox with privileged container settings".into(),
        });
    }

    let podman_escape_hatch_enabled = config.tools.exec.sandbox.allow_host_podman
        || config.tools.exec.sandbox.allow_nested_podman;
    if podman_escape_hatch_enabled && config.tools.exec.sandbox.backend != "podman" {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "tools.exec.sandbox.backend".into(),
            message: "Podman escape hatches require backend = \"podman\"".into(),
        });
    }

    if config.tools.exec.sandbox.allow_host_podman && config.tools.exec.sandbox.allow_nested_podman
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "tools.exec.sandbox".into(),
            message: "allow_host_podman and allow_nested_podman are mutually exclusive".into(),
        });
    }

    // tools.fs: must_read_before_write requires track_reads
    if config.tools.fs.must_read_before_write && !config.tools.fs.track_reads {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "tools.fs".into(),
            message: "must_read_before_write=true requires track_reads=true".into(),
        });
    }

    // tools.fs.workspace_root must be absolute when set
    if let Some(ref root) = config.tools.fs.workspace_root
        && !Path::new(root).is_absolute()
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "tools.fs.workspace_root".into(),
            message: format!("workspace_root must be an absolute path (got '{root}')"),
        });
    }

    // tools.fs.allow_paths / deny_paths entries should be absolute
    for (idx, entry) in config.tools.fs.allow_paths.iter().enumerate() {
        if !entry.starts_with('/') && !entry.starts_with("**") {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: format!("tools.fs.allow_paths[{idx}]"),
                message: format!(
                    "allow_paths entries should be absolute path globs starting with '/' (got '{entry}')"
                ),
            });
        }
    }
    for (idx, entry) in config.tools.fs.deny_paths.iter().enumerate() {
        if !entry.starts_with('/') && !entry.starts_with("**") {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: format!("tools.fs.deny_paths[{idx}]"),
                message: format!(
                    "deny_paths entries should be absolute path globs starting with '/' (got '{entry}')"
                ),
            });
        }
    }

    // tools.exec.fs_deny_paths entries should be valid globs starting with '/' or '**'
    for (idx, entry) in config.tools.exec.fs_deny_paths.iter().enumerate() {
        if let Err(err) = globset::Glob::new(entry) {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: format!("tools.exec.fs_deny_paths[{idx}]"),
                message: format!("invalid glob pattern '{entry}': {err}"),
            });
        } else if !entry.starts_with('/') && !entry.starts_with("**") {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: format!("tools.exec.fs_deny_paths[{idx}]"),
                message: format!(
                    "fs_deny_paths entries should be absolute path globs starting with '/' or '**' (got '{entry}')"
                ),
            });
        }
    }

    // tools.exec.sandbox.fs_allow_paths entries must be absolute paths (Linux Landlock)
    for (idx, entry) in config.tools.exec.sandbox.fs_allow_paths.iter().enumerate() {
        if !entry.starts_with('/') {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: format!("tools.exec.sandbox.fs_allow_paths[{idx}]"),
                message: format!(
                    "fs_allow_paths entries should be absolute paths starting with '/' (got '{entry}')"
                ),
            });
        }
    }
    if !config.tools.exec.sandbox.fs_allow_paths.is_empty() {
        if config.tools.exec.sandbox.backend == "cgroup" {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: "tools.exec.sandbox.fs_allow_paths".into(),
                message: "fs_allow_paths cannot be enforced on backend = \"cgroup\" \
                          (systemd-run spawns commands outside the caller's Landlock domain) \
                          and will fail closed; use backend = \"restricted-host\" for Linux \
                          Landlock VFS isolation or a container sandbox backend"
                    .into(),
            });
        } else if !matches!(
            config.tools.exec.sandbox.backend.as_str(),
            "auto" | "restricted-host"
        ) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: "tools.exec.sandbox.fs_allow_paths".into(),
                message: format!(
                    "fs_allow_paths only applies to the 'restricted-host' backend (current backend is '{}')",
                    config.tools.exec.sandbox.backend
                ),
            });
        }
    }

    // webhooks.allow_unauthenticated security warning
    if config.webhooks.allow_unauthenticated {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "webhooks.allow_unauthenticated".into(),
            message: "webhooks.allow_unauthenticated is enabled — webhooks configured with auth_mode = \"none\" will accept unsigned requests. Restrict these endpoints with allowed_cidrs or switch to signed authentication.".into(),
        });
    }

    // server.external_url: must use http:// or https:// scheme.
    if let Some(ref url) = config.server.external_url {
        if !url.starts_with("http://") && !url.starts_with("https://") {
            let scheme = url.split("://").next().unwrap_or("<unknown>");
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: "server.external_url".into(),
                message: format!(
                    "server.external_url must use http:// or https:// scheme (got \"{scheme}://\")"
                ),
            });
        }
        if url.ends_with('/') {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: "server.external_url".into(),
                message: "server.external_url has a trailing slash; WebAuthn origins must not end with '/' (it will be stripped at runtime)".into(),
            });
        }
    }

    // server.trusted_proxies: every entry must be a valid IP address or CIDR.
    for entry in &config.server.trusted_proxies {
        if crate::schema::ServerConfig::parse_trusted_proxy_entry(entry).is_none() {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: "server.trusted_proxies".into(),
                message: format!(
                    "invalid trusted_proxies entry \"{entry}\": expected an IP address or CIDR (e.g. \"127.0.0.1\" or \"10.0.0.0/8\")"
                ),
            });
        }
    }

    // upstream_proxy: must be a valid URL with a supported scheme.
    if let Some(ref proxy) = config.upstream_proxy {
        let url = proxy.expose_secret();
        let valid = url.starts_with("http://")
            || url.starts_with("https://")
            || url.starts_with("socks5://")
            || url.starts_with("socks5h://");
        if !valid {
            // Extract only the scheme portion (before "://") to avoid leaking
            // credentials that may be embedded in the URL.
            let scheme = url.split("://").next().unwrap_or("<unknown>");
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: "upstream_proxy".into(),
                message: format!(
                    "upstream_proxy must use http://, https://, socks5://, or socks5h:// scheme (got \"{scheme}://\")"
                ),
            });
        }
    }

    // Loop limit must be positive to avoid immediate run failures.
    if config.tools.agent_max_iterations == 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "tools.agent_max_iterations".into(),
            message: "tools.agent_max_iterations must be at least 1".into(),
        });
    }
    if let Some(limit) = config.tools.agent_max_cost_usd
        && !(limit.is_finite() && limit > 0.0)
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "tools.agent_max_cost_usd".into(),
            message: "tools.agent_max_cost_usd must be a positive number of USD".into(),
        });
    }
    for (name, preset) in &config.agents.presets {
        if preset.max_iterations == Some(0) {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: format!("agents.presets.{name}.max_iterations"),
                message: "agents.presets.<name>.max_iterations must be at least 1".into(),
            });
        }
        for (idx, model_id) in preset.fallback_models.iter().enumerate() {
            if model_id.trim().is_empty() {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    category: "invalid-value",
                    path: format!("agents.presets.{name}.fallback_models[{idx}]"),
                    message: "fallback_models entries must be non-empty model IDs".into(),
                });
            }
        }
        validate_tool_controls(
            &format!("agents.presets.{name}.tool_controls"),
            &preset.tool_controls,
            diagnostics,
        );
    }
    validate_tool_controls(
        "heartbeat.tool_controls",
        &config.heartbeat.tool_controls,
        diagnostics,
    );
    if let Err((subpath, message)) = config.heartbeat.active_hours.validate() {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: format!("heartbeat.active_hours{subpath}"),
            message,
        });
    }

    // A zero workspace file limit would silently drop all AGENTS.md / TOOLS.md content.
    if config.chat.workspace_file_max_chars == 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "chat.workspace_file_max_chars".into(),
            message: "chat.workspace_file_max_chars is 0 — AGENTS.md and TOOLS.md will be empty in the prompt".into(),
        });
    }

    // Compaction config sanity.
    let compaction = &config.chat.compaction;
    if !(0.1..=0.95).contains(&compaction.threshold_percent) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "chat.compaction.threshold_percent".into(),
            message: format!(
                "chat.compaction.threshold_percent = {} is outside the supported 0.1–0.95 range; the default (0.95) will be used",
                compaction.threshold_percent
            ),
        });
    }
    if !(0.05..=0.80).contains(&compaction.tail_budget_ratio) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "chat.compaction.tail_budget_ratio".into(),
            message: format!(
                "chat.compaction.tail_budget_ratio = {} is outside the supported 0.05–0.80 range; the default (0.20) will be used",
                compaction.tail_budget_ratio
            ),
        });
    }
    if compaction.protect_head > 32 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "chat.compaction.protect_head".into(),
            message: "chat.compaction.protect_head > 32 will leave little room for the compacted middle region on typical sessions".into(),
        });
    }
    // All four CompactionMode variants are now implemented. Any future
    // "not-implemented" markers would go here; leave the match explicit so
    // adding a new variant forces a decision at compile time.
    match compaction.mode {
        crate::schema::CompactionMode::Deterministic
        | crate::schema::CompactionMode::RecencyPreserving
        | crate::schema::CompactionMode::Structured
        | crate::schema::CompactionMode::LlmReplace => {},
    }

    if config.mcp.request_timeout_secs == 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "mcp.request_timeout_secs".into(),
            message: "mcp.request_timeout_secs must be at least 1".into(),
        });
    }

    validate_instrumentation(&config.instrumentation, diagnostics);

    for (name, server) in &config.mcp.servers {
        if server.request_timeout_secs == Some(0) {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: format!("mcp.servers.{name}.request_timeout_secs"),
                message: "mcp server request_timeout_secs must be at least 1".into(),
            });
        }

        if !server.transport.is_empty()
            && !matches!(
                server.transport.as_str(),
                "stdio" | "sse" | "streamable-http" | "streamable_http" | "http"
            )
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: format!("mcp.servers.{name}.transport"),
                message: format!(
                    "unknown transport type \"{}\"; expected \"stdio\", \"sse\", or \"streamable-http\"",
                    server.transport
                ),
            });
        }
    }

    // Firecrawl as search provider requires an API key.  We cannot check
    // the FIRECRAWL_API_KEY env var here (static validation), so only emit
    // an Info-level hint when neither config path supplies a key.
    if config.tools.web.search.provider == crate::schema::SearchProvider::Firecrawl
        && config.tools.web.firecrawl.api_key.is_none()
        && config.tools.web.search.api_key.is_none()
        && !config.tools.web.search.duckduckgo_fallback
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            category: "unknown-provider",
            path: "tools.web.search.provider".into(),
            message: "search provider is 'firecrawl' but no API key found in config \
                      (may be supplied at runtime via FIRECRAWL_API_KEY env var)"
                .into(),
        });
    }

    // agents.default_preset should reference an existing preset key.
    if let Some(default_preset) = config.agents.default_preset.as_deref()
        && !config.agents.presets.contains_key(default_preset)
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "agents.default_preset".into(),
            message: format!(
                "default preset \"{default_preset}\" is not defined in agents.presets"
            ),
        });
    }

    // Silent-misconfiguration trap: `[agents.presets.*]` tool policies apply
    // ONLY to sub-agents spawned via `spawn_agent`. They do NOT filter tools
    // for the main agent session — that is controlled exclusively by
    // `[tools.policy]`. Users hardening their deployment often put a deny
    // list under a preset and expect it to apply to the main session; it
    // silently doesn't. Warn when at least one preset declares
    // `tools.allow`/`tools.deny` while `[tools.policy]` is entirely empty.
    {
        let main_policy_empty = config.tools.policy.allow.is_empty()
            && config.tools.policy.deny.is_empty()
            && config.tools.policy.profile.is_none();
        if main_policy_empty {
            let mut offending: Vec<&str> = config
                .agents
                .presets
                .iter()
                .filter(|(_, preset)| {
                    !preset.tools.allow.is_empty() || !preset.tools.deny.is_empty()
                })
                .map(|(name, _)| name.as_str())
                .collect();
            if !offending.is_empty() {
                offending.sort_unstable();
                let quoted: Vec<String> =
                    offending.iter().map(|name| format!("\"{name}\"")).collect();
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    category: "security",
                    path: "agents.presets".into(),
                    message: format!(
                        "preset(s) [{}] declare tools.allow/tools.deny, but \
                         [tools.policy] is empty. Preset tool policies apply \
                         ONLY to sub-agents spawned via the spawn_agent tool; \
                         they do NOT filter tools for the main agent session. \
                         To allow/deny tools for the main session, set \
                         tools.policy.allow, tools.policy.deny, or \
                         tools.policy.profile.",
                        quoted.join(", ")
                    ),
                });
            }
        }
    }

    // agents.presets.*.reasoning_effort is now a typed enum (ReasoningEffort)
    // and validated at deserialization time (step 4). No semantic check needed.

    // SSRF allowlist CIDR validation
    for (idx, entry) in config.tools.web.fetch.ssrf_allowlist.iter().enumerate() {
        if entry.parse::<ipnet::IpNet>().is_err() {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "security",
                path: format!("tools.web.fetch.ssrf_allowlist[{idx}]"),
                message: format!(
                    "\"{entry}\" is not a valid CIDR range (expected e.g. \"172.22.0.0/16\")"
                ),
            });
        }
    }
    if !config.tools.web.fetch.ssrf_allowlist.is_empty() {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "tools.web.fetch.ssrf_allowlist".into(),
            message: "ssrf_allowlist is set — SSRF protection is relaxed for the listed ranges. Ensure these are trusted networks.".into(),
        });
    }

    // Unknown tool_mode values on provider entries
    // Note: serde rejects truly invalid values at deserialization, but if a
    // provider entry somehow comes through with a non-standard string we still
    // want to warn at the TOML level.  The enum is auto/native/text/off.

    // Unknown channel types in channels.offered — accept built-in types plus
    // any dynamically configured types from `[channels.<type>]` sections.
    let mut valid_channel_types: Vec<&str> = crate::schema::KNOWN_CHANNEL_TYPES.to_vec();
    for ct in config.channels.extra.keys() {
        valid_channel_types.push(ct.as_str());
    }
    for (idx, entry) in config.channels.offered.iter().enumerate() {
        if !valid_channel_types.contains(&entry.as_str()) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-field",
                path: format!("channels.offered[{idx}]"),
                message: format!(
                    "unknown channel type \"{entry}\"; expected one of: {}",
                    valid_channel_types.join(", ")
                ),
            });
        }
    }

    let valid_agent_kinds = moltis_protocol::ExternalAgentKind::ALL
        .iter()
        .map(moltis_protocol::ExternalAgentKind::as_str)
        .collect::<Vec<_>>();
    for agent_kind in config.external_agents.agents.keys() {
        if !valid_agent_kinds.contains(&agent_kind.as_str()) {
            let suggestion = suggest(agent_kind, &valid_agent_kinds, 3)
                .map(|candidate| format!(" Did you mean \"{candidate}\"?"))
                .unwrap_or_default();
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-field",
                path: format!("external_agents.agents.{agent_kind}"),
                message: format!(
                    "unknown external agent kind \"{agent_kind}\"; expected one of: {}.{}",
                    valid_agent_kinds.join(", "),
                    suggestion
                ),
            });
        }
    }

    // Unknown tailscale mode
    let valid_ts_modes = ["off", "serve", "funnel"];
    if !valid_ts_modes.contains(&config.tailscale.mode.as_str()) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "tailscale.mode".into(),
            message: format!(
                "unknown tailscale mode \"{}\"; expected one of: {}",
                config.tailscale.mode,
                valid_ts_modes.join(", ")
            ),
        });
    }

    let valid_netbird_modes = ["off", "serve"];
    if !valid_netbird_modes.contains(&config.netbird.mode.as_str()) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "netbird.mode".into(),
            message: format!(
                "unknown netbird mode \"{}\"; expected one of: {}",
                config.netbird.mode,
                valid_netbird_modes.join(", ")
            ),
        });
    }

    if config.netbird.mode == "serve" && config.auth.disabled {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "netbird.mode".into(),
            message: "NetBird serve mode is enabled while auth.disabled is true; NetBird mesh peers will be blocked with setup required until authentication is configured".into(),
        });
    }

    if config.ngrok.enabled && config.auth.disabled {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "ngrok.enabled".into(),
            message: "ngrok is enabled while auth.disabled is true; remote visitors will be blocked with setup required until authentication is configured".into(),
        });
    }

    if config.cloudflare_tunnel.enabled && config.auth.disabled {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "security",
            path: "cloudflare_tunnel.enabled".into(),
            message: "Cloudflare Tunnel is enabled while auth.disabled is true; remote visitors will be blocked with setup required until authentication is configured".into(),
        });
    }

    // Unknown sandbox backend
    let valid_sandbox_backends = [
        "auto",
        "docker",
        "podman",
        "apple-container",
        "restricted-host",
        "wasm",
    ];
    if !valid_sandbox_backends.contains(&config.tools.exec.sandbox.backend.as_str()) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "tools.exec.sandbox.backend".into(),
            message: format!(
                "unknown sandbox backend \"{}\"; expected one of: {}",
                config.tools.exec.sandbox.backend,
                valid_sandbox_backends.join(", ")
            ),
        });
    }

    // Unknown sandbox network policy
    if !config.tools.exec.sandbox.network.is_empty() {
        let valid_network_policies = ["blocked", "trusted", "bypass"];
        if !valid_network_policies.contains(&config.tools.exec.sandbox.network.as_str()) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-field",
                path: "tools.exec.sandbox.network".into(),
                message: format!(
                    "unknown sandbox network policy \"{}\"; expected one of: {}",
                    config.tools.exec.sandbox.network,
                    valid_network_policies.join(", ")
                ),
            });
        }
    }

    // Sandbox GPU passthrough validation
    if let Some(ref gpus) = config.tools.exec.sandbox.gpus {
        let valid = gpus == "all"
            || gpus.starts_with("device=")
            || gpus.chars().all(|c| c.is_ascii_digit() || c == ',');
        if !valid {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-field",
                path: "tools.exec.sandbox.gpus".into(),
                message: format!(
                    "unrecognized gpus value \"{gpus}\"; expected \"all\", \"device=0\", \"device=0,1\", or a device index",
                ),
            });
        }
    }

    // Unknown CalDAV provider
    let valid_caldav_providers = ["fastmail", "icloud", "generic"];
    for (name, account) in &config.caldav.accounts {
        if let Some(ref provider) = account.provider
            && !valid_caldav_providers.contains(&provider.as_str())
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-field",
                path: format!("caldav.accounts.{name}.provider"),
                message: format!(
                    "unknown CalDAV provider \"{provider}\"; expected one of: {}",
                    valid_caldav_providers.join(", ")
                ),
            });
        }
    }

    // Home Assistant instances without URL or token
    for (name, instance) in &config.home_assistant.instances {
        if instance.url.is_none() {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "missing-field",
                path: format!("home_assistant.instances.{name}.url"),
                message: format!("HA instance '{name}' has no url configured"),
            });
        }
        if instance.token.is_none() {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                category: "missing-field",
                path: format!("home_assistant.instances.{name}.token"),
                message: format!("HA instance '{name}' has no token configured"),
            });
        }
        if let Some(ref url) = instance.url
            && !url.starts_with("http://")
            && !url.starts_with("https://")
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: format!("home_assistant.instances.{name}.url"),
                message: "HA url should start with http:// or https://".into(),
            });
        }
    }

    // Unknown exec host
    let valid_exec_hosts = ["local", "node", "ssh"];
    if !valid_exec_hosts.contains(&config.tools.exec.host.as_str()) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "tools.exec.host".into(),
            message: format!(
                "unknown exec host \"{}\"; expected one of: {}",
                config.tools.exec.host,
                valid_exec_hosts.join(", ")
            ),
        });
    }

    // Warn if host=node but no node specified
    if config.tools.exec.host == "node" && config.tools.exec.node.is_none() {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "tools.exec.node".into(),
            message: "tools.exec.host is \"node\" but no default node is specified; commands will fail unless a node connects".into(),
        });
    }

    if config.tools.exec.host == "ssh" && config.tools.exec.ssh_target.is_none() {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "tools.exec.ssh_target".into(),
            message:
                "tools.exec.host is \"ssh\" but no SSH target is specified; commands will fail"
                    .into(),
        });
    }

    // Unknown exec security level
    let valid_security_levels = ["allowlist", "permissive", "strict"];
    if !valid_security_levels.contains(&config.tools.exec.security_level.as_str()) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "unknown-field",
            path: "tools.exec.security_level".into(),
            message: format!(
                "unknown security level \"{}\"; expected one of: {}",
                config.tools.exec.security_level,
                valid_security_levels.join(", ")
            ),
        });
    }

    if config.tools.exec.strict_allowlist {
        let sec = config.tools.exec.security_level.trim().to_ascii_lowercase();
        if matches!(sec.as_str(), "permissive" | "full") {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: "tools.exec.strict_allowlist".into(),
                message: "strict_allowlist has no effect while tools.exec.security_level is \"permissive\"".into(),
            });
        }
        let mode = config.tools.exec.approval_mode.trim().to_ascii_lowercase();
        if matches!(mode.as_str(), "off" | "never") && config.tools.exec.allowlist.is_empty() {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: "tools.exec.strict_allowlist".into(),
                message: "strict_allowlist is enabled with approval_mode = \"off\" and an empty allowlist; all host exec commands will be denied until commands are added to tools.exec.allowlist".into(),
            });
        }
    }

    // Unknown voice TTS providers list values
    let valid_voice_tts_providers = [
        "elevenlabs",
        "openai",
        "openai-tts",
        "google",
        "google-tts",
        "piper",
        "coqui",
    ];
    for (idx, provider) in config.voice.tts.providers.iter().enumerate() {
        if !valid_voice_tts_providers.contains(&provider.as_str()) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-field",
                path: format!("voice.tts.providers[{idx}]"),
                message: format!(
                    "unknown TTS provider \"{provider}\"; expected one of: {}",
                    valid_voice_tts_providers.join(", ")
                ),
            });
        }
    }

    // Unknown voice STT providers list values
    let valid_voice_stt_providers = [
        "whisper",
        "groq",
        "deepgram",
        "google",
        "mistral",
        "elevenlabs",
        "elevenlabs-stt",
        "voxtral-local",
        "whisper-local",
        "whisper-cli",
        "sherpa-onnx",
    ];
    for (idx, provider) in config.voice.stt.providers.iter().enumerate() {
        if !valid_voice_stt_providers.contains(&provider.as_str()) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                category: "unknown-field",
                path: format!("voice.stt.providers[{idx}]"),
                message: format!(
                    "unknown STT provider \"{provider}\"; expected one of: {}",
                    valid_voice_stt_providers.join(", ")
                ),
            });
        }
    }

    // Unknown hook event names
    let valid_hook_events = [
        "BeforeAgentStart",
        "AgentEnd",
        "BeforeLLMCall",
        "AfterLLMCall",
        "BeforeCompaction",
        "AfterCompaction",
        "MessageReceived",
        "MessageSending",
        "MessageSent",
        "BeforeToolCall",
        "AfterToolCall",
        "ToolResultPersist",
        "SessionStart",
        "SessionEnd",
        "GatewayStart",
        "GatewayStop",
        "Command",
    ];
    if let Some(ref hooks_config) = config.hooks {
        for (hook_idx, hook) in hooks_config.hooks.iter().enumerate() {
            for (ev_idx, event) in hook.events.iter().enumerate() {
                if !valid_hook_events.contains(&event.as_str()) {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Warning,
                        category: "unknown-field",
                        path: format!("hooks.hooks[{hook_idx}].events[{ev_idx}]"),
                        message: format!(
                            "unknown hook event \"{event}\"; expected one of: {}",
                            valid_hook_events.join(", ")
                        ),
                    });
                }
            }
        }
    }

    // Browser profile_dir should be an absolute path
    if let Some(ref dir) = config.tools.browser.profile_dir
        && !Path::new(dir).is_absolute()
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "tools.browser.profile_dir".into(),
            message: "profile_dir should be an absolute path".into(),
        });
    }

    // port == 0
    if config.server.port == 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            category: "security",
            path: "server.port".into(),
            message: "port is 0; a random port will be assigned at startup".into(),
        });
    }

    // Validate global model overrides.
    // Negative values are rejected by u32 deserialization (type error),
    // so we only need to guard zero and unusually large values here.
    for (model_id, override_cfg) in &config.models {
        validate_context_window(
            override_cfg.context_window,
            &format!("models.{model_id}.context_window"),
            diagnostics,
        );
    }

    // Validate provider-scoped model overrides.
    for (provider_name, provider_entry) in &config.providers.providers {
        for (model_id, override_cfg) in &provider_entry.model_overrides {
            validate_context_window(
                override_cfg.context_window,
                &format!("providers.{provider_name}.model_overrides.{model_id}.context_window"),
                diagnostics,
            );
        }
    }

    // tools: overflow_ratio must not be zero (budget becomes 0, every iteration fails)
    if config.tools.preemptive_overflow_ratio == 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "tools.preemptive_overflow_ratio".into(),
            message: "preemptive_overflow_ratio = 0 means the overflow budget is always \
                      0 tokens; the agent loop will fail immediately on every iteration"
                .into(),
        });
    }

    // tools: ratio fields should not exceed 100 (percentages)
    if config.tools.tool_result_compaction_ratio > 100 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "tools.tool_result_compaction_ratio".into(),
            message: format!(
                "tool_result_compaction_ratio ({}) exceeds 100 — compaction will trigger on every iteration regardless of context usage",
                config.tools.tool_result_compaction_ratio
            ),
        });
    }
    if config.tools.preemptive_overflow_ratio > 100 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "tools.preemptive_overflow_ratio".into(),
            message: format!(
                "preemptive_overflow_ratio ({}) exceeds 100 — overflow protection will always trigger",
                config.tools.preemptive_overflow_ratio
            ),
        });
    }

    // Warn about literal API keys in config (should use env var substitution
    // or the credential store instead).
    check_plaintext_api_keys(config, diagnostics);

    // tools: overflow_ratio must be greater than compaction_ratio
    if config.tools.tool_result_compaction_ratio > 0
        && config.tools.preemptive_overflow_ratio <= config.tools.tool_result_compaction_ratio
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: "tools.preemptive_overflow_ratio".into(),
            message: format!(
                "preemptive_overflow_ratio ({}) should be greater than tool_result_compaction_ratio ({}) to avoid context overflow on every iteration",
                config.tools.preemptive_overflow_ratio, config.tools.tool_result_compaction_ratio
            ),
        });
    }
}

fn validate_instrumentation(
    config: &crate::schema::InstrumentationConfig,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if !config.sample_rate.is_finite() {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "instrumentation.sample_rate".into(),
            message: "instrumentation.sample_rate must be finite and between 0.0 and 1.0".into(),
        });
    } else if !(0.0..=1.0).contains(&config.sample_rate) {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: "instrumentation.sample_rate".into(),
            message: format!(
                "instrumentation.sample_rate must be between 0.0 and 1.0 (got {})",
                config.sample_rate
            ),
        });
    }

    let zero_values = [
        (config.queue_capacity == 0, "instrumentation.queue_capacity"),
        (
            config.flush_interval_ms == 0,
            "instrumentation.flush_interval_ms",
        ),
        (
            config.max_batch_bytes == 0,
            "instrumentation.max_batch_bytes",
        ),
        (
            config.langfuse.timeout_secs == 0,
            "instrumentation.langfuse.timeout_secs",
        ),
        (
            config.otlp.timeout_secs == 0,
            "instrumentation.otlp.timeout_secs",
        ),
        (
            config.datadog.timeout_secs == 0,
            "instrumentation.datadog.timeout_secs",
        ),
        (
            config.feedback.link_retention_days == 0,
            "instrumentation.feedback.link_retention_days",
        ),
    ];
    diagnostics.extend(
        zero_values
            .into_iter()
            .filter(|(is_zero, _)| *is_zero)
            .map(|(_, path)| Diagnostic {
                severity: Severity::Error,
                category: "invalid-value",
                path: path.into(),
                message: format!("{path} must be at least 1"),
            }),
    );

    let unusually_large = [
        (
            config.queue_capacity > 1_000_000,
            "instrumentation.queue_capacity",
            "a queue above 1,000,000 events can consume excessive memory",
        ),
        (
            config.flush_interval_ms > 300_000,
            "instrumentation.flush_interval_ms",
            "an interval above 5 minutes delays delivery and increases shutdown loss risk",
        ),
        (
            config.max_batch_bytes > 100_000_000,
            "instrumentation.max_batch_bytes",
            "a batch above 100 MB can exceed collector and proxy request limits",
        ),
        (
            config.langfuse.timeout_secs > 300,
            "instrumentation.langfuse.timeout_secs",
            "a request timeout above 5 minutes can delay retries and shutdown",
        ),
        (
            config.otlp.timeout_secs > 300,
            "instrumentation.otlp.timeout_secs",
            "a request timeout above 5 minutes can delay retries and shutdown",
        ),
        (
            config.datadog.timeout_secs > 300,
            "instrumentation.datadog.timeout_secs",
            "a request timeout above 5 minutes can delay retries and shutdown",
        ),
    ];
    diagnostics.extend(
        unusually_large
            .into_iter()
            .filter(|(is_large, ..)| *is_large)
            .map(|(_, path, message)| Diagnostic {
                severity: Severity::Warning,
                category: "invalid-value",
                path: path.into(),
                message: message.into(),
            }),
    );
}

/// Validate a `context_window` override value (optional field).
fn validate_context_window(value: Option<u32>, path: &str, diagnostics: &mut Vec<Diagnostic>) {
    let Some(cw) = value else {
        return;
    };
    if cw == 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: path.into(),
            message: "context_window must be at least 1".into(),
        });
    } else if cw > 10_000_000 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: path.into(),
            message: format!("context_window is {cw}, which is unusually large (> 10M)"),
        });
    }
}

/// Warn about literal (non-env-var) API keys stored directly in the config.
///
/// API keys should be supplied via environment variables (e.g. `${{ANTHROPIC_API_KEY}}`)
/// or stored in the credential store (`provider_keys.json`), not hard-coded in
/// `moltis.toml`.  The config file may be backed up, synced, or accidentally
/// committed to version control.
fn looks_like_env_var(value: &str) -> bool {
    // ${VAR} or $VAR (POSIX)
    if value.starts_with('$') {
        return true;
    }
    // %VAR% (Windows)
    if value.starts_with('%') && value.ends_with('%') && value.len() > 2 {
        return true;
    }
    false
}

fn check_plaintext_api_keys(config: &MoltisConfig, diagnostics: &mut Vec<Diagnostic>) {
    // LLM provider keys
    for (name, entry) in &config.providers.providers {
        if let Some(ref key) = entry.api_key {
            let value = key.expose_secret();
            if !value.is_empty() && !looks_like_env_var(value) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    category: "security",
                    path: format!("providers.{name}.api_key"),
                    message: format!(
                        "API key for provider '{name}' is stored as plain text in the config file. \
                         Use an environment variable (api_key = \"${{{}}}\") or save it via the \
                         web UI so it is stored in the credential store instead.",
                        name.to_uppercase().replace('-', "_") + "_API_KEY"
                    ),
                });
            }
        }
    }

    // Voice TTS keys
    let voice_tts_keys: &[(&str, &Option<secrecy::Secret<String>>)] = &[
        (
            "voice.tts.elevenlabs.api_key",
            &config.voice.tts.elevenlabs.api_key,
        ),
        ("voice.tts.openai.api_key", &config.voice.tts.openai.api_key),
        ("voice.tts.google.api_key", &config.voice.tts.google.api_key),
    ];
    for (path, key) in voice_tts_keys {
        if let Some(k) = key {
            let value = k.expose_secret();
            if !value.is_empty() && !looks_like_env_var(value) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    category: "security",
                    path: (*path).into(),
                    message: format!(
                        "Voice API key at {path} is stored as plain text in the config file. \
                         Save it via the web UI so it is stored in the credential store instead."
                    ),
                });
            }
        }
    }

    // Voice STT keys
    let voice_stt_keys: &[(&str, &Option<secrecy::Secret<String>>)] = &[
        (
            "voice.stt.whisper.api_key",
            &config.voice.stt.whisper.api_key,
        ),
        ("voice.stt.groq.api_key", &config.voice.stt.groq.api_key),
        (
            "voice.stt.deepgram.api_key",
            &config.voice.stt.deepgram.api_key,
        ),
        ("voice.stt.google.api_key", &config.voice.stt.google.api_key),
        (
            "voice.stt.mistral.api_key",
            &config.voice.stt.mistral.api_key,
        ),
        (
            "voice.stt.elevenlabs.api_key",
            &config.voice.stt.elevenlabs.api_key,
        ),
    ];
    for (path, key) in voice_stt_keys {
        if let Some(k) = key {
            let value = k.expose_secret();
            if !value.is_empty() && !looks_like_env_var(value) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    category: "security",
                    path: (*path).into(),
                    message: format!(
                        "Voice API key at {path} is stored as plain text in the config file. \
                         Save it via the web UI so it is stored in the credential store instead."
                    ),
                });
            }
        }
    }
}

/// Check that file paths referenced in TLS config exist on disk.
pub(super) fn check_file_references(
    toml_str: &str,
    _config_path: &Path,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // Only check if we can parse the config
    let Ok(config) = toml::from_str::<MoltisConfig>(toml_str) else {
        return;
    };

    let file_refs: &[(&str, &Option<String>)] = &[
        ("tls.cert_path", &config.tls.cert_path),
        ("tls.key_path", &config.tls.key_path),
        ("tls.ca_cert_path", &config.tls.ca_cert_path),
    ];

    for (path_name, value) in file_refs {
        if let Some(file_path) = value {
            let p = Path::new(file_path);
            if !p.exists() {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    category: "file-ref",
                    path: (*path_name).into(),
                    message: format!("file not found: {file_path}"),
                });
            }
        }
    }

    // Agent preset MCP allow/deny server validation — warn on unknown server names.
    // Merge servers from both moltis.toml [mcp.servers] and the persistent
    // mcp-servers.json registry file so we don't false-positive on servers
    // added via the API.
    let mut known_mcp_servers: std::collections::HashSet<String> = config
        .mcp
        .servers
        .keys()
        .map(|k| k.as_str().to_string())
        .collect();
    let registry_path = crate::data_dir().join("mcp-servers.json");
    if let Ok(data) = std::fs::read_to_string(&registry_path)
        && let Ok(json) = serde_json::from_str::<serde_json::Value>(&data)
        && let Some(servers) = json.get("servers").and_then(|v| v.as_object())
    {
        known_mcp_servers.extend(servers.keys().cloned());
    }
    for (preset_name, preset) in &config.agents.presets {
        let servers = match &preset.mcp {
            crate::schema::PresetMcpPolicy::Allow(s) | crate::schema::PresetMcpPolicy::Deny(s) => s,
            crate::schema::PresetMcpPolicy::All => continue,
        };
        for server in servers {
            if !known_mcp_servers.contains(server.as_str()) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    category: "agents",
                    path: format!("agents.presets.{preset_name}.mcp"),
                    message: format!(
                        "MCP server '{}' referenced in preset but not configured in [mcp.servers] or mcp-servers.json",
                        server
                    ),
                });
            }
        }
    }
}

fn validate_tool_controls(
    path_prefix: &str,
    controls: &crate::schema::AgentToolControls,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if controls.active_tools.as_ref().is_some_and(Vec::is_empty) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            category: "invalid-value",
            path: format!("{path_prefix}.active_tools"),
            message: "empty active_tools hides all tools; prefer tool_choice = { type = \"none\" } to disable tools explicitly".into(),
        });
    }
    if let Err((subpath, message)) = controls.validate() {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            category: "invalid-value",
            path: format!("{path_prefix}{subpath}"),
            message,
        });
    }
}
