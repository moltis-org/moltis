import Foundation

/// Curated, realistic sample data and local reply generator for Moltis iOS Demo
/// Mode. Nothing in demo mode makes network requests or touches real Keychain /
/// UserDefaults state.
enum DemoFixtures {
    static let defaultModelId = "claude-sonnet-4-6"

    static let identity = AgentIdentitySummary(
        name: "Moltis",
        emoji: "🦞",
        theme: "Private AI Assistant"
    )

    static let usage = UsageSummary(
        totalInputTokens: 98_400,
        totalOutputTokens: 44_400,
        sessionCount: 5,
        costUsd: 0.42
    )

    static let memory = MemorySummary(
        enabled: true,
        fileCount: 28,
        chunkCount: 194,
        backend: "SQLite FTS + Vector"
    )

    static let heartbeat = HeartbeatSummary(
        enabled: true,
        every: "30m",
        model: defaultModelId,
        prompt: "Check inbox, cron runs, and open PRs.",
        deliver: true,
        channel: "Telegram",
        promptSource: "HEARTBEAT.md",
        hasPrompt: true
    )

    static let models: [ModelInfo] = [
        ModelInfo(id: "claude-sonnet-4-6", name: "Claude Sonnet 4.6", provider: "Anthropic", tier: "Balanced"),
        ModelInfo(id: "gpt-5.4", name: "GPT-5.4", provider: "OpenAI", tier: "Flagship"),
        ModelInfo(id: "gemini-2.5-pro", name: "Gemini 2.5 Pro", provider: "Google", tier: "Reasoning")
    ]

    static let soulText = """
    # Moltis Persona (Demo)

    - Concise, direct, and security-conscious.
    - Prefer structured summaries with concrete next steps.
    - Keep sensitive credentials out of logs and notifications.
    """

    static func makeProjects() -> [ProjectSummary] {
        [
            ProjectSummary(
                id: "engineering",
                label: "Engineering",
                directory: "~/code/moltis",
                systemPrompt: "Focus on Rust, SwiftUI, and clean test coverage.",
                autoWorktree: true,
                detected: true
            ),
            ProjectSummary(
                id: "travel",
                label: "Tokyo Spring Trip",
                directory: nil,
                systemPrompt: "Track flights, hotels, and neighborhood recommendations.",
                autoWorktree: false,
                detected: false
            ),
            ProjectSummary(
                id: "homelab",
                label: "Home Lab",
                directory: "/srv/moltis",
                systemPrompt: "Monitor Docker sandboxes, TLS renewals, and backups.",
                autoWorktree: false,
                detected: true
            )
        ]
    }

    static func makeProjectLabels() -> [String: String] {
        Dictionary(uniqueKeysWithValues: makeProjects().map { ($0.id, $0.label) })
    }
}

extension DemoFixtures {
    static func makeSpaceCustomizations() -> [String: SpaceCustomization] {
        [
            "engineering": makeEngineeringCustomization(),
            "travel": makeTravelCustomization(),
            "homelab": makeHomelabCustomization()
        ]
    }

    private static func makeEngineeringCustomization() -> SpaceCustomization {
        SpaceCustomization(
            projectId: "engineering",
            emoji: "⚡️",
            subtitle: "iOS app, Rust gateway & TestFlight releases",
            routineContexts: [.work],
            metrics: [
                SpaceMetric(label: "Open PRs", value: "2", symbol: "arrow.triangle.pull"),
                SpaceMetric(label: "CI", value: "Green", symbol: "checkmark.seal.fill")
            ],
            checklist: [
                SpaceChecklistItem(title: "Ship iOS Connect redesign", isCompleted: true),
                SpaceChecklistItem(title: "Verify nearby Bonjour discovery", isCompleted: true),
                SpaceChecklistItem(title: "Run nightly benchmark check", isCompleted: false)
            ],
            boundCronId: "cron-dep-audit",
            linkedSessionKeys: ["demo:ios-release"]
        )
    }

    private static func makeTravelCustomization() -> SpaceCustomization {
        SpaceCustomization(
            projectId: "travel",
            emoji: "✈️",
            subtitle: "Shibuya, Kyoto & Hakone itinerary",
            routineContexts: [.travel, .weekend],
            metrics: [
                SpaceMetric(label: "Days", value: "9", symbol: "calendar"),
                SpaceMetric(label: "Booked", value: "4/5", symbol: "checkmark.circle")
            ],
            checklist: [
                SpaceChecklistItem(title: "Reserve Shinkansen seats", isCompleted: true),
                SpaceChecklistItem(title: "Book Hakone ryokan dinner", isCompleted: false)
            ],
            boundCronId: nil,
            linkedSessionKeys: ["demo:tokyo-trip"]
        )
    }

    private static func makeHomelabCustomization() -> SpaceCustomization {
        SpaceCustomization(
            projectId: "homelab",
            emoji: "🏡",
            subtitle: "Docker sandboxes & local gateway",
            routineContexts: [.weekend, .morning],
            metrics: [
                SpaceMetric(label: "Uptime", value: "24d", symbol: "bolt.fill"),
                SpaceMetric(label: "Sandboxes", value: "3", symbol: "shippingbox")
            ],
            checklist: [
                SpaceChecklistItem(title: "Verify weekly backup snapshot", isCompleted: true),
                SpaceChecklistItem(title: "Prune old container layers", isCompleted: false)
            ],
            boundCronId: "cron-morning-brief",
            linkedSessionKeys: ["demo:home-server"]
        )
    }

    static func makeSessions(now: Date = Date()) -> [ChatSession] {
        [
            ChatSession(
                key: "main", title: "Welcome to Moltis",
                preview: "Try sending a message, switching tabs, or toggling a routine.",
                updatedAt: now.addingTimeInterval(-120), messageCount: 3, unreadCount: 0,
                model: defaultModelId, pinned: true
            ),
            ChatSession(
                key: "cron:morning-brief", title: "Morning Brief",
                preview: "3 PRs merged overnight, 2 calendar items today, and zero server alerts.",
                updatedAt: now.addingTimeInterval(-1_500), messageCount: 2, unreadCount: 1,
                model: defaultModelId
            ),
            ChatSession(
                key: "demo:ios-release", title: "iOS TestFlight Release",
                preview: "Build 202612190801 passed validation with zero warnings.",
                updatedAt: now.addingTimeInterval(-3_600), messageCount: 4, unreadCount: 2,
                model: defaultModelId, projectId: "engineering"
            ),
            ChatSession(
                key: "demo:tokyo-trip", title: "Tokyo Spring Itinerary",
                preview: "Added coffee spots in Shimokitazawa and morning train times to Kyoto.",
                updatedAt: now.addingTimeInterval(-10_800), messageCount: 3, unreadCount: 1,
                model: "gpt-5.4", projectId: "travel"
            ),
            ChatSession(
                key: "demo:home-server", title: "Docker Sandbox Setup",
                preview: "All 3 isolated containers healthy — CPU at 4%, memory 1.2 GB.",
                updatedAt: now.addingTimeInterval(-28_800), messageCount: 2, unreadCount: 0,
                model: "gemini-2.5-pro", projectId: "homelab"
            )
        ]
    }

    static func makeCronJobs(now: Date = Date()) -> [CronJobItem] {
        [
            CronJobItem(
                id: "cron-morning-brief",
                name: "Morning Brief",
                enabled: true,
                deleteAfterRun: false,
                sessionTarget: "Daily · 7:30 AM",
                createdAt: now.addingTimeInterval(-86_400 * 14),
                updatedAt: now.addingTimeInterval(-1_500)
            ),
            CronJobItem(
                id: "cron-dep-audit",
                name: "Dependency Security Audit",
                enabled: true,
                deleteAfterRun: false,
                sessionTarget: "Mon · 9:00 AM",
                createdAt: now.addingTimeInterval(-86_400 * 10),
                updatedAt: now.addingTimeInterval(-43_200)
            ),
            CronJobItem(
                id: "cron-memory-digest",
                name: "Weekly Memory Digest",
                enabled: false,
                deleteAfterRun: false,
                sessionTarget: "Sun · 6:00 PM",
                createdAt: now.addingTimeInterval(-86_400 * 7),
                updatedAt: now.addingTimeInterval(-86_400)
            )
        ]
    }

    static func makeCronStatus(now: Date = Date()) -> CronStatusSummary {
        CronStatusSummary(
            running: true,
            jobCount: 3,
            enabledCount: 2,
            nextRunAt: now.addingTimeInterval(3_600)
        )
    }

    static func makeChannels() -> [ChannelSummary] {
        [
            ChannelSummary(
                id: "chan-telegram", name: "Telegram Bot", type: "telegram",
                status: "online", accountId: "tg-1"
            ),
            ChannelSummary(
                id: "chan-slack", name: "Workspace Slack", type: "slack",
                status: "online", accountId: "sl-1"
            )
        ]
    }

    static func makePendingSenders(now: Date = Date()) -> [PendingChannelSender] {
        [
            PendingChannelSender(
                id: "demo-sender-1",
                peerId: "alex_dev",
                senderName: "Alex Rivera",
                username: "alex_dev",
                messageCount: 1,
                lastSeen: now.addingTimeInterval(-420),
                allowed: false,
                otpCode: "482 915",
                otpExpiresAt: now.addingTimeInterval(600),
                accountId: "tg-1",
                channelType: "telegram"
            )
        ]
    }

    static func makeMcpServers() -> [McpServerSummary] {
        [
            McpServerSummary(
                id: "mcp-github",
                name: "github",
                displayName: "GitHub",
                enabled: true,
                status: "running",
                transport: "stdio",
                toolCount: 14
            ),
            McpServerSummary(
                id: "mcp-fs",
                name: "filesystem",
                displayName: "Workspace Files",
                enabled: true,
                status: "running",
                transport: "stdio",
                toolCount: 8
            )
        ]
    }

    static func makeSkills() -> [SkillSummary] {
        [
            SkillSummary(
                id: "skill-search",
                name: "web-search",
                description: "Search the web with privacy-preserving fetch and citations.",
                eligible: true,
                isProtected: false
            ),
            SkillSummary(
                id: "skill-pr",
                name: "github-pr-review",
                description: "Summarize pull requests, CI checks, and review threads.",
                eligible: true,
                isProtected: false
            ),
            SkillSummary(
                id: "skill-brief",
                name: "daily-brief",
                description: "Compile overnight updates, calendar highlights, and open tasks.",
                eligible: true,
                isProtected: true
            )
        ]
    }

    static let voice = VoiceSummary(
        ttsEnabled: true,
        ttsProvider: "OpenAI",
        sttEnabled: true,
        sttProvider: "Whisper (Local)",
        voicewakeEnabled: false
    )
}
