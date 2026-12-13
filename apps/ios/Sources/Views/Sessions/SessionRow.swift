import SwiftUI
import UIKit

struct SessionRow: View {
    let session: ChatSession
    let isActive: Bool
    var project: String?

    private static let relativeDateFormatter: RelativeDateTimeFormatter = {
        let fmt = RelativeDateTimeFormatter()
        fmt.unitsStyle = .abbreviated
        return fmt
    }()

    var body: some View {
        HStack {
            if session.pinned { Image(systemName: "pin.fill").font(.caption).accessibilityLabel("Pinned") }
            VStack(alignment: .leading, spacing: 4) {
                if let project { Label(project, systemImage: "folder").font(.caption).lineLimit(1) }
                Text(session.title)
                    .font(.body)
                    .fontWeight(isActive ? .semibold : .regular)
                    .foregroundStyle(isActive ? Color.white : Color(uiColor: .label))
                    .lineLimit(1)

                if let preview = session.preview, !preview.isEmpty {
                    Text(preview)
                        .font(.caption)
                        .foregroundStyle(isActive ? Color.white.opacity(0.7) : Color(uiColor: .secondaryLabel))
                        .lineLimit(2)
                } else if let model = session.model {
                    Text(model)
                        .font(.caption)
                        .foregroundStyle(isActive ? Color.white.opacity(0.6) : Color(uiColor: .tertiaryLabel))
                        .lineLimit(1)
                }
            }

            Spacer()

            VStack(alignment: .trailing, spacing: 4) {
                Text(Self.relativeDateFormatter.localizedString(
                    for: session.updatedAt, relativeTo: Date()
                ))
                .font(.caption2)
                .foregroundStyle(isActive ? Color.white.opacity(0.6) : Color(uiColor: .tertiaryLabel))

                if session.messageCount > 0 {
                    let hasUnread = !isActive && session.unreadCount > 0
                    Text("\(session.messageCount)")
                        .font(.caption2)
                        .fontWeight(hasUnread ? .semibold : .medium)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .foregroundStyle(
                            isActive ? Color.white : (hasUnread ? Color.white : Color(uiColor: .secondaryLabel))
                        )
                        .background(
                            isActive
                                ? Color.white.opacity(0.25)
                                : (hasUnread ? Color.blue : Color(uiColor: .tertiarySystemFill))
                        )
                        .clipShape(Capsule())
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .fill(isActive ? Color.blue : Color.clear)
        )
    }
}

struct SessionActions: View {
    @EnvironmentObject var sessionStore: SessionStore
    @EnvironmentObject var connectionStore: ConnectionStore
    let session: ChatSession
    let createProject: () -> Void

    private var sortedProjects: [(key: String, value: String)] {
        sessionStore.projects.sorted { $0.value.localizedStandardCompare($1.value) == .orderedAscending }
    }

    var body: some View {
        if connectionStore.canOrganizeChats {
            Button {
                Task { await sessionStore.organize(session.key, pin: !session.pinned) }
            } label: {
                Label(session.pinned ? "Unpin chat" : "Pin chat", systemImage: session.pinned ? "pin.slash" : "pin")
            }
            if connectionStore.canListProjects {
                Menu("Move to project", systemImage: "folder") {
                    if connectionStore.canCreateProject {
                        Button("New project…", action: createProject)
                    }
                    if session.projectId != nil {
                        Button("No project") { Task { await sessionStore.organize(session.key) } }
                    }
                    ForEach(sortedProjects, id: \.key) { id, name in
                        Button(name) {
                            Task { await sessionStore.organize(session.key, project: id) }
                        }.disabled(id == session.projectId)
                    }
                }
            }
        }
        if connectionStore.canDeleteSession {
            Button(role: .destructive) {
                Task { await sessionStore.deleteSession(key: session.key) }
            } label: {
                Label("Delete", systemImage: "trash")
            }
        }
    }
}

#if DEBUG
private struct _PreviewChatSession: Identifiable {
    let id = UUID()
    let title: String
    let preview: String?
    let model: String?
    let updatedAt: Date
    let messageCount: Int
}

extension _PreviewChatSession {
    static let sample = _PreviewChatSession(
        title: "Sample Session",
        preview: "This is a preview of the latest message in the chat session.",
        model: "GPT-4o Mini",
        updatedAt: Date().addingTimeInterval(-3600),
        messageCount: 3
    )
}

#Preview("SessionRow") {
    VStack(spacing: 12) {
        SessionRow(
            session: ChatSession(
                title: _PreviewChatSession.sample.title,
                preview: _PreviewChatSession.sample.preview,
                updatedAt: _PreviewChatSession.sample.updatedAt,
                messageCount: _PreviewChatSession.sample.messageCount,
                model: _PreviewChatSession.sample.model
            ),
            isActive: true
        )
        SessionRow(
            session: ChatSession(
                title: "Another Session With Longer Title That Truncates",
                updatedAt: Date().addingTimeInterval(-86400 * 3),
                model: "Claude 3.5 Sonnet"
            ),
            isActive: false
        )
    }
    .padding()
}
#endif
