import SwiftUI
import UIKit

// MARK: - Turn completion footer

struct TurnCompletionView: View {
    let message: ChatMessage
    var reveal: () -> Void = {}

    @State private var expanded = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var hasDetails: Bool {
        message.provider != nil
            || message.model != nil
            || message.inputTokens != nil
            || message.outputTokens != nil
    }

    private var speed: Double? {
        Self.tokensPerSecond(outputTokens: message.outputTokens, durationMs: message.durationMs)
    }

    private var completionTitle: String {
        if let ms = message.durationMs, ms > 0 {
            return "Finished in \(Self.formatDuration(ms: ms))"
        }
        return "Finished"
    }

    var body: some View {
        if message.role == .assistant, !message.isStreaming {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                if hasDetails {
                    Button {
                        let anim: Animation? = reduceMotion
                            ? nil
                            : .snappy(duration: MoltisTokens.Motion.quick)
                        withAnimation(anim) {
                            expanded.toggle()
                        }
                        if expanded { reveal() }
                    } label: {
                        headerRow
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.vertical, MoltisTokens.Space.xs)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityValue(expanded ? "Expanded" : "Collapsed")
                    .accessibilityHint(expanded ? "Hides turn details" : "Shows provider, model, and token stats")
                } else if message.durationMs != nil {
                    headerRow
                        .padding(.vertical, MoltisTokens.Space.xs)
                }

                if expanded, hasDetails {
                    detailsPanel
                        .transition(.opacity.combined(with: .move(edge: .top)))
                }
            }
            .font(.caption.monospacedDigit())
        }
    }

    private var headerRow: some View {
        HStack(spacing: MoltisTokens.Space.sm) {
            Image(systemName: "checkmark.circle.fill")
                .font(.caption.weight(.semibold))
                .foregroundStyle(MoltisTokens.StatusInk.done)
                .accessibilityHidden(true)

            Text(completionTitle)
                .fontWeight(.semibold)
                .foregroundStyle(MoltisTokens.StatusInk.done)

            if !expanded {
                Text("\u{00B7} \(message.createdAt.formatted(date: .omitted, time: .shortened))")
                    .foregroundStyle(.secondary)
            }

            if hasDetails {
                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(.tertiary)
                    .rotationEffect(.degrees(expanded ? 90 : 0))
                    .accessibilityHidden(true)
            }
        }
    }

    private var detailsPanel: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            if let modelLabel = providerModelLabel {
                HStack(spacing: MoltisTokens.Space.sm) {
                    Image(systemName: "cpu")
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                    Text(modelLabel)
                        .foregroundStyle(.secondary)
                }
            }

            if let tokenLine = tokenSummaryLine {
                HStack(spacing: MoltisTokens.Space.md) {
                    HStack(spacing: MoltisTokens.Space.sm) {
                        Image(systemName: "number")
                            .font(.caption2)
                            .foregroundStyle(.tertiary)
                        Text(tokenLine)
                            .foregroundStyle(.secondary)
                    }

                    if let speed {
                        let ink = Self.speedInk(for: speed)
                        HStack(spacing: 3) {
                            Image(systemName: "bolt.fill")
                                .font(.system(size: 9, weight: .semibold))
                            Text(Self.formatSpeed(speed))
                                .font(.caption2.monospacedDigit().weight(.semibold))
                        }
                        .foregroundStyle(ink)
                        .padding(.horizontal, MoltisTokens.Space.sm)
                        .padding(.vertical, 2)
                        .background(ink.opacity(MoltisTokens.Opacity.tint), in: Capsule())
                    }
                }
            }
        }
        .font(.caption)
        .padding(.leading, MoltisTokens.Space.lg)
        .overlay(alignment: .leading) {
            Capsule()
                .fill(Color(uiColor: .separator))
                .frame(width: 1.5)
        }
        .padding(.leading, MoltisTokens.Space.sm)
        .padding(.bottom, MoltisTokens.Space.xs)
    }

    private var providerModelLabel: String? {
        switch (message.provider, message.model) {
        case (let provider?, let model?) where !provider.isEmpty && !model.isEmpty:
            return "\(provider) / \(model)"
        case (_, let model?) where !model.isEmpty:
            return model
        case (let provider?, _) where !provider.isEmpty:
            return provider
        default:
            return nil
        }
    }

    private var tokenSummaryLine: String? {
        switch (message.inputTokens, message.outputTokens) {
        case (let input?, let output?):
            return "\(input.formatted()) in \u{00B7} \(output.formatted()) out"
        case (let input?, nil):
            return "\(input.formatted()) in"
        case (nil, let output?):
            return "\(output.formatted()) out"
        case (nil, nil):
            return nil
        }
    }

    // MARK: - Formatting helpers

    static func formatDuration(ms: Int) -> String {
        let seconds = Double(ms) / 1000.0
        if seconds < 1.0 {
            return String(format: "%.1fs", max(0.1, seconds))
        }
        if seconds < 60.0 {
            return String(format: "%.1fs", seconds)
        }
        let mins = Int(seconds) / 60
        let rem = Int(seconds) % 60
        return "\(mins)m \(rem)s"
    }

    static func tokensPerSecond(outputTokens: Int?, durationMs: Int?) -> Double? {
        guard let outputTokens, outputTokens > 0, let durationMs, durationMs > 0 else { return nil }
        return Double(outputTokens) / (Double(durationMs) / 1000.0)
    }

    static func formatSpeed(_ tokPerSec: Double) -> String {
        if tokPerSec >= 100 {
            return String(format: "%.0f tok/s", tokPerSec)
        }
        if tokPerSec >= 10 {
            return String(format: "%.1f tok/s", tokPerSec)
        }
        return String(format: "%.2f tok/s", tokPerSec)
    }

    static func speedInk(for tokPerSec: Double) -> Color {
        if tokPerSec >= 25 { return MoltisTokens.StatusInk.done }
        if tokPerSec >= 10 { return MoltisTokens.StatusInk.working }
        return MoltisTokens.StatusInk.blocked
    }
}

// MARK: - Next-step suggestion pills

struct NextStepPillsView: View {
    let suggestions: [NextStepSuggestion]
    let onSend: (NextStepSuggestion) -> Void
    let onEdit: (NextStepSuggestion) -> Void
    let onDismiss: () -> Void

    var body: some View {
        if suggestions.count == 1, let single = suggestions.first {
            singlePill(single)
        } else if suggestions.count > 1 {
            multiCard
        }
    }

    private func singlePill(_ suggestion: NextStepSuggestion) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            singlePillBody(suggestion)

            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 28, height: 28)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Dismiss suggestion")

            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onSend(suggestion)
            } label: {
                Image(systemName: "arrow.up")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(.white)
                    .frame(width: 32, height: 32)
                    .background(MoltisTokens.Brand.accentSolid, in: Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Send suggested reply")
        }
        .padding(.leading, MoltisTokens.Space.xl)
        .padding(.trailing, MoltisTokens.Space.sm)
        .padding(.vertical, MoltisTokens.Space.sm)
        .moltisGlassCard(cornerRadius: MoltisTokens.Radius.lg)
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                .stroke(Color.primary.opacity(0.08), lineWidth: 0.75)
        }
        .contextMenu {
            Button("Send", systemImage: "arrow.up") { onSend(suggestion) }
            Button("Edit in Composer", systemImage: "pencil") { onEdit(suggestion) }
            Button("Dismiss", systemImage: "xmark", action: onDismiss)
        }
    }

    private func singlePillBody(_ suggestion: NextStepSuggestion) -> some View {
        Button {
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            onSend(suggestion)
        } label: {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                Text("Next")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
                Text(suggestion.text)
                    .font(.subheadline)
                    .foregroundStyle(.primary)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private var multiCard: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
            HStack {
                Text("Next")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                        .frame(width: 28, height: 28)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss suggestions")
            }
            .padding(.leading, MoltisTokens.Space.xl)
            .padding(.trailing, MoltisTokens.Space.md)

            ForEach(Array(suggestions.enumerated()), id: \.element.id) { index, suggestion in
                if index > 0 {
                    Divider()
                        .padding(.leading, MoltisTokens.Space.xl)
                }
                suggestionRow(suggestion, primary: index == 0)
            }
        }
        .padding(.vertical, MoltisTokens.Space.sm)
        .moltisGlassCard(cornerRadius: MoltisTokens.Radius.lg)
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.lg, style: .continuous)
                .stroke(Color.primary.opacity(0.08), lineWidth: 0.75)
        }
    }

    private func suggestionRow(_ suggestion: NextStepSuggestion, primary: Bool) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onSend(suggestion)
            } label: {
                Text(suggestion.text)
                    .font(.subheadline)
                    .foregroundStyle(.primary)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            Button {
                UIImpactFeedbackGenerator(style: .light).impactOccurred()
                onSend(suggestion)
            } label: {
                Image(systemName: "arrow.up")
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(primary ? .white : MoltisTokens.Brand.accentInk)
                    .frame(width: 30, height: 30)
                    .background(
                        primary
                            ? MoltisTokens.Brand.accentSolid
                            : MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint),
                        in: Circle()
                    )
            }
            .buttonStyle(.plain)
            .accessibilityHidden(true)
        }
        .padding(.leading, MoltisTokens.Space.xl)
        .padding(.trailing, MoltisTokens.Space.sm)
        .padding(.vertical, MoltisTokens.Space.xs)
        .contextMenu {
            Button("Send", systemImage: "arrow.up") { onSend(suggestion) }
            Button("Edit in Composer", systemImage: "pencil") { onEdit(suggestion) }
            Button("Dismiss All", systemImage: "xmark", action: onDismiss)
        }
    }
}
