import SwiftUI
import UIKit
import UserNotifications

/// Local preferences stored on this iPhone, available even when offline.
struct AppPreferencesView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var settingsStore: SettingsStore
    @EnvironmentObject var locationSharingStore: LocationSharingStore
    @EnvironmentObject var appLockManager: AppLockManager
    @EnvironmentObject var assistantStore: AssistantStore

    @AppStorage("sessionNotifications") private var sessionNotifications = false
    @AppStorage(MoltisAppearance.storageKey) private var appearanceRaw = MoltisAppearance.system.rawValue
    @State private var notificationError: String?

    var body: some View {
        List {
            quickTilesSection
            appearanceSection
            securitySection
            connectionSection
            locationSection
        }
        .listStyle(.insetGrouped)
        .navigationTitle("App Preferences")
        .navigationBarTitleDisplayMode(.inline)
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

    private var appearanceSection: some View {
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

    private var securitySection: some View {
        Section("Privacy & Lock") {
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

    private var connectionSection: some View {
        Section("Notifications & Connection") {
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

    private var locationSection: some View {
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

    private func handleNotificationToggle(_ enabled: Bool) {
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
