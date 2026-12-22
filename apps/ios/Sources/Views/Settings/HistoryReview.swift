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

    struct Report: Decodable {
        let imported: Int
        let skipped: Int
        let failed: Int
        let memories: Int
        let memoryErrors: Int
        var changed: Int?
        var limited: Bool?
        var suggestions: [MemoryProposal]?

        var summary: String {
            var parts = ["\(imported) imported"]
            if skipped > 0 { parts.append("\(skipped) skipped") }
            if failed > 0 { parts.append("\(failed) failed") }
            if let changed, changed > 0 { parts.append("\(changed) changed or missing") }
            if memories > 0 { parts.append(memories == 1 ? "1 note" : "\(memories) notes") }
            if memoryErrors > 0 { parts.append(memoryErrors == 1 ? "1 note error" : "\(memoryErrors) note errors") }
            return parts.joined(separator: " · ")
        }
    }

    var scope = Scope.all
    var suggest = false
    var chats: [Chat] = []
    var picked = Set<String>()
    var next: String?
    var unavailable = 0
    var ideas: [MemoryProposal] = []

    enum MemoryFilter: Hashable {
        case all
        case selected
        case category(String)

        var title: String {
            switch self {
            case .all: "All"
            case .selected: "Selected"
            case .category(let name): name
            }
        }
    }

    var filter = MemoryFilter.all {
        didSet { page = 0 }
    }
    private(set) var page = 0
    private let pageSize = 5

    var filters: [MemoryFilter] {
        [.all, .selected] + Set(ideas.map(\.category)).sorted().map(MemoryFilter.category)
    }

    func matching(_ filter: MemoryFilter) -> [MemoryProposal] {
        switch filter {
        case .all: ideas
        case .selected: ideas.filter(\.approved)
        case .category(let name): ideas.filter { $0.category == name }
        }
    }

    var pageCount: Int {
        max(1, (matching(filter).count + pageSize - 1) / pageSize)
    }

    var visibleIDs: Set<String> {
        Set(matching(filter).dropFirst(page * pageSize).prefix(pageSize).map(\.id))
    }

    var pageSelected: Bool {
        let visible = visibleIDs
        return !visible.isEmpty && ideas.allSatisfy { !visible.contains($0.id) || $0.approved }
    }

    mutating func movePage(_ delta: Int) {
        page = max(0, min(page + delta, pageCount - 1))
    }

    mutating func toggleApproval(ids: Set<String>) {
        // Snapshot the page before clearing it in the Selected filter.
        let select = ideas.contains { ids.contains($0.id) && !$0.approved }
        for index in ideas.indices where ids.contains(ideas[index].id) {
            ideas[index].approved = select
        }
        movePage(0)
    }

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
