import SwiftUI
import UIKit
import UserNotifications

struct AccountSettingsListView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var settingsStore: SettingsStore
    @EnvironmentObject var locationSharingStore: LocationSharingStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject var appLockManager: AppLockManager
    @EnvironmentObject var assistantStore: AssistantStore
    @Environment(\.moltisExitDemo) private var exitDemo

    var isSheet: Bool
    var usageSummary: AccountUsageSummary?
    var onOpenPair: () -> Void
    var onClose: (() -> Void)?
    var onOpenCloudDeploy: () -> Void
    var onNavigate: (AccountRoute) -> Void

    @AppStorage("sessionNotifications") private var sessionNotifications = false
    @AppStorage(MoltisAppearance.storageKey) private var appearanceRaw = MoltisAppearance.system.rawValue
    @State private var notificationError: String?

    private var assistantEmoji: String {
        connectionStore.agentEmoji ?? authManager.activeServer?.displayEmoji ?? "\u{1F916}"
    }

    private var assistantName: String {
        connectionStore.agentName ?? authManager.activeServer?.name ?? "Moltis"
    }

    private var connectionSummary: String {
        if connectionStore.isDemoMode {
            return "Demo Mode · Sample data"
        }
        let count = authManager.servers.count
        let gatewayWord = count == 1 ? "1 gateway" : "\(count) gateways"
        let activeName = authManager.activeServer?.name ?? "Server"
        switch connectionStore.state {
        case .connected: return "\(gatewayWord) · \(activeName) online"
        case .connecting: return "\(gatewayWord) · Connecting…"
        case .reconnecting: return "\(gatewayWord) · Reconnecting…"
        case .revoked: return "\(gatewayWord) · Access revoked"
        case .error: return "\(gatewayWord) · Connection error"
        case .disconnected: return "\(gatewayWord) · Offline"
        }
    }

    var body: some View {
        List {
            headerAndGatewaysSection
            quickTilesSection
            usageSection
            assistantSection
            preferencesSection
            securitySection
            connectionSection
            locationSection
            serverAndAboutSection
        }
        .listStyle(.insetGrouped)
        .listSectionSpacing(.compact)
        .toolbar(isSheet ? .hidden : .visible, for: .navigationBar)
        .navigationTitle("Settings")
    }

    private var headerAndGatewaysSection: some View {
        Section {
            AccountSheetHeaderRow(
                emoji: assistantEmoji,
                title: assistantName,
                subtitle: connectionSummary,
                connectionState: connectionStore.state,
                showClose: isSheet,
                onTapHeader: { onNavigate(.servers) },
                onPair: onOpenPair,
                onClose: { onClose?() }
            )
            GatewaysStrip(
                servers: authManager.servers,
                activeServerId: authManager.activeServer?.id,
                connectionState: connectionStore.state,
                onSelectServer: { server in
                    guard server.hasCredential else { return }
                    authManager.switchServer(server)
                },
                onDeployCloud: onOpenCloudDeploy
            )
        }
        .listRowInsets(EdgeInsets())
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }

    private var quickTilesSection: some View {
        Section {
            Grid(horizontalSpacing: MoltisTokens.Space.md, verticalSpacing: MoltisTokens.Space.md) {
                GridRow {
                    QuickTileButton(
                        title: "Voice Wake",
                        value: assistantStore.voice.voicewakeEnabled ? "Listening" : "Off",
                        symbol: "waveform.badge.mic",
                        isOn: assistantStore.voice.voicewakeEnabled,
                        busy: assistantStore.actionInFlight.contains("voicewake-set")
                    ) {
                        let next = !assistantStore.voice.voicewakeEnabled
                        Task { await assistantStore.setVoicewake(enabled: next) }
                    }
                    .disabled(
                        !connectionStore.state.isConnected
                            || assistantStore.actionInFlight.contains("voicewake-set")
                    )

                    QuickTileButton(
                        title: "Location",
                        value: locationSharingStore.isEnabled
                            ? (locationSharingStore.isTracking ? "Sharing" : "On")
                            : "Off",
                        symbol: "location.fill",
                        isOn: locationSharingStore.isEnabled
                    ) { locationSharingStore.isEnabled.toggle() }
                }
                GridRow {
                    QuickTileButton(
                        title: "Live Activities",
                        value: settingsStore.enableLiveActivities ? "On" : "Off",
                        symbol: "bolt.horizontal.circle.fill",
                        isOn: settingsStore.enableLiveActivities
                    ) { settingsStore.enableLiveActivities.toggle() }

                    QuickTileButton(
                        title: appLockManager.biometryDisplayName,
                        value: appLockManager.isEnabled ? "Locked on exit" : "Off",
                        symbol: appLockManager.biometrySymbol,
                        isOn: appLockManager.isEnabled
                    ) { appLockManager.isEnabled.toggle() }
                }
            }
            .padding(.vertical, MoltisTokens.Space.xs)
        }
        .listRowInsets(EdgeInsets())
        .listRowBackground(Color.clear)
    }

    private var usageSection: some View {
        Section("Usage & Cost") {
            HStack(spacing: MoltisTokens.Space.lg) {
                SettingsIcon(symbol: "chart.bar.fill", color: MoltisTokens.Status.done)
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    if let usageSummary {
                        Text(usageSummary.formattedTokens)
                            .font(.subheadline.weight(.semibold).monospacedDigit())
                        Text(usageSummary.periodLabel)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        Text(connectionStore.modelStore.selectedModelId ?? "Default Model")
                            .font(.subheadline.weight(.semibold))
                            .lineLimit(1)
                        Text("Usage updates once replies stream")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: MoltisTokens.Space.md)
                if let cost = usageSummary?.formattedCost {
                    StatusPill(
                        text: cost,
                        color: MoltisTokens.Status.done,
                        ink: MoltisTokens.StatusInk.done,
                        monospacedDigits: true
                    )
                }
            }
        }
    }

    private var assistantSection: some View {
        Section("Assistant") {
            navigationRow(
                title: "Persona & SOUL.md",
                detail: assistantName,
                symbol: "sparkles",
                color: MoltisTokens.Brand.accent
            ) { onNavigate(.persona) }

            navigationRow(
                title: "Model",
                detail: connectionStore.modelStore.selectedModelId ?? "Default",
                symbol: "cpu",
                color: MoltisTokens.spacePalette[2]
            ) { onNavigate(.modelPicker) }
                .disabled(!connectionStore.canChangeModel)
        }
    }
}

private extension AccountSettingsListView {
    var preferencesSection: some View {
        Section("Display & Appearance") {
            HStack(spacing: MoltisTokens.Space.lg) {
                SettingsIcon(symbol: "circle.lefthalf.filled", color: MoltisTokens.spacePalette[3])
                Picker("Appearance", selection: $appearanceRaw) {
                    ForEach(MoltisAppearance.allCases) { option in
                        Text(option.title).tag(option.rawValue)
                    }
                }
            }
            Toggle(isOn: $settingsStore.showToolCalls) {
                Label {
                    Text("Show Tool Calls")
                } icon: {
                    SettingsIcon(symbol: "wrench.and.screwdriver.fill", color: MoltisTokens.Status.working)
                }
            }
            Toggle(isOn: $settingsStore.enableLiveActivities) {
                Label {
                    Text("Live Activities")
                } icon: {
                    SettingsIcon(symbol: "bolt.horizontal.circle.fill", color: MoltisTokens.Brand.accent)
                }
            }
        }
    }

    var securitySection: some View {
        Section("Security") {
            Toggle(isOn: $appLockManager.isEnabled) {
                Label {
                    Text("Require \(appLockManager.biometryDisplayName)")
                } icon: {
                    SettingsIcon(symbol: appLockManager.biometrySymbol, color: MoltisTokens.Status.idle)
                }
            }
            Toggle(isOn: $appLockManager.hidesNames) {
                Label {
                    Text("Hide Names & Previews")
                } icon: {
                    SettingsIcon(symbol: "eye.slash.fill", color: MoltisTokens.spacePalette[6])
                }
            }
        }
    }

    var connectionSection: some View {
        Section("Connection") {
            Toggle(isOn: $sessionNotifications) {
                Label {
                    Text("Reply & Approval Alerts")
                } icon: {
                    SettingsIcon(symbol: "bell.badge.fill", color: MoltisTokens.Status.blocked)
                }
            }
            .onChange(of: sessionNotifications) { _, enabled in
                handleNotificationToggle(enabled)
            }
            if let notificationError {
                Text(notificationError)
                    .font(.footnote)
                    .foregroundStyle(MoltisTokens.StatusInk.working)
            }
            Toggle(isOn: $settingsStore.autoReconnect) {
                Label {
                    Text("Auto-Reconnect")
                } icon: {
                    SettingsIcon(symbol: "arrow.clockwise", color: MoltisTokens.Status.done)
                }
            }
        }
    }

    var locationSection: some View {
        Section("Location") {
            Toggle(isOn: $locationSharingStore.isEnabled) {
                Label {
                    Text("Share Location with Moltis")
                } icon: {
                    SettingsIcon(symbol: "location.fill", color: MoltisTokens.spacePalette[2])
                }
            }
            LabeledContent("Permission", value: locationSharingStore.authorizationDescription)
            LabeledContent(
                "Last Sent",
                value: locationSharingStore.lastSentAt.map {
                    $0.formatted(.relative(presentation: .named, unitsStyle: .wide))
                } ?? "Never"
            )
            if let lastError = locationSharingStore.lastError {
                Text(lastError)
                    .font(.footnote)
                    .foregroundStyle(MoltisTokens.StatusInk.working)
            }
            if locationSharingStore.authorizationStatus == .denied
                || locationSharingStore.authorizationStatus == .restricted {
                Button("Open iOS Settings") {
                    guard let url = URL(string: UIApplication.openSettingsURLString) else { return }
                    UIApplication.shared.open(url)
                }
            }
        }
    }

    var serverAndAboutSection: some View {
        Section("Gateway") {
            if let host = connectionStore.serverHost {
                LabeledContent("Host", value: host)
            }
            if let version = connectionStore.serverVersion {
                LabeledContent("Version", value: version)
            }
            navigationRow(
                title: "Manage Gateways",
                detail: "\(authManager.servers.count)",
                symbol: "server.rack",
                color: MoltisTokens.Status.unknown
            ) { onNavigate(.servers) }

            navigationRow(
                title: "About Moltis",
                detail: nil,
                symbol: "info.circle.fill",
                color: MoltisTokens.spacePalette[5]
            ) { onNavigate(.about) }

            if connectionStore.isDemoMode {
                Button("Exit Demo Mode", role: .destructive) {
                    onClose?()
                    exitDemo?()
                }
            } else if !connectionStore.state.isDisconnected {
                Button("Disconnect", role: .destructive) {
                    onClose?()
                    authManager.disconnect()
                }
            }
        }
    }

    func navigationRow(
        title: String,
        detail: String?,
        symbol: String,
        color: Color,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: MoltisTokens.Space.lg) {
                SettingsIcon(symbol: symbol, color: color)
                Text(title).foregroundStyle(.primary)
                Spacer()
                if let detail {
                    Text(detail)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                Image(systemName: "chevron.forward")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
        }
    }

    func handleNotificationToggle(_ enabled: Bool) {
        guard enabled else {
            SessionNotifications.clear()
            return
        }
        notificationError = nil
        Task {
            do {
                let allowed = try await UNUserNotificationCenter.current()
                    .requestAuthorization(options: [.alert, .sound])
                if !allowed {
                    sessionNotifications = false
                    notificationError = "Allow notifications for Moltis in iOS Settings."
                }
            } catch {
                sessionNotifications = false
                notificationError = error.localizedDescription
            }
        }
    }
}
