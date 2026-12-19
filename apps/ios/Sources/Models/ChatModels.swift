import Foundation

// MARK: - Message role

enum ChatMessageRole: String, Codable {
    case user
    case assistant
    case system
    case error

    var title: String {
        switch self {
        case .user: return "You"
        case .assistant: return "Assistant"
        case .system: return "System"
        case .error: return "Error"
        }
    }
}

// MARK: - Chat message

struct ChatMessage: Identifiable, Equatable {
    let id: UUID
    var runID: String?
    var role: ChatMessageRole
    var text: String
    var attachments: [String] = []
    let createdAt: Date
    var isStreaming: Bool
    var provider: String?
    var model: String?
    var inputTokens: Int?
    var outputTokens: Int?
    var durationMs: Int?
    var toolCalls: [ToolCallInfo] = []
    var thinkingText: String?

    init?(history dict: [String: Any]) {
        guard let roleStr = dict["role"] as? String,
              let role = ChatMessageRole(rawValue: roleStr) else { return nil }
        let blocks = dict["content"] as? [[String: Any]]
        let parts = blocks?.compactMap { $0["text"] as? String }
        guard let text = dict["content"] as? String ?? parts?.joined(separator: "\n") else { return nil }
        self.init(
            runID: dict["run_id"] as? String,
            role: role,
            text: text,
            provider: dict["provider"] as? String,
            model: dict["model"] as? String,
            inputTokens: dict["inputTokens"] as? Int,
            outputTokens: dict["outputTokens"] as? Int,
            durationMs: dict["durationMs"] as? Int,
            thinkingText: dict["thinking"] as? String ?? dict["thinkingText"] as? String
        )
        let documents = dict["documents"] as? [[String: Any]] ?? []
        attachments = documents.compactMap { $0["display_name"] as? String }
        for block in blocks ?? [] where block["type"] as? String == "image_url" {
            attachments.append("Image")
        }
    }

    init(
        id: UUID = UUID(),
        runID: String? = nil,
        role: ChatMessageRole,
        text: String,
        createdAt: Date = Date(),
        isStreaming: Bool = false,
        provider: String? = nil,
        model: String? = nil,
        inputTokens: Int? = nil,
        outputTokens: Int? = nil,
        durationMs: Int? = nil,
        toolCalls: [ToolCallInfo] = [],
        thinkingText: String? = nil
    ) {
        self.id = id
        self.runID = runID
        self.role = role
        self.text = text
        self.createdAt = createdAt
        self.isStreaming = isStreaming
        self.provider = provider
        self.model = model
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.durationMs = durationMs
        self.toolCalls = toolCalls
        self.thinkingText = thinkingText
    }
}

// MARK: - Chat session

struct ChatSession: Identifiable, Equatable {
    var id: String { key }
    let key: String
    var title: String
    var preview: String?
    var updatedAt: Date
    var messageCount: Int
    var unreadCount: Int
    var model: String?
    var archived: Bool
    var pinned = false
    var projectId: String?

    init(
        key: String = "main",
        title: String,
        preview: String? = nil,
        updatedAt: Date = Date(),
        messageCount: Int = 0,
        unreadCount: Int = 0,
        model: String? = nil,
        archived: Bool = false,
        pinned: Bool = false,
        projectId: String? = nil
    ) {
        self.key = key
        self.title = title
        self.preview = preview
        self.updatedAt = updatedAt
        self.messageCount = messageCount
        self.unreadCount = unreadCount
        self.model = model
        self.archived = archived
        self.pinned = pinned
        self.projectId = projectId
    }

    /// Convert epoch-millisecond timestamp to Date.
    private static func parseDate(_ epochMs: Int?) -> Date? {
        guard let epochMs else { return nil }
        return Date(timeIntervalSince1970: Double(epochMs) / 1000.0)
    }

    /// Create from a GraphQL session response.
    static func from(_ gql: GQLSession) -> ChatSession {
        let total = gql.messageCount ?? 0
        let seen = gql.lastSeenMessageCount ?? 0
        return ChatSession(
            key: gql.key,
            title: gql.label ?? gql.key,
            preview: gql.preview,
            updatedAt: parseDate(gql.updatedAt) ?? Date(),
            messageCount: total,
            unreadCount: max(0, total - seen),
            model: gql.model,
            archived: gql.archived ?? false,
            pinned: gql.pinned ?? false,
            projectId: gql.projectId
        )
    }
}

// MARK: - Model info

struct ModelInfo: Identifiable, Equatable {
    let id: String
    let name: String
    let provider: String
    let tier: String?

    static func from(_ gql: GQLModel) -> ModelInfo? {
        guard let id = gql.id, !id.isEmpty,
              let name = gql.name, !name.isEmpty else {
            return nil
        }
        return ModelInfo(
            id: id,
            name: name,
            provider: gql.provider ?? "unknown",
            tier: gql.tier
        )
    }
}

struct PeekResult {
    let active: Bool
    let thinkingText: String?
    let toolCallNames: [String]

    init(_ payload: [String: Any]) {
        active = payload["active"] as? Bool ?? false
        thinkingText = active ? payload["thinkingText"] as? String : nil
        let tools = payload["toolCalls"] as? [[String: Any]] ?? []
        toolCallNames = active ? tools.compactMap { $0["name"] as? String } : []
    }
}
