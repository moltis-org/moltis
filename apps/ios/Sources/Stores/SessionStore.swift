import Foundation
import os

@MainActor
final class SessionStore: ObservableObject {
    @Published var sessions: [ChatSession] = []
    @Published var isLoading = false

    private weak var connectionStore: ConnectionStore?
    private let logger = Logger(subsystem: "org.moltis.ios", category: "sessions")

    init(connectionStore: ConnectionStore) {
        self.connectionStore = connectionStore
    }

    // MARK: - Load sessions

    func loadSessions() async {
        guard let graphqlClient = connectionStore?.graphqlClient else { return }
        isLoading = true
        defer { isLoading = false }

        do {
            let gqlSessions = try await graphqlClient.fetchSessions()
            // Server returns sessions pre-sorted: main first, then by updated_at DESC.
            sessions = gqlSessions.map { ChatSession.from($0) }
        } catch {
            logger.error("Failed to load sessions: \(error.localizedDescription)")
        }
    }

    // MARK: - Search

    func searchSessions(query: String) async {
        guard let graphqlClient = connectionStore?.graphqlClient else { return }
        guard !query.isEmpty else {
            await loadSessions()
            return
        }

        do {
            let gqlSessions = try await graphqlClient.searchSessions(query: query)
            sessions = gqlSessions.map { ChatSession.from($0) }
        } catch {
            logger.error("Failed to search sessions: \(error.localizedDescription)")
        }
    }

    // MARK: - Create session

    func createSession() async -> String? {
        let key = "session:\(UUID().uuidString.lowercased())"
        logger.info("Prepared new session key: \(key, privacy: .public)")
        return key
    }

    // MARK: - Delete session

    func deleteSession(key: String) async {
        guard let connectionStore, connectionStore.canDeleteSession else { return }
        do {
            let params: [String: AnyCodable] = ["key": AnyCodable(key)]
            _ = try await connectionStore.wsClient.send(method: "sessions.delete", params: params)
            sessions.removeAll { $0.key == key }
        } catch {
            logger.error("Failed to delete session: \(error.localizedDescription)")
        }
    }

    // MARK: - Live preview sync

    func updatePreview(for key: String, preview: String, model: String?) {
        let normalized = preview.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else { return }

        guard let idx = sessions.firstIndex(where: { $0.key == key }) else { return }

        sessions[idx].preview = normalized
        sessions[idx].updatedAt = Date()
        if let model, !model.isEmpty {
            sessions[idx].model = model
        }

        sortSessionsInPlace()
    }

    private func sortSessionsInPlace() {
        let initial = ([ChatSession](), [ChatSession]())
        let (mainSessions, otherSessions) = sessions.reduce(into: initial) { partial, session in
            if session.key == "main" {
                partial.0.append(session)
            } else {
                partial.1.append(session)
            }
        }

        sessions = mainSessions + otherSessions.sorted { $0.updatedAt > $1.updatedAt }
    }
}
