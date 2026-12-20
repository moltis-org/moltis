import SwiftUI

// MARK: - 4. Automation

extension GatewayCategoryView {
    @ViewBuilder
    var automationSections: some View {
        if let nextJob = assistantStore.cronJobs.first(where: \.enabled),
           let nextRun = assistantStore.cronStatus?.nextRunAt {
            Section {
                BannerCard(
                    symbol: "calendar.badge.clock",
                    tint: GatewaySettingsCategory.automation.tint,
                    title: nextJob.name,
                    message: "Next run \(nextRun.formatted(date: .abbreviated, time: .shortened))"
                )
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
            }
        }

        Section("Scheduled Jobs") {
            if assistantStore.cronJobs.isEmpty {
                Label("No scheduled jobs configured yet", systemImage: "calendar.badge.clock")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(assistantStore.cronJobs) { job in
                    CronJobRow(
                        job: job,
                        isRunning: assistantStore.actionInFlight.contains("cron-run-\(job.id)"),
                        isToggling: assistantStore.actionInFlight.contains("cron-toggle-\(job.id)"),
                        isConnected: connectionStore.state.isConnected,
                        onToggle: { enabled in
                            Task { await assistantStore.toggleCron(id: job.id, enabled: enabled) }
                        },
                        onRunOnce: {
                            Task { await assistantStore.runCron(id: job.id) }
                        }
                    )
                }
            }
        }

        Section("Triggers") {
            SettingsActionRow(
                title: "Heartbeat",
                detail: assistantStore.heartbeat?.scheduleSummary ?? "Off",
                symbol: "heart.text.square.fill",
                color: .pink
            ) { onNavigate(.heartbeat) }

            SettingsActionRow(
                title: "Webhooks",
                detail: nil,
                symbol: "globe",
                color: GatewaySettingsCategory.channels.tint
            ) { onNavigate(.managedSection(.webhooks)) }

            SettingsActionRow(
                title: "Hooks",
                detail: nil,
                symbol: "arrow.triangle.branch",
                color: .indigo
            ) { onNavigate(.managedSection(.hooks)) }
        }

        Section("Activity") {
            SettingsActionRow(
                title: "Run History",
                detail: latestCronRunLabel,
                symbol: "clock.arrow.circlepath",
                color: MoltisTokens.Status.unknown,
                subtitle: latestCronJobName
            ) { onNavigate(.managedSection(.runHistory)) }
        }
    }

    private var latestCronJob: CronJobItem? {
        assistantStore.cronJobs
            .filter { $0.updatedAt != nil }
            .max { ($0.updatedAt ?? .distantPast) < ($1.updatedAt ?? .distantPast) }
    }

    private var latestCronRunLabel: String? {
        latestCronJob?.updatedAt?.formatted(date: .omitted, time: .shortened)
    }

    private var latestCronJobName: String? {
        guard let job = latestCronJob else { return nil }
        return "\(job.name) updated"
    }
}

// MARK: - 5. Security & Access

extension GatewayCategoryView {
    @ViewBuilder
    var securitySections: some View {
        Section {
            BannerCard(
                symbol: securityHeroSymbol,
                tint: GatewaySettingsCategory.security.tint,
                title: securityHeroTitle,
                message: securityHeroSubtitle
            )
            .listRowInsets(EdgeInsets())
            .listRowBackground(Color.clear)
        }

        Section("Sign-in & Secrets") {
            SettingsActionRow(
                title: "Authentication",
                detail: nil,
                symbol: "person.badge.key.fill",
                color: GatewaySettingsCategory.security.tint,
                subtitle: "Passkeys, passwords and API keys"
            ) { onNavigate(.managedSection(.authentication)) }

            SettingsActionRow(
                title: "Encryption",
                detail: nil,
                symbol: "lock.fill",
                color: GatewaySettingsCategory.assistant.tint,
                subtitle: "Manage encrypted secrets"
            ) { onNavigate(.managedSection(.encryption)) }
        }

        Section("Connections") {
            SettingsActionRow(
                title: "Remote Access",
                detail: summary.transportLabel,
                symbol: "network",
                color: MoltisTokens.Brand.digitalOcean
            ) { onNavigate(.managedSection(.remoteAccess)) }

            SettingsActionRow(
                title: "SSH",
                detail: nil,
                symbol: "terminal.fill",
                color: MoltisTokens.Status.unknown
            ) { onNavigate(.managedSection(.ssh)) }

            SettingsActionRow(
                title: "Network Audit",
                detail: nil,
                symbol: "waveform.path.ecg",
                color: MoltisTokens.Status.done
            ) { onNavigate(.managedSection(.networkAudit)) }
        }

        Section {
            SettingsActionRow(
                title: "Sandboxes",
                detail: nil,
                symbol: "shippingbox.fill",
                color: GatewaySettingsCategory.tools.tint,
                subtitle: "Where tools run"
            ) { onNavigate(.managedSection(.sandboxes)) }
        } header: {
            Text("Isolation")
        } footer: {
            Text(
                "These settings apply to \(gatewayName). "
                    + "Manage \(appLockManager.biometryDisplayName) for this iPhone in App Preferences."
            )
        }
    }

    private var securityHeroSymbol: String {
        if connectionStore.isDemoMode { return "checkmark.shield.fill" }
        if !connectionStore.state.isConnected { return "exclamationmark.shield.fill" }
        return connectionStore.server?.isRelay == true ? "lock.shield.fill" : "checkmark.shield.fill"
    }

    private var securityHeroTitle: String {
        if connectionStore.isDemoMode { return "Demo Mode active" }
        if !connectionStore.state.isConnected { return "Gateway disconnected" }
        return connectionStore.server?.isRelay == true ? "End-to-end encrypted relay" : "Authenticated connection"
    }

    private var securityHeroSubtitle: String {
        if connectionStore.isDemoMode {
            return "All data stays in memory on this iPhone with zero network traffic."
        }
        if !connectionStore.state.isConnected {
            return "Reconnect to \(gatewayName) to review or update gateway security settings."
        }
        if connectionStore.server?.isRelay == true {
            return "Paired over Sheprd Relay with verified host fingerprint."
        }
        return "Connected to \(connectionStore.serverHost ?? gatewayName)."
    }
}

// MARK: - 6. System & Data

extension GatewayCategoryView {
    @ViewBuilder
    var systemSections: some View {
        Section("Gateway Status") {
            HStack(spacing: MoltisTokens.Space.lg) {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text(gatewayName)
                        .font(.headline)
                    if let host = connectionStore.serverHost {
                        Text(host)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else if connectionStore.isDemoMode {
                        Text("Offline sample gateway")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 0)
                StatusPill(
                    text: systemStatusLabel,
                    color: systemStatusColor,
                    ink: systemStatusInk,
                    look: .tinted
                )
            }

            if let version = connectionStore.serverVersion, !version.isEmpty {
                LabeledContent("Version", value: version)
            }
            if let refreshed = assistantStore.lastRefreshed {
                LabeledContent("Last Read", value: refreshed.formatted(date: .omitted, time: .shortened))
            }
        }

        Section("Workspace") {
            SettingsActionRow(
                title: "Projects",
                detail: "\(assistantStore.projects.count)",
                symbol: "folder.fill",
                color: GatewaySettingsCategory.channels.tint
            ) { onNavigate(.projects) }

            SettingsActionRow(
                title: "Files",
                detail: nil,
                symbol: "doc.text.fill",
                color: MoltisTokens.Brand.digitalOcean
            ) { onNavigate(.managedSection(.files)) }

            SettingsActionRow(
                title: "Imports",
                detail: nil,
                symbol: "square.and.arrow.down.fill",
                color: MoltisTokens.Status.done
            ) { onNavigate(.managedSection(.imports)) }
        }

        Section("Gateway") {
            SettingsActionRow(
                title: "Nodes",
                detail: nil,
                symbol: "desktopcomputer",
                color: .indigo
            ) { onNavigate(.managedSection(.nodes)) }

            SettingsActionRow(
                title: "Environment",
                detail: nil,
                symbol: "curlybraces",
                color: GatewaySettingsCategory.tools.tint
            ) { onNavigate(.managedSection(.environment)) }

            SettingsActionRow(
                title: "Configuration",
                detail: "moltis.toml",
                symbol: "slider.horizontal.3",
                color: MoltisTokens.Status.unknown
            ) { onNavigate(.managedSection(.configuration)) }
        }

        Section("Diagnostics & Developer Tools") {
            SettingsActionRow(
                title: "Logs",
                detail: nil,
                symbol: "list.bullet.rectangle.fill",
                color: GatewaySettingsCategory.channels.tint
            ) { onNavigate(.managedSection(.logs)) }

            SettingsActionRow(
                title: "Terminal",
                detail: nil,
                symbol: "terminal.fill",
                color: MoltisTokens.Status.unknown
            ) { onNavigate(.managedSection(.terminal)) }

            SettingsActionRow(
                title: "Instrumentation",
                detail: nil,
                symbol: "waveform.path.ecg",
                color: MoltisTokens.Status.done
            ) { onNavigate(.managedSection(.instrumentation)) }

            SettingsActionRow(
                title: "GraphQL",
                detail: graphqlDetailLabel,
                symbol: "network",
                color: .pink
            ) { onNavigate(.managedSection(.graphql)) }
        }
    }

    private var systemStatusLabel: String {
        if connectionStore.isDemoMode { return "Demo" }
        switch connectionStore.state {
        case .connected: return "Online"
        case .connecting: return "Connecting"
        case .reconnecting: return "Reconnecting"
        case .revoked: return "Revoked"
        case .error: return "Error"
        case .disconnected: return "Offline"
        }
    }

    private var systemStatusColor: Color {
        if connectionStore.isDemoMode { return MoltisTokens.Brand.accent }
        return connectionStore.state.isConnected ? MoltisTokens.Status.idle : MoltisTokens.Status.working
    }

    private var systemStatusInk: Color {
        if connectionStore.isDemoMode { return MoltisTokens.Brand.accent }
        return connectionStore.state.isConnected ? MoltisTokens.StatusInk.idle : MoltisTokens.StatusInk.working
    }

    private var graphqlDetailLabel: String {
        if connectionStore.isDemoMode { return "Demo" }
        if !connectionStore.state.isConnected { return "Offline" }
        return connectionStore.graphqlClient != nil ? "On" : "Off"
    }
}
