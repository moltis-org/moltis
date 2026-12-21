import Foundation

// MARK: - Assistant overview models

struct AgentIdentitySummary: Codable, Equatable {
    var name: String
    var emoji: String
    var theme: String?

    static let defaultIdentity = AgentIdentitySummary(
        name: "Moltis",
        emoji: "🤖",
        theme: nil
    )
}

struct UsageSummary: Codable, Equatable {
    var totalInputTokens: Int
    var totalOutputTokens: Int
    var sessionCount: Int
    var costUsd: Double?

    var totalTokens: Int {
        totalInputTokens + totalOutputTokens
    }

    var formattedTotalTokens: String {
        if totalTokens >= 1_000_000 {
            return String(format: "%.1fM", Double(totalTokens) / 1_000_000.0)
        }
        if totalTokens >= 1_000 {
            return String(format: "%.1fK", Double(totalTokens) / 1_000.0)
        }
        return "\(totalTokens)"
    }

    var formattedCost: String? {
        guard let costUsd else { return nil }
        return String(format: "$%.2f", costUsd)
    }
}

struct MemorySummary: Codable, Equatable {
    var enabled: Bool
    var fileCount: Int
    var chunkCount: Int
    var backend: String?
}

struct HeartbeatSummary: Codable, Equatable {
    var enabled: Bool
    var every: String?
    var model: String?
    var prompt: String?
    var deliver: Bool
    var channel: String?
    var promptSource: String?
    var hasPrompt: Bool

    var scheduleSummary: String {
        guard let every, !every.isEmpty else {
            return enabled ? "Active" : "Paused"
        }
        return "Every \(every)"
    }
}

// MARK: - Routines, channels, MCP, skills & voice models

struct CronStatusSummary: Codable, Equatable {
    var running: Bool
    var jobCount: Int
    var enabledCount: Int
    var nextRunAt: Date?
}

struct CronJobItem: Identifiable, Codable, Equatable {
    let id: String
    var name: String
    var enabled: Bool
    var deleteAfterRun: Bool
    var sessionTarget: String?
    var createdAt: Date?
    var updatedAt: Date?

    var scheduleBadge: String {
        if deleteAfterRun {
            return "One-shot"
        }
        if let sessionTarget, !sessionTarget.isEmpty {
            return sessionTarget
        }
        return "Scheduled"
    }
}

struct ChannelSummary: Identifiable, Codable, Equatable {
    let id: String
    var name: String
    var type: String
    var status: String
    var accountId: String?

    var isOnline: Bool {
        let lower = status.lowercased()
        return lower == "connected" || lower == "online" || lower == "running" || lower == "ok"
    }

    var systemImage: String {
        switch type.lowercased() {
        case "telegram":
            return "paperplane.fill"
        case "whatsapp":
            return "message.fill"
        case "discord":
            return "headphones"
        case "slack":
            return "number"
        case "email":
            return "envelope.fill"
        default:
            return "bubble.left.and.bubble.right.fill"
        }
    }
}

struct PendingChannelSender: Identifiable, Codable, Equatable {
    let id: String
    var peerId: String
    var senderName: String?
    var username: String?
    var messageCount: Int
    var lastSeen: Date?
    var allowed: Bool
    var otpCode: String?
    var otpExpiresAt: Date?
    var accountId: String?
    var channelType: String?

    var displayName: String {
        if let senderName, !senderName.isEmpty {
            return senderName
        }
        if let username, !username.isEmpty {
            return "@\(username)"
        }
        return peerId
    }

    var identifierForApproval: String {
        if let username, !username.isEmpty {
            return username
        }
        return peerId
    }

    var hasPendingOtp: Bool {
        guard let otpCode, !otpCode.isEmpty else { return false }
        return !allowed
    }
}

struct McpServerSummary: Identifiable, Codable, Equatable {
    let id: String
    var name: String
    var displayName: String
    var enabled: Bool
    var status: String
    var transport: String?
    var toolCount: Int

    var isRunning: Bool {
        let lower = status.lowercased()
        return enabled && (lower == "running" || lower == "connected" || lower == "ready" || lower == "ok")
    }
}

struct SkillSummary: Identifiable, Codable, Equatable {
    let id: String
    var name: String
    var description: String
    var eligible: Bool
    var isProtected: Bool
}

struct VoiceSummary: Codable, Equatable {
    var ttsEnabled: Bool
    var ttsProvider: String?
    var sttEnabled: Bool
    var sttProvider: String?
    var voicewakeEnabled: Bool

    static let empty = VoiceSummary(
        ttsEnabled: false,
        ttsProvider: nil,
        sttEnabled: false,
        sttProvider: nil,
        voicewakeEnabled: false
    )
}

struct ProjectSummary: Identifiable, Codable, Equatable {
    let id: String
    var label: String
    var directory: String?
    var systemPrompt: String?
    var autoWorktree: Bool
    var detected: Bool
}

// MARK: - Living Spaces models

enum SpaceRoutineContext: String, CaseIterable, Identifiable, Codable, Hashable {
    case all
    case morning
    case work
    case weekend
    case travel

    var id: String { rawValue }

    var title: String {
        switch self {
        case .all:
            return "All"
        case .morning:
            return "Morning"
        case .work:
            return "Work"
        case .weekend:
            return "Weekend"
        case .travel:
            return "Travel"
        }
    }

    var systemImage: String {
        switch self {
        case .all:
            return "square.grid.2x2"
        case .morning:
            return "sunrise.fill"
        case .work:
            return "briefcase.fill"
        case .weekend:
            return "leaf.fill"
        case .travel:
            return "airplane"
        }
    }

    static var assignableCases: [SpaceRoutineContext] {
        [.morning, .work, .weekend, .travel]
    }
}

struct SpaceChecklistItem: Identifiable, Codable, Equatable, Hashable {
    let id: UUID
    var title: String
    var isCompleted: Bool

    init(id: UUID = UUID(), title: String, isCompleted: Bool = false) {
        self.id = id
        self.title = title
        self.isCompleted = isCompleted
    }
}

struct SpaceMetric: Identifiable, Codable, Equatable, Hashable {
    let id: UUID
    var label: String
    var value: String
    var symbol: String?

    init(id: UUID = UUID(), label: String, value: String, symbol: String? = nil) {
        self.id = id
        self.label = label
        self.value = value
        self.symbol = symbol
    }
}

struct SpaceCustomization: Codable, Equatable {
    var projectId: String
    var emoji: String
    var subtitle: String?
    var routineContexts: [SpaceRoutineContext]
    var metrics: [SpaceMetric]
    var checklist: [SpaceChecklistItem]
    var boundCronId: String?
    var linkedSessionKeys: [String]
}

struct SpaceItem: Identifiable, Equatable {
    let id: String
    var title: String
    var emoji: String
    var subtitle: String?
    var directory: String?
    var systemPrompt: String?
    var autoWorktree: Bool
    var detected: Bool
    var routineContexts: [SpaceRoutineContext]
    var metrics: [SpaceMetric]
    var checklist: [SpaceChecklistItem]
    var boundCronId: String?
    var linkedSessionKeys: [String]
    var isLocalOnly: Bool

    var completedChecklistCount: Int {
        checklist.filter(\.isCompleted).count
    }

    func matches(context: SpaceRoutineContext) -> Bool {
        if context == .all {
            return true
        }
        return routineContexts.contains(context)
    }

    static func defaultEmoji(for title: String) -> String {
        let lower = title.lowercased()
        if lower.contains("morning") || lower.contains("brief") { return "☀️" }
        if lower.contains("travel") || lower.contains("trip") { return "✈️" }
        if lower.contains("health") || lower.contains("fit") { return "🏃" }
        if lower.contains("home") || lower.contains("weekend") { return "🏡" }
        if lower.contains("finance") || lower.contains("budget") { return "📊" }
        if lower.contains("code") || lower.contains("app") || lower.contains("moltis") { return "⚡️" }
        return "✨"
    }

    static func defaultContexts(for title: String) -> [SpaceRoutineContext] {
        let lower = title.lowercased()
        var tags: [SpaceRoutineContext] = []
        if lower.contains("morning") || lower.contains("daily") { tags.append(.morning) }
        if lower.contains("travel") || lower.contains("trip") { tags.append(.travel) }
        if lower.contains("weekend") || lower.contains("home") { tags.append(.weekend) }
        if tags.isEmpty { tags.append(.work) }
        return tags
    }
}
