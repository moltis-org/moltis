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
    serde_json::{Value, json},
};

pub use crate::provider::demo_seed::{seed_provider_state, spawn_demo_chat_turn};

use crate::{
    provider::{demo_seed::demo_event, state::ProviderState},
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
    agents: Vec<Value>,
    agent_files: HashMap<String, HashMap<String, String>>,
    projects: Vec<Value>,
    skills: Vec<Value>,
    skill_repos: Vec<Value>,
    skill_categories: Vec<Value>,
    mcp_servers: Vec<Value>,
    mcp_timeout_secs: u64,
    channels: Vec<Value>,
    channel_senders: Vec<Value>,
    providers: Vec<Value>,
    models: Vec<Value>,
    local_models: Vec<Value>,
    cron_jobs: Vec<Value>,
    cron_runs: HashMap<String, Vec<Value>>,
    heartbeat: Value,
    heartbeat_runs: Vec<Value>,
    connectors_accounts: Vec<Value>,
    connectors_datasets: Vec<Value>,
    connectors_runs: Vec<Value>,
    webhooks: Vec<Value>,
    webhook_deliveries: HashMap<String, Vec<Value>>,
    hooks: Vec<Value>,
    logs: Vec<Value>,
    audit_entries: Vec<Value>,
    nodes: Vec<Value>,
    pair_requests: Vec<Value>,
    containers: Vec<Value>,
    cached_images: Vec<Value>,
    env_vars: Vec<Value>,
    api_keys: Vec<Value>,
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
        cron_runs.insert(
            "cron-morning".into(),
            vec![
                json!({ "id": "run-102", "status": "ok", "startedAt": "Today 08:00", "durationMs": 4210, "summary": "Delivered 4 PR updates and 2 calendar reminders to Telegram." }),
                json!({ "id": "run-101", "status": "ok", "startedAt": "Yesterday 08:00", "durationMs": 3890, "summary": "All systems nominal; 1 dependency alert flagged." }),
            ],
        );

        let mut webhook_deliveries = HashMap::new();
        webhook_deliveries.insert(
            "wh-github".into(),
            vec![
                json!({ "id": "del-1", "status": "processed", "statusCode": 200, "receivedAt": "12m ago", "event": "pull_request.opened", "summary": "Triaged PR #418 (desktop moonframe) and posted review checklist." }),
                json!({ "id": "del-2", "status": "processed", "statusCode": 200, "receivedAt": "2h ago", "event": "workflow_run.completed", "summary": "CI green on main (6/6 jobs)." }),
            ],
        );

        Self {
            next_id: 200,
            agents: vec![
                json!({ "id": "main", "name": "Moltis", "emoji": "🐙", "theme": "ocean", "is_default": true, "model": "claude-sonnet-4-5", "description": "General personal assistant & daily driver" }),
                json!({ "id": "reviewer", "name": "Code Reviewer", "emoji": "🔍", "theme": "amber", "is_default": false, "model": "claude-opus-4-5", "description": "Deep Rust, security, and architecture reviews" }),
                json!({ "id": "ops", "name": "Homelab Ops", "emoji": "🛡️", "theme": "emerald", "is_default": false, "model": "gpt-5.2", "description": "Infrastructure monitoring, Docker sandboxes, and backups" }),
            ],
            agent_files,
            projects: vec![
                json!({ "id": "proj-moltis", "label": "moltis", "directory": "~/code/moltis", "system_prompt": "Rust workspace for the Moltis personal AI gateway and native Moonframe desktop client.", "auto_worktree": true, "teardown_command": "cargo check" }),
                json!({ "id": "proj-moonframe", "label": "moonframe", "directory": "~/code/moonframe", "system_prompt": "Declarative GPUI + Luau desktop application framework.", "auto_worktree": false }),
                json!({ "id": "proj-homelab", "label": "homelab-infra", "directory": "~/code/homelab-infra", "system_prompt": "Docker Compose, Tailscale ACLs, and WireGuard configs.", "auto_worktree": false }),
            ],
            skills: vec![
                json!({ "name": "rust-review", "description": "Audit Rust crates for unwrap(), lock safety, and idiomatic patterns.", "source": "bundled", "category": "engineering", "enabled": true, "content": "# Rust Review Skill\n\nChecks for panics, `Mutex<()>` misuse, blocking calls in async code, and missing tests." }),
                json!({ "name": "github-triage", "description": "Summarize open issues, label PRs, and draft release notes.", "source": "bundled", "category": "productivity", "enabled": true, "content": "# GitHub Triage\n\nUses the GitHub MCP server to inspect PR diffs, CI status, and review comments." }),
                json!({ "name": "docker-sandbox", "description": "Build and troubleshoot isolated sandbox container images.", "source": "bundled", "category": "devops", "enabled": true, "content": "# Docker Sandbox\n\nHelpers for inspecting running sandbox containers and pruning stale image caches." }),
                json!({ "name": "sql-optimizer", "description": "Analyze SQLite/Postgres EXPLAIN plans and suggest indexes.", "source": "personal", "category": "engineering", "enabled": true, "content": "# SQL Optimizer\n\nRuns `EXPLAIN QUERY PLAN` and flags full table scans." }),
            ],
            skill_repos: vec![
                json!({ "source": "https://github.com/moltis-org/official-skills", "skills_count": 14, "quarantined": false, "updated_at": "2h ago" }),
            ],
            skill_categories: vec![
                json!({ "category": "engineering", "enabled": true, "count": 6 }),
                json!({ "category": "productivity", "enabled": true, "count": 5 }),
                json!({ "category": "devops", "enabled": true, "count": 4 }),
            ],
            mcp_servers: vec![
                json!({ "name": "filesystem", "transport": "stdio", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "~/code"], "enabled": true, "state": "running", "tool_count": 5 }),
                json!({ "name": "github", "transport": "stdio", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github"], "enabled": true, "state": "running", "tool_count": 8 }),
                json!({ "name": "postgres-ro", "transport": "sse", "url": "https://db-mcp.internal/sse", "enabled": false, "state": "stopped", "tool_count": 3 }),
            ],
            mcp_timeout_secs: 30,
            channels: vec![
                json!({ "type": "telegram", "account_id": "main-bot", "status": "connected", "connected": true, "summary": "@moltis_demo_bot · DM policy: allowlist" }),
                json!({ "type": "discord", "account_id": "eng-guild", "status": "connected", "connected": true, "summary": "Moltis Bot · 3 channels active" }),
                json!({ "type": "slack", "account_id": "workspace", "status": "paused", "connected": false, "summary": "Socket Mode paused" }),
            ],
            channel_senders: vec![
                json!({ "type": "telegram", "account_id": "main-bot", "peer_id": "tg:8841209", "sender_name": "Alex (Owner)", "allowed": true, "last_seen": "2m ago" }),
                json!({ "type": "telegram", "account_id": "main-bot", "peer_id": "tg:4410293", "username": "demo-sender", "sender_name": "@sarah_dev", "allowed": false, "otp_pending": { "code": "482-915" }, "last_seen": "4m ago" }),
                json!({ "type": "discord", "account_id": "eng-guild", "peer_id": "dc:9912041", "sender_name": "ops-bot", "allowed": false, "otp_pending": { "code": "731-044" }, "last_seen": "19m ago" }),
            ],
            providers: vec![
                json!({ "name": "anthropic", "displayName": "Anthropic", "configured": true, "authType": "api-key", "defaultBaseUrl": "https://api.anthropic.com" }),
                json!({ "name": "openai", "displayName": "OpenAI", "configured": true, "authType": "api-key", "defaultBaseUrl": "https://api.openai.com/v1" }),
                json!({ "name": "github-copilot", "displayName": "GitHub Copilot", "configured": false, "authType": "oauth", "defaultBaseUrl": "https://api.githubcopilot.com" }),
                json!({ "name": "ollama", "displayName": "Ollama (Local)", "configured": true, "authType": "api-key", "defaultBaseUrl": "http://localhost:11434" }),
                json!({ "name": "openrouter", "displayName": "OpenRouter", "configured": false, "authType": "api-key", "defaultBaseUrl": "https://openrouter.ai/api/v1" }),
            ],
            models: vec![
                json!({ "id": "claude-sonnet-4-5", "displayName": "Claude Sonnet 4.5", "provider": "anthropic", "disabled": false, "supportsTools": true, "supportsReasoning": true, "supportsVision": true }),
                json!({ "id": "claude-opus-4-5", "displayName": "Claude Opus 4.5", "provider": "anthropic", "disabled": false, "supportsTools": true, "supportsReasoning": true, "supportsVision": true }),
                json!({ "id": "gpt-5.2", "displayName": "GPT-5.2", "provider": "openai", "disabled": false, "supportsTools": true, "supportsReasoning": true, "supportsVision": true }),
                json!({ "id": "o4-mini", "displayName": "o4-mini", "provider": "openai", "disabled": false, "supportsTools": true, "supportsReasoning": true, "supportsVision": false }),
                json!({ "id": "llama-3.3-70b-local", "displayName": "Llama 3.3 70B (Local)", "provider": "ollama", "disabled": false, "supportsTools": true, "supportsReasoning": false, "supportsVision": false }),
            ],
            local_models: vec![
                json!({ "id": "qwen2.5-coder-14b-q4", "name": "Qwen 2.5 Coder 14B Q4_K_M", "size_gb": 8.9, "downloaded": true }),
                json!({ "id": "llama-3.3-70b-q4", "name": "Llama 3.3 70B Instruct Q4", "size_gb": 42.1, "downloaded": false }),
            ],
            cron_jobs: vec![
                json!({ "id": "cron-morning", "name": "Morning Engineering Digest", "schedule": {"kind":"cron", "expr":"0 8 * * 1-5"}, "enabled": true, "lastRun": "Today 08:00", "lastStatus": "ok", "payload": {"kind":"agentTurn", "message":"Summarize open PRs, overnight CI failures, and today's calendar."}, "sessionTarget":"isolated" }),
                json!({ "id": "cron-audit", "name": "Weekly Cargo Dependency Audit", "schedule": {"kind":"cron", "expr":"0 9 * * 1"}, "enabled": true, "lastRun": "Mon 09:00", "lastStatus": "ok", "payload": {"kind":"agentTurn", "message":"Run cargo audit and report any security advisories."}, "sessionTarget":"isolated" }),
                json!({ "id": "cron-backup", "name": "Nightly Memory Snapshot", "schedule": {"kind":"cron", "expr":"30 2 * * *"}, "enabled": false, "lastRun": "3d ago", "lastStatus": "ok", "payload": {"kind":"agentTurn", "message":"Verify ~/.moltis/moltis.db backup integrity."}, "sessionTarget":"isolated" }),
            ],
            cron_runs,
            heartbeat: json!({ "enabled": true, "interval_mins": 30, "active_hours": "08:00-22:00", "last_tick": "14m ago", "deliver_to": "telegram:main-bot" }),
            heartbeat_runs: vec![
                json!({ "id": "hb-3", "at": "14m ago", "status": "ok", "note": "No urgent alerts; 0 failed jobs." }),
                json!({ "id": "hb-2", "at": "44m ago", "status": "ok", "note": "Notified user of completed release build." }),
            ],
            connectors_accounts: vec![
                json!({ "id": "acc-gh", "provider": "github", "label": "github.com/moltis-org", "status": "connected", "last_sync": "8m ago" }),
                json!({ "id": "acc-lin", "provider": "linear", "label": "Moltis Engineering", "status": "connected", "last_sync": "22m ago" }),
            ],
            connectors_datasets: vec![
                json!({ "id": "ds-prs", "account_id": "acc-gh", "name": "Pull Requests & Issues", "records": 412, "status": "synced", "last_sync": "8m ago" }),
                json!({ "id": "ds-cyc", "account_id": "acc-lin", "name": "Active Cycle Tasks", "records": 38, "status": "synced", "last_sync": "22m ago" }),
            ],
            connectors_runs: vec![
                json!({ "id": "crun-1", "datasetId": "ds-prs", "dataset": "Pull Requests & Issues", "status": "ok", "items": 14, "started_at": "8m ago", "duration_ms": 1420 }),
                json!({ "id": "crun-2", "datasetId": "ds-cyc", "dataset": "Active Cycle Tasks", "status": "ok", "items": 5, "started_at": "22m ago", "duration_ms": 830 }),
            ],
            webhooks: vec![
                json!({ "id": "wh-github", "name": "GitHub PR Events", "description": "Auto-triage new PRs and failed workflows", "auth_mode": "hmac-sha256", "enabled": true, "endpoint": "/api/webhooks/wh-github", "deliveries_count": 48 }),
                json!({ "id": "wh-alerts", "name": "Grafana Homelab Alerts", "description": "Forward critical host alerts to Ops agent", "auth_mode": "bearer", "enabled": true, "endpoint": "/api/webhooks/wh-alerts", "deliveries_count": 12 }),
            ],
            webhook_deliveries,
            hooks: vec![
                json!({ "name": "secret-guard", "source": "user", "body": "# secret-guard", "event": "before_tool_call", "enabled": true, "description": "Blocks shell commands or writes containing unredacted API keys." }),
                json!({ "name": "memory-sync", "source": "user", "body": "# memory-sync", "event": "after_chat_final", "enabled": true, "description": "Extracts durable user preferences into MEMORY.md." }),
                json!({ "name": "pr-notify", "source": "user", "body": "# pr-notify", "event": "after_cron_run", "enabled": false, "description": "Cross-posts cron summaries to Slack #releases." }),
            ],
            logs: vec![
                json!({ "ts": "16:38:42", "level": "INFO", "target": "moltis_gateway::ws", "message": "Demo client connected (protocol v4, scopes: read/write/approvals/admin)" }),
                json!({ "ts": "16:37:19", "level": "INFO", "target": "moltis_channels::telegram", "message": "Bot @moltis_demo_bot polling healthy (latency 42ms)" }),
                json!({ "ts": "16:35:04", "level": "WARN", "target": "moltis_tools::exec", "message": "Command requires approval: `docker system prune --volumes -f`" }),
                json!({ "ts": "16:31:50", "level": "DEBUG", "target": "moltis_mcp::stdio", "message": "Server `github` responded to tools/list with 8 tools in 18ms" }),
                json!({ "ts": "16:28:11", "level": "INFO", "target": "moltis_cron::runner", "message": "Heartbeat check completed: all subsystems healthy" }),
            ],
            audit_entries: vec![
                json!({ "ts": "16:38:10", "domain": "api.anthropic.com", "method": "POST", "decision": "allowed", "reason": "configured LLM provider", "agent": "Moltis" }),
                json!({ "ts": "16:36:44", "domain": "api.github.com", "method": "GET", "decision": "allowed", "reason": "MCP github server", "agent": "Code Reviewer" }),
                json!({ "ts": "16:34:02", "domain": "169.254.169.254", "method": "GET", "decision": "blocked", "reason": "SSRF link-local protection", "agent": "Moltis" }),
                json!({ "ts": "16:30:18", "domain": "docs.rs", "method": "GET", "decision": "allowed", "reason": "web_fetch public HTTPS", "agent": "Moltis" }),
            ],
            nodes: vec![
                json!({ "id": "node-mac", "name": "Mac Studio (Local)", "platform": "macos-arm64", "status": "online", "version": "20261206.01", "last_seen": "now" }),
                json!({ "id": "node-pi", "name": "pi-gateway.lan", "platform": "linux-aarch64", "status": "online", "version": "20261206.01", "last_seen": "12s ago" }),
            ],
            pair_requests: vec![
                json!({ "id": "pair-ipad", "device_name": "Alex's iPad Pro", "platform": "iOS", "fingerprint": "SHA256:9f2c:4e1a:88b0:c3d1", "requested_at": "3m ago" }),
            ],
            containers: vec![
                json!({ "id": "ctr-rust-01", "name": "moltis-sandbox-rust", "image": "moltis/sandbox:rust-1.99", "status": "running", "memory_mb": 412, "cpu_pct": 1.8 }),
                json!({ "id": "ctr-py-02", "name": "moltis-sandbox-py", "image": "moltis/sandbox:py313", "status": "exited", "memory_mb": 0, "cpu_pct": 0.0 }),
            ],
            cached_images: vec![
                json!({ "tag": "moltis/sandbox:rust-1.99", "size_mb": 684, "created": "2d ago" }),
                json!({ "tag": "moltis/sandbox:py313", "size_mb": 340, "created": "5d ago" }),
            ],
            env_vars: vec![
                json!({ "id": "env-1", "key": "GITHUB_ORG", "masked_value": "molt****", "updated_at": "2d ago" }),
                json!({ "id": "env-2", "key": "LINEAR_TEAM_ID", "masked_value": "ENG-****", "updated_at": "5d ago" }),
            ],
            api_keys: vec![
                json!({ "id": "key-desktop", "label": "Moltis Desktop (Mac Studio)", "prefix": "mk_demo_9a2f", "scopes": ["operator.read", "operator.write", "operator.approvals", "operator.admin"], "created_at": "Today" }),
                json!({ "id": "key-cli", "label": "moltis-ctl (Laptop)", "prefix": "mk_demo_4c10", "scopes": ["operator.read", "operator.write"], "created_at": "4d ago" }),
            ],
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
            "sessions.patch" => {
                let key = params
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or(MAIN_SESSION);
                let label = params.get("label").and_then(Value::as_str).map(Into::into);
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.apply_session_event(&SessionEvent {
                    kind: SessionEventKind::Patched,
                    session_key: key.into(),
                    label,
                    version: None,
                });
                Ok(json!({ "ok": true }))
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
            "agents.set_session" => Ok(json!({ "ok": true })),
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
                let entry = json!({
                    "id": id,
                    "name": params.get("name").and_then(Value::as_str).unwrap_or("New Agent"),
                    "emoji": params.get("emoji").and_then(Value::as_str).unwrap_or("🤖"),
                    "theme": params.get("theme").and_then(Value::as_str).unwrap_or("slate"),
                    "description": params.get("description").and_then(Value::as_str).unwrap_or("Custom demo persona"),
                    "is_default": false,
                });
                self.agents.push(entry.clone());
                self.agent_files.entry(id.clone()).or_default().insert(
                    "SOUL.md".into(),
                    format!(
                        "# {}\n\nCustom demo persona.\n",
                        entry["name"].as_str().unwrap_or("Agent")
                    ),
                );
                Ok(entry)
            },
            "agents.delete" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.agents
                    .retain(|a| a.get("id").and_then(Value::as_str) != Some(id));
                Ok(json!({ "deleted": true }))
            },
            "agents.set_default" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                for a in &mut self.agents {
                    if let Some(obj) = a.as_object_mut() {
                        obj.insert(
                            "is_default".into(),
                            Value::Bool(obj.get("id").and_then(Value::as_str) == Some(id)),
                        );
                    }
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
                let mut entry = params.clone();
                if let Some(obj) = entry.as_object_mut() {
                    obj.insert("id".into(), Value::String(id.clone()));
                }
                self.projects
                    .retain(|p| p.get("id").and_then(Value::as_str) != Some(id.as_str()));
                self.projects.push(entry.clone());
                Ok(entry)
            },
            "projects.delete" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.projects
                    .retain(|p| p.get("id").and_then(Value::as_str) != Some(id));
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
                    if c.get("category").and_then(Value::as_str) == Some(cat)
                        && let Some(obj) = c.as_object_mut()
                    {
                        obj.insert("enabled".into(), Value::Bool(enabled));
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
                    .find(|s| s.get("name").and_then(Value::as_str) == Some(name))
                    .cloned()
                    .unwrap_or_else(
                        || json!({ "name": name, "content": "# Skill\n\nNo details available." }),
                    );
                Ok(found)
            },
            "skills.security.scan" => Ok(json!({
                "status": "clean",
                "scanned": self.skills.len(),
                "findings": [],
                "summary": "All installed skills passed static prompt & command hygiene checks."
            })),
            "skills.install" | "skills.clawhub.install" => {
                let src = params
                    .get("source")
                    .or_else(|| params.get("reference"))
                    .and_then(Value::as_str)
                    .unwrap_or("custom-skill");
                let name = src.rsplit('/').next().unwrap_or(src);
                self.skills.push(json!({
                    "name": name,
                    "description": format!("Installed from {src} (demo)"),
                    "source": "clawhub",
                    "category": "community",
                    "enabled": true,
                    "content": format!("# {name}\n\nInstalled in Demo Mode from `{src}`."),
                }));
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
                self.skill_repos
                    .retain(|r| r.get("source").and_then(Value::as_str) != Some(src));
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
                self.mcp_servers.push(entry.clone());
                Ok(entry)
            },
            "mcp.enable" | "mcp.disable" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let enable = method == "mcp.enable";
                for s in &mut self.mcp_servers {
                    if s.get("name").and_then(Value::as_str) == Some(name)
                        && let Some(obj) = s.as_object_mut()
                    {
                        obj.insert("enabled".into(), Value::Bool(enable));
                        obj.insert(
                            "state".into(),
                            Value::String(
                                if enable {
                                    "running"
                                } else {
                                    "stopped"
                                }
                                .into(),
                            ),
                        );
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
                self.mcp_servers
                    .retain(|s| s.get("name").and_then(Value::as_str) != Some(name));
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
            "channels.status" => Ok(json!({ "channels": self.channels })),
            "channels.add" | "channels.update" => {
                let ch_type = params
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("telegram");
                let acct = params
                    .get("account_id")
                    .and_then(Value::as_str)
                    .unwrap_or("new-account");
                self.channels.retain(|c| {
                    !(c.get("type").and_then(Value::as_str) == Some(ch_type)
                        && c.get("account_id").and_then(Value::as_str) == Some(acct))
                });
                self.channels.push(json!({
                    "type": ch_type,
                    "account_id": acct,
                    "status": "connected",
                    "connected": true,
                    "summary": format!("{ch_type} ({acct}) configured in demo mode")
                }));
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
                self.channels.retain(|c| {
                    !(c.get("type").and_then(Value::as_str) == Some(ch_type)
                        && c.get("account_id").and_then(Value::as_str) == Some(acct))
                });
                Ok(json!({ "ok": true }))
            },
            "channels.retry_ownership" => Ok(json!({ "ok": true })),
            "channels.senders.list" => {
                let senders: Vec<_> = self
                    .channel_senders
                    .iter()
                    .filter(|sender| {
                        sender["type"] == params["type"]
                            && sender["account_id"] == params["account_id"]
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
                    if (s["peer_id"] == sid
                        || s["username"]
                            .as_str()
                            .is_some_and(|username| username.eq_ignore_ascii_case(sid)))
                        && s["type"] == params["type"]
                        && s["account_id"] == params["account_id"]
                        && let Some(obj) = s.as_object_mut()
                    {
                        obj.insert("allowed".into(), Value::Bool(allowed));
                        obj.remove("otp_pending");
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
                    if p.get("name").and_then(Value::as_str) == Some(prov)
                        && let Some(obj) = p.as_object_mut()
                    {
                        obj.insert("configured".into(), Value::Bool(true));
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
                    if p.get("name").and_then(Value::as_str) == Some(prov)
                        && let Some(obj) = p.as_object_mut()
                    {
                        obj.insert("configured".into(), Value::Bool(false));
                    }
                }
                Ok(json!({ "removed": true }))
            },
            "providers.add_custom" => {
                let name = params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("custom-llm");
                self.providers.push(json!({
                    "name": name,
                    "displayName": name,
                    "configured": true,
                    "authType": "api-key",
                    "defaultBaseUrl": params.get("baseUrl").and_then(Value::as_str).unwrap_or("https://api.example.com/v1"),
                }));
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
                    if m.get("id").and_then(Value::as_str) == Some(id)
                        && let Some(obj) = m.as_object_mut()
                    {
                        obj.insert("disabled".into(), Value::Bool(disable));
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
                let mut entry = params.clone();
                entry["id"] = json!(id);
                self.cron_jobs.push(entry.clone());
                Ok(entry)
            },
            "cron.update" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                let patch = params["patch"].as_object().ok_or("Missing job patch")?;
                let job = self
                    .cron_jobs
                    .iter_mut()
                    .find(|job| job["id"] == id)
                    .and_then(Value::as_object_mut)
                    .ok_or("Unknown job")?;
                job.extend(patch.clone());
                Ok(json!({ "ok": true }))
            },
            "cron.run" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                let run_id = self.alloc_id("run");
                self.cron_runs.entry(id.into()).or_default().insert(
                    0,
                    json!({ "id": run_id, "status": "ok", "startedAt": "Just now", "durationMs": 1480, "summary": "Manual demo run succeeded." }),
                );
                Ok(json!({ "ok": true, "runId": run_id }))
            },
            "cron.runs" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                Ok(json!({ "runs": self.cron_runs.get(id).cloned().unwrap_or_default() }))
            },
            "cron.remove" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.cron_jobs
                    .retain(|j| j.get("id").and_then(Value::as_str) != Some(id));
                Ok(json!({ "ok": true }))
            },
            "heartbeat.status" => Ok(self.heartbeat.clone()),
            "heartbeat.runs" => Ok(json!({ "runs": self.heartbeat_runs })),
            "heartbeat.update" => {
                if let (Some(dst), Some(src)) = (self.heartbeat.as_object_mut(), params.as_object())
                {
                    for (k, v) in src {
                        dst.insert(k.clone(), v.clone());
                    }
                }
                Ok(self.heartbeat.clone())
            },
            "heartbeat.run" => {
                let id = self.alloc_id("hb");
                self.heartbeat_runs.insert(
                    0,
                    json!({ "id": id, "at": "Just now", "status": "ok", "note": "Manual heartbeat tick healthy." }),
                );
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
                let account = json!({ "id": id, "name": name, "kind": kind });
                self.connectors_accounts.push(account.clone());
                Ok(account)
            },
            "connectors.runs.list" => {
                let dataset = params["datasetId"].as_str().ok_or("Missing datasetId")?;
                let runs: Vec<_> = self
                    .connectors_runs
                    .iter()
                    .filter(|run| run["datasetId"] == dataset)
                    .collect();
                Ok(json!({ "runs": runs }))
            },
            "connectors.accounts.test" => {
                Ok(json!({ "ok": true, "message": "Connection healthy (demo)" }))
            },
            "connectors.accounts.remove" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.connectors_accounts
                    .retain(|a| a.get("id").and_then(Value::as_str) != Some(id));
                Ok(json!({ "ok": true }))
            },
            "connectors.datasets.sync" => {
                let id = self.alloc_id("crun");
                self.connectors_runs.insert(
                    0,
                    json!({ "id": id, "datasetId": params["id"], "dataset": "Manual Sync", "status": "ok", "items": 9, "started_at": "Just now", "duration_ms": 620 }),
                );
                Ok(json!({ "ok": true }))
            },
            "connectors.datasets.remove" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.connectors_datasets
                    .retain(|d| d.get("id").and_then(Value::as_str) != Some(id));
                Ok(json!({ "ok": true }))
            },

            // --- Webhooks ---
            "webhooks.list" => Ok(json!({ "webhooks": self.webhooks })),
            "webhooks.profiles" => {
                Ok(json!({ "profiles": ["github", "stripe", "linear", "generic"] }))
            },
            "webhooks.create" => {
                let id = self.alloc_id("wh");
                let entry = json!({
                    "id": id,
                    "name": params.get("name").and_then(Value::as_str).unwrap_or("New Webhook"),
                    "description": params.get("description").and_then(Value::as_str).unwrap_or(""),
                    "auth_mode": params.get("authMode").or_else(|| params.get("auth_mode")).and_then(Value::as_str).unwrap_or("bearer"),
                    "enabled": true,
                    "endpoint": format!("/api/webhooks/{id}"),
                    "deliveries_count": 0,
                });
                self.webhooks.push(entry.clone());
                Ok(entry)
            },
            "webhooks.update" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                let enabled = params.pointer("/patch/enabled").and_then(Value::as_bool);
                for w in &mut self.webhooks {
                    if w.get("id").and_then(Value::as_str) == Some(id)
                        && let (Some(obj), Some(en)) = (w.as_object_mut(), enabled)
                    {
                        obj.insert("enabled".into(), Value::Bool(en));
                    }
                }
                Ok(json!({ "ok": true }))
            },
            "webhooks.delete" => {
                let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
                self.webhooks
                    .retain(|w| w.get("id").and_then(Value::as_str) != Some(id));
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
                    if h.get("name").and_then(Value::as_str) == Some(name)
                        && let Some(obj) = h.as_object_mut()
                    {
                        obj.insert("enabled".into(), Value::Bool(enable));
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
                    .find(|hook| hook["name"] == name)
                    .ok_or("Unknown hook")?;
                hook["body"] = Value::from(content);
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
                    && let Some(req) = self
                        .pair_requests
                        .iter()
                        .find(|r| r.get("id").and_then(Value::as_str) == Some(id))
                {
                    self.nodes.push(json!({
                        "id": id,
                        "name": req.get("device_name").and_then(Value::as_str).unwrap_or("Paired Device"),
                        "platform": req.get("platform").and_then(Value::as_str).unwrap_or("unknown"),
                        "status": "online",
                        "version": "20261206.01",
                        "last_seen": "just paired",
                    }));
                }
                self.pair_requests
                    .retain(|r| r.get("id").and_then(Value::as_str) != Some(id));
                Ok(json!({ "ok": true }))
            },
            "device.token.revoke" => {
                let id = params
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.nodes
                    .retain(|n| n.get("id").and_then(Value::as_str) != Some(id));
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
                self.env_vars.push(json!({
                    "id": id,
                    "key": key,
                    "masked_value": "••••••••",
                    "updated_at": "Just now",
                }));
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
                self.api_keys.push(json!({
                    "id": id,
                    "label": label,
                    "prefix": "mk_demo_new",
                    "scopes": ["operator.read", "operator.write", "operator.approvals"],
                    "created_at": "Just now",
                }));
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
                self.env_vars
                    .retain(|e| e.get("id").and_then(Value::as_str) != Some(id));
                (200, json!({ "deleted": true }))
            },
            _ if method == "DELETE" && path.starts_with("/api/auth/api-keys/") => {
                let id = path.trim_start_matches("/api/auth/api-keys/");
                self.api_keys
                    .retain(|k| k.get("id").and_then(Value::as_str) != Some(id));
                (200, json!({ "revoked": true }))
            },
            _ if method == "POST" && path.starts_with("/api/sandbox/containers/") => {
                (200, json!({ "ok": true }))
            },
            _ if method == "DELETE" && path.starts_with("/api/sandbox/containers/") => {
                let id = path.trim_start_matches("/api/sandbox/containers/");
                self.containers
                    .retain(|c| c.get("id").and_then(Value::as_str) != Some(id));
                (200, json!({ "deleted": true }))
            },
            _ => (200, json!({ "ok": true, "demo": true, "path": path })),
        }
    }
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use {super::*, crate::mode::AppMode};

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
