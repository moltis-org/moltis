import SwiftUI

@main
struct MoltisApp: App {
    @UIApplicationDelegateAdaptor(SessionNotifications.self) private var notifications
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var authManager = AuthManager()
    @StateObject private var settingsStore = SettingsStore()
    @StateObject private var cloudDeployModel = CloudDeployModel()
    @StateObject private var bonjourBrowser = BonjourBrowser()
    @AppStorage(MoltisAppearance.storageKey) private var appearanceRaw = MoltisAppearance.system.rawValue

    @State private var invitation: PairingInvitation?
    @State private var invitationError: String?
    @State private var isDemoMode = false

    private var appearance: MoltisAppearance {
        MoltisAppearance(rawValue: appearanceRaw) ?? .system
    }

    var body: some Scene {
        WindowGroup {
            Group {
                if let server = authManager.activeServer {
                    ServerChatView(server: server, onPairInvitation: reviewInvitation)
                        .id(server.id)
                } else if isDemoMode {
                    DemoChatView(
                        onExitDemo: { isDemoMode = false },
                        onPairInvitation: reviewInvitation
                    )
                } else {
                    ConnectView(
                        reviewInvitation: reviewInvitation,
                        onStartDemo: { isDemoMode = true }
                    )
                }
            }
            .environmentObject(authManager)
            .environmentObject(settingsStore)
            .environmentObject(notifications)
            .environmentObject(cloudDeployModel)
            .environmentObject(bonjourBrowser)
            .preferredColorScheme(appearance.colorScheme)
            .onOpenURL { url in
                guard url.scheme == "moltis-pair" else { return }
                reviewInvitation(url.absoluteString)
            }
            .sheet(item: $invitation) {
                PairingInvitationView(invitation: $0).environmentObject(authManager)
            }
            .alert("Pairing invitation", isPresented: Binding(
                get: { invitationError != nil },
                set: { if !$0 { invitationError = nil } }
            )) {
                Button("OK") { invitationError = nil }
            } message: { Text(invitationError ?? "") }
            .task {
                authManager.loadSavedServers()
                if authManager.activeServer == nil {
                    bonjourBrowser.start()
                }
                openNotificationHost()
            }
            .onChange(of: authManager.activeServer?.id) { _, activeID in
                if activeID == nil {
                    if !isDemoMode {
                        bonjourBrowser.start()
                    }
                } else {
                    isDemoMode = false
                    bonjourBrowser.stop(clearServers: false)
                }
            }
            .onChange(of: isDemoMode) { _, demo in
                if demo {
                    bonjourBrowser.stop(clearServers: false)
                } else if authManager.activeServer == nil {
                    bonjourBrowser.start()
                }
            }
            .onChange(of: scenePhase) { _, phase in
                guard authManager.activeServer == nil, !isDemoMode else { return }
                switch phase {
                case .active:
                    bonjourBrowser.restart()
                case .background:
                    bonjourBrowser.stop(clearServers: false)
                default:
                    break
                }
            }
            .onChange(of: notifications.opened) { openNotificationHost() }
        }
    }
    private func reviewInvitation(_ raw: String) {
        do {
            invitation = try PairingInvitation(raw.trimmingCharacters(in: .whitespacesAndNewlines))
            invitationError = nil
        } catch {
            invitation = nil
            invitationError = error.localizedDescription
        }
    }

    private func openNotificationHost() {
        guard let route = notifications.opened,
              let server = authManager.servers.first(where: { $0.id == route.serverID }),
              server.hasCredential else { return }
        if server.id != authManager.activeServer?.id { authManager.switchServer(server) }
    }
}

private struct ServerChatView: View {
    let server: ServerConnection
    let onPairInvitation: (String) -> Void

    @EnvironmentObject private var authManager: AuthManager
    @EnvironmentObject private var settingsStore: SettingsStore
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var connectionStore = ConnectionStore()
    @State private var wasBackgrounded = false
    @StateObject private var locationSharingStore = LocationSharingStore()

    var body: some View {
        ContentView(onPairInvitation: onPairInvitation)
            .environmentObject(connectionStore)
            .environmentObject(connectionStore.sessionStore)
            .environmentObject(connectionStore.modelStore)
            .environmentObject(connectionStore.assistantStore)
            .environmentObject(connectionStore.providerStore)
            .environmentObject(connectionStore.codingAgentStore)
            .environmentObject(locationSharingStore)
            .task {
                locationSharingStore.configure(connectionStore: connectionStore)
                locationSharingStore.setAppIsActive(scenePhase == .active)
                await connectionStore.connect(
                    to: server, authManager: authManager, autoReconnect: settingsStore.autoReconnect
                )
            }
            .onChange(of: settingsStore.enableLiveActivities, initial: true) { _, enabled in
                connectionStore.chatStore.liveActivitiesEnabled = enabled
            }
            .onChange(of: settingsStore.autoReconnect) { _, enabled in
                Task { await connectionStore.setAutoReconnect(enabled) }
            }
            .onChange(of: scenePhase) { _, phase in
                locationSharingStore.setAppIsActive(phase == .active)
                if phase == .background { wasBackgrounded = true }
                if phase == .active, wasBackgrounded {
                    wasBackgrounded = false
                    Task { await connectionStore.resume(authManager: authManager) }
                }
            }
            .onChange(of: connectionStore.state) {
                locationSharingStore.handleConnectionStateChange()
            }
            .onDisappear {
                locationSharingStore.setAppIsActive(false)
                Task { await connectionStore.disconnect() }
            }
    }
}

private struct DemoChatView: View {
    let onExitDemo: () -> Void
    let onPairInvitation: (String) -> Void

    @StateObject private var connectionStore: ConnectionStore
    @StateObject private var locationSharingStore = LocationSharingStore()

    init(onExitDemo: @escaping () -> Void, onPairInvitation: @escaping (String) -> Void) {
        self.onExitDemo = onExitDemo
        self.onPairInvitation = onPairInvitation
        _connectionStore = StateObject(wrappedValue: {
            let store = ConnectionStore()
            store.startDemo()
            return store
        }())
    }

    var body: some View {
        ContentView(onPairInvitation: onPairInvitation, onExitDemo: onExitDemo)
            .environmentObject(connectionStore)
            .environmentObject(connectionStore.sessionStore)
            .environmentObject(connectionStore.modelStore)
            .environmentObject(connectionStore.assistantStore)
            .environmentObject(connectionStore.providerStore)
            .environmentObject(connectionStore.codingAgentStore)
            .environmentObject(locationSharingStore)
            .onDisappear {
                Task { await connectionStore.disconnect() }
            }
    }
}
