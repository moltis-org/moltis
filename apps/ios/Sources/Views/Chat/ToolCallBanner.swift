import SwiftUI

struct ToolCallBanner: View {
    let toolCall: ToolCallInfo

    var body: some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Image(systemName: toolCall.icon)
                .font(.caption.weight(.semibold))
                .foregroundStyle(MoltisTokens.StatusInk.working)

            Text(toolCall.displayLabel)
                .font(.caption.weight(.medium))
                .lineLimit(1)
                .foregroundStyle(.primary)

            Spacer()

            ProgressView()
                .controlSize(.small)
                .tint(MoltisTokens.StatusInk.working)
        }
        .padding(.horizontal, MoltisTokens.Space.xl)
        .padding(.vertical, MoltisTokens.Space.md)
        .moltisGlassCapsule()
        .padding(.horizontal, MoltisTokens.Space.lg)
    }
}
