import Foundation
import os

@MainActor
final class SessionStore: ObservableObject {
    @Published var sessions: [ChatSession] = []
    @Published var isLoading = false
    @Published private(set) var projects: [String: String] = [:]
    @Published var organizationError: String?
    private var pendingRefresh: Task<Void, Never>?
    private var query = ""
    private var revision = 0
    private var projectsChanged = false

    private weak var connectionStore: ConnectionStore?
    private let logger = Logger(subsystem: "org.moltis.ios", category: "sessions")

    init(connectionStore: ConnectionStore) {
        self.connectionStore = connectionStore
    }

    func reset() {
        revision += 1
        pendingRefresh?.cancel()
        pendingRefresh = nil
        sessions = []
        projects = [:]
        query = ""
        organizationError = nil
        projectsChanged = false
        isLoading = false
    }

    // MARK: - Load sessions

    func loadSessions() async {
        query = ""
        await refresh(loadProjects: true)
    }

    func searchSessions(query: String) async {
        self.query = query
        await refresh(loadProjects: false)
    }

    /// Queries the gateway for sessions matching `query` without mutating
    /// `sessions` or retaining a search filter on the Home inbox.
    func querySessions(query: String) async -> [ChatSession]? {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let connectionStore, connectionStore.server != nil else { return nil }
        do {
            let client = connectionStore.graphqlClient
            let results = try await trimmed.isEmpty
                ? client.fetchSessions()
                : client.searchSessions(query: trimmed)
            var keys = Set<String>()
            return results
                .filter { keys.insert($0.key).inserted }
                .map(ChatSession.from)
                .sorted { lhs, rhs in
                    if lhs.pinned != rhs.pinned { return lhs.pinned }
                    if (lhs.key == "main") != (rhs.key == "main") { return lhs.key == "main" }
                    return lhs.updatedAt > rhs.updatedAt
                }
        } catch {
            logger.error("Failed to search chats: \(error.localizedDescription)")
            return nil
        }
    }

    func scheduleRefresh(projects: Bool) {
        projectsChanged = projectsChanged || projects
        guard pendingRefresh == nil else { return }
        pendingRefresh = Task {
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled else { return }
            pendingRefresh = nil
            await refresh(loadProjects: projectsChanged)
        }
    }

    private func refresh(loadProjects: Bool) async {
        guard let connectionStore, let server = connectionStore.server?.id else { return }
        revision += 1
        let current = revision
        projectsChanged = projectsChanged || loadProjects
        isLoading = true
        defer { if current == revision { isLoading = false } }
        do {
            let client = connectionStore.graphqlClient
            let results = try await query.isEmpty ? client.fetchSessions() : client.searchSessions(query: query)
            guard current == revision, server == connectionStore.server?.id else { return }
            var keys = Set<String>()
            sessions = results.filter { keys.insert($0.key).inserted }.map(ChatSession.from)
            sortSessionsInPlace()
            guard projectsChanged else { return }
            guard connectionStore.canListProjects else {
                projects = [:]
                return
            }
            let response = try await connectionStore.wsClient.send(method: "projects.list")
            guard current == revision, server == connectionStore.server?.id else { return }
            projectsChanged = false
            let rows = response.payload?.value as? [[String: Any]] ?? []
            var labels: [String: String] = [:]
            for row in rows {
                if let id = row["id"] as? String { labels[id] = row["label"] as? String }
            }
            projects = labels
        } catch {
            logger.error("Failed to load chats: \(error.localizedDescription)")
        }
    }

    func organize(_ key: String, pin: Bool? = nil, project: String? = nil, newProject: String? = nil) async {
        let isKnownSession = sessions.contains(where: { $0.key == key })
            || connectionStore?.chatStore.currentSessionKey == key
        guard let connectionStore, connectionStore.canOrganizeChats,
              let server = connectionStore.server?.id, isKnownSession else { return }
        do {
            var params = ["key": AnyCodable(key)]
            if let name = newProject {
                let response = try await connectionStore.wsClient.send(
                    method: "projects.upsert", params: ["label": AnyCodable(name)]
                )
                guard server == connectionStore.server?.id else { return }
                guard response.ok == true, let row = response.payload?.value as? [String: Any],
                      let id = row["id"] as? String else {
                    organizationError = response.error?.message ?? "Could not create project."
                    return
                }
                params["projectId"] = AnyCodable(id)
            } else if let pin {
                params["pinned"] = AnyCodable(pin)
            } else {
                params["projectId"] = AnyCodable(project ?? "")
            }
            let response = try await connectionStore.wsClient.send(method: "sessions.organize", params: params)
            guard server == connectionStore.server?.id else { return }
            guard response.ok == true else {
                organizationError = response.error?.message ?? "Could not update chat."
                return
            }
            await refresh(loadProjects: newProject != nil)
        } catch {
            if server == connectionStore.server?.id { organizationError = error.localizedDescription }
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
        sessions.sort {
            if $0.pinned != $1.pinned { return $0.pinned }
            if ($0.key == "main") != ($1.key == "main") { return $0.key == "main" }
            return $0.updatedAt > $1.updatedAt
        }
    }
}
