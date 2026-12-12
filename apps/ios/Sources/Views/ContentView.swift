import SwiftUI

struct ContentView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject private var notifications: SessionNotifications

    var body: some View {
        ChatView()
            .environmentObject(connectionStore.chatStore)
            .safeAreaInset(edge: .top, spacing: 0) {
                if !connectionStore.state.isConnected {
                    connectionBanner
                        .padding(.horizontal, 12)
                        .padding(.top, 6)
                        .transition(.move(edge: .top).combined(with: .opacity))
                }
            }
            .animation(.easeInOut(duration: 0.2), value: connectionStore.state.isConnected)
    }

    private var connectionBanner: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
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
                    .buttonStyle(.borderedProminent)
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
        .padding(.horizontal, 16)
        .padding(.vertical, 14)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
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
                tint: .orange
            )
        case .revoked:
            return BannerStyle(
                title: "Device access revoked", subtitle: "Sign in to \(name) again to restore access.", tint: .red
            )
        case .error(let message):
            return BannerStyle(title: "\(name) unavailable", subtitle: message, tint: .red)
        case .disconnected:
            return BannerStyle(
                title: "\(name) disconnected", subtitle: "Retry to resume this conversation.", tint: .secondary
            )
        case .connected:
            return BannerStyle(title: "Connected", subtitle: "Connected to \(name).", tint: .green)
        }
    }
}
