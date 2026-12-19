import SwiftUI
import UIKit

// MARK: - Theme (matching macOS app / web UI)

enum MoltisTheme {
    static let userBg = Color(
        light: Color(red: 0xf0 / 255, green: 0xf0 / 255, blue: 0xf0 / 255),
        dark: Color(red: 0x1e / 255, green: 0x20 / 255, blue: 0x28 / 255)
    )
    static let userBorder = Color(
        light: Color(red: 0xd4 / 255, green: 0xd4 / 255, blue: 0xd8 / 255),
        dark: Color(red: 0x2a / 255, green: 0x2d / 255, blue: 0x36 / 255)
    )
    static let assistantBg = Color(
        light: Color(red: 0xf5 / 255, green: 0xf5 / 255, blue: 0xf5 / 255),
        dark: Color(red: 0x1a / 255, green: 0x1d / 255, blue: 0x25 / 255)
    )
    static let assistantBorder = Color(
        light: Color(red: 0xe4 / 255, green: 0xe4 / 255, blue: 0xe7 / 255),
        dark: Color(red: 0x27 / 255, green: 0x27 / 255, blue: 0x2a / 255)
    )
    static let error = Color(
        light: Color(red: 0xdc / 255, green: 0x26 / 255, blue: 0x26 / 255),
        dark: Color(red: 0xef / 255, green: 0x44 / 255, blue: 0x44 / 255)
    )
    static let ok = Color(
        light: Color(red: 0x16 / 255, green: 0xa3 / 255, blue: 0x4a / 255),
        dark: Color(red: 0x22 / 255, green: 0xc5 / 255, blue: 0x5e / 255)
    )
    static let muted = Color(
        light: Color(red: 0x71 / 255, green: 0x71 / 255, blue: 0x7a / 255),
        dark: Color(red: 0x71 / 255, green: 0x71 / 255, blue: 0x7a / 255)
    )
}

private extension Color {
    init(light: Color, dark: Color) {
        self.init(uiColor: UIColor { traits in
            traits.userInterfaceStyle == .dark ? UIColor(dark) : UIColor(light)
        })
    }
}

// MARK: - Time formatter

private let shortTimeFormatter: DateFormatter = {
    let fmt = DateFormatter()
    fmt.dateStyle = .none
    fmt.timeStyle = .short
    return fmt
}()

// MARK: - Message bubble

struct MessageBubble: View {
    let message: ChatMessage
    var agentName: String?
    var agentEmoji: String?
    var showToolCalls: Bool = true
    var liveThinkingText: String?

    private var isUser: Bool { message.role == .user }

    private var roleLabel: String {
        if isUser { return message.role.title }
        if let name = agentName, !name.isEmpty { return name }
        return message.role.title
    }

    private var displayBodyText: String {
        guard message.role == .assistant else { return message.text }
        return NextStepParser.extract(from: message.text).cleanedText
    }

    private var effectiveThinkingText: String? {
        if let stored = message.thinkingText, !stored.isEmpty {
            return stored
        }
        if message.isStreaming, let live = liveThinkingText, !live.isEmpty {
            return live
        }
        return nil
    }

    var body: some View {
        switch message.role {
        case .system:
            systemBadge
        case .error:
            errorBadge
        case .user:
            userBubble
        case .assistant:
            assistantTurn
        }
    }

    // MARK: - System badge

    private var systemBadge: some View {
        Text(message.text)
            .font(.caption)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.xs)
            .background(.quaternary.opacity(0.45), in: Capsule())
            .frame(maxWidth: .infinity, alignment: .center)
            .padding(.vertical, MoltisTokens.Space.xs)
    }

    // MARK: - Error badge

    private var errorBadge: some View {
        HStack(spacing: MoltisTokens.Space.md) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.caption)
                .foregroundStyle(MoltisTokens.StatusInk.blocked)
            Text(message.text)
                .font(.caption)
                .foregroundStyle(MoltisTokens.StatusInk.blocked)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.sm)
        .background(
            MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.bannerFill),
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
        )
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.sm, style: .continuous)
                .stroke(MoltisTokens.Status.blocked.opacity(MoltisTokens.Opacity.bannerBorder), lineWidth: 0.75)
        }
        .frame(maxWidth: .infinity, alignment: .center)
        .padding(.vertical, MoltisTokens.Space.xs)
    }

    // MARK: - User bubble

    private var userBubble: some View {
        HStack {
            Spacer(minLength: 48)

            VStack(alignment: .leading, spacing: MoltisTokens.Space.sm) {
                HStack(spacing: MoltisTokens.Space.xs) {
                    Text(roleLabel)
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(MoltisTokens.Brand.accentInk)
                    Spacer(minLength: MoltisTokens.Space.md)
                    Text(shortTimeFormatter.string(from: message.createdAt))
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }

                if !message.attachments.isEmpty {
                    attachmentStrip
                }

                if !message.text.isEmpty {
                    Text(message.text)
                        .font(.body)
                        .foregroundStyle(.primary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.vertical, MoltisTokens.Space.md + 2)
            .background(
                MoltisTokens.Brand.accent.opacity(0.11),
                in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
            )
            .overlay {
                RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
                    .stroke(MoltisTokens.Brand.accent.opacity(0.24), lineWidth: 0.75)
            }
            .contextMenu {
                Button("Copy", systemImage: "doc.on.doc") {
                    UIPasteboard.general.string = message.text
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }

    // MARK: - Assistant turn

    private var assistantTurn: some View {
        let renderedText = displayBodyText
        return VStack(alignment: .leading, spacing: MoltisTokens.Space.md) {
            HStack(spacing: MoltisTokens.Space.sm) {
                assistantAvatar
                Text(roleLabel)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer()
                if message.isStreaming {
                    Text("Streaming")
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(MoltisTokens.StatusInk.working)
                } else {
                    Text(shortTimeFormatter.string(from: message.createdAt))
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
            }

            if showToolCalls {
                ToolCallTimeline(
                    toolCalls: message.toolCalls,
                    thinkingText: effectiveThinkingText,
                    isStreaming: message.isStreaming
                )
            }

            if !message.attachments.isEmpty {
                attachmentStrip
            }

            if message.isStreaming && renderedText.isEmpty {
                StreamingIndicator()
                    .frame(height: 20)
            } else if !renderedText.isEmpty {
                MarkdownMessageView(text: renderedText)
            }

            if !message.isStreaming {
                TurnCompletionView(message: message)
            }
        }
        .padding(.horizontal, MoltisTokens.Space.lg)
        .padding(.vertical, MoltisTokens.Space.lg)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            MoltisTheme.assistantBg,
            in: RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
        )
        .overlay {
            RoundedRectangle(cornerRadius: MoltisTokens.Radius.md, style: .continuous)
                .stroke(MoltisTheme.assistantBorder, lineWidth: 0.75)
        }
        .contextMenu {
            if !renderedText.isEmpty {
                Button("Copy Response", systemImage: "doc.on.doc") {
                    UIPasteboard.general.string = renderedText
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                }
            }
        }
    }

    private var assistantAvatar: some View {
        Group {
            if let emoji = agentEmoji, !emoji.isEmpty {
                Text(emoji)
                    .font(.caption)
            } else {
                Image(systemName: "sparkles")
                    .font(.system(size: MoltisTokens.Icon.badge, weight: .semibold))
                    .foregroundStyle(MoltisTokens.Brand.accentInk)
            }
        }
        .frame(width: MoltisTokens.Size.avatarSmall, height: MoltisTokens.Size.avatarSmall)
        .background(MoltisTokens.Brand.accent.opacity(MoltisTokens.Opacity.tint), in: Circle())
    }

    private var attachmentStrip: some View {
        VStack(alignment: .leading, spacing: MoltisTokens.Space.xs) {
            ForEach(message.attachments.indices, id: \.self) { index in
                HStack(spacing: MoltisTokens.Space.sm) {
                    Image(systemName: "paperclip")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(MoltisTokens.Brand.accentInk)
                    Text(message.attachments[index])
                        .font(.caption.weight(.medium))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .padding(.horizontal, MoltisTokens.Space.md)
                .padding(.vertical, MoltisTokens.Space.xs)
                .background(.quaternary.opacity(0.6), in: Capsule())
            }
        }
    }
}
