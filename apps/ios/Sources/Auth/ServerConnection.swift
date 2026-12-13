import Foundation

struct ServerConnection: Identifiable, Codable, Equatable {
    var id: UUID
    var name: String
    var url: URL
    var emoji: String?
    var keychainKey: String

    init(id: UUID = UUID(), name: String, url: URL, emoji: String? = nil) {
        self.id = id
        self.name = name
        self.url = url
        self.emoji = emoji
        self.keychainKey = "apikey-\(id.uuidString)"
    }

    var isRelay: Bool { keychainKey == RelayPair.key(id) }
    var hasCredential: Bool { isRelay ? RelayPair.load(id: id) != nil : apiKey != nil }

    var apiKey: String? {
        if isRelay {
            guard url.scheme == "http", url.host == "127.0.0.1", url.port != nil else { return nil }
            return RelayPair.load(id: id)?.bearer
        }
        return KeychainHelper.loadString(key: keychainKey)
    }

    @discardableResult
    func saveApiKey(_ key: String) -> Bool {
        !isRelay && KeychainHelper.save(key: keychainKey, string: key)
    }

    func deleteApiKey() {
        KeychainHelper.delete(key: keychainKey)
    }

    /// Normalize a URL by stripping trailing slashes.
    static func normalizedURL(_ url: URL) -> URL {
        var urlString = url.absoluteString
        while urlString.hasSuffix("/") {
            urlString.removeLast()
        }
        return URL(string: urlString) ?? url
    }

    /// Base URL with trailing slash stripped.
    var baseURL: URL {
        Self.normalizedURL(url)
    }

    /// WebSocket URL for the chat endpoint.
    var wsURL: URL {
        var components = URLComponents(url: baseURL, resolvingAgainstBaseURL: false)
        components?.scheme = baseURL.scheme == "https" ? "wss" : "ws"
        components?.path += "/ws/chat"
        return components?.url ?? baseURL
    }

    /// GraphQL HTTP endpoint.
    var graphqlURL: URL {
        baseURL.appendingPathComponent("graphql")
    }

    var displayEmoji: String {
        let trimmed = emoji?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let trimmed, !trimmed.isEmpty {
            return trimmed
        }
        return "\u{1F916}"
    }
}
