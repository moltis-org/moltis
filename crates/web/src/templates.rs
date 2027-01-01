//! SPA templates, gon data, and template rendering.

use std::{collections::HashSet, path::Path};

use {
    askama::Template,
    axum::{
        http::StatusCode,
        response::{Html, IntoResponse},
    },
    moltis_gateway::state::GatewayState,
    tracing::warn,
};

use crate::assets::{asset_content_hash, is_dev_assets};

// ── SPA routes ───────────────────────────────────────────────────────────────

#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpaRoutes {
    chats: &'static str,
    settings: &'static str,
    providers: &'static str,
    security: &'static str,
    profile: &'static str,
    config: &'static str,
    logs: &'static str,
    nodes: &'static str,
    onboarding: &'static str,
    projects: &'static str,
    skills: &'static str,
    crons: &'static str,
    monitoring: &'static str,
    graphql: &'static str,
}

pub(crate) static SPA_ROUTES: SpaRoutes = SpaRoutes {
    chats: "/chats",
    settings: "/settings",
    providers: "/settings/providers",
    security: "/settings/security",
    profile: "/settings/profile",
    config: "/settings/config",
    logs: "/settings/logs",
    nodes: "/settings/nodes",
    onboarding: "/onboarding",
    projects: "/projects",
    skills: "/skills",
    crons: "/settings/crons",
    monitoring: "/monitoring",
    graphql: "/settings/graphql",
};

// ── GonData ──────────────────────────────────────────────────────────────────

/// Server-side data injected into every page as `window.__MOLTIS__`
/// (gon pattern — see CLAUDE.md § Server-Injected Data).
#[derive(serde::Serialize)]
pub(crate) struct GonData {
    pub(crate) identity: moltis_config::ResolvedIdentity,
    version: String,
    port: u16,
    counts: NavCounts,
    crons: Vec<moltis_cron::types::CronJob>,
    cron_status: moltis_cron::types::CronStatus,
    heartbeat_config: moltis_config::schema::HeartbeatConfig,
    heartbeat_runs: Vec<moltis_cron::types::CronRunRecord>,
    voice_enabled: bool,
    stt_enabled: bool,
    tts_enabled: bool,
    graphql_enabled: bool,
    connectors_enabled: bool,
    terminal_enabled: bool,
    rpc_timeout_ms: u64,
    reasoning_default: Option<moltis_config::schema::ReasoningEffort>,
    git_branch: Option<String>,
    mem: MemSnapshot,
    #[serde(skip_serializing_if = "Option::is_none")]
    deploy_platform: Option<String>,
    channels_offered: Vec<String>,
    channel_descriptors: Vec<moltis_channels::ChannelDescriptor>,
    channel_storage_db_path: String,
    update: moltis_gateway::update_check::UpdateAvailability,
    sandbox: SandboxGonInfo,
    routes: SpaRoutes,
    started_at: u64,
    /// Whether an OpenClaw installation was detected (for import UI).
    openclaw_detected: bool,
    /// Whether a Claude Code/Desktop installation was detected (for import UI).
    claude_detected: bool,
    /// Whether a Codex CLI installation was detected (for import UI).
    codex_detected: bool,
    /// Whether a Hermes installation was detected (for import UI).
    exports_detected: bool,
    hermes_detected: bool,
    /// Small recent session snapshot for instant sidebar paint.
    sessions_recent: Vec<serde_json::Value>,
    agents: Vec<serde_json::Value>,
    webhooks: Vec<serde_json::Value>,
    webhook_profiles: Vec<serde_json::Value>,
    auth_has_password: bool,
    #[cfg(feature = "vault")]
    vault_status: String,
}

#[derive(serde::Serialize)]
struct SandboxGonInfo {
    backend: moltis_tools::sandbox::SandboxBackendId,
    os: &'static str,
    default_image: String,
    image_building: bool,
    available_backends: Vec<moltis_tools::sandbox::SandboxBackendId>,
}

/// Memory snapshot included in gon data and tick broadcasts.
#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MemSnapshot {
    process: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_llama_cpp: Option<u64>,
    available: u64,
    total: u64,
}

/// Collect a point-in-time memory snapshot (process RSS + local llama.cpp +
/// system memory).
pub(crate) fn collect_mem_snapshot() -> MemSnapshot {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    let pid = sysinfo::get_current_pid().ok();
    if let Some(pid) = pid {
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[pid]),
            false,
            sysinfo::ProcessRefreshKind::nothing().with_memory(),
        );
    }
    let process = pid
        .and_then(|p| sys.process(p))
        .map(|p| p.memory())
        .unwrap_or(0);
    let local_llama_cpp = moltis_gateway::server::local_llama_cpp_bytes_for_ui();
    let total = sys.total_memory();
    // available_memory() returns 0 on macOS; fall back to total − used.
    let available = match sys.available_memory() {
        0 => total.saturating_sub(sys.used_memory()),
        v => v,
    };
    MemSnapshot {
        process,
        local_llama_cpp: (local_llama_cpp > 0).then_some(local_llama_cpp),
        available,
        total,
    }
}

// ── Git branch ───────────────────────────────────────────────────────────────

fn detect_git_branch() -> Option<String> {
    static BRANCH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    BRANCH
        .get_or_init(|| {
            let repo = gix::discover(".").ok()?;
            let head = repo.head().ok()?;
            let branch = head.referent_name()?.shorten().to_string();
            parse_git_branch(&branch)
        })
        .clone()
}

fn parse_git_branch(raw: &str) -> Option<String> {
    let branch = raw.trim();
    if branch.is_empty() || branch == "main" || branch == "master" {
        None
    } else {
        Some(branch.to_owned())
    }
}

const SESSION_PREVIEW_MAX_CHARS: usize = 200;

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut out = String::new();
    for _ in 0..max_chars {
        if let Some(ch) = chars.next() {
            out.push(ch);
        } else {
            return out;
        }
    }
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn default_channel_session_key(target: &moltis_channels::ChannelReplyTarget) -> String {
    match &target.thread_id {
        Some(thread_id) => format!(
            "{}:{}:{}:{}",
            target.channel_type, target.account_id, target.chat_id, thread_id
        ),
        None => format!(
            "{}:{}:{}",
            target.channel_type, target.account_id, target.chat_id
        ),
    }
}

async fn build_recent_sessions_snapshot(gw: &GatewayState, limit: usize) -> Vec<serde_json::Value> {
    let Some(ref metadata) = gw.services.session_metadata else {
        return Vec::new();
    };

    let mut recent = Vec::new();
    for entry in metadata.list().await.into_iter().take(limit) {
        let active_channel = if let Some(ref binding_json) = entry.channel_binding {
            if let Ok(target) =
                serde_json::from_str::<moltis_channels::ChannelReplyTarget>(binding_json)
            {
                metadata
                    .get_active_session(
                        target.channel_type.as_str(),
                        &target.account_id,
                        &target.chat_id,
                        target.thread_id.as_deref(),
                    )
                    .await
                    .unwrap_or_else(|| default_channel_session_key(&target))
                    == entry.key
            } else {
                false
            }
        } else {
            false
        };
        let preview = entry
            .preview
            .as_deref()
            .map(|text| truncate_preview(text, SESSION_PREVIEW_MAX_CHARS));
        let agent_id = entry.agent_id.clone().unwrap_or_else(|| "main".to_owned());
        let agent_id_camel = agent_id.clone();

        recent.push(serde_json::json!({
            "id": entry.id,
            "key": entry.key,
            "label": entry.label,
            "model": entry.model,
            "createdAt": entry.created_at,
            "updatedAt": entry.updated_at,
            "messageCount": entry.message_count,
            "lastSeenMessageCount": entry.last_seen_message_count,
            "projectId": entry.project_id,
            "sandbox_enabled": entry.sandbox_enabled,
            "sandbox_image": entry.sandbox_image,
            "worktree_branch": entry.worktree_branch,
            "channelBinding": entry.channel_binding,
            "activeChannel": active_channel,
            "parentSessionKey": entry.parent_session_key,
            "forkPoint": entry.fork_point,
            "mcpDisabled": entry.mcp_disabled,
            "preview": preview,
            "archived": entry.archived,
            "pinned": entry.pinned,
            "agent_id": agent_id,
            "agentId": agent_id_camel,
            "node_id": entry.node_id,
            "version": entry.version,
        }));
    }

    recent
}

// ── NavCounts ────────────────────────────────────────────────────────────────

#[derive(Debug, Default, serde::Serialize)]
pub(crate) struct NavCounts {
    projects: usize,
    providers: usize,
    channels: usize,
    skills: usize,
    mcp: usize,
    crons: usize,
    hooks: usize,
}

pub(crate) async fn build_nav_counts(gw: &GatewayState) -> NavCounts {
    let (projects, models, channels, mcp, crons) = tokio::join!(
        gw.services.project.list(),
        gw.services.model.list(),
        gw.services.channel.status(),
        gw.services.mcp.list(),
        gw.services.cron.list(),
    );

    let projects = projects
        .ok()
        .and_then(|v| v.as_array().map(|a| a.len()))
        .unwrap_or(0);

    let providers = models
        .ok()
        .and_then(|v| {
            v.as_array().map(|arr| {
                let mut names: HashSet<&str> = HashSet::new();
                for m in arr {
                    if let Some(p) = m.get("provider").and_then(|p| p.as_str()) {
                        names.insert(p);
                    }
                }
                names.len()
            })
        })
        .unwrap_or(0);

    let channels = channels
        .ok()
        .and_then(|v| {
            v.get("channels")
                .and_then(|c| c.as_array())
                .map(|a| a.len())
        })
        .unwrap_or(0);

    let skills = tokio::task::spawn_blocking(|| {
        let path = moltis_skills::manifest::ManifestStore::default_path().ok()?;
        let store = moltis_skills::manifest::ManifestStore::new(path);
        let m = store.load().ok()?;
        Some(
            m.repos
                .iter()
                .flat_map(|r| &r.skills)
                .filter(|s| s.enabled)
                .count(),
        )
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(0);

    let mcp = mcp
        .ok()
        .and_then(|v| {
            v.as_array().map(|arr| {
                arr.iter()
                    .filter(|s| s.get("state").and_then(|s| s.as_str()) == Some("running"))
                    .count()
            })
        })
        .unwrap_or(0);

    let crons = crons
        .ok()
        .and_then(|v| {
            v.as_array().map(|arr| {
                arr.iter()
                    .filter(|j| {
                        let enabled = j.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false);
                        let system = j.get("system").and_then(|s| s.as_bool()).unwrap_or(false);
                        enabled && !system
                    })
                    .count()
            })
        })
        .unwrap_or(0);

    NavCounts {
        projects,
        providers,
        channels,
        skills,
        mcp,
        crons,
        hooks: 0, // placeholder — set from a single inner.read() in build_gon_data
    }
}

// ── GonData builder ──────────────────────────────────────────────────────────

#[cfg(feature = "voice")]
fn voice_status(gw: &GatewayState) -> (bool, bool, bool) {
    (
        true,
        gw.config.voice.stt.enabled,
        gw.config.voice.tts.enabled,
    )
}

#[cfg(not(feature = "voice"))]
fn voice_status(_gw: &GatewayState) -> (bool, bool, bool) {
    (false, false, false)
}

pub(crate) async fn build_gon_data(gw: &GatewayState) -> GonData {
    const GON_SESSIONS_RECENT_LIMIT: usize = 30;

    let gon_start = std::time::Instant::now();

    let port = gw.port;
    let identity = gw
        .services
        .onboarding
        .identity_get()
        .await
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    tracing::debug!(
        elapsed_ms = gon_start.elapsed().as_millis(),
        "gon: identity"
    );

    let mut counts = build_nav_counts(gw).await;
    tracing::debug!(
        elapsed_ms = gon_start.elapsed().as_millis(),
        "gon: nav_counts"
    );

    // Read all fields from gw.inner in a SINGLE lock acquisition to avoid
    // deadlocks with concurrent write-lock requests (tokio's fair RwLock
    // blocks new reads when a write is queued).
    let (hooks_count, heartbeat_config, cached_channels_offered, update) = {
        let inner = gw.inner.read().await;
        (
            inner.discovered_hooks.len(),
            inner.heartbeat_config.clone(),
            inner.channels_offered.clone(),
            inner.update.clone(),
        )
    };
    counts.hooks = hooks_count;
    tracing::debug!(
        elapsed_ms = gon_start.elapsed().as_millis(),
        "gon: inner_read"
    );

    let (crons, cron_status, webhooks_val, webhook_profiles_val) = tokio::join!(
        gw.services.cron.list(),
        gw.services.cron.status(),
        gw.services.webhooks.list(),
        gw.services.webhooks.profiles(),
    );
    tracing::debug!(
        elapsed_ms = gon_start.elapsed().as_millis(),
        "gon: crons+webhooks"
    );
    let webhooks: Vec<serde_json::Value> = webhooks_val
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let webhook_profiles: Vec<serde_json::Value> = webhook_profiles_val
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let crons: Vec<moltis_cron::types::CronJob> = crons
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let cron_status: moltis_cron::types::CronStatus = cron_status
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let channels_offered =
        tokio::task::spawn_blocking(move || resolve_channels_offered(cached_channels_offered))
            .await
            .unwrap_or_default();
    let channel_descriptors: Vec<moltis_channels::ChannelDescriptor> = channels_offered
        .iter()
        .filter_map(|s| s.parse::<moltis_channels::ChannelType>().ok())
        .map(|ct| ct.descriptor())
        .collect();

    let heartbeat_runs: Vec<moltis_cron::types::CronRunRecord> = gw
        .services
        .cron
        .runs(serde_json::json!({ "id": "__heartbeat__", "limit": 10 }))
        .await
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    tracing::debug!(
        elapsed_ms = gon_start.elapsed().as_millis(),
        "gon: heartbeat_runs"
    );

    let sandbox = if let Some(ref router) = gw.sandbox_router {
        use moltis_tools::sandbox::SandboxBackendId;
        SandboxGonInfo {
            backend: SandboxBackendId::from_name(router.backend_name()),
            os: std::env::consts::OS,
            // Use resolve_default_image_nowait() to avoid blocking on a
            // sandbox image build — default_image() waits up to 10 minutes
            // for build_complete, which hangs every page request during the
            // initial image build on CI.
            default_image: router.resolve_default_image_nowait().await,
            image_building: router
                .building_flag
                .load(std::sync::atomic::Ordering::Relaxed),
            available_backends: router
                .available_backends()
                .into_iter()
                .map(SandboxBackendId::from_name)
                .collect(),
        }
    } else {
        use moltis_tools::sandbox::SandboxBackendId;
        SandboxGonInfo {
            backend: SandboxBackendId::None,
            os: std::env::consts::OS,
            default_image: moltis_tools::sandbox::DEFAULT_SANDBOX_IMAGE.to_owned(),
            image_building: false,
            available_backends: vec![SandboxBackendId::None],
        }
    };

    tracing::warn!(elapsed_ms = gon_start.elapsed().as_millis(), "gon: sandbox");

    // Fetch agent personas for the gon data.
    let agents: Vec<serde_json::Value> = if let Some(ref store) = gw.services.agent_persona_store {
        store
            .list()
            .await
            .ok()
            .map(|list| {
                list.into_iter()
                    .map(|a| serde_json::to_value(a).unwrap_or_default())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    tracing::warn!(elapsed_ms = gon_start.elapsed().as_millis(), "gon: agents");

    let sessions_recent = build_recent_sessions_snapshot(gw, GON_SESSIONS_RECENT_LIMIT).await;
    tracing::debug!(
        elapsed_ms = gon_start.elapsed().as_millis(),
        "gon: sessions_recent"
    );

    let total_ms = gon_start.elapsed().as_millis();
    if total_ms > 1000 {
        tracing::warn!(elapsed_ms = total_ms, "gon: build_gon_data slow");
    } else {
        tracing::warn!(elapsed_ms = total_ms, "gon: build_gon_data complete");
    }

    let (voice_enabled, stt_enabled, tts_enabled) = voice_status(gw);

    GonData {
        identity,
        version: gw.version.clone(),
        port,
        counts,
        crons,
        cron_status,
        heartbeat_config,
        heartbeat_runs,
        voice_enabled,
        stt_enabled,
        tts_enabled,
        graphql_enabled: cfg!(feature = "graphql"),
        connectors_enabled: cfg!(feature = "connectors"),
        terminal_enabled: gw.config.server.is_terminal_enabled(),
        rpc_timeout_ms: gw.config.server.rpc_timeout_ms,
        reasoning_default: gw.config.chat.reasoning_default,
        git_branch: tokio::task::spawn_blocking(detect_git_branch)
            .await
            .ok()
            .flatten(),
        mem: tokio::task::spawn_blocking(collect_mem_snapshot)
            .await
            .unwrap_or_default(),
        deploy_platform: gw.deploy_platform.clone(),
        channels_offered,
        channel_descriptors,
        channel_storage_db_path: moltis_config::data_dir()
            .join("moltis.db")
            .display()
            .to_string(),
        update,
        sandbox,
        routes: SPA_ROUTES.clone(),
        started_at: *PROCESS_STARTED_AT_MS,
        openclaw_detected: moltis_gateway::server::openclaw_detected_for_ui(),
        claude_detected: moltis_gateway::server::claude_detected_for_ui(),
        codex_detected: moltis_gateway::server::codex_detected_for_ui(),
        exports_detected: moltis_config::data_dir()
            .join("conversation-imports")
            .is_dir(),
        hermes_detected: moltis_gateway::server::hermes_detected_for_ui(),
        sessions_recent,
        agents,
        webhooks,
        webhook_profiles,
        auth_has_password: match gw.credential_store.as_ref() {
            Some(store) => store.has_password().await.unwrap_or(false),
            None => false,
        },
        #[cfg(feature = "vault")]
        vault_status: {
            if let Some(ref vault) = gw.vault {
                match vault.status().await {
                    Ok(s) => format!("{s:?}").to_lowercase(),
                    Err(_) => "error".to_owned(),
                }
            } else {
                "disabled".to_owned()
            }
        },
    }
}

fn load_channels_offered_from_config_path(
    path: &Path,
) -> Result<Vec<String>, moltis_config::Error> {
    moltis_config::loader::load_config(path).map(|config| config.channels.offered)
}

fn resolve_channels_offered(cached_channels_offered: Vec<String>) -> Vec<String> {
    let Some(path) = moltis_config::loader::find_config_file() else {
        return cached_channels_offered;
    };

    match load_channels_offered_from_config_path(&path) {
        Ok(channels_offered) => channels_offered,
        Err(error) => {
            warn!(
                path = %path.display(),
                error = %error,
                "failed to reload channels.offered for gon data, using startup value"
            );
            cached_channels_offered
        },
    }
}

// ── Templates ────────────────────────────────────────────────────────────────

/// Unix epoch (milliseconds) captured once at process startup.
pub(crate) static PROCESS_STARTED_AT_MS: std::sync::LazyLock<u64> =
    std::sync::LazyLock::new(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    });

pub(crate) const SHARE_IMAGE_URL: &str = "https://www.moltis.org/og-social.jpg?v=4";

// Shiki is now bundled by Vite — no CDN URL needed.

#[derive(Clone, Copy)]
pub(crate) enum SpaTemplate {
    Index,
    Login,
    Onboarding,
    SetupRequired,
}

#[derive(Clone, Copy)]
pub(crate) enum ErrorPageKind {
    NotFound,
    InternalServerError,
}

pub(crate) struct ShareMeta {
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) site_name: String,
    pub(crate) image_alt: String,
}

#[derive(Template)]
#[template(path = "index.html", escape = "html")]
struct IndexHtmlTemplate<'a> {
    build_ts: &'a str,
    asset_prefix: &'a str,
    nonce: &'a str,
    gon_json: &'a str,
    share_title: &'a str,
    share_description: &'a str,
    share_site_name: &'a str,
    share_image_url: &'a str,
    share_image_alt: &'a str,
    routes: &'a SpaRoutes,
}

#[derive(Template)]
#[template(path = "login.html", escape = "html")]
struct LoginHtmlTemplate<'a> {
    build_ts: &'a str,
    asset_prefix: &'a str,
    nonce: &'a str,
    page_title: &'a str,
    gon_json: &'a str,
}

#[derive(Template)]
#[template(path = "onboarding.html", escape = "html")]
struct OnboardingHtmlTemplate<'a> {
    build_ts: &'a str,
    asset_prefix: &'a str,
    nonce: &'a str,
    page_title: &'a str,
    gon_json: &'a str,
}

#[derive(Template)]
#[template(path = "setup-required.html", escape = "html")]
struct SetupRequiredHtmlTemplate<'a> {
    asset_prefix: &'a str,
}

#[derive(Template)]
#[template(path = "error.html", escape = "html")]
struct ErrorHtmlTemplate<'a> {
    asset_prefix: &'a str,
    nonce: &'a str,
    page_title: &'a str,
    eyebrow: &'a str,
    message: &'a str,
}

#[derive(serde::Deserialize)]
pub struct ShareAccessQuery {
    #[serde(default)]
    pub k: Option<String>,
}

pub(crate) fn script_safe_json<T: serde::Serialize>(value: &T) -> String {
    let json = match serde_json::to_string(value) {
        Ok(json) => json,
        Err(e) => {
            warn!(error = %e, "failed to serialize gon data for html template");
            "{}".to_owned()
        },
    };
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

pub(crate) fn build_share_meta(identity: &moltis_config::ResolvedIdentity) -> ShareMeta {
    let agent_name = identity_name(identity);
    let user_name = identity
        .user_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());

    let title = match user_name {
        Some(user_name) => format!("{agent_name}: {user_name} AI assistant"),
        None => format!("{agent_name}: AI assistant"),
    };
    let description = match user_name {
        Some(user_name) => format!(
            "{agent_name} is {user_name}'s personal AI assistant. Multi-provider models, tools, memory, sandboxed execution, and channel access in one Rust binary."
        ),
        None => format!(
            "{agent_name} is a personal AI assistant. Multi-provider models, tools, memory, sandboxed execution, and channel access in one Rust binary."
        ),
    };
    let image_alt = format!("{agent_name} - personal AI assistant");

    ShareMeta {
        title,
        description,
        site_name: agent_name.to_owned(),
        image_alt,
    }
}

pub(crate) fn identity_name(identity: &moltis_config::ResolvedIdentity) -> &str {
    let name = identity.name.trim();
    if name.is_empty() {
        "moltis"
    } else {
        name
    }
}

fn build_asset_prefix() -> String {
    if is_dev_assets() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        format!("/assets/v/{ts}/")
    } else {
        static HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(asset_content_hash);
        format!("/assets/v/{}/", *HASH)
    }
}

fn build_nonce() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn insert_standard_headers(response: &mut axum::response::Response, csp: &str) {
    let headers = response.headers_mut();
    if let Ok(val) = "no-cache, no-store".parse() {
        headers.insert(axum::http::header::CACHE_CONTROL, val);
    }
    if let Ok(val) = csp.parse() {
        headers.insert(axum::http::header::CONTENT_SECURITY_POLICY, val);
    }
}

fn trim_route_path(path: &str) -> &str {
    if path.len() > 1 {
        path.trim_end_matches('/')
    } else {
        path
    }
}

fn matches_exact_or_nested(path: &str, base: &str) -> bool {
    path == base
        || path
            .strip_prefix(base)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

pub(crate) fn is_known_spa_route(path: &str) -> bool {
    let path = trim_route_path(path);
    path == "/"
        || matches_exact_or_nested(path, SPA_ROUTES.projects)
        || matches_exact_or_nested(path, SPA_ROUTES.skills)
        || matches_exact_or_nested(path, SPA_ROUTES.chats)
        || matches_exact_or_nested(path, SPA_ROUTES.settings)
        || matches_exact_or_nested(path, SPA_ROUTES.monitoring)
}

pub(crate) fn render_error_page(
    status: StatusCode,
    kind: ErrorPageKind,
    _requested_path: Option<&str>,
) -> axum::response::Response {
    let asset_prefix = build_asset_prefix();
    let nonce = build_nonce();
    let (page_title, eyebrow, message) = match kind {
        ErrorPageKind::NotFound => ("Page not found", "404", "This page could not be found."),
        ErrorPageKind::InternalServerError => (
            "Internal server error",
            "500",
            "Moltis hit an internal error while building this page.",
        ),
    };

    let template = ErrorHtmlTemplate {
        asset_prefix: &asset_prefix,
        nonce: &nonce,
        page_title,
        eyebrow,
        message,
    };

    let body = match template.render() {
        Ok(html) => html,
        Err(error) => {
            warn!(%error, ?status, "failed to render error template");
            format!(
                "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{status} {page_title}</title></head><body><h1>{eyebrow}</h1><p>{message}</p><p><a href=\"/\">Go home</a></p></body></html>",
            )
        },
    };

    let csp = format!(
        "default-src 'self'; \
         script-src 'self' 'nonce-{nonce}'; \
         style-src 'self' 'unsafe-inline'; \
         img-src 'self' data:; \
         font-src 'self'; \
         frame-ancestors 'none'; \
         form-action 'self'; \
         base-uri 'self'; \
         object-src 'none'",
    );

    let mut response = (status, Html(body)).into_response();
    insert_standard_headers(&mut response, &csp);
    response
}

pub(crate) async fn render_spa_template(
    gateway: &GatewayState,
    template: SpaTemplate,
) -> axum::response::Response {
    let build_ts = if is_dev_assets() {
        "dev".to_owned()
    } else {
        asset_content_hash()
    };
    let asset_prefix = build_asset_prefix();
    let nonce = build_nonce();

    let gon =
        match tokio::time::timeout(std::time::Duration::from_secs(10), build_gon_data(gateway))
            .await
        {
            Ok(gon) => gon,
            Err(_) => {
                tracing::error!("build_gon_data timed out after 10s — possible deadlock");
                return render_error_page(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ErrorPageKind::InternalServerError,
                    None,
                );
            },
        };

    let body = match template {
        SpaTemplate::Index => {
            let share_meta = build_share_meta(&gon.identity);
            let gon_json = script_safe_json(&gon);
            let template = IndexHtmlTemplate {
                build_ts: &build_ts,
                asset_prefix: &asset_prefix,
                nonce: &nonce,
                gon_json: &gon_json,
                share_title: &share_meta.title,
                share_description: &share_meta.description,
                share_site_name: &share_meta.site_name,
                share_image_url: SHARE_IMAGE_URL,
                share_image_alt: &share_meta.image_alt,
                routes: &SPA_ROUTES,
            };
            match template.render() {
                Ok(html) => html,
                Err(e) => {
                    warn!(error = %e, "failed to render index template");
                    return render_error_page(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        ErrorPageKind::InternalServerError,
                        None,
                    );
                },
            }
        },
        SpaTemplate::Login => {
            let gon_json = script_safe_json(&gon);
            let page_title = identity_name(&gon.identity).to_owned();
            let template = LoginHtmlTemplate {
                build_ts: &build_ts,
                asset_prefix: &asset_prefix,
                nonce: &nonce,
                page_title: &page_title,
                gon_json: &gon_json,
            };
            match template.render() {
                Ok(html) => html,
                Err(e) => {
                    warn!(error = %e, "failed to render login template");
                    return render_error_page(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        ErrorPageKind::InternalServerError,
                        None,
                    );
                },
            }
        },
        SpaTemplate::Onboarding => {
            let gon_json = script_safe_json(&gon);
            let page_title = format!("{} onboarding", identity_name(&gon.identity));
            let template = OnboardingHtmlTemplate {
                build_ts: &build_ts,
                asset_prefix: &asset_prefix,
                nonce: &nonce,
                page_title: &page_title,
                gon_json: &gon_json,
            };
            match template.render() {
                Ok(html) => html,
                Err(e) => {
                    warn!(error = %e, "failed to render onboarding template");
                    return render_error_page(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        ErrorPageKind::InternalServerError,
                        None,
                    );
                },
            }
        },
        SpaTemplate::SetupRequired => {
            let template = SetupRequiredHtmlTemplate {
                asset_prefix: &asset_prefix,
            };
            match template.render() {
                Ok(html) => html,
                Err(e) => {
                    warn!(error = %e, "failed to render setup-required template");
                    return render_error_page(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        ErrorPageKind::InternalServerError,
                        None,
                    );
                },
            }
        },
    };

    let csp = format!(
        "default-src 'self'; \
         script-src 'self' 'nonce-{nonce}' 'wasm-unsafe-eval'; \
         style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob: https://github.com https://avatars.githubusercontent.com https://clawhub.ai; \
         media-src 'self' blob:; \
         font-src 'self'; \
         connect-src 'self' ws: wss:; \
         frame-ancestors 'none'; \
         form-action 'self'; \
         base-uri 'self'; \
         object-src 'none'",
    );

    let mut response = Html(body).into_response();
    insert_standard_headers(&mut response, &csp);
    response
}

// ── Onboarding helpers ───────────────────────────────────────────────────────

pub(crate) fn should_redirect_to_onboarding(path: &str, onboarded: bool) -> bool {
    !is_onboarding_path(path) && !onboarded
}

pub(crate) fn should_redirect_from_onboarding(onboarded: bool, auth_setup_pending: bool) -> bool {
    onboarded && !auth_setup_pending
}

fn is_onboarding_path(path: &str) -> bool {
    path == "/onboarding" || path == "/onboarding/"
}

pub(crate) async fn onboarding_completed(_gw: &GatewayState) -> bool {
    // Check the onboarded sentinel file directly instead of going through
    // wizard_status() which acquires a std::sync::Mutex and does filesystem
    // I/O — both block the async runtime on low-CPU runners.
    tokio::task::spawn_blocking(|| moltis_config::onboarded_sentinel_path().exists())
        .await
        .unwrap_or(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use {super::*, std::io::Write};

    #[test]
    fn parse_git_branch_filters_defaults() {
        assert_eq!(parse_git_branch("main"), None);
        assert_eq!(parse_git_branch("master"), None);
        assert_eq!(parse_git_branch(""), None);
        assert_eq!(parse_git_branch("  "), None);
        assert_eq!(
            parse_git_branch("feature/foo"),
            Some("feature/foo".to_owned())
        );
    }

    #[test]
    fn script_safe_json_escapes_html() {
        let val = "<script>alert(1)</script>";
        let safe = script_safe_json(&val);
        assert!(!safe.contains('<'));
        assert!(!safe.contains('>'));
    }

    #[test]
    fn recognizes_known_spa_routes() {
        assert!(is_known_spa_route("/"));
        assert!(is_known_spa_route("/projects/123"));
        assert!(is_known_spa_route("/skills/example"));
        assert!(is_known_spa_route("/chats/main"));
        assert!(is_known_spa_route("/settings/providers"));
        assert!(is_known_spa_route("/monitoring/charts"));
        assert!(is_known_spa_route("/skills/"));
        assert!(!is_known_spa_route("/definitely-not-a-route"));
        assert!(!is_known_spa_route("/api/skills"));
    }

    #[test]
    fn setup_required_template_renders_html() {
        let template = SetupRequiredHtmlTemplate {
            asset_prefix: "/assets/v/test123/",
        };
        let html = template.render().unwrap();
        assert!(
            html.contains("<!DOCTYPE html>"),
            "should produce a full HTML document"
        );
        assert!(
            html.contains("First-time setup"),
            "should contain the new setup heading"
        );
        assert!(
            html.contains("setup code"),
            "should mention the one-time setup code"
        );
        assert!(
            html.contains("href=\"/onboarding\""),
            "should link to the onboarding wizard"
        );
        assert!(
            html.contains("/assets/v/test123/"),
            "should interpolate the asset prefix"
        );
    }

    #[test]
    fn mem_snapshot_omits_llama_cpp_when_none() {
        let snapshot = MemSnapshot {
            process: 1,
            local_llama_cpp: None,
            available: 2,
            total: 3,
        };
        let json = serde_json::to_value(snapshot).unwrap();
        assert!(json.get("localLlamaCpp").is_none());
    }

    #[test]
    fn mem_snapshot_includes_llama_cpp_when_present() {
        let snapshot = MemSnapshot {
            process: 1,
            local_llama_cpp: Some(4),
            available: 2,
            total: 3,
        };
        let json = serde_json::to_value(snapshot).unwrap();
        assert_eq!(json.get("localLlamaCpp").and_then(|v| v.as_u64()), Some(4));
    }

    #[test]
    fn onboarding_redirect_waits_for_auth_recovery() {
        assert!(should_redirect_from_onboarding(true, false));
        assert!(!should_redirect_from_onboarding(true, true));
        assert!(!should_redirect_from_onboarding(false, false));
        assert!(!should_redirect_from_onboarding(false, true));
    }

    #[test]
    fn load_channels_offered_from_config_path_reads_matrix_entries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("moltis.toml");
        let mut file = std::fs::File::create(&path).unwrap();
        writeln!(
            file,
            "[channels]\noffered = [\"telegram\", \"matrix\", \"whatsapp\"]"
        )
        .unwrap();

        let offered = load_channels_offered_from_config_path(&path).unwrap();

        assert_eq!(offered, vec![
            "telegram".to_owned(),
            "matrix".to_owned(),
            "whatsapp".to_owned(),
        ]);
    }

    #[test]
    fn spa_templates_include_script_boot_failure_fallback() {
        let index = IndexHtmlTemplate {
            build_ts: "test",
            asset_prefix: "/assets/v/test123/",
            nonce: "test-nonce",
            gon_json: "{}",
            share_title: "moltis",
            share_description: "desc",
            share_site_name: "moltis",
            share_image_url: SHARE_IMAGE_URL,
            share_image_alt: "moltis",
            routes: &SPA_ROUTES,
        }
        .render()
        .unwrap();
        assert!(index.contains("id=\"appLoadErrorBanner\""));
        assert!(index.contains("id=\"appEntryScript\""));
        assert!(index.contains("Failed to load application scripts."));
        assert!(index.contains("script load failed"));
        assert!(index.contains("nonce=\"test-nonce\""));

        let login = LoginHtmlTemplate {
            build_ts: "test",
            asset_prefix: "/assets/v/test123/",
            nonce: "test-nonce",
            page_title: "moltis",
            gon_json: "{}",
        }
        .render()
        .unwrap();
        assert!(login.contains("id=\"appLoadErrorBanner\""));
        assert!(login.contains("id=\"loginEntryScript\""));
        assert!(login.contains("Failed to load application scripts."));

        let onboarding = OnboardingHtmlTemplate {
            build_ts: "test",
            asset_prefix: "/assets/v/test123/",
            nonce: "test-nonce",
            page_title: "moltis onboarding",
            gon_json: "{}",
        }
        .render()
        .unwrap();
        assert!(onboarding.contains("id=\"appLoadErrorBanner\""));
        assert!(onboarding.contains("id=\"onboardingEntryScript\""));
        assert!(onboarding.contains("Failed to load application scripts."));
    }
}
