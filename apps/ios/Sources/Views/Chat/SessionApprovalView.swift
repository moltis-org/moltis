import SwiftUI
import UIKit

// MARK: - Command risk classification

enum CommandRiskLevel: Equatable {
    case standard
    case elevated
    case high

    var label: String {
        switch self {
        case .standard: "Standard"
        case .elevated: "Elevated"
        case .high: "High Risk"
        }
    }

    var icon: String {
        switch self {
        case .standard: "checkmark.shield"
        case .elevated: "shield.lefthalf.filled"
        case .high: "exclamationmark.shield.fill"
        }
    }

    var inkColor: Color {
        switch self {
        case .standard: MoltisTokens.StatusInk.done
        case .elevated: MoltisTokens.StatusInk.working
        case .high: MoltisTokens.StatusInk.blocked
        }
    }

    var fillColor: Color {
        switch self {
        case .standard: MoltisTokens.Status.done
        case .elevated: MoltisTokens.Status.working
        case .high: MoltisTokens.Status.blocked
        }
    }

    static func classify(_ command: String) -> CommandRiskLevel {
        let lower = command.lowercased()
        let highPatterns = [
            "rm -rf", "rm -fr", "sudo ", "mkfs", "dd if=", "chmod 777",
            "| sh", "| bash", "git push --force", "git push -f",
            "drop table", "drop database", "shutdown", "reboot"
        ]
        if highPatterns.contains(where: { lower.contains($0) }) {
            return .high
        }
        let elevatedPatterns = [
            "rm ", "mv ", "chmod ", "chown ", "kill ", "pkill ",
            "git reset", "git clean", "docker rm", "kubectl delete",
            "curl ", "wget "
        ]
        if elevatedPatterns.contains(where: { lower.contains($0) }) {
            return .elevated
        }
        return .standard
    }
}

// MARK: - Glass Exec Approval AnswerCard

struct SessionApprovalView: View {
    @ObservedObject var store: ApprovalStore

    @State private var copiedRequestID: String?
    @State private var expanded = false

    var body: some View {
        VStack(spacing: MoltisTokens.Space.md) {
            if let request = store.requests.first {
                approvalCard(request)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }

            if let error = store.errorMessage {
                errorBanner(error)
            }
        }
        .animation(.snappy(duration: MoltisTokens.Motion.quick), value: store.requests.first?.id)
    }

    private func approvalCard(_ request: SessionApproval) -> some View {
        let risk = CommandRiskLevel.classify(request.command)
        let isResolving = store.resolving.contains(request.id)
        let isCopied = copiedRequestID == request.id
        let isMultiline = request.command.contains("\n") || request.command.count > 90

        return VStack(alignment: .leading, spacing: MoltisTokens.Space.lg) {
            headerRow(risk: risk)
            commandWell(request: request, isCopied: isCopied, isMultiline: isMultiline)
            actionRow(request: request, isResolving: isResolving)
        }
        .padding(.leading, MoltisTokens.Space.xl + MoltisTokens.Space.sm)
        .padding(.trailing, MoltisTokens.Space.xl)
        .padding(.vertical, MoltisTokens.Space.lg)
        .overlay(alignment: .leading) {
            Capsule()
                .fill(MoltisTokens.Status.blocked)
                .frame(width: MoltisTokens.Size.statusRail)
                .padding(.vertical, MoltisTokens.Space.lg)
                .padding(.leading, MoltisTokens.Space.md)
        }
        .moltisGlassCard(cornerRadius: MoltisTokens.Radius.lg)
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                .stroke(
                    MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.bannerBorder),
                    lineWidth: 1
                )
        }
        .shadow(color: .black.opacity(0.14), radius: 14, x: 0, y: 6)
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.xs)
    }

    private func headerRow(risk: CommandRiskLevel) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            HStack(spacing: MoltisTokens.Space.xs) {
                Image(systemName: "terminal.fill")
                    .font(.system(size: MoltisTokens.Icon.badge, weight: .semibold))
                Text("Command Approval")
                    .font(.caption.weight(.bold))
            }
            .foregroundStyle(MoltisTokens.StatusInk.blocked)
            .padding(.horizontal, MoltisTokens.Space.md)
            .padding(.vertical, MoltisTokens.Space.xs)
            .background(
                MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.tint),
                in: Capsule()
            )

            HStack(spacing: 3) {
                Image(systemName: risk.icon)
                    .font(.system(size: MoltisTokens.Icon.badge, weight: .semibold))
                Text(risk.label)
                    .font(.caption2.weight(.semibold))
            }
            .foregroundStyle(risk.inkColor)
            .padding(.horizontal, MoltisTokens.Space.md)
            .padding(.vertical, MoltisTokens.Space.xs)
            .background(risk.fillColor.opacity(MoltisTokens.Opacity.tint), in: Capsule())

            Spacer(minLength: 0)

            if store.requests.count > 1 {
                Text("1 of \(store.requests.count)")
                    .font(.caption2.monospacedDigit().weight(.semibold))
                    .foregroundStyle(.secondary)
            }
        }
    }

    private func commandWell(
        request: SessionApproval,
        isCopied: Bool,
        isMultiline: Bool
    ) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            commandWellToolbar(request: request, isCopied: isCopied, isMultiline: isMultiline)
            Divider()
            commandBody(request.command)
        }
        .background(
            Color(uiColor: .secondarySystemGroupedBackground),
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
        )
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                .stroke(Color.primary.opacity(0.10), lineWidth: 0.75)
        }
        .clipShape(RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous))
    }

    private func commandBody(_ command: String) -> some View {
        let content = Text(command)
            .font(.system(.footnote, design: .monospaced))
            .foregroundStyle(.primary)
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(MoltisTokens.Space.lg)
        return ViewThatFits(in: .vertical) {
            ScrollView(.horizontal, showsIndicators: false) { content }
            ScrollView([.vertical, .horizontal], showsIndicators: true) { content }
                .frame(height: expanded ? 220 : 96)
        }
    }

    private func commandWellToolbar(
        request: SessionApproval,
        isCopied: Bool,
        isMultiline: Bool
    ) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Text("Shell command")
                .font(.caption2.weight(.medium))
                .foregroundStyle(.secondary)

            Spacer()

            if isMultiline {
                Button {
                    withAnimation(.snappy(duration: MoltisTokens.Motion.quick)) {
                        expanded.toggle()
                    }
                } label: {
                    Image(systemName: expanded
                        ? "arrow.down.right.and.arrow.up.left"
                        : "arrow.up.left.and.arrow.down.right")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(expanded ? "Collapse command" : "Expand command")
            }

            Button {
                copyCommand(request)
            } label: {
                HStack(spacing: MoltisTokens.Space.xs) {
                    Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                        .font(.caption2.weight(.semibold))
                    Text(isCopied ? "Copied" : "Copy")
                        .font(.caption2.weight(.semibold))
                }
                .foregroundStyle(isCopied ? MoltisTokens.StatusInk.done : .secondary)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Copy command")
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.sm)
        .background(Color.primary.opacity(0.04))
    }

    @ViewBuilder
    private func actionRow(request: SessionApproval, isResolving: Bool) -> some View {
        if isResolving {
            HStack(spacing: MoltisTokens.Space.md) {
                ProgressView()
                    .controlSize(.small)
                Text("Resolving approval...")
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, minHeight: MoltisTokens.Size.tapTarget)
            .background(.quaternary.opacity(0.4), in: Capsule())
        } else {
            HStack(spacing: MoltisTokens.Space.md) {
                denyButton(for: request)
                allowButton(for: request)
            }
        }
    }

    private func denyButton(for request: SessionApproval) -> some View {
        Button {
            UINotificationFeedbackGenerator().notificationOccurred(.warning)
            Task { await store.resolve(request, decision: .denied) }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                Image(systemName: "xmark")
                    .font(.subheadline.weight(.semibold))
                Text("Deny")
                    .font(.subheadline.weight(.semibold))
            }
            .foregroundStyle(MoltisTokens.StatusInk.blocked)
            .frame(maxWidth: .infinity, minHeight: MoltisTokens.Size.tapTarget)
            .background(
                MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.bannerFill),
                in: Capsule()
            )
            .overlay {
                Capsule()
                    .stroke(
                        MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.tintBorder),
                        lineWidth: 0.8
                    )
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
    }

    private func allowButton(for request: SessionApproval) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            Task { await store.resolve(request, decision: .approved) }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                Image(systemName: "checkmark")
                    .font(.subheadline.weight(.bold))
                Text("Allow once")
                    .font(.subheadline.weight(.semibold))
            }
            .foregroundStyle(.white)
            .frame(maxWidth: .infinity, minHeight: MoltisTokens.Size.tapTarget)
            .background(MoltisTokens.StatusSolid.blocked, in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
    }
}

extension SessionApprovalView {
    private func errorBanner(_ message: String) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.caption)
                .foregroundStyle(MoltisTokens.StatusInk.working)
            Text("Approvals: \(message)")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .lineLimit(2)
            Spacer(minLength: MoltisTokens.Space.xs)
            Button("Refresh") {
                Task { await store.refresh() }
            }
            .font(.footnote.weight(.semibold))
            .foregroundStyle(MoltisTokens.Brand.accentInk)
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.md)
        .moltisGlassCard(cornerRadius: MoltisTokens.Radius.sm)
        .padding(.horizontal, MoltisTokens.Space.lg)
    }

    private func copyCommand(_ request: SessionApproval) {
        UIPasteboard.general.string = request.command
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        withAnimation(.easeInOut(duration: MoltisTokens.Motion.leave)) {
            copiedRequestID = request.id
        }
        Task {
            try? await Task.sleep(for: .seconds(1.8))
            if copiedRequestID == request.id {
                withAnimation(.easeInOut(duration: MoltisTokens.Motion.leave)) {
                    copiedRequestID = nil
                }
            }
        }
    }
}
