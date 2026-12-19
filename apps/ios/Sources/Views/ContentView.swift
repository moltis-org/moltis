import SwiftUI

struct ContentView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject private var notifications: SessionNotifications
    @StateObject private var appLockManager = AppLockManager()
    @Environment(\.scenePhase) private var scenePhase

    var onPairInvitation: ((String) -> Void)?
    var onExitDemo: (() -> Void)?

    var body: some View {
        VStack(spacing: 0) {
            if connectionStore.isDemoMode {
                DemoModeBar(
                    onEnd: { onExitDemo?() },
                    onConnect: { onExitDemo?() }
                )
                .padding(.bottom, MoltisTokens.Space.xs)
                .transition(.move(edge: .top).combined(with: .opacity))
            }

            RootView(onPairInvitation: onPairInvitation)
                .environmentObject(connectionStore.chatStore)
                .environmentObject(appLockManager)
                .environment(\.moltisExitDemo, onExitDemo.map { MoltisExitDemo(perform: $0) })
                .safeAreaInset(edge: .top, spacing: 0) {
                    if !connectionStore.isDemoMode, !connectionStore.state.isConnected {
                        connectionBanner
                            .padding(.horizontal, MoltisTokens.Space.lg)
                            .padding(.top, MoltisTokens.Space.sm)
                            .transition(.move(edge: .top).combined(with: .opacity))
                    }
                }
        }
        .background(Color(uiColor: .systemBackground).ignoresSafeArea())
        .background {
            AppLockWindowHost(
                lockManager: appLockManager,
                assistantEmoji: connectionStore.agentEmoji
                    ?? authManager.activeServer?.displayEmoji
                    ?? "\u{1F916}"
            )
        }
        .onChange(of: scenePhase) { _, phase in
            appLockManager.handleScenePhase(phase)
        }
        .animation(.easeInOut(duration: MoltisTokens.Motion.quick), value: connectionStore.state.isConnected)
    }

    private var connectionBanner: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                Text(bannerStyle.title)
                    .font(.headline.weight(.semibold))
                    .foregroundStyle(.primary)
                Text(bannerStyle.subtitle)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }

            Spacer(minLength: 10)

            VStack {
                if connectionStore.state.canRetry {
                    Button("Retry") {
                        Task { await connectionStore.retry(authManager: authManager) }
                    }
                    .moltisButtonKind(.prominent)
                }
                Button(connectionStore.state == .revoked ? "Servers" : "Cancel") {
                    if notifications.opened?.serverID == authManager.activeServer?.id {
                        notifications.opened = nil
                    }
                    authManager.disconnect()
                }
            }
            .font(.subheadline.weight(.medium))
            .buttonStyle(.plain)
        }
        .padding(.horizontal, MoltisTokens.Space.xl)
        .padding(.vertical, 14)
        .moltisGlassCard(cornerRadius: 18)
        .overlay {
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .stroke(bannerStyle.tint.opacity(0.35), lineWidth: 0.9)
        }
        .shadow(color: .black.opacity(0.22), radius: 14, x: 0, y: 6)
    }

    private struct BannerStyle {
        let title: String
        let subtitle: String
        let tint: Color
    }

    private var bannerStyle: BannerStyle {
        let name = authManager.activeServer?.name ?? "Server"
        switch connectionStore.state {
        case .connecting:
            return BannerStyle(title: "Connecting to \(name)", subtitle: "Establishing secure session...", tint: .blue)
        case .reconnecting(let attempt, let nextRetryIn):
            let seconds = max(1, Int(nextRetryIn.rounded(.up)))
            return BannerStyle(
                title: "\(name) unavailable",
                subtitle: "Retrying in \(seconds)s (attempt \(attempt))...",
                tint: MoltisTokens.Status.working
            )
        case .revoked:
            return BannerStyle(
                title: "Device access revoked",
                subtitle: "Sign in to \(name) again to restore access.",
                tint: MoltisTokens.Status.blocked
            )
        case .error(let message):
            return BannerStyle(title: "\(name) unavailable", subtitle: message, tint: MoltisTokens.Status.blocked)
        case .disconnected:
            return BannerStyle(
                title: "\(name) disconnected",
                subtitle: "Retry to resume this conversation.",
                tint: .secondary
            )
        case .connected:
            return BannerStyle(title: "Connected", subtitle: "Connected to \(name).", tint: MoltisTokens.Status.idle)
        }
    }
}
