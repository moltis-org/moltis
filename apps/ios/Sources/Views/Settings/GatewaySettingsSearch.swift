import SwiftUI

enum SettingsSearchSection: Hashable, CaseIterable {
    case gateway(GatewaySettingsCategory)
    case thisIPhone

    static var allCases: [SettingsSearchSection] {
        GatewaySettingsCategory.allCases.map { .gateway($0) } + [.thisIPhone]
    }

    var title: String {
        switch self {
        case .gateway(let category): category.title
        case .thisIPhone: "This iPhone"
        }
    }

    var tint: Color {
        switch self {
        case .gateway(let category): category.tint
        case .thisIPhone: .indigo
        }
    }
}

struct SettingsSearchEntry: Identifiable, Hashable {
    let id: String
    let title: String
    let subtitle: String
    let symbol: String
    let section: SettingsSearchSection
    let route: AccountRoute
    let aliases: [String]
}

struct SettingsSearchGroup: Identifiable, Hashable {
    var id: SettingsSearchSection { section }
    let section: SettingsSearchSection
    let items: [SettingsSearchEntry]
}

enum SettingsSearchIndex {
    static let entries: [SettingsSearchEntry] = assistantEntries + channelsAndToolsEntries
        + automationAndSecurityEntries + systemAndDeviceEntries

    static func search(_ rawQuery: String) -> [SettingsSearchGroup] {
        let trimmed = rawQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        let tokens = trimmed.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        guard !tokens.isEmpty else { return [] }

        let matching = entries.filter { entry in
            let haystack = ([entry.title, entry.subtitle, entry.section.title] + entry.aliases)
                .joined(separator: " ")
                .lowercased()
            return tokens.allSatisfy { haystack.contains($0) }
        }

        return SettingsSearchSection.allCases.compactMap { section in
            let items = matching.filter { $0.section == section }
            return items.isEmpty ? nil : SettingsSearchGroup(section: section, items: items)
        }
    }

    private static let assistantEntries: [SettingsSearchEntry] = [
        SettingsSearchEntry(
            id: "chat-model", title: "Chat Model", subtitle: "Model for the current conversation",
            symbol: "sparkles", section: .gateway(.assistant), route: .modelPicker,
            aliases: ["default model", "llm", "claude", "gpt", "gemini", "sonnet", "opus", "model"]
        ),
        SettingsSearchEntry(
            id: "model-providers", title: "Model Providers", subtitle: "API keys and connections",
            symbol: "key.fill", section: .gateway(.assistant), route: .modelProviders,
            aliases: [
                "anthropic", "openai", "openrouter", "google", "api key", "provider",
                "membership", "subscription", "chatgpt", "copilot", "sign in"
            ]
        ),
        SettingsSearchEntry(
            id: "coding-agents", title: "Coding Agents", subtitle: "Install and sign in to ACP agents",
            symbol: "terminal.fill", section: .gateway(.assistant), route: .codingAgents,
            aliases: ["acp", "claude code", "gemini cli", "codex", "agent install", "claude subscription"]
        ),
        SettingsSearchEntry(
            id: "agents", title: "Agents", subtitle: "Assistant presets and overrides",
            symbol: "person.2.fill", section: .gateway(.assistant), route: .managedSection(.agents),
            aliases: ["bots", "presets"]
        ),
        SettingsSearchEntry(
            id: "persona", title: "Persona & SOUL.md", subtitle: "Name, personality and instructions",
            symbol: "signature", section: .gateway(.assistant), route: .persona,
            aliases: ["soul", "identity", "emoji", "prompt", "personality"]
        ),
        SettingsSearchEntry(
            id: "memory", title: "Memory", subtitle: "Indexed files and recall",
            symbol: "brain.head.profile", section: .gateway(.assistant), route: .memory,
            aliases: ["embeddings", "fts", "vector", "recall"]
        ),
        SettingsSearchEntry(
            id: "user-profile", title: "User Profile", subtitle: "Personal preferences",
            symbol: "person.crop.circle.fill", section: .gateway(.assistant),
            route: .managedSection(.userProfile), aliases: ["timezone", "profile", "account"]
        ),
        SettingsSearchEntry(
            id: "usage-cost", title: "Usage & Cost", subtitle: "Tokens and estimated spend",
            symbol: "chart.bar.fill", section: .gateway(.assistant), route: .usage,
            aliases: ["tokens", "billing", "spend", "budget"]
        )
    ]

    private static let channelsAndToolsEntries: [SettingsSearchEntry] = [
        SettingsSearchEntry(
            id: "messaging", title: "Messaging Channels", subtitle: "Telegram, Slack, Discord and approvals",
            symbol: "paperplane.fill", section: .gateway(.channels), route: .category(.channels),
            aliases: ["telegram", "slack", "whatsapp", "discord", "otp", "senders"]
        ),
        SettingsSearchEntry(
            id: "voice", title: "Voice", subtitle: "Speech input, output and Voice Wake",
            symbol: "waveform", section: .gateway(.channels), route: .voiceSettings,
            aliases: ["tts", "stt", "whisper", "wake word", "audio", "speech"]
        ),
        SettingsSearchEntry(
            id: "phone", title: "Phone", subtitle: "Incoming and outgoing calls",
            symbol: "phone.fill", section: .gateway(.channels), route: .managedSection(.phone),
            aliases: ["calls", "telephony"]
        ),
        SettingsSearchEntry(
            id: "notifications", title: "Gateway Notifications", subtitle: "Where your gateway sends alerts",
            symbol: "bell.fill", section: .gateway(.channels), route: .managedSection(.notifications),
            aliases: ["alerts", "push", "delivery"]
        ),
        SettingsSearchEntry(
            id: "tools", title: "Tools", subtitle: "Browse available tools",
            symbol: "wrench.and.screwdriver.fill", section: .gateway(.tools), route: .mcpServers,
            aliases: ["capabilities", "functions"]
        ),
        SettingsSearchEntry(
            id: "skills", title: "Skills", subtitle: "Installed task instructions",
            symbol: "wand.and.stars", section: .gateway(.tools), route: .skills,
            aliases: ["plugins", "workflows", "instructions"]
        ),
        SettingsSearchEntry(
            id: "connectors", title: "Connectors", subtitle: "Linked accounts and services",
            symbol: "link", section: .gateway(.tools), route: .managedSection(.connectors),
            aliases: ["oauth", "integrations"]
        ),
        SettingsSearchEntry(
            id: "mcp-servers", title: "MCP Servers", subtitle: "External tools and resources",
            symbol: "puzzlepiece.extension.fill", section: .gateway(.tools), route: .mcpServers,
            aliases: ["mcp", "stdio", "sse"]
        ),
        SettingsSearchEntry(
            id: "tool-approvals", title: "Tool Approvals", subtitle: "Execution confirmation policy",
            symbol: "shield.lefthalf.filled", section: .gateway(.tools),
            route: .managedSection(.toolApprovals), aliases: ["permissions", "exec", "confirm"]
        ),
        SettingsSearchEntry(
            id: "sandboxes", title: "Sandboxes", subtitle: "Container isolation for tools",
            symbol: "shippingbox.fill", section: .gateway(.tools), route: .managedSection(.sandboxes),
            aliases: ["docker", "container", "isolation"]
        )
    ]

    private static let automationAndSecurityEntries: [SettingsSearchEntry] = [
        SettingsSearchEntry(
            id: "scheduled-jobs", title: "Scheduled Jobs", subtitle: "Recurring cron routines",
            symbol: "calendar", section: .gateway(.automation), route: .category(.automation),
            aliases: ["cron", "routines", "schedule", "timer"]
        ),
        SettingsSearchEntry(
            id: "heartbeat", title: "Heartbeat", subtitle: "Periodic proactive check-ins",
            symbol: "heart.text.square.fill", section: .gateway(.automation), route: .heartbeat,
            aliases: ["check-in", "poll", "heartbeat.md"]
        ),
        SettingsSearchEntry(
            id: "webhooks", title: "Webhooks", subtitle: "Inbound and outbound triggers",
            symbol: "globe", section: .gateway(.automation), route: .managedSection(.webhooks),
            aliases: ["http", "callbacks"]
        ),
        SettingsSearchEntry(
            id: "hooks", title: "Hooks", subtitle: "Lifecycle automation hooks",
            symbol: "arrow.triangle.branch", section: .gateway(.automation),
            route: .managedSection(.hooks), aliases: ["events", "triggers"]
        ),
        SettingsSearchEntry(
            id: "run-history", title: "Run History", subtitle: "Recent routine executions",
            symbol: "clock.arrow.circlepath", section: .gateway(.automation),
            route: .managedSection(.runHistory), aliases: ["activity", "runs"]
        ),
        SettingsSearchEntry(
            id: "authentication", title: "Authentication", subtitle: "Passkeys, passwords and API keys",
            symbol: "person.badge.key.fill", section: .gateway(.security),
            route: .managedSection(.authentication), aliases: ["passkey", "webauthn", "password", "auth"]
        ),
        SettingsSearchEntry(
            id: "encryption", title: "Encryption", subtitle: "Encrypted secrets vault",
            symbol: "lock.fill", section: .gateway(.security), route: .managedSection(.encryption),
            aliases: ["vault", "secrets", "keys"]
        ),
        SettingsSearchEntry(
            id: "remote-access", title: "Remote Access", subtitle: "Relay, Tailscale and exposure",
            symbol: "network", section: .gateway(.security), route: .managedSection(.remoteAccess),
            aliases: ["tailscale", "relay", "lan", "https"]
        ),
        SettingsSearchEntry(
            id: "ssh", title: "SSH", subtitle: "Keys and remote hosts",
            symbol: "terminal.fill", section: .gateway(.security), route: .managedSection(.ssh),
            aliases: ["keys", "hosts"]
        ),
        SettingsSearchEntry(
            id: "network-audit", title: "Network Audit", subtitle: "Outbound request log and SSRF",
            symbol: "waveform.path.ecg", section: .gateway(.security),
            route: .managedSection(.networkAudit), aliases: ["ssrf", "firewall", "egress"]
        )
    ]

    private static let systemAndDeviceEntries: [SettingsSearchEntry] = [
        SettingsSearchEntry(
            id: "monitoring", title: "Gateway Status", subtitle: "Connection health and version",
            symbol: "chart.bar.fill", section: .gateway(.system), route: .category(.system),
            aliases: ["health", "status", "version", "host"]
        ),
        SettingsSearchEntry(
            id: "projects", title: "Projects", subtitle: "Workspaces and directories",
            symbol: "folder.fill", section: .gateway(.system), route: .projects,
            aliases: ["spaces", "repos", "worktree"]
        ),
        SettingsSearchEntry(
            id: "files", title: "Files", subtitle: "Workspace documents",
            symbol: "doc.text.fill", section: .gateway(.system), route: .managedSection(.files),
            aliases: ["documents", "data dir"]
        ),
        SettingsSearchEntry(
            id: "imports", title: "Imports", subtitle: "Bring data into Moltis",
            symbol: "square.and.arrow.down.fill", section: .gateway(.system),
            route: .managedSection(.imports), aliases: ["migrate", "backup"]
        ),
        SettingsSearchEntry(
            id: "nodes", title: "Nodes", subtitle: "Paired devices and workers",
            symbol: "desktopcomputer", section: .gateway(.system), route: .managedSection(.nodes),
            aliases: ["devices", "paired", "mac"]
        ),
        SettingsSearchEntry(
            id: "environment", title: "Environment", subtitle: "Runtime variables",
            symbol: "curlybraces", section: .gateway(.system), route: .managedSection(.environment),
            aliases: ["env", "variables"]
        ),
        SettingsSearchEntry(
            id: "configuration", title: "Configuration", subtitle: "moltis.toml",
            symbol: "slider.horizontal.3", section: .gateway(.system),
            route: .managedSection(.configuration), aliases: ["toml", "config"]
        ),
        SettingsSearchEntry(
            id: "logs", title: "Logs", subtitle: "Gateway diagnostic output",
            symbol: "list.bullet.rectangle.fill", section: .gateway(.system),
            route: .managedSection(.logs), aliases: ["debug", "errors", "diagnostics"]
        ),
        SettingsSearchEntry(
            id: "terminal", title: "Terminal", subtitle: "Interactive shell access",
            symbol: "terminal.fill", section: .gateway(.system), route: .managedSection(.terminal),
            aliases: ["shell", "bash", "console"]
        ),
        SettingsSearchEntry(
            id: "instrumentation", title: "Instrumentation", subtitle: "Tracing and metrics",
            symbol: "waveform.path.ecg", section: .gateway(.system),
            route: .managedSection(.instrumentation), aliases: ["metrics", "otel", "tracing"]
        ),
        SettingsSearchEntry(
            id: "graphql", title: "GraphQL", subtitle: "API endpoint and schema",
            symbol: "network", section: .gateway(.system), route: .managedSection(.graphql),
            aliases: ["api", "schema"]
        ),
        SettingsSearchEntry(
            id: "app-preferences", title: "App Preferences",
            subtitle: "Alerts, appearance, Face ID, location & more",
            symbol: "iphone", section: .thisIPhone, route: .appPreferences,
            aliases: [
                "appearance", "dark mode", "light mode", "face id", "touch id", "biometrics",
                "location", "live activities", "tool calls", "auto-reconnect", "hide names",
                "notifications", "alerts", "this iphone"
            ]
        ),
        SettingsSearchEntry(
            id: "manage-gateways", title: "Manage Gateways", subtitle: "Switch, add or remove servers",
            symbol: "server.rack", section: .thisIPhone, route: .servers,
            aliases: ["servers", "pair", "switch", "cloud"]
        ),
        SettingsSearchEntry(
            id: "about-moltis", title: "About Moltis", subtitle: "App version and links",
            symbol: "info.circle.fill", section: .thisIPhone, route: .about,
            aliases: ["version", "build", "credits"]
        )
    ]
}
