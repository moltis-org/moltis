use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Write,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
};

use tracing::{debug, info, warn};

use moltis_providers::ProviderRegistry;

use moltis_tools::approval::{ApprovalManager, ApprovalMode, SecurityLevel};

// ── QMD helpers ──────────────────────────────────────────────────────────────

#[cfg(feature = "qmd")]
pub(crate) fn sanitize_qmd_index_name(root: &FsPath) -> String {
    let mut sanitized = String::new();
    let mut previous_was_separator = false;
    for character in root.to_string_lossy().chars() {
        let normalized = character.to_ascii_lowercase();
        if normalized.is_ascii_alphanumeric() {
            sanitized.push(normalized);
            previous_was_separator = false;
        } else if !previous_was_separator {
            sanitized.push('_');
            previous_was_separator = true;
        }
    }
    let sanitized = sanitized.trim_matches('_').to_string();
    if sanitized.is_empty() {
        "moltis".into()
    } else {
        format!("moltis-{sanitized}")
    }
}

#[cfg(feature = "qmd")]
pub(crate) fn build_qmd_collections(
    data_dir: &FsPath,
    config: &moltis_config::schema::QmdConfig,
) -> HashMap<String, moltis_qmd::QmdCollection> {
    if config.collections.is_empty() {
        return HashMap::from([
            ("moltis-root-memory".into(), moltis_qmd::QmdCollection {
                path: data_dir.to_path_buf(),
                glob: "MEMORY.md".into(),
            }),
            (
                "moltis-root-memory-lower".into(),
                moltis_qmd::QmdCollection {
                    path: data_dir.to_path_buf(),
                    glob: "memory.md".into(),
                },
            ),
            ("moltis-memory".into(), moltis_qmd::QmdCollection {
                path: data_dir.join("memory"),
                glob: "**/*.md".into(),
            }),
            ("moltis-agents".into(), moltis_qmd::QmdCollection {
                path: data_dir.join("agents"),
                glob: "**/*.md".into(),
            }),
        ]);
    }

    let mut collections = HashMap::new();
    for (name, collection) in &config.collections {
        let globs = if collection.globs.is_empty() {
            vec!["**/*.md".to_string()]
        } else {
            collection.globs.clone()
        };

        for (path_index, path) in collection.paths.iter().enumerate() {
            let root = FsPath::new(path);
            let root = if root.is_absolute() {
                root.to_path_buf()
            } else {
                data_dir.join(root)
            };

            for (glob_index, glob) in globs.iter().enumerate() {
                let key = if collection.paths.len() == 1 && globs.len() == 1 {
                    name.clone()
                } else {
                    format!("{name}-{path_index}-{glob_index}")
                };
                collections.insert(key, moltis_qmd::QmdCollection {
                    path: root.clone(),
                    glob: glob.clone(),
                });
            }
        }
    }

    collections
}

// ── Sandbox helpers ──────────────────────────────────────────────────────────

pub(crate) fn should_prebuild_sandbox_image(
    mode: &moltis_tools::sandbox::SandboxMode,
    packages: &[String],
) -> bool {
    !matches!(mode, moltis_tools::sandbox::SandboxMode::Off) && !packages.is_empty()
}

pub(crate) fn instance_slug(config: &moltis_config::MoltisConfig) -> String {
    let mut raw_name = config.identity.name.clone();
    if let Some(file_identity) = moltis_config::load_identity_for_agent("main")
        && file_identity.name.is_some()
    {
        raw_name = file_identity.name;
    }

    let base = raw_name
        .unwrap_or_else(|| "moltis".to_string())
        .to_lowercase();
    let mut out = String::new();
    let mut last_dash = false;
    for ch in base.chars() {
        let mapped = if ch.is_ascii_alphanumeric() {
            ch
        } else {
            '-'
        };
        if mapped == '-' {
            if !last_dash {
                out.push(mapped);
            }
            last_dash = true;
        } else {
            out.push(mapped);
            last_dash = false;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "moltis".to_string()
    } else {
        out
    }
}

pub(crate) fn sandbox_container_prefix(instance_slug: &str) -> String {
    format!("moltis-{instance_slug}-sandbox")
}

pub fn sandbox_container_prefix_for_config(config: &moltis_config::MoltisConfig) -> String {
    sandbox_container_prefix(&instance_slug(config))
}

pub(crate) fn browser_container_prefix(instance_slug: &str) -> String {
    format!("moltis-{instance_slug}-browser")
}

// ── Environment helpers ──────────────────────────────────────────────────────

pub(crate) fn env_value_with_overrides(
    env_overrides: &HashMap<String, String>,
    key: &str,
) -> Option<String> {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            env_overrides
                .get(key)
                .cloned()
                .filter(|value| !value.trim().is_empty())
        })
}

pub(crate) fn env_var_or_unset(name: &str) -> String {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "<unset>".to_string())
}

pub(crate) fn env_flag_enabled(name: &str) -> bool {
    std::env::var(name)
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

// ── Model inventory logging ──────────────────────────────────────────────────

pub(crate) fn summarize_model_ids_for_logs(
    sorted_model_ids: &[String],
    max_items: usize,
) -> Vec<String> {
    if max_items == 0 {
        return Vec::new();
    }

    if sorted_model_ids.len() <= max_items || max_items < 3 {
        return sorted_model_ids.iter().take(max_items).cloned().collect();
    }

    let head_count = max_items / 2;
    let tail_count = max_items - head_count - 1;
    let mut sample = Vec::with_capacity(max_items);
    sample.extend(sorted_model_ids.iter().take(head_count).cloned());
    sample.push("...".to_string());
    sample.extend(
        sorted_model_ids
            .iter()
            .skip(sorted_model_ids.len().saturating_sub(tail_count))
            .cloned(),
    );
    sample
}

pub(crate) fn log_startup_model_inventory(reg: &ProviderRegistry) {
    const STARTUP_MODEL_SAMPLE_SIZE: usize = 8;
    const STARTUP_PROVIDER_MODEL_SAMPLE_SIZE: usize = 4;

    let mut by_provider: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    let mut model_ids: Vec<String> = Vec::with_capacity(reg.list_models().len());
    for model in reg.list_models() {
        model_ids.push(model.id.clone());
        by_provider
            .entry(model.provider.clone())
            .or_default()
            .push(model.id.clone());
    }
    model_ids.sort();

    let provider_model_counts: Vec<(String, usize)> = by_provider
        .iter()
        .map(|(provider, provider_models)| (provider.clone(), provider_models.len()))
        .collect();

    info!(
        model_count = model_ids.len(),
        provider_count = by_provider.len(),
        provider_model_counts = ?provider_model_counts,
        sample_model_ids = ?summarize_model_ids_for_logs(&model_ids, STARTUP_MODEL_SAMPLE_SIZE),
        "startup model inventory"
    );

    for (provider, provider_models) in &mut by_provider {
        provider_models.sort();
        debug!(
            provider = %provider,
            model_count = provider_models.len(),
            sample_model_ids = ?summarize_model_ids_for_logs(
                provider_models,
                STARTUP_PROVIDER_MODEL_SAMPLE_SIZE
            ),
            "startup provider model inventory"
        );
    }
}

// ── Ollama helpers ───────────────────────────────────────────────────────────

pub(crate) async fn ollama_has_model(base_url: &str, model: &str) -> bool {
    let url = format!("{}/api/tags", base_url.trim_end_matches('/'));
    let response = match reqwest::Client::new().get(url).send().await {
        Ok(resp) => resp,
        Err(_) => return false,
    };
    if !response.status().is_success() {
        return false;
    }
    let value: serde_json::Value = match response.json().await {
        Ok(v) => v,
        Err(_) => return false,
    };
    value
        .get("models")
        .and_then(|m| m.as_array())
        .map(|models| {
            models.iter().any(|m| {
                let name = m.get("name").and_then(|n| n.as_str()).unwrap_or_default();
                name == model || name.starts_with(&format!("{model}:"))
            })
        })
        .unwrap_or(false)
}

pub(crate) async fn ensure_ollama_model(base_url: &str, model: &str) {
    if ollama_has_model(base_url, model).await {
        return;
    }

    warn!(
        model = %model,
        base_url = %base_url,
        "memory: missing Ollama embedding model, attempting auto-pull"
    );

    let url = format!("{}/api/pull", base_url.trim_end_matches('/'));
    let pull = reqwest::Client::new()
        .post(url)
        .json(&serde_json::json!({ "name": model, "stream": false }))
        .send()
        .await;

    match pull {
        Ok(resp) if resp.status().is_success() => {
            info!(model = %model, "memory: Ollama model pull complete");
        },
        Ok(resp) => {
            warn!(
                model = %model,
                status = %resp.status(),
                "memory: Ollama model pull failed"
            );
        },
        Err(e) => {
            warn!(model = %model, error = %e, "memory: Ollama model pull request failed");
        },
    }
}

// ── Approval manager ─────────────────────────────────────────────────────────

pub fn approval_manager_from_config(config: &moltis_config::MoltisConfig) -> ApprovalManager {
    let mut manager = ApprovalManager::default();

    manager.mode = ApprovalMode::parse(&config.tools.exec.approval_mode).unwrap_or_else(|| {
        warn!(
            value = %config.tools.exec.approval_mode,
            "invalid tools.exec.approval_mode; falling back to 'on-miss'"
        );
        ApprovalMode::OnMiss
    });

    manager.security_level = SecurityLevel::parse(&config.tools.exec.security_level)
        .unwrap_or_else(|| {
            warn!(
                value = %config.tools.exec.security_level,
                "invalid tools.exec.security_level; falling back to 'allowlist'"
            );
            SecurityLevel::Allowlist
        });

    manager.allowlist = config.tools.exec.allowlist.clone();
    manager.strict_allowlist = config.tools.exec.strict_allowlist;
    manager
}

/// Build the container-less exec path deny policy from config, failing closed
/// if any configured glob pattern fails to compile.
pub fn exec_fs_deny_policy_from_config(
    config: &moltis_config::MoltisConfig,
) -> Option<Arc<moltis_tools::exec::ExecFsDenyPolicy>> {
    match moltis_tools::exec::ExecFsDenyPolicy::new(
        &config.tools.exec.fs_deny_paths,
        config.tools.exec.on_opaque,
    ) {
        Ok(policy) => policy.map(Arc::new),
        Err(e) => {
            tracing::error!(
                error = %e,
                "invalid tools.exec.fs_deny_paths — failing closed for host exec until fixed"
            );
            Some(Arc::new(moltis_tools::exec::ExecFsDenyPolicy::fail_closed(
                e,
            )))
        },
    }
}

// ── FS tools warning ─────────────────────────────────────────────────────────

#[cfg(feature = "fs-tools")]
pub(crate) fn fs_tools_host_warning_message(
    router: &moltis_tools::sandbox::SandboxRouter,
) -> Option<String> {
    if router.backend().is_real() {
        return None;
    }

    Some(format!(
        "fs tools are registered but no real sandbox backend is available (backend: {}). Read/Write/Edit/MultiEdit/Glob/Grep will operate on the gateway host directly. Install Docker, Podman, or Apple Container, or disable fs tools via --no-default-features for isolation. If you must run without a container runtime, constrain access with [tools.fs].allow_paths = [...].",
        router.backend_name()
    ))
}

// ── Memory / process diagnostics ─────────────────────────────────────────────

pub(crate) fn process_rss_bytes() -> u64 {
    let mut sys = sysinfo::System::new();
    let Some(pid) = sysinfo::get_current_pid().ok() else {
        return 0;
    };
    sys.refresh_memory();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&[pid]),
        false,
        sysinfo::ProcessRefreshKind::nothing().with_memory(),
    );
    sys.process(pid).map(|p| p.memory()).unwrap_or(0)
}

pub(crate) struct StartupMemProbe {
    enabled: bool,
    last_rss_bytes: u64,
}

impl StartupMemProbe {
    pub(crate) fn new() -> Self {
        let enabled = env_flag_enabled("MOLTIS_STARTUP_MEM_TRACE");
        let last_rss_bytes = if enabled {
            process_rss_bytes()
        } else {
            0
        };
        Self {
            enabled,
            last_rss_bytes,
        }
    }

    pub(crate) fn checkpoint(&mut self, stage: &str) {
        if !self.enabled {
            return;
        }
        let rss_bytes = process_rss_bytes();
        let delta_bytes = rss_bytes as i128 - self.last_rss_bytes as i128;
        self.last_rss_bytes = rss_bytes;

        info!(
            stage,
            rss_bytes,
            delta_bytes = delta_bytes as i64,
            "startup memory checkpoint"
        );
    }
}

// ── TLS / proxy validation ───────────────────────────────────────────────────

pub(crate) fn validate_proxy_tls_configuration(
    behind_proxy: bool,
    tls_enabled: bool,
    allow_tls_behind_proxy: bool,
) -> anyhow::Result<()> {
    if behind_proxy && tls_enabled && !allow_tls_behind_proxy {
        anyhow::bail!(
            "MOLTIS_BEHIND_PROXY=true with Moltis TLS enabled is usually a proxy misconfiguration. Run with --no-tls (or MOLTIS_NO_TLS=true). If your proxy upstream is HTTPS/TCP passthrough by design, set MOLTIS_ALLOW_TLS_BEHIND_PROXY=true."
        );
    }
    Ok(())
}

/// Refuse to start when `MOLTIS_BEHIND_PROXY=true` on a non-loopback bind
/// without explicit `server.trusted_proxies` / `MOLTIS_TRUSTED_PROXIES`.
///
/// On a non-loopback bind (e.g. `0.0.0.0` in a container or LAN host), the
/// reverse proxy connects from a non-loopback peer IP. If `trusted_proxies` is
/// unset (`DefaultLoopback`) or contains no valid entries (`Explicit([])`),
/// forwarding headers are ignored and every client shares one rate-limit bucket
/// keyed to the proxy IP — allowing a single remote attacker to lock out
/// `/api/auth/login` for all users and breaking webhook `allowed_cidrs`.
pub(crate) fn validate_behind_proxy_trusted_proxies(
    behind_proxy: bool,
    bind: &str,
    trusted_proxies: &moltis_config::schema::TrustedProxyPolicy,
) -> anyhow::Result<()> {
    if !behind_proxy || moltis_config::is_loopback_bind(bind) {
        return Ok(());
    }
    match trusted_proxies {
        moltis_config::schema::TrustedProxyPolicy::DefaultLoopback => {
            anyhow::bail!(
                "MOLTIS_BEHIND_PROXY=true on non-loopback bind '{bind}' requires \
                 server.trusted_proxies (in moltis.toml) or MOLTIS_TRUSTED_PROXIES \
                 to list your reverse proxy IP/CIDR (e.g. \
                 MOLTIS_TRUSTED_PROXIES=\"172.18.0.2/32\" or \"127.0.0.1/32\"). \
                 Without explicit trusted_proxies, forwarding headers from a \
                 non-loopback proxy are ignored and all clients share a single \
                 rate-limit bucket (enabling remote login lockout DoS)."
            );
        },
        moltis_config::schema::TrustedProxyPolicy::Explicit(nets) if nets.is_empty() => {
            anyhow::bail!(
                "MOLTIS_BEHIND_PROXY=true on non-loopback bind '{bind}' has no valid \
                 entries in server.trusted_proxies / MOLTIS_TRUSTED_PROXIES. \
                 Configure valid reverse proxy IP/CIDR entries so forwarded client IPs \
                 can be verified safely."
            );
        },
        moltis_config::schema::TrustedProxyPolicy::Explicit(_) => Ok(()),
    }
}

// ── Path / storage diagnostics ───────────────────────────────────────────────

pub(crate) fn log_path_diagnostics(kind: &str, path: &FsPath) {
    match std::fs::metadata(path) {
        Ok(metadata) => {
            info!(
                kind,
                path = %path.display(),
                exists = true,
                is_dir = metadata.is_dir(),
                readonly = metadata.permissions().readonly(),
                size_bytes = metadata.len(),
                "startup path diagnostics"
            );
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            info!(kind, path = %path.display(), exists = false, "startup path missing");
        },
        Err(error) => {
            warn!(
                kind,
                path = %path.display(),
                error = %error,
                "failed to inspect startup path"
            );
        },
    }
}

pub(crate) fn log_directory_write_probe(dir: &FsPath) {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let probe_path = dir.join(format!(
        ".moltis-write-check-{}-{nanos}.tmp",
        std::process::id()
    ));

    match OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&probe_path)
    {
        Ok(mut file) => {
            if let Err(error) = file.write_all(b"probe") {
                warn!(
                    path = %probe_path.display(),
                    error = %error,
                    "startup write probe could not write to config directory"
                );
            } else {
                info!(
                    path = %probe_path.display(),
                    "startup write probe succeeded for config directory"
                );
            }
            if let Err(error) = std::fs::remove_file(&probe_path) {
                warn!(
                    path = %probe_path.display(),
                    error = %error,
                    "failed to clean up startup write probe file"
                );
            }
        },
        Err(error) => {
            warn!(
                path = %probe_path.display(),
                error = %error,
                "startup write probe failed for config directory"
            );
        },
    }
}

// ── Config / storage startup logging ─────────────────────────────────────────

pub(crate) fn log_startup_config_storage_diagnostics() {
    let config_dir = moltis_config::config_dir().unwrap_or_else(|| PathBuf::from(".moltis"));
    let discovered_config = moltis_config::loader::find_config_file();
    let expected_config = moltis_config::find_or_default_config_path();
    let provider_keys_path = config_dir.join("provider_keys.json");

    let discovered_display = discovered_config
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "<none>".to_string());
    info!(
        user = %env_var_or_unset("USER"),
        home = %env_var_or_unset("HOME"),
        config_dir = %config_dir.display(),
        discovered_config = %discovered_display,
        expected_config = %expected_config.display(),
        provider_keys_path = %provider_keys_path.display(),
        "startup configuration storage diagnostics"
    );

    log_path_diagnostics("config-dir", &config_dir);
    log_directory_write_probe(&config_dir);

    if let Some(path) = discovered_config {
        log_path_diagnostics("config-file", &path);
    } else if expected_config.exists() {
        info!(
            path = %expected_config.display(),
            "default config file exists even though discovery did not report a named config"
        );
        log_path_diagnostics("config-file", &expected_config);
    } else {
        warn!(
            path = %expected_config.display(),
            "no config file detected on startup; Moltis is running with in-memory defaults until config is persisted"
        );
    }

    if provider_keys_path.exists() {
        log_path_diagnostics("provider-keys", &provider_keys_path);
        match std::fs::read_to_string(&provider_keys_path) {
            Ok(content) => match serde_json::from_str::<serde_json::Value>(&content) {
                Ok(_) => {
                    info!(
                        path = %provider_keys_path.display(),
                        bytes = content.len(),
                        "provider key store file is readable JSON"
                    );
                },
                Err(error) => {
                    warn!(
                        path = %provider_keys_path.display(),
                        error = %error,
                        "provider key store file contains invalid JSON"
                    );
                },
            },
            Err(error) => {
                warn!(
                    path = %provider_keys_path.display(),
                    error = %error,
                    "provider key store file exists but is not readable"
                );
            },
        }
    } else {
        info!(
            path = %provider_keys_path.display(),
            "provider key store file not found yet; it will be created after the first providers.save_key"
        );
    }
}

// ── Cron delivery ────────────────────────────────────────────────────────────

pub(crate) struct CronDeliveryHistory {
    pub(crate) registry: Arc<moltis_channels::ChannelRegistry>,
    pub(crate) metadata: Arc<moltis_sessions::metadata::SqliteSessionMetadata>,
    pub(crate) store: Arc<moltis_sessions::store::SessionStore>,
    pub(crate) delivery_id: String,
}

fn cron_delivery_target(
    registry: &moltis_channels::ChannelRegistry,
    account_id: &str,
    outbound_to: &str,
) -> Option<moltis_channels::ChannelReplyTarget> {
    let channel_type = match registry.resolve_known_channel_type(account_id) {
        Ok(Some(channel_type)) => channel_type,
        Ok(None) => return None,
        Err(error) => {
            warn!(
                account_id,
                %error,
                "cannot add cron delivery to history for an unknown channel type"
            );
            return None;
        },
    };
    let (chat_id, thread_id) = match channel_type {
        moltis_channels::ChannelType::Telegram => match outbound_to.split_once(':') {
            Some((chat_id, thread_id)) if !chat_id.is_empty() && !thread_id.is_empty() => {
                (chat_id.to_string(), Some(thread_id.to_string()))
            },
            Some(_) => return None,
            None => (outbound_to.to_string(), None),
        },
        // WhatsApp accepts bare phone numbers for outbound sends, but inbound
        // conversations are keyed by their canonical phone-number JID.
        moltis_channels::ChannelType::Whatsapp if !outbound_to.contains('@') => {
            (format!("{outbound_to}@s.whatsapp.net"), None)
        },
        _ => (outbound_to.to_string(), None),
    };

    Some(moltis_channels::ChannelReplyTarget {
        direct_chat: false,
        channel_type,
        account_id: account_id.to_string(),
        chat_id,
        message_id: None,
        thread_id,
        ack_message_id: None,
    })
}

fn same_channel_conversation(
    left: &moltis_channels::ChannelReplyTarget,
    right: &moltis_channels::ChannelReplyTarget,
) -> bool {
    left.channel_type == right.channel_type
        && left.account_id == right.account_id
        && left.chat_id == right.chat_id
        && left.thread_id == right.thread_id
}

async fn bound_cron_delivery_session(
    history: &CronDeliveryHistory,
    account_id: &str,
    outbound_to: &str,
) -> Option<String> {
    let target = cron_delivery_target(&history.registry, account_id, outbound_to)?;
    let session_key = history
        .metadata
        .get_active_session(
            target.channel_type.as_str(),
            &target.account_id,
            &target.chat_id,
            target.thread_id.as_deref(),
        )
        .await
        .unwrap_or_else(|| target.default_session_key());
    let entry = history.metadata.get(&session_key).await?;
    let binding = entry.channel_binding.as_deref()?;
    let bound_target = serde_json::from_str::<moltis_channels::ChannelReplyTarget>(binding).ok()?;
    same_channel_conversation(&target, &bound_target).then_some(session_key)
}

fn cron_delivery_run_id(delivery_id: &str) -> String {
    format!("cron-delivery:{delivery_id}")
}

#[derive(serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum CronDeliveryRole {
    Assistant,
}

#[derive(serde::Serialize)]
struct CronDeliveryChannelContext {
    private_context: bool,
}

#[derive(serde::Serialize)]
struct CronDeliveryMessage<'a> {
    role: CronDeliveryRole,
    content: &'a str,
    created_at: u64,
    run_id: &'a str,
    channel: CronDeliveryChannelContext,
}

fn cron_delivery_message<'a>(delivery_text: &'a str, run_id: &'a str) -> CronDeliveryMessage<'a> {
    let created_at = u64::try_from(
        (time::OffsetDateTime::now_utc() - time::OffsetDateTime::UNIX_EPOCH).whole_milliseconds(),
    )
    .unwrap_or_default();
    CronDeliveryMessage {
        role: CronDeliveryRole::Assistant,
        content: delivery_text,
        created_at,
        run_id,
        // A scheduled answer delivered to a shared chat is already public to
        // that audience. Marking it keeps the message in that chat's public
        // history filter without exposing anything from the isolated run.
        channel: CronDeliveryChannelContext {
            private_context: false,
        },
    }
}

async fn cron_delivery_was_recorded(
    history: &CronDeliveryHistory,
    session_key: &str,
    run_id: &str,
) -> bool {
    match history.store.read_by_run_id(session_key, run_id).await {
        Ok(messages) => !messages.is_empty(),
        Err(error) => {
            warn!(
                session = session_key,
                %error,
                "could not check cron delivery history; continuing delivery"
            );
            false
        },
    }
}

async fn record_cron_delivery(
    history: &CronDeliveryHistory,
    session_key: &str,
    delivery_text: &str,
    run_id: &str,
) -> moltis_sessions::Result<()> {
    let message = serde_json::to_value(cron_delivery_message(delivery_text, run_id))?;
    history.store.append(session_key, &message).await?;
    let message_count = history.store.count(session_key).await?;
    history.metadata.touch(session_key, message_count).await;
    Ok(())
}

pub(crate) async fn maybe_deliver_cron_output(
    outbound: Option<Arc<dyn moltis_channels::ChannelOutbound>>,
    req: &moltis_cron::service::AgentTurnRequest,
    delivery_text: &str,
    history: Option<&CronDeliveryHistory>,
) -> moltis_cron::Result<()> {
    if !req.deliver || delivery_text.trim().is_empty() {
        return Ok(());
    }

    let (Some(channel_account), Some(chat_id)) = (&req.channel, &req.to) else {
        return Err(moltis_cron::Error::message(
            "cron delivery requires both channel and destination",
        ));
    };

    let outbound = outbound.ok_or_else(|| {
        moltis_cron::Error::message("cron delivery requested but channel outbound is unavailable")
    })?;

    let bound_session = match history {
        Some(history) => bound_cron_delivery_session(history, channel_account, chat_id).await,
        None => None,
    };
    let run_id = history.map(|history| cron_delivery_run_id(&history.delivery_id));
    if let (Some(history), Some(session_key), Some(run_id)) =
        (history, bound_session.as_deref(), run_id.as_deref())
        && cron_delivery_was_recorded(history, session_key, run_id).await
    {
        debug!(
            session = session_key,
            delivery_id = %history.delivery_id,
            "cron output delivery already recorded; skipping duplicate"
        );
        return Ok(());
    }

    outbound
        .send_text(channel_account, chat_id, delivery_text, None)
        .await
        .map_err(|error| {
            moltis_cron::Error::message(format!(
                "failed to deliver cron output to {channel_account}: {error}"
            ))
        })?;

    let bound_session_after_delivery = match history {
        Some(history) => bound_cron_delivery_session(history, channel_account, chat_id).await,
        None => None,
    };
    if let (Some(history), Some(session_key), Some(run_id)) =
        (history, bound_session.as_deref(), run_id.as_deref())
    {
        if bound_session_after_delivery.as_deref() != Some(session_key) {
            warn!(
                session = session_key,
                delivery_id = %history.delivery_id,
                "cron output was delivered but the channel session changed; skipping history"
            );
            return Ok(());
        }

        if let Err(error) = record_cron_delivery(history, session_key, delivery_text, run_id).await
        {
            warn!(
                session = session_key,
                delivery_id = %history.delivery_id,
                %error,
                "cron output was delivered but could not be added to channel history"
            );
        } else {
            debug!(
                session = session_key,
                delivery_id = %history.delivery_id,
                "added delivered cron output to channel history"
            );
        }
    }

    Ok(())
}

// ── Skill hot-reload watcher ─────────────────────────────────────────────────

#[cfg(feature = "file-watcher")]
pub(crate) async fn start_skill_hot_reload_watcher() -> anyhow::Result<(
    moltis_skills::watcher::SkillWatcher,
    tokio::sync::mpsc::UnboundedReceiver<moltis_skills::watcher::SkillWatchEvent>,
)> {
    let watch_specs = tokio::task::spawn_blocking(moltis_skills::watcher::default_watch_specs)
        .await
        .map_err(|error| anyhow::anyhow!("skills watcher task failed: {error}"))??;

    Ok(moltis_skills::watcher::SkillWatcher::start(watch_specs)?)
}

// ── Local-LLM model restoration ─────────────────────────────────────────────

pub(crate) fn restore_saved_local_llm_models(
    registry: &mut ProviderRegistry,
    providers_config: &moltis_config::schema::ProvidersConfig,
) {
    #[cfg(feature = "local-llm")]
    {
        if !providers_config.is_enabled("local") {
            return;
        }

        crate::local_llm_setup::register_saved_local_models(registry, providers_config);
    }

    #[cfg(not(feature = "local-llm"))]
    {
        let _ = (registry, providers_config);
    }
}

#[cfg(test)]
mod container_prefix_tests {
    use super::*;

    #[test]
    fn sandbox_prefix_for_config_is_identity_scoped() {
        let prefix = sandbox_container_prefix_for_config(&moltis_config::MoltisConfig::default());

        assert!(prefix.starts_with("moltis-"));
        assert!(prefix.ends_with("-sandbox"));
    }
}
