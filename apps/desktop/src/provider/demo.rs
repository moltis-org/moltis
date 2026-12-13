//! Interactive in-memory Demo Mode backend so users can explore every workspace,
//! streaming ACP chat, tool calls, command approvals, channels, skills, MCP,
//! monitoring sparklines, and settings without starting a `moltis` daemon.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use {
    moltis_client::protocol::{
        chat_event::ChatEventKind,
        client_api::{SessionEvent, SessionEventKind},
    },
    serde::Deserialize,
    serde_json::{Value, json},
};

pub use crate::provider::demo_seed::{seed_provider_state, spawn_demo_chat_turn};

use crate::{
    provider::{demo_fixtures, demo_records::*, demo_seed::demo_event, state::ProviderState},
    sessions::MAIN_SESSION,
};

/// Synthetic server identifier used while Demo Mode is active.
pub const DEMO_SERVER_ID: &str = "demo";

/// Return true if `MOLTIS_DESKTOP_DEMO` requests booting directly into Demo Mode.
#[must_use]
pub fn demo_env_enabled() -> bool {
    std::env::var("MOLTIS_DESKTOP_DEMO")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

/// Stateful in-memory store backing every RPC and REST endpoint in Demo Mode.
pub struct DemoBackend {
    next_id: u64,
    agents: Vec<Agent>,
    agent_files: HashMap<String, HashMap<String, String>>,
    projects: Vec<Project>,
    skills: Vec<Skill>,
    skill_repos: Vec<SkillRepo>,
    skill_categories: Vec<SkillCategory>,
    mcp_servers: Vec<McpServer>,
    mcp_timeout_secs: u64,
    channels: Vec<Channel>,
    channel_senders: Vec<ChannelSender>,
    providers: Vec<Provider>,
    models: Vec<Model>,
    local_models: Vec<LocalModel>,
    cron_jobs: Vec<Job>,
    cron_runs: HashMap<String, Vec<JobRun>>,
    heartbeat: Heartbeat,
    heartbeat_runs: Vec<HeartbeatRun>,
    connectors_accounts: Vec<Account>,
    connectors_datasets: Vec<Dataset>,
    connectors_runs: Vec<SyncRun>,
    webhooks: Vec<Webhook>,
    webhook_deliveries: HashMap<String, Vec<Delivery>>,
    hooks: Vec<Hook>,
    logs: Vec<Log>,
    audit_entries: Vec<AuditEntry>,
    nodes: Vec<Node>,
    pair_requests: Vec<PairRequest>,
    containers: Vec<Container>,
    cached_images: Vec<CachedImage>,
    env_vars: Vec<EnvVar>,
    api_keys: Vec<ApiKey>,
    config_toml: String,
    graphql_enabled: bool,
}

impl Default for DemoBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoBackend {
    #[must_use]
    pub fn new() -> Self {
        let mut agent_files = HashMap::new();
        let mut main_files = HashMap::new();
        main_files.insert(
            "SOUL.md".into(),
            "# Moltis\n\nConcise, reliable personal engineering assistant.\n\n- Prefer verifiable actions over guesswork.\n- Ask before running destructive shell commands.\n- Keep responses crisp with runnable examples.\n".into(),
        );
        main_files.insert(
            "AGENTS.md".into(),
            "# Workspace Rules\n\n- Run tests after edits.\n- Never commit secrets or API tokens.\n- Document user-facing changes alongside code.\n".into(),
        );
        main_files.insert(
            "TOOLS.md".into(),
            "# Available Tooling\n\n- `exec`: sandboxed shell execution (requires approval for mutating commands)\n- `read_file` / `write_file`: workspace inspection & editing\n- `web_search`: live web lookups with SSRF protection\n".into(),
        );
        main_files.insert(
            "MEMORY.md".into(),
            "# Long-Term Memory\n\n- Primary dev machine: Mac Studio (Apple Silicon)\n- Prefers Rust + Moonframe native UI and minimal dependencies\n- Production homelab node: `pi-gateway.lan` via Tailscale\n".into(),
        );
        agent_files.insert("main".into(), main_files);

        let mut rev_files = HashMap::new();
        rev_files.insert(
            "SOUL.md".into(),
            "# Code Reviewer\n\nStrict Rust & security reviewer. Focus on correctness, error handling, deadlocks, and test coverage.\n".into(),
        );
        agent_files.insert("reviewer".into(), rev_files);

        let mut cron_runs = HashMap::new();
        cron_runs.insert("cron-morning".into(), demo_fixtures::cron_runs());

        let mut webhook_deliveries = HashMap::new();
        webhook_deliveries.insert("wh-github".into(), demo_fixtures::webhook_deliveries());

        Self {
            next_id: 200,
            agents: demo_fixtures::agents(),
            agent_files,
            projects: demo_fixtures::projects(),
            skills: demo_fixtures::skills(),
            skill_repos: demo_fixtures::skill_repos(),
            skill_categories: demo_fixtures::skill_categories(),
            mcp_servers: demo_fixtures::mcp_servers(),
            mcp_timeout_secs: 30,
            channels: demo_fixtures::channels(),
            channel_senders: demo_fixtures::channel_senders(),
            providers: demo_fixtures::providers(),
            models: demo_fixtures::models(),
            local_models: demo_fixtures::local_models(),
            cron_jobs: demo_fixtures::cron_jobs(),
            cron_runs,
            heartbeat: demo_fixtures::heartbeat(),
            heartbeat_runs: demo_fixtures::heartbeat_runs(),
            connectors_accounts: demo_fixtures::connectors_accounts(),
            connectors_datasets: demo_fixtures::connectors_datasets(),
            connectors_runs: demo_fixtures::connectors_runs(),
            webhooks: demo_fixtures::webhooks(),
            webhook_deliveries,
            hooks: demo_fixtures::hooks(),
            logs: demo_fixtures::logs(),
            audit_entries: demo_fixtures::audit_entries(),
            nodes: demo_fixtures::nodes(),
            pair_requests: demo_fixtures::pair_requests(),
            containers: demo_fixtures::containers(),
            cached_images: demo_fixtures::cached_images(),
            env_vars: demo_fixtures::env_vars(),
            api_keys: demo_fixtures::api_keys(),
            config_toml: "# Moltis Demo Configuration (changes stay in memory)\n\n[server]\nbind = \"127.0.0.1\"\nport = 58446\ntls = true\n\n[llm]\ndefault_model = \"claude-sonnet-4-5\"\n\n[sandbox]\nbackend = \"docker\"\nnetwork = \"restricted\"\n\n[metrics]\nenabled = true\n".into(),
            graphql_enabled: true,
        }
    }

    fn alloc_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
    }

    /// Populate `ProviderState` with Demo Mode sessions, transcripts, models, and approvals.
    pub fn seed_provider_state(state: &mut ProviderState) {
        seed_provider_state(state);
    }

    /// Handle a generic RPC request in Demo Mode.
    pub fn handle_rpc(
        &mut self,
        state: &Arc<Mutex<ProviderState>>,
        method: &str,
        params: &Value,
    ) -> Result<Value, String> {
        match method {
            // --- Chat & Sessions ---
            "chat.clear" => {
                let key = params
                    .get("sessionKey")
                    .and_then(Value::as_str)
                    .unwrap_or(MAIN_SESSION);
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                let event = demo_event(key, None, ChatEventKind::SessionCleared);
                guard.transcripts.apply(&event);
                guard.sessions.apply_chat_event(&event);
                Ok(json!({ "cleared": true }))
            },
            "chat.compact" => Ok(json!({
                "compacted": true,
                "savedTokens": 6420,
                "summary": "Compacted 4 earlier turns into a concise context summary."
            })),
            "chat.raw_prompt" => Ok(json!({
                "prompt": "You are Moltis (🐙), a personal AI assistant running on Alex's workstation.\nActive model: claude-sonnet-4-5\nTools enabled: exec, read_file, write_file, web_search, mcp:filesystem, mcp:github\n[Demo Mode: synthetic system prompt preview]"
            })),
            "chat.full_context" => Ok(json!({
                "sessionKey": params.get("sessionKey").and_then(Value::as_str).unwrap_or(MAIN_SESSION),
                "model": "claude-sonnet-4-5",
                "tokenUsage": { "currentTotal": 24800, "contextWindow": 200000 },
                "activeSkills": ["rust-review", "github-triage"],
                "mcpServers": ["filesystem", "github"],
                "mode": "demo"
            })),
            "sessions.patch" | "sessions.organize" => {
                let key = params
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or(MAIN_SESSION);
                let label = params.get("label").and_then(Value::as_str).map(Into::into);
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                let pinned = params.get("pinned").and_then(Value::as_bool);
                if let Some(pin) = pinned {
                    guard.sessions.set_pinned(key, pin)?;
                }
                if let Some(archived) = params.get("archived").and_then(Value::as_bool) {
                    guard.sessions.set_archived(key, archived)?;
                }
                if let Some(id) = params.get("projectId").and_then(Value::as_str) {
                    guard.sessions.set_project(key, id)?;
                }
                guard.sessions.apply_session_event(&SessionEvent {
                    kind: SessionEventKind::Patched,
                    session_key: key.into(),
                    label,
                    version: None,
                });
                Ok(json!({ "ok": true, "pinned": pinned }))
            },
            "sessions.fork" => {
                let new_key = self.alloc_id("demo:fork");
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.insert_draft(&new_key);
                guard.transcripts.insert_draft(&new_key);
                guard.sessions.apply_session_event(&SessionEvent {
                    kind: SessionEventKind::Patched,
                    session_key: new_key.clone(),
                    label: Some("Forked Demo Chat".into()),
                    version: None,
                });
                Ok(json!({ "key": new_key, "sessionKey": new_key }))
            },
            "sessions.share.create" => Ok(json!({
                "path": "/share/demo-snapshot-8f3c",
                "token": "demo-snapshot-8f3c"
            })),
            "sessions.search" => {
                let q = params
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                let hits: Vec<Value> = guard
                    .sessions
                    .entries()
                    .iter()
                    .filter(|s| {
                        s.title().to_ascii_lowercase().contains(&q)
                            || s.preview
                                .as_deref()
                                .unwrap_or_default()
                                .to_ascii_lowercase()
                                .contains(&q)
                    })
                    .map(|s| {
                        json!({
                            "sessionKey": s.key,
                            "label": s.title(),
                            "snippet": s.preview.clone().unwrap_or_default(),
                        })
                    })
                    .collect();
                Ok(json!({ "results": hits }))
            },

            // --- Agents ---
            "agents.list" => Ok(json!({ "agents": self.agents })),
            "agents.set_session" => {
                let key = params["session_key"]
                    .as_str()
                    .ok_or("Missing session key")?;
                let agent = params["agent_id"].as_str().ok_or("Missing agent")?;
                if !self.agents.iter().any(|entry| entry.id == agent) {
                    return Err(format!("Unknown agent {agent}"));
                }
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.set_agent(key, agent)?;
                Ok(json!({ "ok": true }))
            },
            "agents.presets_list" => Ok(json!({
                "presets": [
                    { "id": "coder", "name": "Rust Engineer", "description": "Tools + high reasoning + strict test verification" },
                    { "id": "researcher", "name": "Deep Researcher", "description": "Web search + citation synthesis" },
                    { "id": "ops", "name": "Ops Responder", "description": "Read-only diagnostics with explicit exec approvals" }
                ]
            })),
            "modes.list" => Ok(json!({
                "modes": [
                    { "id": "default", "name": "Balanced", "description": "Approve mutating commands; auto-allow read-only tools" },
                    { "id": "plan", "name": "Plan Only", "description": "Inspect and propose plans without modifying files" },
                    { "id": "autonomous", "name": "Autonomous Sandbox", "description": "Execute freely inside Docker sandbox" }
                ]
            })),
            "external_agents.list" => Ok(json!({
                "agents": [
                    { "id": "claude-code", "name": "Claude Code (ACP)", "command": "claude --acp", "available": true },
                    { "id": "codex", "name": "Codex CLI (ACP)", "command": "codex --acp", "available": true }
                ]
            })),
            "agents.create" => {
                let id = params
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| self.alloc_id("agent"), ToString::to_string);
                let agent = Agent {
                    id: id.clone(),
                    name: params["name"].as_str().unwrap_or("New Agent").into(),
                    emoji: params["emoji"].as_str().unwrap_or("🤖").into(),
                    theme: params["theme"].as_str().unwrap_or("slate").into(),
                    description: params["description"]
                        .as_str()
                        .unwrap_or("Custom demo persona")
                        .into(),
                    is_default: false,
                    model: None,
                };
                self.agent_files.entry(id).or_default().insert(
                    "SOUL.md".into(),
                    format!("# {}\n\nCustom demo persona.\n", agent.name),
                );
                let response = json!(agent);
                self.agents.push(agent);
                Ok(response)
            },
            "agents.delete" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.agents.retain(|a| a.id != id);
                Ok(json!({ "deleted": true }))
            },
            "agents.set_default" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                for a in &mut self.agents {
                    a.is_default = a.id == id;
                }
                Ok(json!({ "ok": true }))
            },
            "agents.identity.get" | "agent.identity.get" => {
                let id = params
                    .get("agent_id")
                    .and_then(Value::as_str)
                    .unwrap_or("main");
                let soul = self
                    .agent_files
                    .get(id)
                    .and_then(|m| m.get("SOUL.md"))
                    .cloned()
                    .unwrap_or_default();
                Ok(
                    json!({ "name": "Moltis", "emoji": "🐙", "theme": "ocean", "user_name": "Alex", "soul": soul }),
                )
            },
            "agents.identity.update" => Ok(json!({ "ok": true })),
            "agents.identity.update_soul" => {
                let id = params
                    .get("agent_id")
                    .and_then(Value::as_str)
                    .unwrap_or("main");
                let soul = params
                    .get("soul")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.agent_files
                    .entry(id.into())
                    .or_default()
                    .insert("SOUL.md".into(), soul.into());
                Ok(json!({ "ok": true }))
            },
            "agents.files.list" => {
                let id = params
                    .get("agent_id")
                    .and_then(Value::as_str)
                    .unwrap_or("main");
                let files: Vec<Value> = self
                    .agent_files
                    .get(id)
                    .into_iter()
                    .flat_map(|m| m.iter())
                    .map(|(path, content)| json!({ "path": path, "size": content.len() }))
                    .collect();
                Ok(json!({ "files": files }))
            },
            "agents.files.get" => {
                let id = params
                    .get("agent_id")
                    .and_then(Value::as_str)
                    .unwrap_or("main");
                let path = params
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("SOUL.md");
                let content = self
                    .agent_files
                    .get(id)
                    .and_then(|m| m.get(path))
                    .cloned()
                    .unwrap_or_default();
                Ok(json!({ "path": path, "content": content }))
            },
            "agents.files.set" => {
                let id = params
                    .get("agent_id")
                    .and_then(Value::as_str)
                    .unwrap_or("main");
                let path = params
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or("NOTES.md");
                let content = params
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.agent_files
                    .entry(id.into())
                    .or_default()
                    .insert(path.into(), content.into());
                Ok(json!({ "ok": true }))
            },

            // --- Projects ---
            "projects.list" => Ok(json!({ "projects": self.projects })),
            "projects.detect" => Ok(json!({ "detected": 1, "projects": self.projects })),
            "projects.upsert" => {
                let id = params
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| self.alloc_id("proj"), ToString::to_string);
                let mut entry = Project::deserialize(params).map_err(|e| e.to_string())?;
                entry.id.clone_from(&id);
                self.projects.retain(|p| p.id != id);
                let response = json!(entry);
                self.projects.push(entry);
                Ok(response)
            },
            "projects.delete" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.projects.retain(|p| p.id != id);
                Ok(json!({ "deleted": true }))
            },
            "projects.context" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                Ok(json!({
                    "id": id,
                    "branch": "main",
                    "context": "# Project Context (Demo)\n\nDetected Cargo.toml + git repository.\nRecent commits: 14 in the last 7 days.\nWorkspace docs: AGENTS.md, README.md."
                }))
            },

            // --- Skills ---
            "skills.list" => Ok(json!({ "skills": self.skills })),
            "skills.repos.list" => Ok(json!({ "repos": self.skill_repos })),
            "skills.bundled.categories" => Ok(json!({ "categories": self.skill_categories })),
            "skills.bundled.toggle_category" => {
                let cat = params
                    .get("category")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let enabled = params
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                for c in &mut self.skill_categories {
                    if c.category == cat {
                        c.enabled = enabled;
                    }
                }
                Ok(json!({ "ok": true }))
            },
            "skills.skill.detail" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let found = self
                    .skills
                    .iter()
                    .find(|s| s.name == name)
                    .map(|skill| json!(skill))
                    .unwrap_or_else(
                        || json!({ "name": name, "content": "# Skill\n\nNo details available." }),
                    );
                Ok(found)
            },
            "skills.security.scan" => Ok(json!({
                "ok": true,
                "results": { "mode": "demo", "scanned": self.skills.len(), "findings": [] },
            })),
            "skills.install" | "skills.clawhub.install" => {
                let src = params
                    .get("source")
                    .or_else(|| params.get("reference"))
                    .and_then(Value::as_str)
                    .unwrap_or("custom-skill");
                let name = src.rsplit('/').next().unwrap_or(src);
                self.skills.push(Skill {
                    name: name.into(),
                    description: format!("Installed from {src} (demo)"),
                    source: "clawhub".into(),
                    category: "community".into(),
                    enabled: true,
                    content: format!("# {name}\n\nInstalled in Demo Mode from `{src}`."),
                });
                Ok(json!({ "installed": name }))
            },
            "skills.clawhub.search" => {
                let q = params
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("rust");
                Ok(json!({
                    "results": [
                        { "reference": format!("clawhub/{q}-assistant"), "name": format!("{q}-assistant"), "description": format!("Community workflow skill matching '{q}'"), "downloads": 1840 },
                        { "reference": "clawhub/k8s-troubleshooter", "name": "k8s-troubleshooter", "description": "Inspect pods, events, and rollout diffs safely", "downloads": 3210 }
                    ]
                }))
            },
            "skills.repos.remove" => {
                let src = params
                    .get("source")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.skill_repos.retain(|r| r.source != src);
                Ok(json!({ "ok": true }))
            },
            "skills.repos.unquarantine" | "skills.emergency_disable" => Ok(json!({ "ok": true })),

            // --- MCP ---
            "mcp.list" => Ok(json!({ "servers": self.mcp_servers })),
            "mcp.config.get" => Ok(json!({ "request_timeout_secs": self.mcp_timeout_secs })),
            "mcp.config.update" => {
                if let Some(secs) = params.get("request_timeout_secs").and_then(Value::as_u64) {
                    self.mcp_timeout_secs = secs;
                }
                Ok(json!({ "request_timeout_secs": self.mcp_timeout_secs }))
            },
            "mcp.add" => {
                let mut entry = params.clone();
                if let Some(obj) = entry.as_object_mut() {
                    obj.entry("enabled").or_insert(Value::Bool(true));
                    obj.entry("state")
                        .or_insert(Value::String("running".into()));
                    obj.entry("tool_count").or_insert(json!(3));
                }
                let server = McpServer::deserialize(entry).map_err(|e| e.to_string())?;
                let response = json!(server);
                self.mcp_servers.push(server);
                Ok(response)
            },
            "mcp.enable" | "mcp.disable" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let enable = method == "mcp.enable";
                for s in &mut self.mcp_servers {
                    if s.name == name {
                        s.enabled = enable;
                        s.state = if enable {
                            "running"
                        } else {
                            "stopped"
                        }
                        .into();
                    }
                }
                Ok(json!({ "ok": true }))
            },
            "mcp.restart" => Ok(json!({ "restarted": true })),
            "mcp.remove" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.mcp_servers.retain(|s| s.name != name);
                Ok(json!({ "removed": true }))
            },
            "mcp.tools" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("mcp");
                Ok(json!({
                    "tools": [
                        { "name": format!("{name}.list"), "description": "List available resources" },
                        { "name": format!("{name}.read"), "description": "Read a resource by URI or ID" },
                        { "name": format!("{name}.search"), "description": "Full-text search across workspace items" }
                    ]
                }))
            },

            // --- Channels ---
            "channels.status" => {
                let channels: Vec<_> = self
                    .channels
                    .iter()
                    .map(|channel| {
                        let pending = self
                            .channel_senders
                            .iter()
                            .filter(|sender| {
                                sender.channel_type == channel.channel_type
                                    && sender.account_id == channel.account_id
                                    && sender.otp_pending.is_some()
                            })
                            .count();
                        let mut entry = json!(channel);
                        entry["pending_count"] = json!(pending);
                        entry
                    })
                    .collect();
                Ok(json!({ "channels": channels }))
            },
            "channels.add" | "channels.update" => {
                let ch_type = params
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("telegram");
                let acct = params
                    .get("account_id")
                    .and_then(Value::as_str)
                    .unwrap_or("new-account");
                self.channels
                    .retain(|c| !(c.channel_type == ch_type && c.account_id == acct));
                self.channels.push(Channel {
                    channel_type: ch_type.into(),
                    account_id: acct.into(),
                    status: "connected".into(),
                    connected: true,
                    summary: format!("{ch_type} ({acct}) configured in demo mode"),
                });
                Ok(json!({ "ok": true }))
            },
            "channels.remove" => {
                let ch_type = params
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let acct = params
                    .get("account_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.channels
                    .retain(|c| !(c.channel_type == ch_type && c.account_id == acct));
                Ok(json!({ "ok": true }))
            },
            "channels.retry_ownership" => Ok(json!({ "ok": true })),
            "channels.senders.list" => {
                let senders: Vec<_> = self
                    .channel_senders
                    .iter()
                    .filter(|sender| {
                        Some(sender.channel_type.as_str()) == params["type"].as_str()
                            && Some(sender.account_id.as_str()) == params["account_id"].as_str()
                    })
                    .collect();
                Ok(json!({ "senders": senders }))
            },
            "channels.senders.approve" | "channels.senders.deny" => {
                let sid = params
                    .get("peer_id")
                    .or_else(|| params.get("identifier"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let allowed = method == "channels.senders.approve";
                for s in &mut self.channel_senders {
                    if (s.peer_id == sid
                        || s.username
                            .as_deref()
                            .is_some_and(|username| username.eq_ignore_ascii_case(sid)))
                        && Some(s.channel_type.as_str()) == params["type"].as_str()
                        && Some(s.account_id.as_str()) == params["account_id"].as_str()
                    {
                        s.allowed = allowed;
                        s.otp_pending = None;
                    }
                }
                Ok(json!({ "ok": true }))
            },

            // --- Providers & Models ---
            "providers.available" => Ok(json!({ "providers": self.providers })),
            "models.list_all" => Ok(json!({ "models": self.models })),
            "providers.local.status" => Ok(
                json!({ "available": true, "backend": "llama.cpp (Metal)", "gpu": "Apple Silicon Unified Memory" }),
            ),
            "providers.local.models" => Ok(json!({ "models": self.local_models })),
            "providers.save_key" => {
                let prov = params
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                for p in &mut self.providers {
                    if p.name == prov {
                        p.configured = true;
                    }
                }
                Ok(json!({ "saved": true }))
            },
            "providers.remove_key" => {
                let prov = params
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                for p in &mut self.providers {
                    if p.name == prov {
                        p.configured = false;
                    }
                }
                Ok(json!({ "removed": true }))
            },
            "providers.add_custom" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("custom-llm");
                self.providers.push(Provider {
                    name: name.into(),
                    display_name: name.into(),
                    configured: true,
                    auth_type: "api-key".into(),
                    default_base_url: params["baseUrl"]
                        .as_str()
                        .unwrap_or("https://api.example.com/v1")
                        .into(),
                });
                Ok(json!({ "added": true }))
            },
            "providers.oauth.start" => Ok(json!({ "alreadyAuthenticated": true })),
            "models.enable" | "models.disable" => {
                let id = params
                    .get("modelId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let disable = method == "models.disable";
                for m in &mut self.models {
                    if m.id == id {
                        m.disabled = disable;
                    }
                }
                Ok(json!({ "ok": true }))
            },
            "models.test" => Ok(json!({ "ok": true, "latencyMs": 284, "reply": "pong (demo)" })),
            "models.detect_supported" => Ok(json!({ "detected": self.models.len() })),
            "providers.local.search_hf" => {
                let q = params
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("qwen");
                Ok(json!({
                    "results": [
                        { "id": format!("bartowski/{q}-14B-Instruct-GGUF"), "downloads": 84200, "likes": 312 },
                        { "id": format!("unsloth/{q}-7B-GGUF"), "downloads": 41900, "likes": 178 }
                    ]
                }))
            },

            // --- Crons & Heartbeat ---
            "cron.status" => Ok(json!({ "running": true, "jobs": self.cron_jobs.len() })),
            "cron.list" => Ok(json!({ "jobs": self.cron_jobs })),
            "cron.add" => {
                let id = self.alloc_id("cron");
                let mut entry = params
                    .as_object()
                    .ok_or("Expected cron job fields")?
                    .clone();
                entry.insert("id".into(), json!(id));
                let job = Job::deserialize(Value::Object(entry)).map_err(|e| e.to_string())?;
                let response = json!(job);
                self.cron_jobs.push(job);
                Ok(response)
            },
            "cron.update" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                let patch = params["patch"].as_object().ok_or("Missing job patch")?;
                let job = self
                    .cron_jobs
                    .iter_mut()
                    .find(|job| job.id == id)
                    .ok_or("Unknown job")?;
                apply_patch(job, patch)?;
                Ok(json!({ "ok": true }))
            },
            "cron.run" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                let run_id = self.alloc_id("run");
                self.cron_runs
                    .entry(id.into())
                    .or_default()
                    .insert(0, JobRun {
                        id: run_id.clone(),
                        status: "ok".into(),
                        started_at: "Just now".into(),
                        duration_ms: 1480,
                        summary: "Manual demo run succeeded.".into(),
                    });
                Ok(json!({ "ok": true, "runId": run_id }))
            },
            "cron.runs" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                Ok(json!({ "runs": self.cron_runs.get(id).cloned().unwrap_or_default() }))
            },
            "cron.remove" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.cron_jobs.retain(|j| j.id != id);
                Ok(json!({ "ok": true }))
            },
            "heartbeat.status" => Ok(json!(self.heartbeat)),
            "heartbeat.runs" => Ok(json!({ "runs": self.heartbeat_runs })),
            "heartbeat.update" => {
                let patch = params.as_object().ok_or("Missing heartbeat settings")?;
                apply_patch(&mut self.heartbeat, patch)?;
                Ok(json!(self.heartbeat))
            },
            "heartbeat.run" => {
                let id = self.alloc_id("hb");
                self.heartbeat_runs.insert(0, HeartbeatRun {
                    id,
                    at: "Just now".into(),
                    status: "ok".into(),
                    note: "Manual heartbeat tick healthy.".into(),
                });
                Ok(json!({ "ok": true }))
            },

            // --- Connectors ---
            "connectors.available" => Ok(json!({
                "connectors": [
                    { "kind": "caldav", "name": "CalDAV" },
                    { "kind": "gmail", "name": "Gmail" },
                    { "kind": "himalaya", "name": "Himalaya" }
                ]
            })),
            "connectors.accounts.list" => Ok(json!({ "accounts": self.connectors_accounts })),
            "connectors.datasets.list" => Ok(json!({ "datasets": self.connectors_datasets })),
            "connectors.accounts.add" => {
                let name = params["name"].as_str().ok_or("Missing account name")?;
                let kind = params["kind"].as_str().ok_or("Missing connector kind")?;
                let id = self.alloc_id("account");
                let account = Account {
                    id,
                    name: Some(name.into()),
                    kind: Some(kind.into()),
                    ..Default::default()
                };
                let response = json!(account);
                self.connectors_accounts.push(account);
                Ok(response)
            },
            "connectors.runs.list" => {
                let dataset = params["datasetId"].as_str().ok_or("Missing datasetId")?;
                let runs: Vec<_> = self
                    .connectors_runs
                    .iter()
                    .filter(|run| run.dataset_id == dataset)
                    .collect();
                Ok(json!({ "runs": runs }))
            },
            "connectors.accounts.test" => {
                Ok(json!({ "ok": true, "message": "Connection healthy (demo)" }))
            },
            "connectors.accounts.remove" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.connectors_accounts.retain(|a| a.id != id);
                Ok(json!({ "ok": true }))
            },
            "connectors.datasets.sync" => {
                let id = self.alloc_id("crun");
                self.connectors_runs.insert(0, SyncRun {
                    id,
                    dataset_id: params["id"].as_str().ok_or("Missing dataset id")?.into(),
                    dataset: "Manual Sync".into(),
                    status: "ok".into(),
                    items: 9,
                    started_at: "Just now".into(),
                    duration_ms: 620,
                });
                Ok(json!({ "ok": true }))
            },
            "connectors.datasets.remove" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.connectors_datasets.retain(|d| d.id != id);
                Ok(json!({ "ok": true }))
            },

            // --- Webhooks ---
            "webhooks.list" => Ok(json!({ "webhooks": self.webhooks })),
            "webhooks.profiles" => {
                Ok(json!({ "profiles": ["github", "stripe", "linear", "generic"] }))
            },
            "webhooks.create" => {
                let id = self.alloc_id("wh");
                let entry = Webhook {
                    endpoint: format!("/api/webhooks/{id}"),
                    id,
                    name: params["name"].as_str().unwrap_or("New Webhook").into(),
                    description: params["description"].as_str().unwrap_or_default().into(),
                    auth_mode: params
                        .get("authMode")
                        .or_else(|| params.get("auth_mode"))
                        .and_then(Value::as_str)
                        .unwrap_or("bearer")
                        .into(),
                    enabled: true,
                    deliveries_count: 0,
                };
                let response = json!(entry);
                self.webhooks.push(entry);
                Ok(response)
            },
            "webhooks.update" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                let enabled = params.pointer("/patch/enabled").and_then(Value::as_bool);
                for w in &mut self.webhooks {
                    if w.id == id
                        && let Some(en) = enabled
                    {
                        w.enabled = en;
                    }
                }
                Ok(json!({ "ok": true }))
            },
            "webhooks.delete" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.webhooks.retain(|w| w.id != id);
                Ok(json!({ "ok": true }))
            },
            "webhooks.deliveries" => {
                let id = params
                    .get("webhookId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                Ok(
                    json!({ "deliveries": self.webhook_deliveries.get(id).cloned().unwrap_or_default() }),
                )
            },

            // --- Hooks ---
            "hooks.list" => Ok(json!({ "hooks": self.hooks })),
            "hooks.reload" => Ok(json!({ "reloaded": self.hooks.len() })),
            "hooks.enable" | "hooks.disable" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let enable = method == "hooks.enable";
                for h in &mut self.hooks {
                    if h.name == name {
                        h.enabled = enable;
                    }
                }
                Ok(json!({ "ok": true }))
            },
            "hooks.save" => {
                let name = params["name"].as_str().ok_or("Missing hook name")?;
                let content = params["content"].as_str().ok_or("Missing hook content")?;
                let hook = self
                    .hooks
                    .iter_mut()
                    .find(|hook| hook.name == name)
                    .ok_or("Unknown hook")?;
                hook.body = content.into();
                Ok(json!({ "saved": true }))
            },

            // --- Monitoring, Logs, Audit, Nodes, Settings ---
            "usage.status" => Ok(json!({ "period": "30d", "requests": 1428, "tokens": 4_820_400 })),
            "usage.cost" => Ok(json!({
                "total_usd": 14.82,
                "by_provider": {
                    "anthropic": { "input_tokens": 2_410_000, "output_tokens": 620_000, "completions": 912 },
                    "openai": { "input_tokens": 1_180_000, "output_tokens": 310_400, "completions": 384 },
                    "ollama (local)": { "input_tokens": 240_000, "output_tokens": 60_000, "completions": 132 }
                }
            })),
            "logs.list" => Ok(json!({ "entries": self.logs })),
            "logs.status" => Ok(json!({ "level": "info", "buffered": self.logs.len() })),
            "network.audit.list" => Ok(json!({ "entries": self.audit_entries })),
            "network.audit.stats" => {
                Ok(json!({ "total": self.audit_entries.len(), "allowed": 3, "blocked": 1 }))
            },
            "node.list" => Ok(json!({ "nodes": self.nodes })),
            "node.pairing.status" => Ok(json!({ "enabled": true })),
            "node.pair.list" => Ok(json!(self.pair_requests)),
            "node.pair.approve" | "node.pair.reject" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                if method.ends_with("approve")
                    && let Some(req) = self.pair_requests.iter().find(|r| r.id == id)
                {
                    self.nodes.push(Node {
                        id: id.into(),
                        name: req.device_name.clone(),
                        platform: req.platform.clone(),
                        status: "online".into(),
                        version: "20261206.01".into(),
                        last_seen: "just paired".into(),
                    });
                }
                self.pair_requests.retain(|r| r.id != id);
                Ok(json!({ "ok": true }))
            },
            "device.token.revoke" => {
                let id = params
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.nodes.retain(|n| n.id != id);
                Ok(json!({ "ok": true }))
            },
            "memory.status" => Ok(
                json!({ "files": 12, "chunks": 384, "embeddings": "text-embedding-3-small", "indexed_at": "5m ago" }),
            ),
            "memory.search" => {
                let q = params.get("query").and_then(Value::as_str).unwrap_or("");
                Ok(json!({
                    "results": [
                        { "file": "MEMORY.md", "score": 0.94, "snippet": format!("Matched '{q}': Primary dev machine Mac Studio; prefers Rust + Moonframe native UI.") },
                        { "file": "memory/2026-12-05.md", "score": 0.87, "snippet": "Enabled Tailscale MagicDNS for pi-gateway.lan." }
                    ]
                }))
            },
            "tts.status" => {
                Ok(json!({ "enabled": true, "provider": "elevenlabs", "voice": "Rachel" }))
            },
            "stt.status" => {
                Ok(json!({ "enabled": true, "provider": "whisper-local", "model": "base.en" }))
            },
            "graphql.config.get" => {
                Ok(json!({ "enabled": self.graphql_enabled, "endpoint": "/graphql" }))
            },
            "graphql.config.set" => {
                if let Some(en) = params.get("enabled").and_then(Value::as_bool) {
                    self.graphql_enabled = en;
                }
                Ok(json!({ "enabled": self.graphql_enabled }))
            },
            "instrumentation.status" => {
                Ok(json!({ "tracing": true, "metrics": true, "otlp_endpoint": "none" }))
            },

            _ => Ok(json!({ "ok": true, "demo": true, "method": method })),
        }
    }

    /// Handle a generic REST `/api/*` request in Demo Mode.
    pub fn handle_http(&mut self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        match (method, path) {
            ("GET", "/api/skills") => (200, json!({ "skills": self.skills })),
            ("GET", "/api/metrics") => (
                200,
                json!({
                    "categories": {
                        "llm": { "completions_total": 1428, "input_tokens": 3_830_000, "output_tokens": 990_400, "errors": 2,
                            "by_provider": {
                                "anthropic": { "input_tokens": 2_410_000, "output_tokens": 620_000, "completions": 912 },
                                "openai": { "input_tokens": 1_180_000, "output_tokens": 310_400, "completions": 384 },
                                "ollama": { "input_tokens": 240_000, "output_tokens": 60_000, "completions": 132 }
                            }
                        },
                        "tools": { "total": 618, "errors": 1 },
                        "session": { "active": 4 }
                    }
                }),
            ),
            ("GET", "/api/metrics/history") => {
                let series = [
                    (18, 42_000),
                    (24, 58_000),
                    (31, 79_000),
                    (27, 64_000),
                    (45, 112_000),
                    (52, 134_000),
                    (39, 98_000),
                    (61, 155_000),
                    (48, 121_000),
                    (74, 189_000),
                    (66, 162_000),
                    (83, 210_000),
                    (71, 178_000),
                    (92, 240_000),
                    (88, 224_000),
                    (64, 165_000),
                    (79, 198_000),
                    (95, 252_000),
                ];
                let points: Vec<Value> = series
                    .iter()
                    .enumerate()
                    .map(|(i, (reqs, toks))| {
                        json!({ "ts": i, "llm_completions": reqs, "llm_input_tokens": toks * 3 / 4, "llm_output_tokens": toks / 4 })
                    })
                    .collect();
                (200, json!({ "points": points }))
            },
            ("GET", "/api/sandbox/containers") => (200, json!({ "containers": self.containers })),
            ("GET", "/api/images/cached") => (200, json!({ "images": self.cached_images })),
            ("GET", "/api/sandbox/disk-usage") => (
                200,
                json!({ "containers_mb": 412, "images_mb": 1024, "total_mb": 1436 }),
            ),
            ("POST", "/api/sandbox/containers/clean") => {
                self.containers.clear();
                (200, json!({ "cleaned": true }))
            },
            ("POST", "/api/sandbox/daemon/restart") => (200, json!({ "restarted": true })),
            ("DELETE", "/api/images/cached") => {
                self.cached_images.clear();
                (200, json!({ "pruned": true }))
            },
            ("GET", "/api/env") => (200, json!({ "env_vars": self.env_vars })),
            ("POST", "/api/env") => {
                let key = body
                    .and_then(|b| b.get("key"))
                    .and_then(Value::as_str)
                    .unwrap_or("NEW_VAR");
                let id = self.alloc_id("env");
                self.env_vars.push(EnvVar {
                    id,
                    key: key.into(),
                    masked_value: "••••••••".into(),
                    updated_at: "Just now".into(),
                });
                (200, json!({ "saved": true }))
            },
            ("GET", "/api/auth/status") => (
                200,
                json!({ "has_password": true, "passkeys_count": 1, "api_keys_count": self.api_keys.len() }),
            ),
            ("GET", "/api/auth/api-keys") => (200, json!({ "api_keys": self.api_keys })),
            ("POST", "/api/auth/api-keys") => {
                let id = self.alloc_id("key");
                let label = body
                    .and_then(|b| b.get("label"))
                    .and_then(Value::as_str)
                    .unwrap_or("Demo Key");
                let raw = format!("mk_demo_{id}_secret_preview");
                self.api_keys.push(ApiKey {
                    id: id.clone(),
                    label: label.into(),
                    prefix: "mk_demo_new".into(),
                    scopes: ["operator.read", "operator.write", "operator.approvals"]
                        .map(String::from)
                        .into(),
                    created_at: "Just now".into(),
                });
                (200, json!({ "key": raw, "id": id }))
            },
            ("GET", "/api/tailscale/status") => (
                200,
                json!({ "connected": true, "mode": "serve", "hostname": "mac-studio.tail-demo.ts.net" }),
            ),
            ("GET", "/api/netbird/status") => (200, json!({ "connected": false })),
            ("GET", "/api/ngrok/status") => (200, json!({ "connected": false })),
            ("GET", "/api/cloudflare-tunnel/status") => (200, json!({ "connected": false })),
            ("GET", "/api/config") => (200, json!({ "toml": self.config_toml })),
            ("POST", "/api/config/validate") => (200, json!({ "valid": true, "warnings": [] })),
            ("POST", "/api/config") => {
                if let Some(toml) = body.and_then(|b| b.get("toml")).and_then(Value::as_str) {
                    self.config_toml = toml.into();
                }
                (200, json!({ "saved": true }))
            },
            ("POST", "/api/restart") => (200, json!({ "restarted": true })),
            _ if method == "DELETE" && path.starts_with("/api/env/") => {
                let id = path.trim_start_matches("/api/env/");
                self.env_vars.retain(|e| e.id != id);
                (200, json!({ "deleted": true }))
            },
            _ if method == "DELETE" && path.starts_with("/api/auth/api-keys/") => {
                let id = path.trim_start_matches("/api/auth/api-keys/");
                self.api_keys.retain(|k| k.id != id);
                (200, json!({ "revoked": true }))
            },
            _ if method == "POST" && path.starts_with("/api/sandbox/containers/") => {
                (200, json!({ "ok": true }))
            },
            _ if method == "DELETE" && path.starts_with("/api/sandbox/containers/") => {
                let id = path.trim_start_matches("/api/sandbox/containers/");
                self.containers.retain(|c| c.id != id);
                (200, json!({ "deleted": true }))
            },
            _ => (200, json!({ "ok": true, "demo": true, "path": path })),
        }
    }
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use {
        crate::{
            mode::AppMode,
            provider::{demo::DemoBackend, state::ProviderState},
        },
        serde_json::json,
        std::sync::{Arc, Mutex},
    };

    #[test]
    fn sidebar_project_move_archive_and_pending_counts() -> Result<(), String> {
        let mut backend = DemoBackend::new();
        let mut seeded = ProviderState::new(AppMode::RemoteAssistant);
        DemoBackend::seed_provider_state(&mut seeded);
        let state = Arc::new(Mutex::new(seeded));
        let key = "demo:rust-review";
        backend.handle_rpc(
            &state,
            "sessions.patch",
            &json!({"key":key,"projectId":"proj-homelab"}),
        )?;
        backend.handle_rpc(
            &state,
            "sessions.patch",
            &json!({"key":key,"archived":true}),
        )?;
        {
            let guard = state.lock().unwrap_or_else(|e| e.into_inner());
            assert!(!guard.sessions.entries().iter().any(|s| s.key == key));
            let [item] = guard.sessions.archived() else {
                return Err("expected one archived chat".into());
            };
            assert_eq!(item.project_id.as_deref(), Some("proj-homelab"));
        }
        backend.handle_rpc(
            &state,
            "sessions.patch",
            &json!({"key":key,"archived":false}),
        )?;
        backend.handle_rpc(&state, "sessions.patch", &json!({"key":key,"projectId":""}))?;
        let guard = state.lock().unwrap_or_else(|e| e.into_inner());
        assert!(guard.sessions.archived().is_empty());
        assert!(
            guard
                .sessions
                .entries()
                .iter()
                .any(|s| s.key == key && s.project_id.is_none())
        );
        drop(guard);

        let status = backend.handle_rpc(&state, "channels.status", &json!({}))?;
        let telegram = &status["channels"][0];
        assert_eq!(telegram["pending_count"], 1);
        assert!(telegram.get("otp_pending").is_none());
        let selector = json!({"type":telegram["type"], "account_id":telegram["account_id"]});
        let senders = backend.handle_rpc(&state, "channels.senders.list", &selector)?;
        let mut approval = selector;
        let pending = senders["senders"]
            .as_array()
            .and_then(|rows| rows.iter().find(|sender| sender["otp_pending"].is_object()))
            .ok_or("missing pending sender")?;
        approval["peer_id"] = pending["peer_id"].clone();
        backend.handle_rpc(&state, "channels.senders.approve", &approval)?;
        let status = backend.handle_rpc(&state, "channels.status", &json!({}))?;
        assert_eq!(status["channels"][0]["pending_count"], 0);
        Ok(())
    }

    #[test]
    fn typed_demo_records_preserve_rpc_fields_and_reject_invalid_updates() {
        let mut backend = DemoBackend::new();
        let state = Arc::new(Mutex::new(ProviderState::new(AppMode::RemoteAssistant)));
        let project = json!({"id":"demo","directory":"~/src","label":"Example","auto_worktree":true,"code_index_enabled":false,"created_at":1,"updated_at":2});
        assert_eq!(
            backend
                .handle_rpc(&state, "projects.upsert", &project)
                .unwrap(),
            project
        );
        let installed = backend
            .handle_rpc(
                &state,
                "mcp.add",
                &json!({"name":"local", "transport":"stdio", "command":"example"}),
            )
            .unwrap();
        assert_eq!(installed["enabled"], true);
        assert_eq!(installed["state"], "running");
        let before = backend.handle_rpc(&state, "cron.list", &json!({})).unwrap();
        assert!(
            backend
                .handle_rpc(
                    &state,
                    "cron.update",
                    &json!({"id":"cron-morning", "patch":{"name":"Changed","enabled":"invalid"}})
                )
                .is_err()
        );
        assert_eq!(
            backend.handle_rpc(&state, "cron.list", &json!({})).unwrap(),
            before
        );
        assert!(backend.handle_rpc(&state, "cron.add", &json!([])).is_err());
    }

    #[test]
    fn composer_agent_switch_only_updates_the_requested_demo_session() {
        let mut backend = DemoBackend::new();
        let state = Arc::new(Mutex::new(ProviderState::new(AppMode::RemoteAssistant)));
        DemoBackend::seed_provider_state(&mut state.lock().unwrap());
        let switch = |key: &str, agent: &str| json!({"session_key": key, "agent_id": agent});
        backend
            .handle_rpc(
                &state,
                "agents.set_session",
                &switch("demo:rust-review", "ops"),
            )
            .unwrap();
        assert!(
            backend
                .handle_rpc(&state, "agents.set_session", &switch("main", "unknown"))
                .is_err()
        );
        assert!(
            backend
                .handle_rpc(&state, "agents.set_session", &switch("missing", "ops"))
                .is_err()
        );
        let guard = state.lock().unwrap();
        assert_eq!(
            guard.sessions.selected_entry().unwrap().agent_id.as_deref(),
            Some("main")
        );
        let review = guard
            .sessions
            .entries()
            .iter()
            .find(|entry| entry.key == "demo:rust-review")
            .unwrap();
        assert_eq!(review.agent_id.as_deref(), Some("ops"));
    }

    #[test]
    fn demo_backend_handles_core_rpcs_and_http() {
        let mut backend = DemoBackend::new();
        let state = Arc::new(Mutex::new(ProviderState::new(AppMode::RemoteAssistant)));
        {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            DemoBackend::seed_provider_state(&mut guard);
            assert!(guard.demo);
            assert!(guard.is_connected());
            assert_eq!(guard.sessions.entries().len(), 4);
            assert_eq!(guard.approvals.len(), 1);
        }

        let agents = backend
            .handle_rpc(&state, "agents.list", &json!({}))
            .unwrap();
        assert_eq!(agents["agents"].as_array().unwrap().len(), 3);

        let channels = backend
            .handle_rpc(&state, "channels.status", &json!({}))
            .unwrap();
        let channel = &channels["channels"][0];
        let mut selector = json!({ "type": channel["type"], "account_id": channel["account_id"] });
        let senders = backend
            .handle_rpc(&state, "channels.senders.list", &selector)
            .unwrap();
        let pending = senders["senders"]
            .as_array()
            .unwrap()
            .iter()
            .find(|sender| sender["otp_pending"]["code"].is_string())
            .unwrap();
        let username = pending["username"].as_str().unwrap();
        let peer = pending["peer_id"].as_str().unwrap();
        selector["identifier"] = json!(username);
        let mut approval = selector.clone();
        approval["peer_id"] = json!(peer);
        for (method, params, allowed) in [
            ("channels.senders.approve", &approval, true),
            ("channels.senders.deny", &selector, false),
        ] {
            backend.handle_rpc(&state, method, params).unwrap();
            let senders = backend
                .handle_rpc(&state, "channels.senders.list", &selector)
                .unwrap();
            assert!(
                senders["senders"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|sender| sender["peer_id"] == peer
                        && sender["allowed"] == allowed
                        && sender["otp_pending"].is_null())
            );
        }

        let account = backend
            .handle_rpc(
                &state,
                "connectors.accounts.add",
                &json!({"kind":"caldav","name":"Work","password":"demo-only"}),
            )
            .unwrap();
        assert_eq!(account["name"], "Work");
        assert!(account.get("password").is_none());
        let runs = backend
            .handle_rpc(
                &state,
                "connectors.runs.list",
                &json!({"datasetId":"ds-prs"}),
            )
            .unwrap();
        assert_eq!(runs["runs"].as_array().unwrap().len(), 1);
        assert!(
            backend
                .handle_rpc(&state, "connectors.runs.list", &json!({}))
                .is_err()
        );
        backend
            .handle_rpc(
                &state,
                "hooks.save",
                &json!({"name":"memory-sync","content":"Edited instructions"}),
            )
            .unwrap();
        assert!(
            backend
                .handle_rpc(
                    &state,
                    "hooks.save",
                    &json!({"name":"unknown","content":"test"})
                )
                .is_err()
        );
        let hooks = backend
            .handle_rpc(&state, "hooks.list", &json!({}))
            .unwrap();
        assert!(
            hooks["hooks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|hook| hook["body"] == "Edited instructions")
        );
        let (_, keys) = backend.handle_http("GET", "/api/auth/api-keys", None);
        assert!(keys["api_keys"].is_array());

        let (status, metrics) = backend.handle_http("GET", "/api/metrics", None);
        assert_eq!(status, 200);
        assert_eq!(metrics["categories"]["llm"]["completions_total"], 1428);

        let (status, history) = backend.handle_http("GET", "/api/metrics/history", None);
        assert_eq!(status, 200);
        assert!(history["points"].as_array().unwrap().len() >= 10);
    }
}
