//! Snapshot state of the `moltis` native provider published to Luau as `app.moltis`.

#[cfg(feature = "local-daemon")]
use std::time::Instant;
use std::{collections::HashMap, path::PathBuf};

use {
    moltis_client::{
        Endpoint, SecretString,
        auth::AuthStatus,
        protocol::client_api::{AgentIdentity, ContextTokenUsage, ExecApprovalRequest, ModelEntry},
    },
    serde::Serialize,
    serde_json::{Value, json},
};

use crate::{
    chat_view::{ProjectInput, project},
    history::TranscriptCache,
    mode::AppMode,
    servers::{ServerKind, ServerProfile, ServerStore},
    sessions::Sessions,
};

/// Where the active server connection currently stands.
#[derive(Debug, Clone)]
pub enum ConnectionPhase {
    /// No server selected yet (e.g. Remote Assistant with no saved servers).
    Onboarding,
    Connecting {
        attempt: u32,
    },
    Connected,
    Reconnecting {
        reason: String,
        retry_in_ms: u64,
    },
    NeedsLogin {
        reason: String,
        status: Option<AuthStatus>,
        busy: bool,
        error: Option<String>,
    },
    UntrustedCertificate {
        server_id: String,
        generation: u64,
        fingerprint: String,
        changed: bool,
    },
    #[cfg(feature = "local-daemon")]
    LocalNotRunning {
        moltis_path: Option<PathBuf>,
        starting: bool,
        error: Option<String>,
    },
    Failed {
        reason: String,
    },
}

/// A daemon discovered on the LAN via mDNS (`_moltis._tcp`).
#[derive(Debug, Clone, Serialize)]
pub struct NearbyServer {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub port: u16,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
struct ServerSummary {
    id: String,
    name: String,
    address: String,
    is_local: bool,
    kind: &'static str,
}

impl From<&ServerProfile> for ServerSummary {
    fn from(profile: &ServerProfile) -> Self {
        let kind = match &profile.kind {
            ServerKind::Direct { .. } => "direct",
            #[cfg(feature = "ssh")]
            ServerKind::Ssh { .. } => "ssh",
        };
        Self {
            id: profile.id.clone(),
            name: profile.name.clone(),
            address: profile.address(),
            is_local: profile.is_local(),
            kind,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct SessionSummary {
    key: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    preview: Option<String>,
    updated_at: u64,
    elapsed_seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pinned: Option<bool>,
    replying: bool,
    unread: bool,
    message_count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent_id: Option<String>,
}

/// Complete mutable state of the Moltis provider.
pub struct ProviderState {
    pub mode: AppMode,
    pub demo: bool,
    pub store: ServerStore,
    pub active: Option<ServerProfile>,
    pub phase: ConnectionPhase,
    pub connected_once: bool,
    pub auto_started: bool,
    #[cfg(feature = "local-daemon")]
    pub local_starting_until: Option<Instant>,
    pub endpoint: Option<Endpoint>,
    pub api_key: Option<SecretString>,
    pub daemon_version: Option<String>,
    pub reinstall: bool,
    pub outdated: Option<(String, String)>,
    pub guest: crate::provider::guest::Guest,
    pub sessions: Sessions,
    pub transcripts: TranscriptCache,
    /// None until the first successful model listing for this server.
    pub models: Option<Vec<ModelEntry>>,
    pub model_revision: u64,
    pub projects_revision: u64,
    pub external_agents: crate::provider::external_agents::AgentUpdates,
    pub active_model: Option<String>,
    pub contexts: HashMap<String, ContextTokenUsage>,
    pub voice_player: Result<PathBuf, &'static str>,
    pub voice_enabled: bool,
    pub feedback_enabled: bool,
    pub identity: Option<AgentIdentity>,
    pub local_setup: bool,
    pub approvals: Vec<ExecApprovalRequest>,
    pub auto_accept: bool,
    pub nearby: Vec<NearbyServer>,
    pub scanning_nearby: bool,
    pub seq: u64,
    pub generation: u64,
    pub data_epoch: u64,
    pub(crate) cloud_tickets: crate::provider::cloud::Tickets,
    pub toast: Option<String>,
}

impl ProviderState {
    #[must_use]
    pub fn new(mode: AppMode) -> Self {
        let store = ServerStore::load(ServerStore::default_path());
        let active = initial_server(mode, &store);
        let phase = if active.is_some() {
            ConnectionPhase::Connecting { attempt: 1 }
        } else {
            ConnectionPhase::Onboarding
        };
        Self {
            mode,
            demo: false,
            store,
            active,
            phase,
            connected_once: false,
            auto_started: false,
            #[cfg(feature = "local-daemon")]
            local_starting_until: None,
            endpoint: None,
            api_key: None,
            daemon_version: None,
            reinstall: false,
            outdated: None,
            guest: Default::default(),
            sessions: Sessions::default(),
            transcripts: TranscriptCache::default(),
            models: None,
            model_revision: 0,
            projects_revision: 0,
            external_agents: Default::default(),
            active_model: None,
            contexts: HashMap::new(),
            voice_player: crate::provider::voice::find_player(),
            voice_enabled: false,
            feedback_enabled: false,
            identity: None,
            local_setup: false,
            approvals: Vec::new(),
            auto_accept: false,
            nearby: Vec::new(),
            scanning_nearby: false,
            seq: 0,
            generation: 0,
            data_epoch: 0,
            cloud_tickets: Default::default(),
            toast: None,
        }
    }

    pub fn apply_models(&mut self, revision: u64, models: Vec<ModelEntry>) {
        if self.model_revision != revision {
            return;
        }
        if self.active_model.is_none() {
            self.active_model = crate::models::default_model_id(&models);
        }
        self.models = Some(models);
    }

    pub fn invalidate_data(&mut self) {
        self.data_epoch += 1;
        self.voice_enabled = false;
        self.feedback_enabled = false;
        self.cloud_tickets = Default::default();
        self.external_agents.clear();
        self.transcripts.invalidate();
    }

    pub fn reset_for_server_switch(&mut self) {
        self.generation += 1;
        self.phase = ConnectionPhase::Onboarding;
        self.demo = false;
        self.auto_accept = false;
        self.invalidate_data();
        self.connected_once = false;
        self.auto_started = false;
        #[cfg(feature = "local-daemon")]
        {
            self.local_starting_until = None;
        }
        self.endpoint = None;
        self.api_key = None;
        self.daemon_version = None;
        self.reinstall = false;
        self.outdated = None;
        self.guest = Default::default();
        self.sessions = Sessions::default();
        self.transcripts = TranscriptCache::default();
        self.models = None;
        self.active_model = None;
        self.contexts.clear();
        self.identity = None;
        self.local_setup = false;
        self.approvals.clear();
    }

    pub fn certificate_prompt_matches(
        &self,
        server_id: &str,
        generation: u64,
        fingerprint: &str,
    ) -> bool {
        let ConnectionPhase::UntrustedCertificate {
            server_id: shown_server,
            generation: shown_generation,
            fingerprint: shown_fingerprint,
            ..
        } = &self.phase
        else {
            return false;
        };
        generation == self.generation
            && generation == *shown_generation
            && server_id == shown_server
            && fingerprint == shown_fingerprint
    }

    #[must_use]
    pub fn is_connected(&self) -> bool {
        matches!(self.phase, ConnectionPhase::Connected)
    }

    pub fn can_start_desktop(&self) -> bool {
        #[cfg(all(target_os = "macos", feature = "local-daemon"))]
        {
            self.mode.allows_local_daemon()
                && !self.demo
                && (matches!(self.phase, ConnectionPhase::NeedsLogin { busy: false, .. })
                    || (self.is_connected()
                        && !self.local_setup
                        && matches!(
                            crate::servers::desktop_dir()
                                .join("moltis.toml")
                                .try_exists(),
                            Ok(false)
                        )))
                && self.active.as_ref().is_some_and(|profile| {
                    profile.id == crate::servers::LOCAL_ID && profile.is_local()
                })
                && crate::local_daemon::bundled_daemon().is_some()
        }
        #[cfg(not(all(target_os = "macos", feature = "local-daemon")))]
        false
    }

    /// Build the JSON snapshot published to Luau as `app.moltis`.
    #[must_use]
    pub fn snapshot(&mut self) -> Value {
        let guest = crate::provider::guest::snapshot(self);
        let connected = self.is_connected();
        let reconnecting = matches!(self.phase, ConnectionPhase::Reconnecting { .. });

        let mut servers: Vec<ServerSummary> = Vec::new();
        #[cfg(feature = "local-daemon")]
        if self.mode.allows_local_daemon()
            && let Some(local) = ServerProfile::local()
        {
            servers.push(ServerSummary::from(&local));
        }
        #[cfg(all(target_os = "macos", feature = "local-daemon"))]
        if self.mode.allows_local_daemon()
            && crate::servers::desktop_dir().join("moltis.toml").is_file()
            && let Some(profile) = ServerProfile::discover(crate::servers::DESKTOP_ID)
        {
            servers.push(ServerSummary::from(&profile));
        }
        for profile in self.store.servers() {
            servers.push(ServerSummary::from(profile));
        }

        let now = time::OffsetDateTime::now_utc() - time::OffsetDateTime::UNIX_EPOCH;
        let now_ms = u64::try_from(now.whole_milliseconds()).unwrap_or_default();
        let sessions: Vec<SessionSummary> = self
            .sessions
            .entries()
            .iter()
            .map(|entry| SessionSummary {
                key: entry.key.clone(),
                title: if entry.message_count == 0 && entry.title() == entry.key {
                    "New chat".into()
                } else {
                    entry.title().to_owned()
                },
                preview: entry.preview.clone(),
                updated_at: entry.updated_at,
                elapsed_seconds: std::time::Duration::from_millis(
                    now_ms.saturating_sub(entry.updated_at),
                )
                .as_secs(),
                project_id: entry.project_id.clone(),
                pinned: entry.pinned,
                replying: entry.replying,
                unread: entry.has_unread(),
                message_count: entry.message_count,
                model: entry.model.clone(),
                agent_id: entry.agent_id.clone(),
            })
            .collect();

        let selected_key = self
            .sessions
            .selected()
            .unwrap_or(crate::sessions::MAIN_SESSION)
            .to_string();
        let active_chat = project(&ProjectInput {
            generation: self.generation,
            epoch: self.data_epoch,
            feedback: self.feedback_enabled,
            voice: self.voice_enabled,
            player_error: self.voice_player.as_ref().err().copied(),
            session_key: &selected_key,
            connected,
            reconnecting,
            transcript: self.transcripts.get(&selected_key),
            models: self.models.as_deref().unwrap_or_default(),
            active_model: self.active_model.as_deref(),
            context: self.contexts.get(&selected_key).copied(),
            identity: self.identity.as_ref(),
            approvals: &self.approvals,
            auto_accept: self.auto_accept,
        });

        let phase_json = match &self.phase {
            ConnectionPhase::Onboarding => json!({ "kind": "onboarding" }),
            ConnectionPhase::Connecting { attempt } => json!({
                "kind": "connecting",
                "attempt": attempt,
            }),
            ConnectionPhase::Connected => json!({ "kind": "connected" }),
            ConnectionPhase::Reconnecting {
                reason,
                retry_in_ms,
            } => json!({
                "kind": "reconnecting",
                "reason": reason,
                "retry_in_ms": retry_in_ms,
            }),
            ConnectionPhase::NeedsLogin {
                reason,
                status,
                busy,
                error,
            } => json!({
                "kind": "needs_login",
                "reason": reason,
                "status": status,
                "busy": busy,
                "error": error,
            }),
            ConnectionPhase::UntrustedCertificate {
                server_id,
                generation,
                fingerprint,
                changed,
            } => json!({
                "kind": "untrusted_cert",
                "server_id": server_id,
                "generation": generation,
                "fingerprint": fingerprint,
                "changed": changed,
            }),
            #[cfg(feature = "local-daemon")]
            ConnectionPhase::LocalNotRunning {
                moltis_path,
                starting,
                error,
            } => json!({
                "kind": "local_not_running",
                "moltis_path": moltis_path.as_ref().map(|p| p.display().to_string()),
                "can_install": moltis_path.is_some(),
                "starting": starting,
                "error": error,
            }),
            ConnectionPhase::Failed { reason } => json!({
                "kind": "failed",
                "reason": reason,
            }),
        };

        let outdated_json = self
            .outdated
            .as_ref()
            .map(|(running, bundled)| json!({ "running": running, "bundled": bundled }));

        let identity_json = self.identity.as_ref().map(|id| {
            json!({
                "name": id.name,
                "emoji": id.emoji,
                "owner_name": id.user_name,
            })
        });

        let web_url = self
            .endpoint
            .as_ref()
            .map(|ep| ep.base_url().as_str().trim_end_matches('/').to_string());

        use sha2::{Digest, Sha256};
        let mut chat_instance_id = format!("{:x}", Sha256::digest(selected_key.as_bytes()));
        chat_instance_id.truncate(32);
        let selected_session_info = sessions.iter().find(|s| s.key == selected_key).cloned();

        let active_server = if self.demo {
            Some(ServerSummary {
                id: crate::provider::demo::DEMO_SERVER_ID.into(),
                name: "Demo Workspace".into(),
                address: "in-memory demo".into(),
                is_local: false,
                kind: "demo",
            })
        } else {
            self.active.as_ref().map(ServerSummary::from)
        };

        json!({
            "mode": self.mode.as_str(),
            "generation": self.generation,
            "data_epoch": self.data_epoch,
            "projects_revision": self.projects_revision,
            "external_agents_changed": self.external_agents.to_json(),
            "demo": self.demo,
            "allows_local": self.mode.allows_local_daemon(),
            "can_start_desktop": self.can_start_desktop(),
            "supports_ssh": cfg!(feature = "ssh"),
            "supports_mdns": cfg!(feature = "mdns"),
            "connected": connected,
            "phase": phase_json,
            "active_server": active_server,
            "servers": servers,
            "nearby": self.nearby,
            "scanning_nearby": self.scanning_nearby,
            "daemon_version": self.daemon_version,
            "outdated": outdated_json,
            "reinstall": self.reinstall,
            "web_url": web_url,
            "identity": identity_json,
            "local_setup": connected && !self.demo && self.local_setup,
            "guest": guest,
            "sessions": sessions,
            "archived_sessions": self.sessions.archived().iter().map(|entry|
                json!({"key": entry.key, "title": entry.title()})).collect::<Vec<_>>(),
            "selected_session": selected_key,
            "selected_session_info": selected_session_info,
            "active_chat": active_chat,
            "chat_instance_id": chat_instance_id,
            "models": self.models,
            "active_model": self.active_model,
            "approvals_count": self.approvals.len(),
            "approvals": self.approvals,
            "toast": self.toast,
        })
    }
}

/// Pick the initial server profile on launch.
fn initial_server(mode: AppMode, store: &ServerStore) -> Option<ServerProfile> {
    if let Some(last_id) = store.last_used() {
        if crate::servers::builtin(last_id) {
            #[cfg(feature = "local-daemon")]
            if mode.allows_local_daemon() {
                return ServerProfile::discover(last_id);
            }
        } else if let Some(saved) = store.get(last_id) {
            return Some(saved.clone());
        }
    }
    #[cfg(feature = "local-daemon")]
    if mode.allows_local_daemon() {
        return ServerProfile::local();
    }
    let _ = mode;
    store.servers().first().cloned()
}

#[cfg(test)]
mod tests {
    use crate::{
        mode::AppMode,
        provider::{
            demo::DemoBackend,
            state::{ConnectionPhase, ProviderState},
        },
    };

    #[test]
    fn certificate_trust_requires_the_displayed_server_generation_and_fingerprint() {
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        state.generation = 2;
        state.phase = ConnectionPhase::UntrustedCertificate {
            server_id: "home".into(),
            generation: 2,
            fingerprint: "AB:CD".into(),
            changed: false,
        };
        assert!(state.certificate_prompt_matches("home", 2, "AB:CD"));
        assert!(!state.certificate_prompt_matches("work", 2, "AB:CD"));
        assert!(!state.certificate_prompt_matches("home", 1, "AB:CD"));
        assert!(!state.certificate_prompt_matches("home", 2, "12:34"));
        state.reset_for_server_switch();
        assert!(!state.certificate_prompt_matches("home", 2, "AB:CD"));
    }

    #[test]
    fn switching_from_demo_clears_demo_routing_and_automatic_approval() {
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        DemoBackend::seed_provider_state(&mut state);
        state.auto_accept = true;
        state.reset_for_server_switch();
        assert!(!state.demo);
        assert!(!state.auto_accept);
        assert!(state.approvals.is_empty());
    }
}
