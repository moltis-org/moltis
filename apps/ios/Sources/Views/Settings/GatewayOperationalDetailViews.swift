import SwiftUI

// MARK: - MCP Servers & Tools

struct McpServersSettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore

    var body: some View {
        List {
            if assistantStore.mcpServers.isEmpty {
                Section {
                    Label("No MCP servers configured on this gateway.", systemImage: "puzzlepiece.extension.fill")
                        .foregroundStyle(.secondary)
                }
            } else {
                Section("MCP Tool Servers") {
                    ForEach(assistantStore.mcpServers) { server in
                        HStack(spacing: MoltisTokens.Space.lg) {
                            let iconColor = server.isRunning
                                ? GatewaySettingsCategory.tools.tint
                                : MoltisTokens.Status.unknown
                            SettingsIcon(symbol: "puzzlepiece.extension.fill", color: iconColor)
                            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                                Text(server.displayName)
                                    .font(.body)
                                Text(mcpSubtitle(for: server))
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 0)
                            StatusPill(
                                text: server.isRunning ? "\(server.toolCount) tools" : server.status.capitalized,
                                color: server.isRunning ? MoltisTokens.Status.idle : MoltisTokens.Status.unknown,
                                ink: server.isRunning ? MoltisTokens.StatusInk.idle : nil,
                                look: server.isRunning ? .tinted : .neutral,
                                monospacedDigits: true
                            )
                        }
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("MCP Servers & Tools")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await assistantStore.refreshRoutines() }
    }

    private func mcpSubtitle(for server: McpServerSummary) -> String {
        if let transport = server.transport, !transport.isEmpty {
            return "\(server.name) · \(transport)"
        }
        return server.name
    }
}

// MARK: - Heartbeat

struct HeartbeatSettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var connectionStore: ConnectionStore

    var body: some View {
        List {
            Section("Configuration") {
                if let heartbeat = assistantStore.heartbeat {
                    LabeledContent("Status", value: heartbeat.enabled ? "Enabled" : "Paused")
                    LabeledContent("Schedule", value: heartbeat.scheduleSummary)
                    if let model = heartbeat.model, !model.isEmpty {
                        LabeledContent("Model", value: model)
                    }
                    if let channel = heartbeat.channel, !channel.isEmpty {
                        LabeledContent("Delivery", value: heartbeat.deliver ? channel : "In-app only")
                    }
                    if let source = heartbeat.promptSource, !source.isEmpty {
                        LabeledContent("Prompt Source", value: source)
                    }
                } else {
                    Text("Heartbeat status is unavailable.")
                        .foregroundStyle(.secondary)
                }
            }

            if let prompt = assistantStore.heartbeat?.prompt, !prompt.isEmpty {
                Section("Prompt") {
                    Text(prompt)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }

            Section {
                Button {
                    Task { await assistantStore.runHeartbeat() }
                } label: {
                    HStack(spacing: MoltisTokens.Space.md) {
                        if assistantStore.actionInFlight.contains("heartbeat-run") {
                            ProgressView().controlSize(.small)
                        } else {
                            Image(systemName: "heart.text.square.fill")
                        }
                        Text("Run Heartbeat Now")
                    }
                }
                .disabled(
                    !connectionStore.state.isConnected
                        || assistantStore.actionInFlight.contains("heartbeat-run")
                )
            }

            SettingsFeedbackSection()
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Heartbeat")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await assistantStore.refreshOverview() }
    }
}

// MARK: - Projects

struct ProjectsSettingsView: View {
    @EnvironmentObject var assistantStore: AssistantStore

    var body: some View {
        List {
            if assistantStore.projects.isEmpty {
                Section {
                    Label("No projects configured on this gateway.", systemImage: "folder.fill")
                        .foregroundStyle(.secondary)
                }
            } else {
                Section("\(assistantStore.projects.count) Projects") {
                    ForEach(assistantStore.projects) { project in
                        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                            HStack {
                                Text(project.label)
                                    .font(.headline)
                                Spacer(minLength: 0)
                                if project.autoWorktree {
                                    StatusPill(
                                        text: "Auto-worktree",
                                        color: MoltisTokens.Status.done,
                                        ink: MoltisTokens.StatusInk.done,
                                        look: .tinted
                                    )
                                }
                            }
                            if let directory = project.directory, !directory.isEmpty {
                                Text(directory)
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                            }
                            if let prompt = project.systemPrompt, !prompt.isEmpty {
                                Text(prompt)
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                            }
                        }
                        .padding(.vertical, MoltisTokens.Space.xxs)
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle("Projects")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await assistantStore.refreshSpaces() }
    }
}

// MARK: - Web-managed / status-only gateway sections

struct GatewayManagedSectionView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var assistantStore: AssistantStore
    @Environment(\.openURL) private var openURL

    let destination: GatewaySettingDestination
    let onNavigate: (AccountRoute) -> Void

    private var directWebSettingsURL: URL? {
        guard !connectionStore.isDemoMode,
              let server = connectionStore.server,
              !server.isRelay else { return nil }
        return server.url.appendingPathComponent("settings/\(destination.webSectionId)")
    }

    var body: some View {
        List {
            Section {
                HStack(spacing: MoltisTokens.Space.lg) {
                    SettingsIcon(symbol: destination.symbol, color: destination.category.tint)
                    VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                        Text(destination.title)
                            .font(.headline)
                        Text(destination.description)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(.vertical, MoltisTokens.Space.xs)
            }

            liveContextSection

            Section("Manage on Gateway") {
                if connectionStore.isDemoMode {
                    Label(
                        "Previewing \(destination.title) in Demo Mode. Connect a Moltis gateway to edit this section.",
                        systemImage: "sparkles"
                    )
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                } else if let url = directWebSettingsURL {
                    Button {
                        openURL(url)
                    } label: {
                        Label("Open in Gateway Web UI", systemImage: "safari")
                    }
                } else if connectionStore.server?.isRelay == true {
                    Label(
                        "Connected via Sheprd Relay. Open Moltis on your host to configure \(destination.title).",
                        systemImage: "network"
                    )
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                } else {
                    Label("Gateway is offline.", systemImage: "wifi.slash")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle(destination.title)
        .navigationBarTitleDisplayMode(.inline)
    }

    @ViewBuilder
    private var liveContextSection: some View {
        switch destination {
        case .agents:
            Section("Active Agent") {
                LabeledContent("Name", value: assistantStore.identity.name)
                LabeledContent("Avatar", value: assistantStore.identity.emoji)
                SettingsActionRow(
                    title: "Edit Persona & SOUL.md",
                    detail: assistantStore.identity.name,
                    symbol: "signature",
                    color: GatewaySettingsCategory.assistant.tint
                ) { onNavigate(.persona) }
            }
        case .toolApprovals:
            Section("Pending Approvals") {
                let count = connectionStore.approvals.requests.count
                LabeledContent("Waiting for Approval", value: "\(count)")
            }
        case .runHistory:
            Section {
                if assistantStore.cronJobs.isEmpty {
                    Text("No scheduled jobs configured yet.")
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(assistantStore.cronJobs) { job in
                        LabeledContent(
                            job.name,
                            value: job.updatedAt?.formatted(date: .abbreviated, time: .shortened) ?? "Not available"
                        )
                    }
                }
            } header: {
                Text("Job Edit History")
            } footer: {
                Text(
                    "Timestamps reflect when each job was last created or edited. "
                        + "Execution logs are available in the Gateway Web UI."
                )
            }
        case .authentication, .remoteAccess:
            Section("Current Connection") {
                LabeledContent(
                    "Transport",
                    value: GatewaySettingsSummary.transportDescription(
                        isDemoMode: connectionStore.isDemoMode,
                        isConnected: connectionStore.state.isConnected,
                        isRelay: connectionStore.server?.isRelay == true,
                        urlScheme: connectionStore.server?.url.scheme
                    )
                )
                if let host = connectionStore.serverHost {
                    LabeledContent("Host", value: host)
                }
                LabeledContent("Pending Channel Approvals", value: "\(assistantStore.sendersAwaitingApproval.count)")
            }
        case .graphql:
            Section("Endpoint Status") {
                LabeledContent(
                    "GraphQL Client",
                    value: connectionStore.isDemoMode
                        ? "Demo (Offline)"
                        : (connectionStore.graphqlClient != nil ? "Active" : "Unavailable")
                )
                if let host = connectionStore.serverHost {
                    LabeledContent("Host", value: host)
                }
            }
        case .notifications:
            Section("On This iPhone") {
                SettingsActionRow(
                    title: "App Preferences",
                    detail: "Alerts & banners",
                    symbol: "iphone",
                    color: .indigo
                ) { onNavigate(.appPreferences) }
            }
        default:
            EmptyView()
        }
    }
}
