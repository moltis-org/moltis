import SwiftUI

@main
struct MoltisApp: App {
    @UIApplicationDelegateAdaptor(SessionNotifications.self) private var notifications
    @StateObject private var authManager = AuthManager()
    @StateObject private var settingsStore = SettingsStore()

    @State private var invitation: PairingInvitation?
    @State private var invitationError: String?

    var body: some Scene {
        WindowGroup {
            Group {
                if let server = authManager.activeServer {
                    ServerChatView(server: server)
                        .id(server.id)
                } else {
                    ConnectView(reviewInvitation: reviewInvitation)
                }
            }
            .environmentObject(authManager)
            .environmentObject(settingsStore)
            .environmentObject(notifications)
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
                openNotificationHost()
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

    @EnvironmentObject private var authManager: AuthManager
    @EnvironmentObject private var settingsStore: SettingsStore
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var connectionStore = ConnectionStore()
    @State private var wasBackgrounded = false
    @StateObject private var locationSharingStore = LocationSharingStore()

    var body: some View {
        ContentView()
            .environmentObject(connectionStore)
            .environmentObject(connectionStore.sessionStore)
            .environmentObject(connectionStore.modelStore)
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
