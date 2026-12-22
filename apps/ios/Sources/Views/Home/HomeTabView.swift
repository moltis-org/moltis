import SwiftUI

struct HomeTabView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var sessionStore: SessionStore
    @EnvironmentObject var chatStore: ChatStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject var appLockManager: AppLockManager

    var showsAccountButton = true
    var externalRecap: HomeRecapBrief?
    var pendingOTPSenders: [HomePendingOTPSender] = []
    var onOpenSession: (ChatSession) -> Void
    var onNewChat: () -> Void
    var onOpenVoiceTalk: () -> Void
    var onOpenAccount: () -> Void
    var onResolveOTP: ((HomePendingOTPSender, Bool) -> Void)?

    @AppStorage(HomeSessionSort.storageKey) private var sortRaw = HomeSessionSort.priority.rawValue
    @AppStorage("moltisHomeUnreadOnly") private var unreadOnly = false
    @State private var selectedProjectId: String?
    @State private var briefDismissed = false
    @State private var projectTarget: String?
    @State private var importingHistory = false
    @State private var projectName = ""

    private var sort: HomeSessionSort {
        HomeSessionSort(rawValue: sortRaw) ?? .priority
    }

    private var filter: HomeInboxFilter {
        HomeInboxFilter(sort: sort, unreadOnly: unreadOnly, projectId: selectedProjectId)
    }

    private var activeStreamingKey: String? {
        chatStore.isStreaming ? chatStore.currentSessionKey : nil
    }

    private var pendingApprovalKeys: Set<String> {
        Set(connectionStore.approvals.requests.map(\.sessionKey))
    }

    private var visibleSessions: [ChatSession] {
        filter.apply(
            to: sessionStore.sessions,
            activeStreamingKey: activeStreamingKey,
            pendingApprovalKeys: pendingApprovalKeys
        )
    }

    private var pinnedSessions: [ChatSession] { visibleSessions.filter(\.pinned) }
    private var activeSessions: [ChatSession] { visibleSessions.filter { !$0.pinned } }

    private var unreadSessionCount: Int {
        sessionStore.sessions.filter { !$0.archived && $0.unreadCount > 0 }.count
    }

    private var activeBrief: HomeRecapBrief? {
        guard !briefDismissed else { return nil }
        return externalRecap ?? HomeInboxFilter.deriveRecapBrief(from: sessionStore.sessions)
    }

    private var hasNeedsYou: Bool {
        !connectionStore.approvals.requests.isEmpty || !pendingOTPSenders.isEmpty
    }

    private var assistantEmoji: String {
        connectionStore.agentEmoji ?? authManager.activeServer?.displayEmoji ?? "\u{1F916}"
    }

    private var filterBadgeActive: Bool {
        unreadOnly || selectedProjectId != nil || sort != .priority
    }

    var body: some View {
        List {
            if connectionStore.canImportHistory, !unreadOnly, selectedProjectId == nil,
               !sessionStore.isLoading, visibleSessions.count == 1,
               visibleSessions.first?.key == "main", visibleSessions.first?.messageCount == 0 {
                Button("Import conversations", systemImage: "square.and.arrow.down") { importingHistory = true }
            }
            if let brief = activeBrief {
                briefBannerSection(brief)
            }
            if hasNeedsYou {
                needsYouSection
            }
            if !pinnedSessions.isEmpty {
                Section {
                    ForEach(pinnedSessions) { sessionRow($0) }
                } header: {
                    HomeSectionLabel(title: "Pinned", symbol: "pin.fill", count: pinnedSessions.count)
                }
            }
            if !activeSessions.isEmpty {
                Section {
                    ForEach(activeSessions) { sessionRow($0) }
                } header: {
                    HomeSectionLabel(
                        title: pinnedSessions.isEmpty ? "Conversations" : "Active",
                        symbol: "bubble.left.and.text.bubble.right",
                        count: activeSessions.count
                    )
                }
            }
        }
        .listStyle(.insetGrouped)
        .navigationTitle(connectionStore.agentName ?? authManager.activeServer?.name ?? "Home")
        .navigationBarTitleDisplayMode(.large)
        .refreshable {
            await sessionStore.loadSessions()
            await connectionStore.approvals.refresh()
        }
        .overlay {
            if visibleSessions.isEmpty && !hasNeedsYou && !sessionStore.isLoading {
                emptyState
            }
        }
        .toolbar { homeToolbar }
        .sheet(isPresented: $importingHistory) {
            if let id = connectionStore.server?.id {
                HistoryImportView(serverID: id)
            }
        }
        .onChange(of: connectionStore.server?.id) { _, _ in importingHistory = false }
        .alert("New Space", isPresented: Binding(
            get: { projectTarget != nil },
            set: { if !$0 { projectTarget = nil } }
        ), presenting: projectTarget) { key in
            TextField("Space name", text: $projectName)
            Button("Cancel", role: .cancel) { projectName = "" }
            Button("Create and move") {
                let targetName = projectName
                projectName = ""
                Task { await sessionStore.organize(key, newProject: targetName) }
            }
            .disabled(projectName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .alert("Could not update chat", isPresented: Binding(
            get: { sessionStore.organizationError != nil },
            set: { if !$0 { sessionStore.organizationError = nil } }
        )) {
            Button("OK") {}
        } message: {
            Text(sessionStore.organizationError ?? "")
        }
        .task {
            if sessionStore.sessions.isEmpty && connectionStore.state.isConnected {
                await sessionStore.loadSessions()
            }
        }
    }

    private func briefBannerSection(_ brief: HomeRecapBrief) -> some View {
        Section {
            BannerCard(
                symbol: "sun.max.fill",
                tint: MoltisTokens.Brand.accent,
                title: brief.title,
                message: appLockManager.displayText(
                    brief.summary,
                    placeholder: "Unlock to preview your briefing."
                ),
                primary: MoltisSurfaceAction(label: "Open Brief") { openBrief(brief) },
                secondary: MoltisSurfaceAction(label: "Listen") { onOpenVoiceTalk() },
                dismiss: {
                    withAnimation(.snappy(duration: MoltisTokens.Motion.leave)) {
                        briefDismissed = true
                    }
                }
            )
        }
        .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }

    private var needsYouSection: some View {
        Section {
            ForEach(connectionStore.approvals.requests) { approval in
                HomeApprovalCard(
                    approval: approval,
                    isResolving: connectionStore.approvals.resolving.contains(approval.id),
                    hidesContent: appLockManager.shouldRedactContent,
                    onApprove: {
                        Task { await connectionStore.approvals.resolve(approval, decision: .approved) }
                    },
                    onDeny: {
                        Task { await connectionStore.approvals.resolve(approval, decision: .denied) }
                    }
                )
            }
            ForEach(pendingOTPSenders) { sender in
                HomeOTPCard(
                    sender: sender,
                    hidesContent: appLockManager.shouldRedactContent,
                    onApprove: { onResolveOTP?(sender, true) },
                    onDeny: { onResolveOTP?(sender, false) }
                )
            }
        } header: {
            HomeSectionLabel(
                title: "Needs You",
                symbol: "exclamationmark.circle.fill",
                tint: MoltisTokens.Status.blocked,
                count: connectionStore.approvals.requests.count + pendingOTPSenders.count
            )
        }
        .listRowInsets(EdgeInsets(top: 6, leading: 16, bottom: 6, trailing: 16))
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }

    private func sessionRow(_ session: ChatSession) -> some View {
        let status = filter.status(
            for: session,
            activeStreamingKey: activeStreamingKey,
            pendingApprovalKeys: pendingApprovalKeys
        )
        let projectName = session.projectId.flatMap { sessionStore.projects[$0] }
        let isUnread = session.unreadCount > 0 || status == .blocked || status == .working

        return Button {
            onOpenSession(session)
        } label: {
            HomeSessionRow(
                session: session,
                status: status,
                isUnread: isUnread,
                projectName: projectName,
                displayTitle: appLockManager.displayText(session.title),
                displayPreview: session.preview.map {
                    appLockManager.displayText($0, placeholder: "Message preview hidden")
                }
            )
        }
        .buttonStyle(.plain)
        .listRowInsets(EdgeInsets(top: 10, leading: 20, bottom: 10, trailing: 16))
        .swipeActions(edge: .leading, allowsFullSwipe: true) { pinSwipeButton(session) }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) { deleteSwipeButton(session) }
        .contextMenu { SessionActions(session: session) { projectTarget = session.key } }
        .accessibilityAction(named: session.pinned ? "Unpin chat" : "Pin chat") {
            guard connectionStore.canOrganizeChats else { return }
            Task { await sessionStore.organize(session.key, pin: !session.pinned) }
        }
        .accessibilityAction(named: "Delete chat") {
            guard connectionStore.canDeleteSession else { return }
            Task { await sessionStore.deleteSession(key: session.key) }
        }
    }

    @ViewBuilder
    private func pinSwipeButton(_ session: ChatSession) -> some View {
        if connectionStore.canOrganizeChats {
            Button {
                Task { await sessionStore.organize(session.key, pin: !session.pinned) }
            } label: {
                Label(session.pinned ? "Unpin" : "Pin", systemImage: session.pinned ? "pin.slash" : "pin")
            }
            .tint(MoltisTokens.Brand.accent)
        }
    }
}

private extension HomeTabView {
    @ViewBuilder
    func deleteSwipeButton(_ session: ChatSession) -> some View {
        if connectionStore.canDeleteSession {
            Button(role: .destructive) {
                Task { await sessionStore.deleteSession(key: session.key) }
            } label: {
                Label("Delete", systemImage: "trash")
            }
        }
    }

    @ViewBuilder
    var emptyState: some View {
        if unreadOnly {
            EmptyStateView(
                symbol: "checkmark.circle",
                title: "All Caught Up",
                message: "No unread or active conversations right now.",
                primary: MoltisSurfaceAction(label: "Show All") { unreadOnly = false }
            )
        } else if selectedProjectId != nil {
            EmptyStateView(
                symbol: "folder",
                title: "No Chats in Space",
                message: "Clear the Space filter or start a new chat.",
                primary: MoltisSurfaceAction(label: "Clear Filter") { selectedProjectId = nil },
                secondary: MoltisSurfaceAction(label: "New Chat", perform: onNewChat)
            )
        } else {
            EmptyStateView(
                symbol: "bubble.left.and.text.bubble.right",
                title: "Start a Conversation",
                message: "Ask your assistant anything, run tools, or pick up where you left off.",
                primary: MoltisSurfaceAction(label: "New Chat", perform: onNewChat),
                secondary: connectionStore.canImportHistory
                    ? MoltisSurfaceAction(label: "Import conversations") { importingHistory = true }
                    : MoltisSurfaceAction(label: "Voice Talk", perform: onOpenVoiceTalk)
            )
        }
    }

    @ToolbarContentBuilder
    var homeToolbar: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) { sortFilterMenu }
        ToolbarItem(placement: .topBarTrailing) {
            Button(action: onOpenVoiceTalk) {
                Image(systemName: "waveform")
            }
            .accessibilityLabel("Voice Talk")
            .disabled(!connectionStore.state.isConnected)
        }
        if showsAccountButton {
            ToolbarItem(placement: .topBarTrailing) {
                AccountAvatarButton(
                    emoji: assistantEmoji,
                    connectionState: connectionStore.state,
                    action: onOpenAccount
                )
            }
        }
    }

    var sortFilterMenu: some View {
        Menu {
            if connectionStore.canImportHistory {
                Button("Import conversations", systemImage: "square.and.arrow.down") { importingHistory = true }
            }
            Section("Sort By") {
                ForEach(HomeSessionSort.allCases) { option in
                    Button {
                        sortRaw = option.rawValue
                    } label: {
                        Label(option.title, systemImage: sort == option ? "checkmark" : option.symbol)
                    }
                }
            }
            Section("Filter") {
                Toggle("Unread & Active Only", isOn: $unreadOnly)
                if !sessionStore.projects.isEmpty {
                    spaceFilterMenu
                }
            }
        } label: {
            HStack(spacing: MoltisTokens.Space.xs) {
                Image(systemName: filterBadgeActive
                      ? "line.3.horizontal.decrease.circle.fill"
                      : "line.3.horizontal.decrease.circle")
                if unreadOnly {
                    Text("Unread").font(.caption.weight(.semibold))
                } else if unreadSessionCount > 0 {
                    Text("\(unreadSessionCount)").font(.caption.weight(.semibold).monospacedDigit())
                }
            }
        }
        .accessibilityLabel("Sort and filter conversations")
    }

    var spaceFilterMenu: some View {
        Menu("Space") {
            Button {
                selectedProjectId = nil
            } label: {
                Label("All Spaces", systemImage: selectedProjectId == nil ? "checkmark" : "square.stack")
            }
            ForEach(
                sessionStore.projects.sorted {
                    $0.value.localizedStandardCompare($1.value) == .orderedAscending
                },
                id: \.key
            ) { key, name in
                Button {
                    selectedProjectId = key
                } label: {
                    Label(name, systemImage: selectedProjectId == key ? "checkmark" : "folder")
                }
            }
        }
    }

    func openBrief(_ brief: HomeRecapBrief) {
        if let key = brief.sessionKey,
           let session = sessionStore.sessions.first(where: { $0.key == key }) {
            onOpenSession(session)
        } else {
            onNewChat()
        }
    }
}
