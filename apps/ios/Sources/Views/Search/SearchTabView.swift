import SwiftUI

// MARK: - Search models & matching

struct SearchableSpace: Identifiable, Equatable {
    let id: String
    let name: String
    let sessionCount: Int
}

struct SearchableRoutine: Identifiable, Equatable {
    let id: String
    let name: String
    let subtitle: String
    let symbol: String
}

struct RemoteSearchResult: Equatable {
    let query: String
    let sessions: [ChatSession]
}

enum UnifiedSearchMatcher {
    static func resolveSessions(
        local: [ChatSession],
        remote: RemoteSearchResult?,
        query: String
    ) -> [ChatSession] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if !needle.isEmpty, let remote, remote.query == needle {
            return remote.sessions.filter { !$0.archived }
        }
        return filterSessions(local, query: needle)
    }

    static func filterSessions(_ sessions: [ChatSession], query: String) -> [ChatSession] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !needle.isEmpty else { return sessions.filter { !$0.archived } }
        return sessions.filter { session in
            guard !session.archived else { return false }
            if session.title.localizedCaseInsensitiveContains(needle) { return true }
            if let preview = session.preview, preview.localizedCaseInsensitiveContains(needle) {
                return true
            }
            if let model = session.model, model.localizedCaseInsensitiveContains(needle) {
                return true
            }
            return session.key.localizedCaseInsensitiveContains(needle)
        }
    }

    static func filterSpaces(_ spaces: [SearchableSpace], query: String) -> [SearchableSpace] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !needle.isEmpty else { return spaces }
        return spaces.filter { $0.name.localizedCaseInsensitiveContains(needle) }
    }

    static func filterRoutines(_ routines: [SearchableRoutine], query: String) -> [SearchableRoutine] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !needle.isEmpty else { return routines }
        return routines.filter { routine in
            routine.name.localizedCaseInsensitiveContains(needle)
                || routine.subtitle.localizedCaseInsensitiveContains(needle)
        }
    }
}

// MARK: - Unified search tab

struct SearchTabView: View {
    @EnvironmentObject var sessionStore: SessionStore
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var appLockManager: AppLockManager

    @Binding var query: String
    var embeddedSearchField = false
    var routines: [SearchableRoutine] = []
    var onSelectSession: (ChatSession) -> Void
    var onSelectSpace: (String) -> Void
    var onSelectRoutine: (SearchableRoutine) -> Void

    @State private var debounceTask: Task<Void, Never>?
    @State private var remoteResult: RemoteSearchResult?
    @State private var isSearching = false

    private var trimmedQuery: String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var allSpaces: [SearchableSpace] {
        sessionStore.projects
            .map { key, name in
                let count = sessionStore.sessions.filter { !$0.archived && $0.projectId == key }.count
                return SearchableSpace(id: key, name: name, sessionCount: count)
            }
            .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    private var matchingSessions: [ChatSession] {
        UnifiedSearchMatcher.resolveSessions(
            local: sessionStore.sessions,
            remote: remoteResult,
            query: trimmedQuery
        )
    }

    private var matchingSpaces: [SearchableSpace] {
        UnifiedSearchMatcher.filterSpaces(allSpaces, query: trimmedQuery)
    }

    private var matchingRoutines: [SearchableRoutine] {
        UnifiedSearchMatcher.filterRoutines(routines, query: trimmedQuery)
    }

    private var hasAnyResults: Bool {
        !matchingSessions.isEmpty || !matchingSpaces.isEmpty || !matchingRoutines.isEmpty
    }

    var body: some View {
        listContent
            .navigationTitle("Search")
            .navigationBarTitleDisplayMode(.large)
            .onAppear {
                resumeServerSearchIfNeeded()
            }
            .onChange(of: query) { _, updated in
                scheduleServerSearch(for: updated)
            }
            .onChange(of: connectionStore.state.isConnected) { _, isConnected in
                if isConnected {
                    resumeServerSearchIfNeeded()
                }
            }
            .onDisappear {
                debounceTask?.cancel()
                debounceTask = nil
                isSearching = false
            }
    }

    @ViewBuilder
    private var listContent: some View {
        let baseList = List {
            if !matchingSessions.isEmpty {
                Section(trimmedQuery.isEmpty ? "Recent Conversations" : "Conversations") {
                    ForEach(trimmedQuery.isEmpty ? Array(matchingSessions.prefix(8)) : matchingSessions) { session in
                        Button {
                            onSelectSession(session)
                        } label: {
                            HStack(spacing: MoltisTokens.Space.lg) {
                                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                                    Text(appLockManager.displayText(session.title))
                                        .font(.body.weight(session.unreadCount > 0 ? .semibold : .regular))
                                        .foregroundStyle(.primary)
                                        .lineLimit(1)
                                    if let preview = session.preview, !preview.isEmpty {
                                        Text(appLockManager.displayText(
                                            preview,
                                            placeholder: "Message preview hidden"
                                        ))
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                    }
                                }
                                Spacer(minLength: MoltisTokens.Space.md)
                                if let projectId = session.projectId,
                                   let projectName = sessionStore.projects[projectId] {
                                    StatusPill(
                                        text: projectName,
                                        color: MoltisTokens.spaceTint(for: projectName)
                                    )
                                }
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            if !matchingSpaces.isEmpty {
                Section("Spaces") {
                    ForEach(matchingSpaces) { space in
                        Button {
                            onSelectSpace(space.id)
                        } label: {
                            HStack(spacing: MoltisTokens.Space.lg) {
                                GlyphTile(
                                    symbol: "folder.fill",
                                    color: MoltisTokens.spaceTint(for: space.name),
                                    side: MoltisTokens.Size.settingsTile
                                )
                                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                                    Text(space.name)
                                        .font(.body)
                                        .foregroundStyle(.primary)
                                    Text("\(space.sessionCount) chats")
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                                Spacer()
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }

            if !matchingRoutines.isEmpty {
                Section("Routines & Skills") {
                    ForEach(matchingRoutines) { routine in
                        Button {
                            onSelectRoutine(routine)
                        } label: {
                            HStack(spacing: MoltisTokens.Space.lg) {
                                SettingsIcon(symbol: routine.symbol, color: MoltisTokens.Brand.accent)
                                VStack(alignment: .leading, spacing: MoltisTokens.Space.xxs) {
                                    Text(routine.name)
                                        .font(.body)
                                        .foregroundStyle(.primary)
                                    if !routine.subtitle.isEmpty {
                                        Text(routine.subtitle)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                    }
                                }
                                Spacer()
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .overlay {
            if !trimmedQuery.isEmpty && !hasAnyResults && !isSearching && !sessionStore.isLoading {
                EmptyStateView(
                    symbol: "magnifyingglass",
                    title: "No Matches",
                    message: "No conversations, spaces, or routines match \"\(trimmedQuery)\".",
                    primary: MoltisSurfaceAction(label: "Clear Search") { query = "" }
                )
            }
        }

        if embeddedSearchField {
            baseList.searchable(text: $query, prompt: "Chats, spaces, routines")
        } else {
            baseList
        }
    }

    private func resumeServerSearchIfNeeded() {
        let cleaned = trimmedQuery
        guard !cleaned.isEmpty, remoteResult?.query != cleaned else { return }
        scheduleServerSearch(for: cleaned)
    }

    private func scheduleServerSearch(for rawQuery: String) {
        debounceTask?.cancel()
        debounceTask = nil
        let cleaned = rawQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if remoteResult?.query != cleaned {
            remoteResult = nil
        }
        guard !cleaned.isEmpty else {
            isSearching = false
            return
        }
        if remoteResult?.query == cleaned {
            isSearching = false
            return
        }
        guard connectionStore.state.isConnected else {
            isSearching = false
            return
        }
        isSearching = true
        debounceTask = Task {
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }
            let results = await sessionStore.querySessions(query: cleaned)
            guard !Task.isCancelled, trimmedQuery == cleaned else { return }
            if let results {
                remoteResult = RemoteSearchResult(query: cleaned, sessions: results)
            }
            isSearching = false
        }
    }
}
