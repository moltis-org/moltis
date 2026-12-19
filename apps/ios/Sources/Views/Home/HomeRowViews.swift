import SwiftUI

struct HomeSectionLabel: View {
    let title: String
    let symbol: String
    var tint: Color = .secondary
    var count: Int?

    var body: some View {
        HStack(spacing: MoltisTokens.Space.sm) {
            Image(systemName: symbol)
                .font(.caption.weight(.semibold))
                .foregroundStyle(tint)
            Text(title)
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(.primary)
            if let count {
                Text("\(count)")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.tertiary)
            }
        }
        .textCase(nil)
    }
}

struct HomeSessionRow: View {
    let session: ChatSession
    let status: MoltisSessionStatus
    let isUnread: Bool
    let projectName: String?
    let displayTitle: String
    let displayPreview: String?

    private static let relativeFormatter: RelativeDateTimeFormatter = {
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .abbreviated
        return formatter
    }()

    var body: some View {
        HStack(alignment: .top, spacing: MoltisTokens.Space.lg) {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                titleLine
                previewLine
                badgesRow
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            trailingMeta
        }
        .leadingStatusRail(status: status, unread: isUnread)
        .contentShape(Rectangle())
    }

    private var titleLine: some View {
        HStack(spacing: MoltisTokens.Space.sm) {
            if session.pinned {
                Image(systemName: "pin.fill")
                    .font(.caption2)
                    .foregroundStyle(MoltisTokens.Brand.accent)
                    .accessibilityLabel("Pinned")
            }
            Text(displayTitle)
                .font(isUnread ? .body.weight(.semibold) : .body)
                .foregroundStyle(.primary)
                .lineLimit(1)
        }
    }

    @ViewBuilder
    private var previewLine: some View {
        if let preview = displayPreview, !preview.isEmpty {
            Text(preview)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .lineLimit(2)
        } else if let model = session.model, !model.isEmpty {
            Text(model)
                .font(.subheadline)
                .foregroundStyle(.tertiary)
                .lineLimit(1)
        }
    }

    @ViewBuilder
    private var badgesRow: some View {
        if projectName != nil || status == .blocked || status == .working {
            HStack(spacing: MoltisTokens.Space.sm) {
                if let projectName {
                    StatusPill(
                        text: projectName,
                        color: MoltisTokens.spaceTint(for: projectName),
                        symbol: "folder.fill"
                    )
                }
                if status == .blocked {
                    StatusPill(
                        text: "Approval needed",
                        color: MoltisTokens.Status.blocked,
                        ink: MoltisTokens.StatusInk.blocked,
                        symbol: "exclamationmark.circle.fill"
                    )
                } else if status == .working {
                    HStack(spacing: MoltisTokens.Space.xs) {
                        WorkingOrbit(lineWidth: 1.8)
                            .frame(width: 12, height: 12)
                        Text("Responding…")
                            .font(.caption.weight(.medium))
                            .foregroundStyle(MoltisTokens.StatusInk.working)
                    }
                }
            }
        }
    }

    private var trailingMeta: some View {
        VStack(alignment: .trailing, spacing: MoltisTokens.Space.sm) {
            Text(Self.relativeFormatter.localizedString(for: session.updatedAt, relativeTo: Date()))
                .font(.footnote.monospacedDigit())
                .foregroundStyle(.tertiary)

            if status == .working {
                WorkingOrbit()
                    .frame(width: 16, height: 16)
            } else if session.unreadCount > 0 {
                StatusPill(
                    text: "\(session.unreadCount)",
                    color: MoltisTokens.Status.done,
                    solid: MoltisTokens.StatusSolid.done,
                    look: .filled,
                    monospacedDigits: true
                )
            }
        }
    }
}

struct HomeApprovalCard: View {
    let approval: SessionApproval
    let isResolving: Bool
    let hidesContent: Bool
    let onApprove: () -> Void
    let onDeny: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.lg) {
            HStack(alignment: .top, spacing: MoltisTokens.Space.md) {
                GlyphTile(
                    symbol: "terminal.fill",
                    color: MoltisTokens.Status.blocked,
                    side: MoltisTokens.Size.avatarMedium
                )
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text("Command Approval")
                        .font(.subheadline.weight(.semibold))
                    Text(hidesContent ? "Unlock to view command" : approval.command)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                }
                Spacer(minLength: 0)
            }

            HStack(spacing: MoltisTokens.Space.md) {
                Button("Deny", action: onDeny)
                    .moltisButtonKind(.secondary)
                    .disabled(isResolving)

                Button("Allow", action: onApprove)
                    .moltisButtonKind(.destructive)
                    .disabled(isResolving)

                if isResolving {
                    ProgressView()
                        .controlSize(.small)
                }
            }
        }
        .padding(MoltisTokens.Space.xl)
        .moltisGlassCard(cornerRadius: MoltisTokens.Radius.lg)
        .overlay(
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                .strokeBorder(MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.bannerBorder))
        )
    }
}

struct HomeOTPCard: View {
    let sender: HomePendingOTPSender
    let hidesContent: Bool
    let onApprove: () -> Void
    let onDeny: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.lg) {
            HStack(alignment: .top, spacing: MoltisTokens.Space.md) {
                GlyphTile(
                    symbol: "key.fill",
                    color: MoltisTokens.Status.working,
                    side: MoltisTokens.Size.avatarMedium
                )
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                    Text("Channel Sender Verification")
                        .font(.subheadline.weight(.semibold))
                    Text(hidesContent ? "Unlock to view sender details" : "\(sender.senderName) via \(sender.channel)")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    if !hidesContent {
                        Text("Code: \(sender.code)")
                            .font(.caption.weight(.semibold).monospaced())
                            .foregroundStyle(MoltisTokens.StatusInk.working)
                    }
                }
                Spacer(minLength: 0)
            }

            HStack(spacing: MoltisTokens.Space.md) {
                Button("Deny", action: onDeny)
                    .moltisButtonKind(.secondary)
                Button("Approve", action: onApprove)
                    .moltisButtonKind(.prominent)
                    .tint(MoltisTokens.Brand.accent)
            }
        }
        .padding(MoltisTokens.Space.xl)
        .moltisGlassCard(cornerRadius: MoltisTokens.Radius.lg)
        .overlay(
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                .strokeBorder(MoltisTokens.Status.working.opacity(MoltisTokens.Opacity.bannerBorder))
        )
    }
}
