import SwiftUI

/// AirPods / Sheprd-style floating proximity card that rises smoothly when a
/// running Moltis gateway is discovered on the local network.
struct NearbyProximityCard: View {
    let servers: [DiscoveredServer]
    let activeServer: DiscoveredServer
    let identityFor: (DiscoveredServer) -> ServerPublicIdentity?
    let trustState: ServerTrustState
    let onSelectServer: (DiscoveredServer) -> Void
    let onRefreshTrust: () async -> Void
    let onDismiss: () -> Void

    @Environment(\.openURL) var openURL
    @EnvironmentObject var authManager: AuthManager

    @State var step: ConnectStep = .idle
    @State var authStatus: AuthStatusResponse?
    @State var password = ""
    @State var apiKey = ""
    @State var showCASteps = false

    enum ConnectStep: Equatable {
        case idle
        case checking
        case needsCA
        case passkey
        case password
        case apiKey
        case failed(String)
    }

    var activeIdentity: ServerPublicIdentity? {
        identityFor(activeServer)
    }

    var displayName: String {
        activeIdentity?.normalizedName ?? activeServer.name
    }

    var displayEmoji: String? {
        activeIdentity?.normalizedEmoji
    }

    var effectiveNeedsCA: Bool {
        trustState == .needsCA || step == .needsCA
    }

    var body: some View {
        VStack(spacing: MoltisTokens.Space.xl) {
            topBar

            heroArtwork

            VStack(spacing: MoltisTokens.Space.xs) {
                Text(displayName)
                    .font(.title2.bold())
                    .multilineTextAlignment(.center)
                Text(subtitleText)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }

            addressPill

            actionArea
        }
        .padding(.horizontal, MoltisTokens.Space.xxl)
        .padding(.top, MoltisTokens.Space.xl)
        .padding(.bottom, MoltisTokens.Space.xxl)
        .background(
            Color(uiColor: .secondarySystemBackground),
            in: RoundedRectangle(cornerRadius: 40, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 40, style: .continuous)
                .strokeBorder(Color.primary.opacity(0.08))
        )
        .shadow(color: Color.black.opacity(0.35), radius: 28, y: 12)
        .padding(.horizontal, 10)
        .padding(.bottom, 6)
        .transition(.move(edge: .bottom).combined(with: .opacity))
        .onChange(of: activeServer.id) { _, _ in
            resetFlow()
        }
        .onChange(of: trustState) { _, updated in
            if updated == .trusted, step == .needsCA {
                step = .idle
            }
        }
        .accessibilityIdentifier("nearby-proximity-card")
    }

    private var topBar: some View {
        HStack(spacing: MoltisTokens.Space.sm) {
            if servers.count > 1 {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        ForEach(servers) { server in
                            let selected = server.id == activeServer.id
                            Button {
                                onSelectServer(server)
                            } label: {
                                Text(serverTabLabel(for: server))
                                    .font(.caption.weight(.semibold))
                                    .lineLimit(1)
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 5)
                                    .foregroundStyle(selected ? MoltisTokens.Brand.accentInk : .secondary)
                                    .background(
                                        selected
                                            ? MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint)
                                            : Color.primary.opacity(0.06),
                                        in: Capsule()
                                    )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            } else {
                StatusPill(
                    text: "Nearby Moltis",
                    color: MoltisTokens.Brand.accent,
                    ink: MoltisTokens.Brand.accentInk,
                    look: .tinted
                )
            }

            Spacer(minLength: MoltisTokens.Space.sm)

            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(.secondary)
                    .frame(width: 30, height: 30)
                    .background(Color.primary.opacity(0.09), in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Close")
        }
    }

    @ViewBuilder
    private var heroArtwork: some View {
        if let emoji = displayEmoji {
            Text(emoji)
                .font(.system(size: 56))
                .padding(.vertical, 2)
                .accessibilityHidden(true)
        } else {
            Image(systemName: "desktopcomputer")
                .font(.system(size: 54, weight: .thin))
                .foregroundStyle(MoltisTokens.Brand.accent)
                .padding(.vertical, 4)
                .accessibilityHidden(true)
        }
    }

    private var subtitleText: String {
        switch step {
        case .idle, .checking:
            if effectiveNeedsCA {
                return "Found on your Wi-Fi. Trust its local CA once to connect securely."
            }
            return "Moltis is running nearby on your Wi-Fi network."
        case .needsCA:
            return "Download and enable the Moltis Local CA certificate in iOS Settings, then retry."
        case .passkey:
            return "Use Face ID or your saved passkey to sign in."
        case .password:
            return "Enter your gateway password to connect."
        case .apiKey:
            return "Enter a Moltis API key (mk_...) to connect."
        case .failed(let message):
            return message
        }
    }

    private var addressPill: some View {
        let color = effectiveNeedsCA ? MoltisTokens.Status.working : MoltisTokens.Status.idle
        let ink = effectiveNeedsCA ? MoltisTokens.StatusInk.working : MoltisTokens.StatusInk.idle
        let symbol = effectiveNeedsCA ? "exclamationmark.triangle.fill" : "wifi"
        let prefix = effectiveNeedsCA ? "Needs CA · " : "Same Wi-Fi · "
        return StatusPill(
            text: "\(prefix)\(activeServer.displayAddress)",
            color: color,
            ink: ink,
            look: .tinted,
            symbol: symbol
        )
    }

    private func serverTabLabel(for server: DiscoveredServer) -> String {
        let identity = identityFor(server)
        let name = identity?.normalizedName ?? server.name
        if let emoji = identity?.normalizedEmoji {
            return "\(emoji) \(name)"
        }
        return name
    }
}
