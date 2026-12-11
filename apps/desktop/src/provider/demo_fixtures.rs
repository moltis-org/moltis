//! Typed example data for the offline desktop workspace.

use crate::provider::demo_records::*;

pub(super) fn agents() -> Vec<Agent> {
    vec![
        Agent {
            id: "main".into(),
            name: "Moltis".into(),
            emoji: "🐙".into(),
            theme: "ocean".into(),
            is_default: true,
            model: Some("claude-sonnet-4-5".into()),
            description: "General personal assistant & daily driver".into(),
        },
        Agent {
            id: "reviewer".into(),
            name: "Code Reviewer".into(),
            emoji: "🔍".into(),
            theme: "amber".into(),
            is_default: false,
            model: Some("claude-opus-4-5".into()),
            description: "Deep Rust, security, and architecture reviews".into(),
        },
        Agent {
            id: "ops".into(),
            name: "Homelab Ops".into(),
            emoji: "🛡️".into(),
            theme: "emerald".into(),
            is_default: false,
            model: Some("gpt-5.2".into()),
            description: "Infrastructure monitoring, Docker sandboxes, and backups".into(),
        },
    ]
}

pub(super) fn projects() -> Vec<Project> {
    vec![
        Project {
            id: "proj-moltis".into(),
            label: "moltis".into(),
            directory: "~/code/moltis".into(),
            system_prompt: Some("Rust workspace for the Moltis personal AI gateway and native Moonframe desktop client.".into()),
            auto_worktree: true,
            teardown_command: Some("cargo check".into()),
            created_at: None,
            updated_at: None,
            branch_prefix: None,
            sandbox_image: None,
            setup_command: None,
            detected: None,
            code_index_enabled: None,
        },
        Project {
            id: "proj-moonframe".into(),
            label: "moonframe".into(),
            directory: "~/code/moonframe".into(),
            system_prompt: Some("Declarative GPUI + Luau desktop application framework.".into()),
            auto_worktree: false,
            teardown_command: None,
            created_at: None,
            updated_at: None,
            branch_prefix: None,
            sandbox_image: None,
            setup_command: None,
            detected: None,
            code_index_enabled: None,
        },
        Project {
            id: "proj-homelab".into(),
            label: "homelab-infra".into(),
            directory: "~/code/homelab-infra".into(),
            system_prompt: Some("Docker Compose, Tailscale ACLs, and WireGuard configs.".into()),
            auto_worktree: false,
            teardown_command: None,
            created_at: None,
            updated_at: None,
            branch_prefix: None,
            sandbox_image: None,
            setup_command: None,
            detected: None,
            code_index_enabled: None,
        },
    ]
}

pub(super) fn skills() -> Vec<Skill> {
    vec![
        Skill {
            name: "rust-review".into(),
            description: "Audit Rust crates for unwrap(), lock safety, and idiomatic patterns.".into(),
            source: "bundled".into(),
            category: "engineering".into(),
            enabled: true,
            content: "# Rust Review Skill\n\nChecks for panics, `Mutex<()>` misuse, blocking calls in async code, and missing tests.".into(),
        },
        Skill {
            name: "github-triage".into(),
            description: "Summarize open issues, label PRs, and draft release notes.".into(),
            source: "bundled".into(),
            category: "productivity".into(),
            enabled: true,
            content: "# GitHub Triage\n\nUses the GitHub MCP server to inspect PR diffs, CI status, and review comments.".into(),
        },
        Skill {
            name: "docker-sandbox".into(),
            description: "Build and troubleshoot isolated sandbox container images.".into(),
            source: "bundled".into(),
            category: "devops".into(),
            enabled: true,
            content: "# Docker Sandbox\n\nHelpers for inspecting running sandbox containers and pruning stale image caches.".into(),
        },
        Skill {
            name: "sql-optimizer".into(),
            description: "Analyze SQLite/Postgres EXPLAIN plans and suggest indexes.".into(),
            source: "personal".into(),
            category: "engineering".into(),
            enabled: true,
            content: "# SQL Optimizer\n\nRuns `EXPLAIN QUERY PLAN` and flags full table scans.".into(),
        },
    ]
}

pub(super) fn skill_repos() -> Vec<SkillRepo> {
    vec![SkillRepo {
        source: "https://github.com/moltis-org/official-skills".into(),
        skills_count: 14,
        quarantined: false,
        updated_at: "2h ago".into(),
    }]
}

pub(super) fn skill_categories() -> Vec<SkillCategory> {
    vec![
        SkillCategory {
            category: "engineering".into(),
            enabled: true,
            count: 6,
        },
        SkillCategory {
            category: "productivity".into(),
            enabled: true,
            count: 5,
        },
        SkillCategory {
            category: "devops".into(),
            enabled: true,
            count: 4,
        },
    ]
}

pub(super) fn mcp_servers() -> Vec<McpServer> {
    vec![
        McpServer {
            name: "filesystem".into(),
            transport: "stdio".into(),
            command: Some("npx".into()),
            args: Some(vec![
                "-y".into(),
                "@modelcontextprotocol/server-filesystem".into(),
                "~/code".into(),
            ]),
            enabled: true,
            state: "running".into(),
            tool_count: 5,
            url: None,
            env: None,
        },
        McpServer {
            name: "github".into(),
            transport: "stdio".into(),
            command: Some("npx".into()),
            args: Some(vec![
                "-y".into(),
                "@modelcontextprotocol/server-github".into(),
            ]),
            enabled: true,
            state: "running".into(),
            tool_count: 8,
            url: None,
            env: None,
        },
        McpServer {
            name: "postgres-ro".into(),
            transport: "sse".into(),
            command: None,
            args: None,
            enabled: false,
            state: "stopped".into(),
            tool_count: 3,
            url: Some("https://db-mcp.internal/sse".into()),
            env: None,
        },
    ]
}

pub(super) fn channels() -> Vec<Channel> {
    vec![
        Channel {
            channel_type: "telegram".into(),
            account_id: "main-bot".into(),
            status: "connected".into(),
            connected: true,
            summary: "@moltis_demo_bot · DM policy: allowlist".into(),
        },
        Channel {
            channel_type: "discord".into(),
            account_id: "eng-guild".into(),
            status: "connected".into(),
            connected: true,
            summary: "Moltis Bot · 3 channels active".into(),
        },
        Channel {
            channel_type: "slack".into(),
            account_id: "workspace".into(),
            status: "paused".into(),
            connected: false,
            summary: "Socket Mode paused".into(),
        },
    ]
}

pub(super) fn channel_senders() -> Vec<ChannelSender> {
    vec![
        ChannelSender {
            channel_type: "telegram".into(),
            account_id: "main-bot".into(),
            peer_id: "tg:8841209".into(),
            sender_name: "Alex (Owner)".into(),
            allowed: true,
            last_seen: "2m ago".into(),
            username: None,
            otp_pending: None,
        },
        ChannelSender {
            channel_type: "telegram".into(),
            account_id: "main-bot".into(),
            peer_id: "tg:4410293".into(),
            sender_name: "@sarah_dev".into(),
            allowed: false,
            last_seen: "4m ago".into(),
            username: Some("demo-sender".into()),
            otp_pending: Some(PendingCode {
                code: "482-915".into(),
            }),
        },
        ChannelSender {
            channel_type: "discord".into(),
            account_id: "eng-guild".into(),
            peer_id: "dc:9912041".into(),
            sender_name: "ops-bot".into(),
            allowed: false,
            last_seen: "19m ago".into(),
            username: None,
            otp_pending: Some(PendingCode {
                code: "731-044".into(),
            }),
        },
    ]
}

pub(super) fn providers() -> Vec<Provider> {
    vec![
        Provider {
            name: "anthropic".into(),
            display_name: "Anthropic".into(),
            configured: true,
            auth_type: "api-key".into(),
            default_base_url: "https://api.anthropic.com".into(),
        },
        Provider {
            name: "openai".into(),
            display_name: "OpenAI".into(),
            configured: true,
            auth_type: "api-key".into(),
            default_base_url: "https://api.openai.com/v1".into(),
        },
        Provider {
            name: "github-copilot".into(),
            display_name: "GitHub Copilot".into(),
            configured: false,
            auth_type: "oauth".into(),
            default_base_url: "https://api.githubcopilot.com".into(),
        },
        Provider {
            name: "ollama".into(),
            display_name: "Ollama (Local)".into(),
            configured: true,
            auth_type: "api-key".into(),
            default_base_url: "http://localhost:11434".into(),
        },
        Provider {
            name: "openrouter".into(),
            display_name: "OpenRouter".into(),
            configured: false,
            auth_type: "api-key".into(),
            default_base_url: "https://openrouter.ai/api/v1".into(),
        },
    ]
}

pub(super) fn models() -> Vec<Model> {
    vec![
        Model {
            id: "claude-sonnet-4-5".into(),
            display_name: "Claude Sonnet 4.5".into(),
            provider: "anthropic".into(),
            disabled: false,
            supports_tools: true,
            supports_reasoning: true,
            supports_vision: true,
        },
        Model {
            id: "claude-opus-4-5".into(),
            display_name: "Claude Opus 4.5".into(),
            provider: "anthropic".into(),
            disabled: false,
            supports_tools: true,
            supports_reasoning: true,
            supports_vision: true,
        },
        Model {
            id: "gpt-5.2".into(),
            display_name: "GPT-5.2".into(),
            provider: "openai".into(),
            disabled: false,
            supports_tools: true,
            supports_reasoning: true,
            supports_vision: true,
        },
        Model {
            id: "o4-mini".into(),
            display_name: "o4-mini".into(),
            provider: "openai".into(),
            disabled: false,
            supports_tools: true,
            supports_reasoning: true,
            supports_vision: false,
        },
        Model {
            id: "llama-3.3-70b-local".into(),
            display_name: "Llama 3.3 70B (Local)".into(),
            provider: "ollama".into(),
            disabled: false,
            supports_tools: true,
            supports_reasoning: false,
            supports_vision: false,
        },
    ]
}

pub(super) fn local_models() -> Vec<LocalModel> {
    vec![
        LocalModel {
            id: "qwen2.5-coder-14b-q4".into(),
            name: "Qwen 2.5 Coder 14B Q4_K_M".into(),
            size_gb: 8.9,
            downloaded: true,
        },
        LocalModel {
            id: "llama-3.3-70b-q4".into(),
            name: "Llama 3.3 70B Instruct Q4".into(),
            size_gb: 42.1,
            downloaded: false,
        },
    ]
}

pub(super) fn cron_jobs() -> Vec<Job> {
    vec![
        Job {
            id: "cron-morning".into(),
            name: "Morning Engineering Digest".into(),
            schedule: serde_json::json!({"kind": "cron", "expr": "0 8 * * 1-5"}),
            enabled: true,
            last_run: Some("Today 08:00".into()),
            last_status: Some("ok".into()),
            payload: serde_json::json!({"kind": "agentTurn", "message": "Summarize open PRs, overnight CI failures, and today's calendar."}),
            session_target: "isolated".into(),
            sandbox: None,
        },
        Job {
            id: "cron-audit".into(),
            name: "Weekly Cargo Dependency Audit".into(),
            schedule: serde_json::json!({"kind": "cron", "expr": "0 9 * * 1"}),
            enabled: true,
            last_run: Some("Mon 09:00".into()),
            last_status: Some("ok".into()),
            payload: serde_json::json!({"kind": "agentTurn", "message": "Run cargo audit and report any security advisories."}),
            session_target: "isolated".into(),
            sandbox: None,
        },
        Job {
            id: "cron-backup".into(),
            name: "Nightly Memory Snapshot".into(),
            schedule: serde_json::json!({"kind": "cron", "expr": "30 2 * * *"}),
            enabled: false,
            last_run: Some("3d ago".into()),
            last_status: Some("ok".into()),
            payload: serde_json::json!({"kind": "agentTurn", "message": "Verify ~/.moltis/moltis.db backup integrity."}),
            session_target: "isolated".into(),
            sandbox: None,
        },
    ]
}

pub(super) fn cron_runs() -> Vec<JobRun> {
    vec![
        JobRun {
            id: "run-102".into(),
            status: "ok".into(),
            started_at: "Today 08:00".into(),
            duration_ms: 4210,
            summary: "Delivered 4 PR updates and 2 calendar reminders to Telegram.".into(),
        },
        JobRun {
            id: "run-101".into(),
            status: "ok".into(),
            started_at: "Yesterday 08:00".into(),
            duration_ms: 3890,
            summary: "All systems nominal; 1 dependency alert flagged.".into(),
        },
    ]
}

pub(super) fn heartbeat() -> Heartbeat {
    Heartbeat {
        enabled: true,
        interval_mins: 30,
        active_hours: "08:00-22:00".into(),
        last_tick: "14m ago".into(),
        deliver_to: "telegram:main-bot".into(),
        every: None,
        prompt: None,
    }
}

pub(super) fn heartbeat_runs() -> Vec<HeartbeatRun> {
    vec![
        HeartbeatRun {
            id: "hb-3".into(),
            at: "14m ago".into(),
            status: "ok".into(),
            note: "No urgent alerts; 0 failed jobs.".into(),
        },
        HeartbeatRun {
            id: "hb-2".into(),
            at: "44m ago".into(),
            status: "ok".into(),
            note: "Notified user of completed release build.".into(),
        },
    ]
}

pub(super) fn connectors_accounts() -> Vec<Account> {
    vec![
        Account {
            id: "acc-gh".into(),
            provider: Some("github".into()),
            label: Some("github.com/moltis-org".into()),
            status: Some("connected".into()),
            last_sync: Some("8m ago".into()),
            kind: None,
            name: None,
        },
        Account {
            id: "acc-lin".into(),
            provider: Some("linear".into()),
            label: Some("Moltis Engineering".into()),
            status: Some("connected".into()),
            last_sync: Some("22m ago".into()),
            kind: None,
            name: None,
        },
    ]
}

pub(super) fn connectors_datasets() -> Vec<Dataset> {
    vec![
        Dataset {
            id: "ds-prs".into(),
            account_id: "acc-gh".into(),
            name: "Pull Requests & Issues".into(),
            records: 412,
            status: "synced".into(),
            last_sync: "8m ago".into(),
        },
        Dataset {
            id: "ds-cyc".into(),
            account_id: "acc-lin".into(),
            name: "Active Cycle Tasks".into(),
            records: 38,
            status: "synced".into(),
            last_sync: "22m ago".into(),
        },
    ]
}

pub(super) fn connectors_runs() -> Vec<SyncRun> {
    vec![
        SyncRun {
            id: "crun-1".into(),
            dataset_id: "ds-prs".into(),
            dataset: "Pull Requests & Issues".into(),
            status: "ok".into(),
            items: 14,
            started_at: "8m ago".into(),
            duration_ms: 1420,
        },
        SyncRun {
            id: "crun-2".into(),
            dataset_id: "ds-cyc".into(),
            dataset: "Active Cycle Tasks".into(),
            status: "ok".into(),
            items: 5,
            started_at: "22m ago".into(),
            duration_ms: 830,
        },
    ]
}

pub(super) fn webhooks() -> Vec<Webhook> {
    vec![
        Webhook {
            id: "wh-github".into(),
            name: "GitHub PR Events".into(),
            description: "Auto-triage new PRs and failed workflows".into(),
            auth_mode: "hmac-sha256".into(),
            enabled: true,
            endpoint: "/api/webhooks/wh-github".into(),
            deliveries_count: 48,
        },
        Webhook {
            id: "wh-alerts".into(),
            name: "Grafana Homelab Alerts".into(),
            description: "Forward critical host alerts to Ops agent".into(),
            auth_mode: "bearer".into(),
            enabled: true,
            endpoint: "/api/webhooks/wh-alerts".into(),
            deliveries_count: 12,
        },
    ]
}

pub(super) fn webhook_deliveries() -> Vec<Delivery> {
    vec![
        Delivery {
            id: "del-1".into(),
            status: "processed".into(),
            status_code: 200,
            received_at: "12m ago".into(),
            event: "pull_request.opened".into(),
            summary: "Triaged PR #418 (desktop moonframe) and posted review checklist.".into(),
        },
        Delivery {
            id: "del-2".into(),
            status: "processed".into(),
            status_code: 200,
            received_at: "2h ago".into(),
            event: "workflow_run.completed".into(),
            summary: "CI green on main (6/6 jobs).".into(),
        },
    ]
}

pub(super) fn hooks() -> Vec<Hook> {
    vec![
        Hook {
            name: "secret-guard".into(),
            source: "user".into(),
            body: "# secret-guard".into(),
            event: "before_tool_call".into(),
            enabled: true,
            description: "Blocks shell commands or writes containing unredacted API keys.".into(),
        },
        Hook {
            name: "memory-sync".into(),
            source: "user".into(),
            body: "# memory-sync".into(),
            event: "after_chat_final".into(),
            enabled: true,
            description: "Extracts durable user preferences into MEMORY.md.".into(),
        },
        Hook {
            name: "pr-notify".into(),
            source: "user".into(),
            body: "# pr-notify".into(),
            event: "after_cron_run".into(),
            enabled: false,
            description: "Cross-posts cron summaries to Slack #releases.".into(),
        },
    ]
}

pub(super) fn logs() -> Vec<Log> {
    vec![
        Log {
            ts: "16:38:42".into(),
            level: "INFO".into(),
            target: "moltis_gateway::ws".into(),
            message: "Demo client connected (protocol v4, scopes: read/write/approvals/admin)"
                .into(),
        },
        Log {
            ts: "16:37:19".into(),
            level: "INFO".into(),
            target: "moltis_channels::telegram".into(),
            message: "Bot @moltis_demo_bot polling healthy (latency 42ms)".into(),
        },
        Log {
            ts: "16:35:04".into(),
            level: "WARN".into(),
            target: "moltis_tools::exec".into(),
            message: "Command requires approval: `docker system prune --volumes -f`".into(),
        },
        Log {
            ts: "16:31:50".into(),
            level: "DEBUG".into(),
            target: "moltis_mcp::stdio".into(),
            message: "Server `github` responded to tools/list with 8 tools in 18ms".into(),
        },
        Log {
            ts: "16:28:11".into(),
            level: "INFO".into(),
            target: "moltis_cron::runner".into(),
            message: "Heartbeat check completed: all subsystems healthy".into(),
        },
    ]
}

pub(super) fn audit_entries() -> Vec<AuditEntry> {
    vec![
        AuditEntry {
            ts: "16:38:10".into(),
            domain: "api.anthropic.com".into(),
            method: "POST".into(),
            decision: "allowed".into(),
            reason: "configured LLM provider".into(),
            agent: "Moltis".into(),
        },
        AuditEntry {
            ts: "16:36:44".into(),
            domain: "api.github.com".into(),
            method: "GET".into(),
            decision: "allowed".into(),
            reason: "MCP github server".into(),
            agent: "Code Reviewer".into(),
        },
        AuditEntry {
            ts: "16:34:02".into(),
            domain: "169.254.169.254".into(),
            method: "GET".into(),
            decision: "blocked".into(),
            reason: "SSRF link-local protection".into(),
            agent: "Moltis".into(),
        },
        AuditEntry {
            ts: "16:30:18".into(),
            domain: "docs.rs".into(),
            method: "GET".into(),
            decision: "allowed".into(),
            reason: "web_fetch public HTTPS".into(),
            agent: "Moltis".into(),
        },
    ]
}

pub(super) fn nodes() -> Vec<Node> {
    vec![
        Node {
            id: "node-mac".into(),
            name: "Mac Studio (Local)".into(),
            platform: "macos-arm64".into(),
            status: "online".into(),
            version: "20261206.01".into(),
            last_seen: "now".into(),
        },
        Node {
            id: "node-pi".into(),
            name: "pi-gateway.lan".into(),
            platform: "linux-aarch64".into(),
            status: "online".into(),
            version: "20261206.01".into(),
            last_seen: "12s ago".into(),
        },
    ]
}

pub(super) fn pair_requests() -> Vec<PairRequest> {
    vec![PairRequest {
        id: "pair-ipad".into(),
        device_name: "Alex's iPad Pro".into(),
        platform: "iOS".into(),
        fingerprint: "SHA256:9f2c:4e1a:88b0:c3d1".into(),
        requested_at: "3m ago".into(),
    }]
}

pub(super) fn containers() -> Vec<Container> {
    vec![
        Container {
            id: "ctr-rust-01".into(),
            name: "moltis-sandbox-rust".into(),
            image: "moltis/sandbox:rust-1.99".into(),
            status: "running".into(),
            memory_mb: 412,
            cpu_pct: 1.8,
        },
        Container {
            id: "ctr-py-02".into(),
            name: "moltis-sandbox-py".into(),
            image: "moltis/sandbox:py313".into(),
            status: "exited".into(),
            memory_mb: 0,
            cpu_pct: 0.0,
        },
    ]
}

pub(super) fn cached_images() -> Vec<CachedImage> {
    vec![
        CachedImage {
            tag: "moltis/sandbox:rust-1.99".into(),
            size_mb: 684,
            created: "2d ago".into(),
        },
        CachedImage {
            tag: "moltis/sandbox:py313".into(),
            size_mb: 340,
            created: "5d ago".into(),
        },
    ]
}

pub(super) fn env_vars() -> Vec<EnvVar> {
    vec![
        EnvVar {
            id: "env-1".into(),
            key: "GITHUB_ORG".into(),
            masked_value: "molt****".into(),
            updated_at: "2d ago".into(),
        },
        EnvVar {
            id: "env-2".into(),
            key: "LINEAR_TEAM_ID".into(),
            masked_value: "ENG-****".into(),
            updated_at: "5d ago".into(),
        },
    ]
}

pub(super) fn api_keys() -> Vec<ApiKey> {
    vec![
        ApiKey {
            id: "key-desktop".into(),
            label: "Moltis Desktop (Mac Studio)".into(),
            prefix: "mk_demo_9a2f".into(),
            scopes: vec![
                "operator.read".into(),
                "operator.write".into(),
                "operator.approvals".into(),
                "operator.admin".into(),
            ],
            created_at: "Today".into(),
        },
        ApiKey {
            id: "key-cli".into(),
            label: "moltis-ctl (Laptop)".into(),
            prefix: "mk_demo_4c10".into(),
            scopes: vec!["operator.read".into(), "operator.write".into()],
            created_at: "4d ago".into(),
        },
    ]
}
