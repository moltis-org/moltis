import SwiftUI

@main
struct MoltisApp: App {
    @StateObject private var authManager = AuthManager()
    @StateObject private var settingsStore = SettingsStore()

    var body: some Scene {
        WindowGroup {
            Group {
                if let server = authManager.activeServer {
                    ServerChatView(server: server)
                        .id(server.id)
                } else {
                    ConnectView()
                }
            }
            .environmentObject(authManager)
            .environmentObject(settingsStore)
            .task { authManager.loadSavedServers() }
        }
    }
}

private struct ServerChatView: View {
    let server: ServerConnection

    @EnvironmentObject private var authManager: AuthManager
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var connectionStore = ConnectionStore()
    @StateObject private var locationSharingStore = LocationSharingStore()

    var body: some View {
        ContentView()
            .environmentObject(connectionStore)
            .environmentObject(connectionStore.sessionStore)
            .environmentObject(locationSharingStore)
            .task {
                locationSharingStore.configure(connectionStore: connectionStore)
                locationSharingStore.setAppIsActive(scenePhase == .active)
                await connectionStore.connect(to: server, authManager: authManager)
            }
            .onChange(of: scenePhase) { _, phase in
                locationSharingStore.setAppIsActive(phase == .active)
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
