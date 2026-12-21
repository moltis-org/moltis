import SwiftUI

enum GatewaySettingDestination: String, CaseIterable, Identifiable, Hashable {
    // Assistant & Models
    case agents
    case userProfile

    // Channels & Voice
    case phone
    case notifications

    // Tools & Integrations
    case connectors
    case toolApprovals
    case sandboxes

    // Automation
    case webhooks
    case hooks
    case runHistory

    // Security & Access
    case authentication
    case encryption
    case remoteAccess
    case ssh
    case networkAudit

    // System & Data
    case files
    case imports
    case nodes
    case environment
    case configuration
    case logs
    case terminal
    case instrumentation
    case graphql

    var id: Self { self }

    var category: GatewaySettingsCategory {
        switch self {
        case .agents, .userProfile: .assistant
        case .phone, .notifications: .channels
        case .connectors, .toolApprovals, .sandboxes: .tools
        case .webhooks, .hooks, .runHistory: .automation
        case .authentication, .encryption, .remoteAccess, .ssh, .networkAudit: .security
        case .files, .imports, .nodes, .environment, .configuration,
             .logs, .terminal, .instrumentation, .graphql: .system
        }
    }

    var title: String {
        switch self {
        case .agents: "Agents"
        case .userProfile: "User Profile"
        case .phone: "Phone"
        case .notifications: "Notifications"
        case .connectors: "Connectors"
        case .toolApprovals: "Tool Approvals"
        case .sandboxes: "Sandboxes"
        case .webhooks: "Webhooks"
        case .hooks: "Hooks"
        case .runHistory: "Run History"
        case .authentication: "Authentication"
        case .encryption: "Encryption"
        case .remoteAccess: "Remote Access"
        case .ssh: "SSH"
        case .networkAudit: "Network Audit"
        case .files: "Files"
        case .imports: "Imports"
        case .nodes: "Nodes"
        case .environment: "Environment"
        case .configuration: "Configuration"
        case .logs: "Logs"
        case .terminal: "Terminal"
        case .instrumentation: "Instrumentation"
        case .graphql: "GraphQL"
        }
    }

    var symbol: String {
        switch self {
        case .agents: "person.2.fill"
        case .userProfile: "person.crop.circle.fill"
        case .phone: "phone.fill"
        case .notifications: "bell.fill"
        case .connectors: "link"
        case .toolApprovals: "shield.lefthalf.filled"
        case .sandboxes: "shippingbox.fill"
        case .webhooks: "globe"
        case .hooks: "arrow.triangle.branch"
        case .runHistory: "clock.arrow.circlepath"
        case .authentication: "person.badge.key.fill"
        case .encryption: "lock.fill"
        case .remoteAccess: "network"
        case .ssh: "terminal.fill"
        case .networkAudit: "waveform.path.ecg"
        case .files: "doc.text.fill"
        case .imports: "square.and.arrow.down.fill"
        case .nodes: "desktopcomputer"
        case .environment: "curlybraces"
        case .configuration: "slider.horizontal.3"
        case .logs: "list.bullet.rectangle.fill"
        case .terminal: "terminal.fill"
        case .instrumentation: "waveform.path.ecg"
        case .graphql: "network"
        }
    }

    var webSectionId: String {
        switch self {
        case .agents: "agents"
        case .userProfile: "profile"
        case .phone: "phone"
        case .notifications: "notifications"
        case .connectors: "connectors"
        case .toolApprovals: "tools"
        case .sandboxes: "sandboxes"
        case .webhooks: "webhooks"
        case .hooks: "hooks"
        case .runHistory: "crons"
        case .authentication: "security"
        case .encryption: "vault"
        case .remoteAccess: "remote-access"
        case .ssh: "ssh"
        case .networkAudit: "network-audit"
        case .files: "files"
        case .imports: "import"
        case .nodes: "nodes"
        case .environment: "environment"
        case .configuration: "config"
        case .logs: "logs"
        case .terminal: "terminal"
        case .instrumentation: "instrumentation"
        case .graphql: "graphql"
        }
    }

    var description: String {
        switch self {
        case .agents:
            "Manage assistant personas, agent presets, and model overrides configured on your gateway."
        case .userProfile:
            "Configure your preferred name, timezone, and personal context shared with your assistant."
        case .phone:
            "Configure incoming and outgoing voice call integrations on your Moltis gateway."
        case .notifications:
            "Choose which gateway events deliver alerts across messaging channels and devices."
        case .connectors:
            "Link external accounts and OAuth services that your assistant can call as tools."
        case .toolApprovals:
            "Review pending tool executions and configure which actions require confirmation."
        case .sandboxes:
            "Control container isolation (Docker or Apple Container) used when tools execute commands."
        case .webhooks:
            "Inspect inbound and outbound webhooks that trigger routines or notify external systems."
        case .hooks:
            "Configure lifecycle hooks that run automatically before or after tool and session events."
        case .runHistory:
            "Review recent scheduled job executions, durations, and output transcripts."
        case .authentication:
            "Manage passkeys, passwords, active sessions, and scoped API keys on the gateway."
        case .encryption:
            "Lock, unlock, or rotate the encrypted secret vault used for provider keys and tokens."
        case .remoteAccess:
            "Review how this gateway is exposed over LAN, Tailscale, reverse proxy, or Sheprd Relay."
        case .ssh:
            "Manage SSH keys and trusted hosts used by remote tools and workspace automations."
        case .networkAudit:
            "Inspect outbound HTTP requests, SSRF protections, and allowed domains."
        case .files:
            "Browse workspace files, MEMORY.md, and agent documents stored in your gateway data directory."
        case .imports:
            "Import conversations, prompts, or settings from other assistants into Moltis."
        case .nodes:
            "Monitor paired companion devices and worker nodes connected to this gateway."
        case .environment:
            "Configure encrypted environment variables injected into tools and sandboxes."
        case .configuration:
            "Inspect and validate your gateway's moltis.toml configuration file."
        case .logs:
            "Stream structured gateway logs for troubleshooting providers, channels, and tools."
        case .terminal:
            "Open an interactive shell session on your gateway host or inside a sandbox."
        case .instrumentation:
            "Inspect OpenTelemetry tracing, Prometheus metrics, and latency histograms."
        case .graphql:
            "Control the gateway's GraphQL API endpoint used by the iOS app and developer tools."
        }
    }
}

// MARK: - Live summaries (honest state, never fabricated)

struct GatewaySettingsSummary {
    let connectionState: ConnectionState
    let isDemoMode: Bool
    let isRelay: Bool
    let serverURLScheme: String?
    let serverHost: String?
    let serverVersion: String?
    let selectedModelId: String?
    let boundAgentName: String?
    let modelCount: Int
    let identity: AgentIdentitySummary
    let usage: UsageSummary?
    let memory: MemorySummary?
    let heartbeat: HeartbeatSummary?
    let cronStatus: CronStatusSummary?
    let cronJobs: [CronJobItem]
    let channels: [ChannelSummary]
    let pendingSenderCount: Int
    let mcpServers: [McpServerSummary]
    let skills: [SkillSummary]
    let projects: [ProjectSummary]
    let voice: VoiceSummary

    @MainActor
    init(connectionStore: ConnectionStore, assistantStore: AssistantStore, modelStore: ModelStore) {
        self.connectionState = connectionStore.state
        self.isDemoMode = connectionStore.isDemoMode
        self.isRelay = connectionStore.server?.isRelay == true
        self.serverURLScheme = connectionStore.server?.url.scheme?.lowercased()
        self.serverHost = connectionStore.serverHost
        self.serverVersion = connectionStore.serverVersion
        self.selectedModelId = modelStore.selectedModelId
        self.boundAgentName = modelStore.boundAgent?.name
        self.modelCount = modelStore.models.count
        self.identity = assistantStore.identity
        self.usage = assistantStore.usage
        self.memory = assistantStore.memory
        self.heartbeat = assistantStore.heartbeat
        self.cronStatus = assistantStore.cronStatus
        self.cronJobs = assistantStore.cronJobs
        self.channels = assistantStore.channels
        self.pendingSenderCount = assistantStore.sendersAwaitingApproval.count
        self.mcpServers = assistantStore.mcpServers
        self.skills = assistantStore.skills
        self.projects = assistantStore.projects
        self.voice = assistantStore.voice
    }

    var shortModelName: String {
        if let boundAgentName { return boundAgentName }
        guard let selectedModelId, !selectedModelId.isEmpty else {
            return modelCount > 0 ? "Default" : "Not set"
        }
        let cleaned = selectedModelId.components(separatedBy: "::").last ?? selectedModelId
        if cleaned.lowercased().hasPrefix("claude-") {
            return cleaned
                .dropFirst("claude-".count)
                .replacingOccurrences(of: "-", with: " ")
                .capitalized
                .replacingOccurrences(of: " 4 6", with: " 4.6")
                .replacingOccurrences(of: " 4 5", with: " 4.5")
        }
        return cleaned
    }

    var nextRunValue: String {
        if let nextRun = cronStatus?.nextRunAt {
            return nextRun.formatted(date: .omitted, time: .shortened)
        }
        if !cronJobs.isEmpty {
            let enabled = cronJobs.filter(\.enabled).count
            return enabled == 0 ? "Paused" : "\(enabled) active"
        }
        if heartbeat?.enabled == true {
            return heartbeat?.scheduleSummary ?? "Active"
        }
        return connectionState.isConnected ? "None" : "Offline"
    }

    var needsProviderSetup: Bool {
        connectionState.isConnected && !isDemoMode && modelCount == 0 && selectedModelId == nil
    }

    var onlineChannelCount: Int {
        channels.filter(\.isOnline).count
    }

    var totalMcpToolCount: Int {
        mcpServers.filter(\.enabled).reduce(0) { $0 + $1.toolCount }
    }

    var runningMcpCount: Int {
        mcpServers.filter(\.isRunning).count
    }

    var transportLabel: String {
        if isDemoMode { return "Demo" }
        if !connectionState.isConnected { return "Offline" }
        return isRelay ? "Relay" : "Direct"
    }

    var connectionTransportDescription: String {
        Self.transportDescription(
            isDemoMode: isDemoMode,
            isConnected: connectionState.isConnected,
            isRelay: isRelay,
            urlScheme: serverURLScheme
        )
    }

    static func transportDescription(
        isDemoMode: Bool,
        isConnected: Bool,
        isRelay: Bool,
        urlScheme: String?
    ) -> String {
        if isDemoMode { return "Demo Mode (Local)" }
        if !isConnected { return "Disconnected" }
        if isRelay { return "Sheprd Relay (E2E)" }
        switch urlScheme?.lowercased() {
        case "https": return "Direct HTTPS"
        case "http": return "Direct HTTP"
        default: return "Direct"
        }
    }

    func summary(for category: GatewaySettingsCategory) -> String? {
        guard isDemoMode || connectionState.isConnected else { return "Offline" }
        switch category {
        case .assistant: return shortModelName
        case .channels: return channelsSummary
        case .tools: return toolsSummary
        case .automation: return automationSummary
        case .security: return pendingSenderCount > 0 ? "\(pendingSenderCount) pending" : transportLabel
        case .system: return systemSummary
        }
    }

    private var channelsSummary: String {
        if !channels.isEmpty { return "\(onlineChannelCount) online" }
        return voice.voicewakeEnabled ? "Voice on" : "0 channels"
    }

    private var toolsSummary: String {
        if totalMcpToolCount > 0 { return "\(totalMcpToolCount) tools" }
        if !skills.isEmpty { return "\(skills.count) skills" }
        return "0 tools"
    }

    private var automationSummary: String {
        if !cronJobs.isEmpty {
            return cronJobs.count == 1 ? "1 job" : "\(cronJobs.count) jobs"
        }
        return heartbeat?.enabled == true ? "Heartbeat on" : "0 jobs"
    }

    private var systemSummary: String {
        if isDemoMode { return "Demo" }
        if let serverVersion, !serverVersion.isEmpty { return "v\(serverVersion)" }
        return "Online"
    }
}
