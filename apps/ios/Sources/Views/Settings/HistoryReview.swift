import Foundation

struct MemoryProposal: Identifiable, Decodable {
    let id: String
    let key: String
    let category: String
    let title: String
    let mentions: Int
    var text: String
    var approved = false

    private enum CodingKeys: String, CodingKey {
        case id, key, category, title, mentions, text
    }
}

struct HistoryReview {
    enum Scope: String, CaseIterable {
        case all = "All chats"
        case recent = "Last 30 days"
        case chosen = "Choose chats"
    }

    struct Chat: Decodable, Identifiable {
        let key: String
        let revision: String
        let title: String
        let messages: Int
        let updated: Double?
        let existing: Bool
        var id: String { key }

        var detail: String {
            var fields = [messages == 1 ? "1 message" : "\(messages) messages"]
            if let updated {
                fields.append(Date(timeIntervalSince1970: updated / 1000).formatted(date: .abbreviated, time: .omitted))
            }
            if existing { fields.append("Already imported") }
            return fields.joined(separator: " · ")
        }
    }

    struct Page: Decodable {
        let chats: [Chat]
        let skipped: Int
        let failed: Int
        let next: String?
    }

    var scope = Scope.all
    var suggest = false
    var chats: [Chat] = []
    var picked = Set<String>()
    var next: String?
    var unavailable = 0
    var ideas: [MemoryProposal] = []

    var options: [String: Any] {
        var values: [String: Any] = ["recent": scope == .recent, "suggest": suggest]
        if scope == .chosen {
            values["selection"] = chats.reduce(into: [String: String]()) { result, chat in
                if picked.contains(chat.key) { result[chat.key] = chat.revision }
            }
        }
        return values
    }

    var approvals: [[String: String]] {
        ideas.filter(\.approved).map { ["id": $0.id, "key": $0.key, "text": $0.text] }
    }
}
