import SwiftUI

struct GatewayCategoryView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var modelStore: ModelStore
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var providerStore: ProviderStore
    @EnvironmentObject var codingAgentStore: CodingAgentStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject var appLockManager: AppLockManager

    let category: GatewaySettingsCategory
    let onNavigate: (AccountRoute) -> Void

    var summary: GatewaySettingsSummary {
        GatewaySettingsSummary(
            connectionStore: connectionStore,
            assistantStore: assistantStore,
            modelStore: modelStore
        )
    }

    var gatewayName: String {
        if connectionStore.isDemoMode { return assistantStore.identity.name }
        return authManager.activeServer?.name ?? connectionStore.agentName ?? "Moltis"
    }

    var assistantName: String {
        connectionStore.agentName ?? assistantStore.identity.name
    }

    var body: some View {
        List {
            categoryStatusBanner

            switch category {
            case .assistant: assistantSections
            case .channels: channelsSections
            case .tools: toolsSections
            case .automation: automationSections
            case .security: securitySections
            case .system: systemSections
            }

            SettingsFeedbackSection()
        }
        .listStyle(.insetGrouped)
        .navigationTitle(category.title)
        .toolbar {
            ToolbarItem(placement: .principal) {
                gatewayContextBadge
            }
        }
        .refreshable {
            await assistantStore.refreshAll()
        }
    }

    private var gatewayContextBadge: some View {
        HStack(spacing: MoltisTokens.Space.xs) {
            Text(connectionStore.agentEmoji ?? authManager.activeServer?.displayEmoji ?? "🤖")
                .font(.caption)
            Text(gatewayName)
                .font(.subheadline.weight(.semibold))
                .lineLimit(1)
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Gateway \(gatewayName)")
    }

    @ViewBuilder
    private var categoryStatusBanner: some View {
        if !connectionStore.isDemoMode, !connectionStore.state.isConnected {
            Section {
                BannerCard(
                    symbol: "wifi.slash",
                    tint: MoltisTokens.Status.working,
                    title: "Gateway offline",
                    message: "Showing last known values. Reconnect to \(gatewayName) to refresh or edit."
                )
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
            }
        } else if assistantStore.restrictedCapabilities {
            Section {
                Label(
                    "Scoped session · Some gateway controls are read-only.",
                    systemImage: "lock.shield"
                )
                .font(.caption)
                .foregroundStyle(.secondary)
            }
        }
    }
}

// MARK: - 1. Assistant & Models

extension GatewayCategoryView {
    @ViewBuilder
    var assistantSections: some View {
        Section("Models") {
            SettingsActionRow(
                title: "Chat Model",
                detail: summary.shortModelName,
                symbol: "sparkles",
                color: GatewaySettingsCategory.assistant.tint,
                subtitle: "Current conversation"
            ) { onNavigate(.modelPicker) }
                .disabled(!connectionStore.canChangeModel)

            SettingsActionRow(
                title: "Model Providers",
                detail: activeProvidersSummary,
                symbol: "key.fill",
                color: MoltisTokens.Status.working
            ) { onNavigate(.modelProviders) }

            SettingsActionRow(
                title: "Coding Agents",
                detail: codingAgentStore.summary,
                symbol: "terminal.fill",
                color: .indigo,
                subtitle: "Claude Code, Gemini CLI, Codex"
            ) { onNavigate(.codingAgents) }
        }
        .task {
            if !providerStore.hasLoaded { await providerStore.load() }
            if !codingAgentStore.hasLoaded { await codingAgentStore.refresh() }
        }

        Section("Assistant") {
            SettingsActionRow(
                title: "Agents",
                detail: "1",
                symbol: "person.2.fill",
                color: .indigo,
                subtitle: assistantName
            ) { onNavigate(.managedSection(.agents)) }

            SettingsActionRow(
                title: "Persona",
                detail: assistantStore.identity.name,
                symbol: "signature",
                color: GatewaySettingsCategory.assistant.tint,
                subtitle: "Name, personality and instructions"
            ) { onNavigate(.persona) }

            SettingsActionRow(
                title: "Memory",
                detail: memorySummaryDetail,
                symbol: "brain.head.profile",
                color: .pink,
                subtitle: "What \(assistantName) remembers"
            ) { onNavigate(.memory) }
        }

        Section("Personalization") {
            SettingsActionRow(
                title: "User Profile",
                detail: nil,
                symbol: "person.crop.circle.fill",
                color: GatewaySettingsCategory.channels.tint
            ) { onNavigate(.managedSection(.userProfile)) }
        }

        Section {
            Button { onNavigate(.usage) } label: {
                HStack(spacing: MoltisTokens.Space.lg) {
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                        Text(usageHeadlineLabel)
                            .font(.caption.weight(.medium))
                            .foregroundStyle(.secondary)
                        Text(usagePrimaryMetric)
                            .font(.title2.bold().monospacedDigit())
                            .foregroundStyle(.primary)
                        if let usage = assistantStore.usage {
                            Text("\(usage.formattedTotalTokens) tokens")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chart.bar.fill")
                        .font(.title2)
                        .foregroundStyle(GatewaySettingsCategory.assistant.tint)
                    Image(systemName: "chevron.forward")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                        .accessibilityHidden(true)
                }
                .padding(.vertical, MoltisTokens.Space.xs)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        } header: {
            Text("Usage & Cost")
        } footer: {
            Text("Estimated model usage across sessions on \(gatewayName).")
        }
    }

    private var activeProvidersSummary: String {
        if let summary = providerStore.groups.summary { return summary }
        let providers = Array(Set(modelStore.models.map(\.provider))).sorted()
        if providers.isEmpty { return "Set up" }
        if providers.count == 1 { return providers[0] }
        return "\(providers[0]) +\(providers.count - 1)"
    }

    private var memorySummaryDetail: String {
        guard let memory = assistantStore.memory else {
            return connectionStore.state.isConnected ? "Unavailable" : "Offline"
        }
        return memory.enabled ? "On" : "Off"
    }

    private var usageHeadlineLabel: String {
        guard let usage = assistantStore.usage else { return "Usage" }
        return usage.sessionCount == 1 ? "1 session" : "\(usage.sessionCount) sessions"
    }

    private var usagePrimaryMetric: String {
        if let cost = assistantStore.usage?.formattedCost { return cost }
        if let usage = assistantStore.usage { return "\(usage.formattedTotalTokens) tokens" }
        return "No usage yet"
    }
}

// MARK: - 2. Channels & Voice

extension GatewayCategoryView {
    @ViewBuilder
    var channelsSections: some View {
        Section("Messaging") {
            if assistantStore.channels.isEmpty {
                Label("No messaging channels connected", systemImage: "paperplane")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(assistantStore.channels) { channel in
                    HStack(spacing: MoltisTokens.Space.lg) {
                        SettingsIcon(symbol: channel.systemImage, color: channelColor(for: channel))
                        VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                            Text(channel.name)
                                .foregroundStyle(.primary)
                            if let accountId = channel.accountId, !accountId.isEmpty {
                                Text(accountId)
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        Spacer(minLength: 0)
                        HStack(spacing: MoltisTokens.Space.xs) {
                            Circle()
                                .fill(channel.isOnline ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown)
                                .frame(width: 7, height: 7)
                            Text(channel.isOnline ? "Online" : channel.status.capitalized)
                                .font(.subheadline)
                                .foregroundStyle(channel.isOnline ? MoltisTokens.StatusInk.idle : .secondary)
                        }
                    }
                }
            }
        }

        if !assistantStore.sendersAwaitingApproval.isEmpty {
            Section("Pending Sender Approvals") {
                ForEach(assistantStore.sendersAwaitingApproval) { sender in
                    PendingSenderApprovalCard(
                        sender: sender,
                        isBusy: assistantStore.actionInFlight.contains("sender-approve-\(sender.id)")
                            || assistantStore.actionInFlight.contains("sender-deny-\(sender.id)"),
                        onApprove: { Task { await assistantStore.approveSender(sender) } },
                        onDeny: { Task { await assistantStore.denySender(sender) } }
                    )
                }
            }
        }

        Section("Voice & Calls") {
            SettingsActionRow(
                title: "Voice",
                detail: voiceSummaryDetail,
                symbol: "waveform",
                color: .pink,
                subtitle: "Speech input and output"
            ) { onNavigate(.voiceSettings) }

            SettingsActionRow(
                title: "Phone",
                detail: "Web UI",
                symbol: "phone.fill",
                color: MoltisTokens.Status.done,
                subtitle: "Incoming and outgoing calls"
            ) { onNavigate(.managedSection(.phone)) }
        }

        Section {
            SettingsActionRow(
                title: "Notifications",
                detail: nil,
                symbol: "bell.fill",
                color: MoltisTokens.Status.blocked,
                subtitle: "Where \(assistantName) sends alerts"
            ) { onNavigate(.managedSection(.notifications)) }
        } header: {
            Text("Delivery")
        } footer: {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
                Text("For banners and sounds on this iPhone, open App Preferences.")
                Button("Open App Preferences") {
                    onNavigate(.appPreferences)
                }
                .font(.footnote.weight(.semibold))
            }
            .padding(.top, MoltisTokens.Space.xs)
        }
    }

    private var voiceSummaryDetail: String {
        if assistantStore.voice.voicewakeEnabled { return "Wake on" }
        if assistantStore.voice.ttsEnabled, let provider = assistantStore.voice.ttsProvider {
            return provider
        }
        return "System"
    }

    private func channelColor(for channel: ChannelSummary) -> Color {
        switch channel.type.lowercased() {
        case "telegram": GatewaySettingsCategory.channels.tint
        case "slack": .purple
        case "whatsapp": MoltisTokens.Status.idle
        case "discord": .indigo
        default: MoltisTokens.Brand.accent
        }
    }
}
