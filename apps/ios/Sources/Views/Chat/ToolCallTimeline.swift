import SwiftUI

struct ToolCallTimeline: View {
    let toolCalls: [ToolCallInfo]
    let thinkingText: String?
    var isStreaming: Bool = false

    @State private var expanded = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var hasThinking: Bool {
        guard let thinkingText else { return false }
        return !thinkingText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var hasActiveTool: Bool {
        toolCalls.contains(where: \.isActive)
    }

    private var isWorking: Bool {
        hasActiveTool || (isStreaming && toolCalls.isEmpty && hasThinking)
    }

    var body: some View {
        if !toolCalls.isEmpty || hasThinking {
            VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
                headerButton

                if expanded {
                    expandedContent
                        .transition(.opacity.combined(with: .move(edge: .top)))
                }
            }
        }
    }

    private var headerButton: some View {
        Button {
            let animation: Animation? = reduceMotion
                ? nil
                : .snappy(duration: MoltisTokens.Motion.quick)
            withAnimation(animation) {
                expanded.toggle()
            }
        } label: {
            HStack(spacing: MoltisTokens.Space.sm) {
                if isWorking {
                    ProgressView()
                        .controlSize(.mini)
                        .tint(MoltisTokens.StatusInk.working)
                } else {
                    Image(systemName: toolCalls.isEmpty ? "sparkles" : "wrench.and.screwdriver")
                        .font(.system(size: MoltisTokens.Icon.badge, weight: .semibold))
                        .foregroundStyle(MoltisTokens.Brand.accentInk)
                }

                Text(Self.summaryLabel(
                    toolCalls: toolCalls,
                    hasThinking: hasThinking,
                    isStreaming: isStreaming
                ))
                .font(.caption.weight(.medium))
                .foregroundStyle(isWorking ? MoltisTokens.StatusInk.working : .secondary)
                .lineLimit(1)

                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(.tertiary)
                    .rotationEffect(.degrees(expanded ? 90 : 0))
            }
            .padding(.horizontal, MoltisTokens.Space.md)
            .padding(.vertical, MoltisTokens.Space.sm)
            .background(
                (isWorking ? MoltisTokens.Status.working : Color.primary)
                    .opacity(isWorking ? MoltisTokens.Opacity.bannerFill : 0.05),
                in: Capsule()
            )
            .overlay {
                Capsule()
                    .stroke(
                        isWorking
                            ? MoltisTokens.Status.working.opacity(MoltisTokens.Opacity.bannerBorder)
                            : Color.primary.opacity(0.08),
                        lineWidth: 0.75
                    )
            }
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Self.summaryLabel(
            toolCalls: toolCalls,
            hasThinking: hasThinking,
            isStreaming: isStreaming
        ))
        .accessibilityValue(expanded ? "Expanded" : "Collapsed")
    }

    private var expandedContent: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
            if !toolCalls.isEmpty {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                    ForEach(toolCalls) { tool in
                        toolRow(tool)
                    }
                }
            }

            if let thinkingText, hasThinking {
                VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
                    HStack(spacing: MoltisTokens.Space.xs) {
                        Image(systemName: "sparkles")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(MoltisTokens.StatusInk.working)
                        Text("Thinking")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(.secondary)
                    }
                    Text(thinkingText.trimmingCharacters(in: .whitespacesAndNewlines))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
                .padding(MoltisTokens.Space.md)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    MoltisTokens.Status.working.opacity(0.07),
                    in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.xs, style: .continuous)
                )
            }
        }
        .padding(.leading, MoltisTokens.Space.md)
        .overlay(alignment: .leading) {
            Capsule()
                .fill(Color(uiColor: .separator))
                .frame(width: 1.5)
        }
        .padding(.leading, MoltisTokens.Space.xs)
    }

    private func toolRow(_ tool: ToolCallInfo) -> some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Image(systemName: tool.icon)
                .font(.caption2.weight(.semibold))
                .foregroundStyle(tool.isActive ? MoltisTokens.StatusInk.working : MoltisTokens.Brand.accentInk)
                .frame(width: 22, height: 22)
                .background(
                    (tool.isActive ? MoltisTokens.Status.working : MoltisTokens.Brand.accent)
                        .opacity(MoltisTokens.Opacity.tint),
                    in: RoundedRectangle(cornerRadius: 6, style: .continuous)
                )

            Text(tool.displayLabel)
                .font(.caption)
                .foregroundStyle(.primary)
                .lineLimit(1)

            Spacer(minLength: MoltisTokens.Space.xs)

            if tool.isActive {
                ProgressView()
                    .controlSize(.mini)
            } else {
                HStack(spacing: MoltisTokens.Space.xs) {
                    Text(Self.formattedDuration(for: tool))
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                    Image(systemName: "checkmark.circle.fill")
                        .font(.caption2)
                        .foregroundStyle(MoltisTokens.StatusInk.done)
                }
            }
        }
        .padding(.vertical, MoltisTokens.Space.xxs)
    }

    // MARK: - Formatting helpers

    static func summaryLabel(
        toolCalls: [ToolCallInfo],
        hasThinking: Bool,
        isStreaming: Bool
    ) -> String {
        if let active = toolCalls.last(where: \.isActive) {
            let stepText = toolCalls.count == 1 ? "1 step" : "\(toolCalls.count) steps"
            return "Running \(active.name) \u{00B7} \(stepText)"
        }
        if !toolCalls.isEmpty {
            var uniqueNames: [String] = []
            var seen: Set<String> = []
            for tool in toolCalls where seen.insert(tool.name).inserted {
                uniqueNames.append(tool.name)
            }
            let shownNames: String
            if uniqueNames.count > 2 {
                let firstTwo = uniqueNames.prefix(2).joined(separator: ", ")
                shownNames = "\(firstTwo), +\(uniqueNames.count - 2)"
            } else {
                shownNames = uniqueNames.joined(separator: ", ")
            }
            let stepText = toolCalls.count == 1 ? "1 step" : "\(toolCalls.count) steps"
            return "Used \(shownNames) \u{00B7} \(stepText)"
        }
        if hasThinking {
            return isStreaming ? "Thinking..." : "Thought process"
        }
        return ""
    }

    static func formattedDuration(for tool: ToolCallInfo) -> String {
        guard let endedAt = tool.endedAt else { return "Running" }
        let elapsed = max(0, endedAt.timeIntervalSince(tool.startedAt))
        if elapsed < 0.1 { return "<0.1s" }
        if elapsed < 10 { return String(format: "%.1fs", elapsed) }
        if elapsed < 60 { return String(format: "%.0fs", elapsed) }
        let minutes = Int(elapsed) / 60
        let seconds = Int(elapsed) % 60
        return "\(minutes)m \(seconds)s"
    }
}
