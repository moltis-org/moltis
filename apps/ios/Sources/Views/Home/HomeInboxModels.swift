import Foundation

// MARK: - Home inbox models & pure sorting/filtering logic

enum HomeSessionSort: String, CaseIterable, Identifiable {
    case priority
    case recent
    case name

    static let storageKey = "moltisHomeSessionSort"

    var id: String { rawValue }

    var title: String {
        switch self {
        case .priority: "Priority"
        case .recent: "Recent"
        case .name: "Name"
        }
    }

    var symbol: String {
        switch self {
        case .priority: "sparkles"
        case .recent: "clock"
        case .name: "textformat.abc"
        }
    }
}

struct HomePendingOTPSender: Identifiable, Equatable {
    let id: String
    let channel: String
    let senderName: String
    let code: String
    let requestedAt: Date
}

struct HomeRecapBrief: Equatable {
    let title: String
    let summary: String
    let sessionKey: String?
    let updatedAt: Date
}

struct HomeInboxFilter: Equatable {
    var sort: HomeSessionSort = .priority
    var unreadOnly = false
    var projectId: String?

    func status(
        for session: ChatSession,
        activeStreamingKey: String?,
        pendingApprovalKeys: Set<String>
    ) -> MoltisSessionStatus {
        if pendingApprovalKeys.contains(session.key) {
            return .blocked
        }
        if activeStreamingKey == session.key {
            return .working
        }
        if session.unreadCount > 0 {
            return .done
        }
        return .idle
    }

    func priorityRank(
        for session: ChatSession,
        activeStreamingKey: String?,
        pendingApprovalKeys: Set<String>
    ) -> Int {
        if pendingApprovalKeys.contains(session.key) { return 0 }
        if activeStreamingKey == session.key { return 1 }
        if session.pinned { return 2 }
        if session.unreadCount > 0 { return 3 }
        if session.key == "main" { return 4 }
        return 5
    }

    func apply(
        to sessions: [ChatSession],
        activeStreamingKey: String?,
        pendingApprovalKeys: Set<String>
    ) -> [ChatSession] {
        let filtered = sessions.filter { session in
            guard !session.archived else { return false }
            if let projectId, session.projectId != projectId {
                return false
            }
            if unreadOnly {
                return pendingApprovalKeys.contains(session.key)
                    || activeStreamingKey == session.key
                    || session.unreadCount > 0
            }
            return true
        }

        return filtered.sorted { lhs, rhs in
            compare(lhs, rhs, activeStreamingKey: activeStreamingKey, pendingApprovalKeys: pendingApprovalKeys)
        }
    }

    private func compare(
        _ lhs: ChatSession,
        _ rhs: ChatSession,
        activeStreamingKey: String?,
        pendingApprovalKeys: Set<String>
    ) -> Bool {
        switch sort {
        case .priority:
            let lhsRank = priorityRank(
                for: lhs,
                activeStreamingKey: activeStreamingKey,
                pendingApprovalKeys: pendingApprovalKeys
            )
            let rhsRank = priorityRank(
                for: rhs,
                activeStreamingKey: activeStreamingKey,
                pendingApprovalKeys: pendingApprovalKeys
            )
            if lhsRank != rhsRank { return lhsRank < rhsRank }
            return lhs.updatedAt > rhs.updatedAt
        case .recent:
            if lhs.pinned != rhs.pinned { return lhs.pinned }
            return lhs.updatedAt > rhs.updatedAt
        case .name:
            if lhs.pinned != rhs.pinned { return lhs.pinned }
            let comparison = lhs.title.localizedStandardCompare(rhs.title)
            if comparison != .orderedSame { return comparison == .orderedAscending }
            return lhs.updatedAt > rhs.updatedAt
        }
    }

    static func deriveRecapBrief(
        from sessions: [ChatSession],
        now: Date = Date(),
        windowSeconds: TimeInterval = 12 * 3600
    ) -> HomeRecapBrief? {
        let cutoff = now.addingTimeInterval(-windowSeconds)
        let recent = sessions
            .filter { !$0.archived && $0.updatedAt >= cutoff }
            .sorted { $0.updatedAt > $1.updatedAt }

        if let cronSession = recent.first(where: {
            $0.key.hasPrefix("cron:") || $0.title.localizedCaseInsensitiveContains("brief")
        }) {
            let summary = cronSession.preview?.trimmingCharacters(in: .whitespacesAndNewlines)
            return HomeRecapBrief(
                title: "Morning Brief",
                summary: (summary?.isEmpty == false ? summary : nil)
                    ?? "Recent routine activity is ready to review.",
                sessionKey: cronSession.key,
                updatedAt: cronSession.updatedAt
            )
        }

        let unreadRecent = recent.filter { $0.unreadCount > 0 }
        guard unreadRecent.count >= 2 else { return nil }
        return HomeRecapBrief(
            title: "Catch-Up Recap",
            summary: "\(unreadRecent.count) conversations have new replies while you were away.",
            sessionKey: unreadRecent.first?.key,
            updatedAt: unreadRecent.first?.updatedAt ?? now
        )
    }
}
