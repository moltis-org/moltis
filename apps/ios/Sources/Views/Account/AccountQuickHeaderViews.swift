import SwiftUI

struct AccountSheetHeaderRow: View {
    let emoji: String
    let title: String
    let subtitle: String
    let connectionState: ConnectionState
    let showClose: Bool
    let onTapHeader: () -> Void
    let onPair: () -> Void
    let onClose: () -> Void

    var body: some View {
        HStack(spacing: MoltisTokens.Space.lg) {
            Button(action: onTapHeader) {
                HStack(spacing: MoltisTokens.Space.lg) {
                    AccountAvatarView(
                        emoji: emoji,
                        dotState: GatewayConnectionDotState.from(connectionState),
                        size: 50
                    )
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title)
                            .font(.title3.weight(.semibold))
                            .foregroundStyle(.primary)
                            .lineLimit(1)
                        Text(subtitle)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .monospacedDigit()
                            .lineLimit(1)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)

            Spacer(minLength: 0)

            Button(action: onPair) {
                Image(systemName: "qrcode.viewfinder")
                    .font(.body.weight(.semibold))
                    .foregroundStyle(.primary)
                    .frame(width: MoltisTokens.Size.tapTarget, height: MoltisTokens.Size.tapTarget)
                    .moltisGlassCircle()
            }
            .buttonStyle(.borderless)
            .accessibilityLabel("Pair a Gateway")

            if showClose {
                Button(action: onClose) {
                    Image(systemName: "xmark")
                        .font(.body.weight(.semibold))
                        .foregroundStyle(.primary)
                        .frame(width: MoltisTokens.Size.tapTarget, height: MoltisTokens.Size.tapTarget)
                        .moltisGlassCircle()
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Close")
            }
        }
        .padding(.top, MoltisTokens.Space.xl)
    }
}

struct GatewaysStrip: View {
    let servers: [ServerConnection]
    let activeServerId: UUID?
    let connectionState: ConnectionState
    let onSelectServer: (ServerConnection) -> Void
    let onDeployCloud: () -> Void

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: MoltisTokens.Space.md) {
                ForEach(servers) { server in
                    gatewayChip(for: server)
                }
                deployCloudChip
            }
        }
        .scrollClipDisabled()
        .padding(.vertical, MoltisTokens.Space.md)
    }

    private func gatewayChip(for server: ServerConnection) -> some View {
        let isActive = server.id == activeServerId
        let dotColor = gatewayDotColor(isActive: isActive, hasCredential: server.hasCredential)
        return Button {
            onSelectServer(server)
        } label: {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: MoltisTokens.Space.sm) {
                    Circle()
                        .fill(dotColor)
                        .frame(width: 8, height: 8)
                    Text(server.displayEmoji)
                        .font(.caption)
                    Text(server.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                }
                Text(gatewaySubtitle(server: server, isActive: isActive))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.md)
            .background(
                isActive
                    ? MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint)
                    : Color(uiColor: .secondarySystemGroupedBackground),
                in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                    .strokeBorder(
                        isActive
                            ? MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tintBorder)
                            : Color.clear
                    )
            )
        }
        .buttonStyle(.plain)
    }

    private var deployCloudChip: some View {
        Button(action: onDeployCloud) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: MoltisTokens.Space.sm) {
                    Image(systemName: "cloud.fill")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(MoltisTokens.Brand.digitalOcean)
                    Text("Deploy on DigitalOcean")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                }
                Text("One-click cloud gateway")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.md)
            .background(
                MoltisTokens.Brand.digitalOcean.opacity(MoltisTokens.Opacity.tint),
                in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                    .strokeBorder(
                        MoltisTokens.Brand.digitalOcean.opacity(MoltisTokens.Opacity.tintBorder)
                    )
            )
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("deployOnDigitalOceanButton")
    }

    private func gatewayDotColor(isActive: Bool, hasCredential: Bool) -> Color {
        if isActive {
            return GatewayConnectionDotState.from(connectionState).color
        }
        return hasCredential ? MoltisTokens.Status.unknown : MoltisTokens.Status.blocked
    }

    private func gatewaySubtitle(server: ServerConnection, isActive: Bool) -> String {
        if isActive {
            switch connectionState {
            case .connected: return "Online"
            case .connecting: return "Connecting…"
            case .reconnecting: return "Reconnecting…"
            case .revoked: return "Revoked"
            case .error: return "Error"
            case .disconnected: return "Offline"
            }
        }
        if !server.hasCredential { return "Needs sign-in" }
        return server.isRelay ? "Relay" : (server.url.host ?? "Saved")
    }
}
