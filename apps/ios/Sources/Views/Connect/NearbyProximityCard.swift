import SwiftUI

/// AirPods / Sheprd-style floating proximity card that rises smoothly when a
/// Moltis gateway is discovered on the local network.
///
/// Security invariant: mDNS advertisements on a shared Wi-Fi network are
/// unauthenticated. Only already-saved gateways offer one-tap reconnect; any
/// unverified advertiser is clearly labeled as unverified and directs the user
/// to cryptographically verified QR pairing rather than collecting passwords,
/// API keys, or downloading root CAs over HTTP.
struct NearbyProximityCard: View {
    let servers: [DiscoveredServer]
    let activeServer: DiscoveredServer
    let matchedSavedServer: ServerConnection?
    let onSelectServer: (DiscoveredServer) -> Void
    let onReconnectSaved: (ServerConnection) -> Void
    let onPairViaQR: () -> Void
    let onDismiss: () -> Void

    private var displayName: String {
        matchedSavedServer?.name ?? activeServer.name
    }

    var body: some View {
        VStack(spacing: MoltisTokens.Space.lg) {
            topBar

            ScrollView(.vertical, showsIndicators: false) {
                VStack(spacing: MoltisTokens.Space.xl) {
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
                .frame(maxWidth: .infinity)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .padding(.horizontal, MoltisTokens.Space.xxl)
        .padding(.top, MoltisTokens.Space.xl)
        .padding(.bottom, MoltisTokens.Space.xxl)
        .frame(maxHeight: 480)
        .fixedSize(horizontal: false, vertical: true)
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
                                Text(server.name)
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
            } else if matchedSavedServer != nil {
                StatusPill(
                    text: "Saved Moltis",
                    color: MoltisTokens.Status.idle,
                    ink: MoltisTokens.StatusInk.idle,
                    look: .tinted
                )
            } else {
                StatusPill(
                    text: "Nearby · Unverified",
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
        if let saved = matchedSavedServer {
            Text(saved.displayEmoji)
                .font(.system(size: 54))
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
        if matchedSavedServer != nil {
            return "Your saved Moltis gateway is available on this Wi-Fi network."
        }
        return "Advertised on this Wi-Fi network. Scan the QR code on your Mac "
            + "to verify its identity and pair securely."
    }

    private var addressPill: some View {
        if matchedSavedServer != nil {
            return StatusPill(
                text: "Same Wi-Fi · \(activeServer.displayAddress)",
                color: MoltisTokens.Status.idle,
                ink: MoltisTokens.StatusInk.idle,
                look: .tinted,
                symbol: "wifi"
            )
        }
        return StatusPill(
            text: "\(activeServer.displayAddress) · Unverified",
            color: MoltisTokens.Status.unknown,
            look: .neutral,
            symbol: "wifi"
        )
    }

    private var actionArea: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            if let saved = matchedSavedServer {
                Button {
                    onReconnectSaved(saved)
                } label: {
                    Text("Reconnect")
                        .font(.headline)
                        .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.accentSolid)
                .controlSize(.large)
                .accessibilityIdentifier("nearby-reconnect-button")
            } else {
                Button(action: onPairViaQR) {
                    Label("Pair via QR Code", systemImage: "qrcode.viewfinder")
                        .font(.headline)
                        .frame(maxWidth: .infinity)
                }
                .moltisButtonKind(.prominent)
                .tint(MoltisTokens.Brand.accentSolid)
                .controlSize(.large)
                .accessibilityIdentifier("nearby-pair-qr-button")
            }

            Button("Not now", action: onDismiss)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .padding(.top, 2)
        }
    }
}
