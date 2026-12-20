import SwiftUI

enum RootTab: Hashable { case home, spaces, routines, search }
enum SidebarDestination: Hashable { case home, spaces, routines, search, settings }
enum RootRoute: Hashable { case chat(sessionKey: String, title: String) }

struct RootView: View {
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var sessionStore: SessionStore
    @EnvironmentObject var chatStore: ChatStore
    @EnvironmentObject var modelStore: ModelStore
    @EnvironmentObject var settingsStore: SettingsStore
    @EnvironmentObject var locationSharingStore: LocationSharingStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject var notifications: SessionNotifications
    @EnvironmentObject var appLockManager: AppLockManager
    @EnvironmentObject var assistantStore: AssistantStore
    @EnvironmentObject var cloudDeployModel: CloudDeployModel

    @Environment(\.horizontalSizeClass) private var sizeClass
    @State private var windowWidth: CGFloat = 0
    @State private var selectedTab: RootTab = .home
    @State private var sidebarDestination: SidebarDestination? = .home
    @State private var homePath: [RootRoute] = []
    @State private var searchPath: [RootRoute] = []
    @State private var searchQuery = ""
    @State private var selectedChatRoute: RootRoute?
    @State private var showAccountSheet = false
    @State private var showVoiceTalk = false
    @State private var showCloudDeploy = false
    @State private var showQuickAsk = false
    @State private var quickAskDraft = ""
    @State private var iPadSettingsPath: [AccountRoute] = []
    @State private var showIPadPairSheet = false

    var onPairInvitation: ((String) -> Void)?

    static let wideWidthThreshold: CGFloat = 600
    private static let routinesSymbol = "clock.arrow.trianglehead.2.counterclockwise.rotate.90"

    private var isWideLayout: Bool {
        sizeClass == .regular || windowWidth >= Self.wideWidthThreshold
    }

    private var pendingAttentionCount: Int {
        connectionStore.approvals.requests.count + assistantStore.sendersAwaitingApproval.count
    }

    private var assistantEmoji: String {
        connectionStore.agentEmoji ?? authManager.activeServer?.displayEmoji ?? "\u{1F916}"
    }

    private var isAtTabRoot: Bool {
        switch selectedTab {
        case .home: homePath.isEmpty
        case .spaces, .routines: true
        case .search: searchPath.isEmpty
        }
    }

    private var showsAskAccessory: Bool {
        !isWideLayout && selectedTab != .search && isAtTabRoot && !showQuickAsk
    }

    var body: some View {
        Group {
            if isWideLayout { regularSplitView } else { compactTabView }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { windowWidth = $0 }
        .onChange(of: isWideLayout) { _, nowWide in syncSelectionAcrossSizeClass(nowWide: nowWide) }
        .onChange(of: notifications.opened, initial: true) { openNotificationSession() }
        .onChange(of: chatStore.sessionReady) { openNotificationSession() }
        .onChange(of: appLockManager.isLocked) { _, locked in if locked { dismissPresentedSheets() } }
        .sheet(isPresented: Binding(
            get: { showAccountSheet && !isWideLayout },
            set: { showAccountSheet = $0 }
        )) {
            AccountSheetView(
                usageSummary: mappedUsageSummary,
                onPairInvitation: onPairInvitation,
                cloudDeployDestination: { CloudDeployView() },
                personaDestination: { PersonaStudioView() }
            )
        }
        .fullScreenCover(isPresented: $showVoiceTalk) { TalkView(onDismiss: { showVoiceTalk = false }) }
        .sheet(isPresented: $showCloudDeploy) { CloudDeployView() }
        .sheet(isPresented: $showIPadPairSheet) {
            QuickPairSheet { raw in showIPadPairSheet = false; onPairInvitation?(raw) }
        }
        .sheet(isPresented: $showQuickAsk) {
            QuickAskSheet(
                assistantEmoji: assistantEmoji,
                assistantName: connectionStore.agentName ?? "Moltis",
                draft: $quickAskDraft,
                onSend: { text in showQuickAsk = false; Task { await startQuickAsk(text) } },
                onVoice: { showQuickAsk = false; showVoiceTalk = true }
            )
        }
    }

    @ViewBuilder
    private var compactTabView: some View {
        if #available(iOS 26, *) {
            modernCompactTabView
        } else {
            legacyCompactTabView
        }
    }

    @available(iOS 26, *)
    private var modernCompactTabView: some View {
        TabView(selection: $selectedTab) {
            Tab("Home", systemImage: "house", value: RootTab.home) {
                NavigationStack(path: $homePath) {
                    homeTab.navigationDestination(for: RootRoute.self) { pushedChatView($0) }
                }
            }
            .badge(pendingAttentionCount)

            Tab("Spaces", systemImage: "square.stack.3d.up", value: RootTab.spaces) {
                SpacesTabView { key in openSessionByKey(key) }
            }

            Tab("Routines", systemImage: Self.routinesSymbol, value: RootTab.routines) {
                RoutinesTabView()
            }

            Tab("Search", systemImage: "magnifyingglass", value: RootTab.search, role: .search) {
                NavigationStack(path: $searchPath) {
                    searchTab(embeddedSearchField: false)
                        .navigationDestination(for: RootRoute.self) { pushedChatView($0) }
                }
            }
        }
        .searchable(text: $searchQuery, prompt: "Chats, spaces, routines")
        .tabViewSearchActivation(.searchTabSelection)
        .moltisTabBarBottomAccessory(isEnabled: showsAskAccessory) { askBar }
    }

    private var legacyCompactTabView: some View {
        TabView(selection: $selectedTab) {
            NavigationStack(path: $homePath) {
                homeTab.navigationDestination(for: RootRoute.self) { pushedChatView($0) }
            }
            .tabItem { Label("Home", systemImage: "house") }
            .badge(pendingAttentionCount)
            .tag(RootTab.home)

            SpacesTabView { key in openSessionByKey(key) }
                .tabItem { Label("Spaces", systemImage: "square.stack.3d.up") }
                .tag(RootTab.spaces)

            RoutinesTabView()
                .tabItem { Label("Routines", systemImage: "clock.arrow.circlepath") }
                .tag(RootTab.routines)

            NavigationStack(path: $searchPath) {
                searchTab(embeddedSearchField: true)
                    .navigationDestination(for: RootRoute.self) { pushedChatView($0) }
            }
            .tabItem { Label("Search", systemImage: "magnifyingglass") }
            .tag(RootTab.search)
        }
        .moltisTabBarBottomAccessory(isEnabled: showsAskAccessory) { askBar }
    }
}

private extension RootView {
    var askBar: some View {
        AskAccessoryBar(
            assistantEmoji: assistantEmoji,
            assistantName: connectionStore.agentName,
            enabled: connectionStore.state.isConnected,
            onAsk: { showQuickAsk = true },
            onVoiceTalk: { showVoiceTalk = true },
            onNewChat: { Task { await startNewChat() } }
        )
    }

    var regularSplitView: some View {
        NavigationSplitView {
            List(selection: $sidebarDestination) {
                Section(connectionStore.agentName ?? authManager.activeServer?.name ?? "Moltis") {
                    Label("Home", systemImage: "house").badge(pendingAttentionCount).tag(SidebarDestination.home)
                    Label("Spaces", systemImage: "square.stack.3d.up").tag(SidebarDestination.spaces)
                    Label("Routines", systemImage: "clock.arrow.circlepath").tag(SidebarDestination.routines)
                    Label("Search", systemImage: "magnifyingglass").tag(SidebarDestination.search)
                }
                Section("Account") {
                    Label("Settings", systemImage: "gearshape").tag(SidebarDestination.settings)
                }
            }
            .navigationTitle("Moltis")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button { Task { await startNewChat() } } label: { Image(systemName: "square.and.pencil") }
                        .accessibilityLabel("New Chat")
                }
            }
        } content: {
            sidebarContentColumn
        } detail: {
            if let route = selectedChatRoute {
                chatDestinationView(route)
            } else {
                EmptyStateView(
                    symbol: "bubble.left.and.text.bubble.right",
                    title: "Select a Conversation",
                    message: "Pick a chat from Home or start a new one.",
                    primary: MoltisSurfaceAction(label: "New Chat") { Task { await startNewChat() } },
                    secondary: MoltisSurfaceAction(label: "Voice Talk") { showVoiceTalk = true }
                )
            }
        }
    }

    @ViewBuilder
    var sidebarContentColumn: some View {
        switch sidebarDestination ?? .home {
        case .home: homeTab
        case .spaces: SpacesTabView { key in openSessionByKey(key) }
        case .routines: RoutinesTabView()
        case .search: searchTab(embeddedSearchField: true)
        case .settings:
            NavigationStack(path: $iPadSettingsPath) {
                AccountSettingsListView(
                    isSheet: false,
                    usageSummary: mappedUsageSummary,
                    onOpenPair: { showIPadPairSheet = true },
                    onClose: nil,
                    onOpenCloudDeploy: { showCloudDeploy = true },
                    onNavigate: { iPadSettingsPath.append($0) }
                )
                .navigationDestination(for: AccountRoute.self) { route in
                    AccountRouteDestination(
                        route: route,
                        onNavigate: { iPadSettingsPath.append($0) },
                        personaDestination: { PersonaStudioView() }
                    )
                }
            }
        }
    }

    var mappedOTPSenders: [HomePendingOTPSender] {
        assistantStore.sendersAwaitingApproval.map { sender in
            HomePendingOTPSender(
                id: sender.id,
                channel: sender.channelType?.capitalized ?? "Channel",
                senderName: sender.displayName,
                code: sender.otpCode ?? "Pending",
                requestedAt: sender.lastSeen ?? Date()
            )
        }
    }

    var mappedUsageSummary: AccountUsageSummary? {
        guard let usage = assistantStore.usage else { return nil }
        let label = usage.sessionCount == 1 ? "1 session" : "\(usage.sessionCount) sessions"
        return AccountUsageSummary(
            inputTokens: usage.totalInputTokens,
            outputTokens: usage.totalOutputTokens,
            estimatedCostUSD: usage.costUsd,
            periodLabel: label
        )
    }

    var searchableRoutines: [SearchableRoutine] {
        let crons = assistantStore.cronJobs.map {
            SearchableRoutine(
                id: "cron-\($0.id)", name: $0.name,
                subtitle: $0.enabled ? $0.scheduleBadge : "Paused", symbol: "clock.fill"
            )
        }
        let skills = assistantStore.skills.map {
            SearchableRoutine(id: "skill-\($0.id)", name: $0.name, subtitle: $0.description, symbol: "sparkles")
        }
        return crons + skills
    }

    var homeTab: some View {
        HomeTabView(
            showsAccountButton: !isWideLayout,
            pendingOTPSenders: mappedOTPSenders,
            onOpenSession: { openSession($0, in: .home) },
            onNewChat: { Task { await startNewChat() } },
            onOpenVoiceTalk: { showVoiceTalk = true },
            onOpenAccount: { showAccountSheet = true },
            onResolveOTP: { item, approve in resolveOTP(item, approve: approve) }
        )
    }

    func searchTab(embeddedSearchField: Bool) -> some View {
        SearchTabView(
            query: $searchQuery,
            embeddedSearchField: embeddedSearchField,
            routines: searchableRoutines,
            onSelectSession: { openSession($0, in: .search) },
            onSelectSpace: { _ in
                if isWideLayout { sidebarDestination = .spaces } else { selectedTab = .spaces }
            },
            onSelectRoutine: { _ in
                if isWideLayout { sidebarDestination = .routines } else { selectedTab = .routines }
            }
        )
    }

    func pushedChatView(_ route: RootRoute) -> some View {
        chatDestinationView(route).toolbar(.hidden, for: .tabBar)
    }

    @ViewBuilder
    func chatDestinationView(_ route: RootRoute) -> some View {
        switch route {
        case .chat(let sessionKey, let title):
            ChatView(embeddedInNavigation: true, onOpenTalk: { showVoiceTalk = true })
                .navigationTitle(appLockManager.displayText(title))
                .navigationBarTitleDisplayMode(.inline)
                .task(id: sessionKey) {
                    if chatStore.currentSessionKey != sessionKey {
                        await chatStore.switchSession(key: sessionKey)
                    }
                }
        }
    }

    func resolveOTP(_ item: HomePendingOTPSender, approve: Bool) {
        guard let sender = assistantStore.pendingSenders.first(where: { $0.id == item.id }) else { return }
        Task {
            if approve { await assistantStore.approveSender(sender) } else { await assistantStore.denySender(sender) }
        }
    }

    func openSessionByKey(_ key: String) {
        let title = sessionStore.sessions.first(where: { $0.key == key })?.title ?? "Chat"
        let route = RootRoute.chat(sessionKey: key, title: title)
        if isWideLayout { selectedChatRoute = route } else { selectedTab = .home; homePath = [route] }
    }

    func openSession(_ session: ChatSession, in sourceTab: RootTab) {
        let route = RootRoute.chat(sessionKey: session.key, title: session.title)
        if isWideLayout {
            selectedChatRoute = route
        } else if sourceTab == .search {
            searchPath = [route]
        } else {
            selectedTab = .home
            homePath = [route]
        }
    }

    func startNewChat() async {
        guard let key = await sessionStore.createSession() else { return }
        await chatStore.switchSession(key: key)
        await sessionStore.loadSessions()
        let route = RootRoute.chat(sessionKey: key, title: "New Chat")
        if isWideLayout { selectedChatRoute = route } else { selectedTab = .home; homePath = [route] }
    }

    func startQuickAsk(_ text: String) async {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let key = await sessionStore.createSession() else { return }
        quickAskDraft = ""
        await chatStore.switchSession(key: key)
        chatStore.draftMessage = trimmed
        let route = RootRoute.chat(sessionKey: key, title: trimmed)
        if isWideLayout { selectedChatRoute = route } else { selectedTab = .home; homePath = [route] }
        await chatStore.sendMessage()
        await sessionStore.loadSessions()
    }

    func dismissPresentedSheets() {
        showAccountSheet = false; showQuickAsk = false; showVoiceTalk = false
        showCloudDeploy = false; showIPadPairSheet = false
    }

    func openNotificationSession() {
        guard let route = notifications.takeRoute(
            for: chatStore.selection?.serverID,
            ready: chatStore.sessionReady
        ) else { return }
        dismissPresentedSheets()
        openSessionByKey(route.key)
        if chatStore.currentSessionKey != route.key {
            Task { await chatStore.switchSession(key: route.key) }
        }
    }

    func syncSelectionAcrossSizeClass(nowWide: Bool) {
        if nowWide {
            showAccountSheet = false
            if let active = homePath.last ?? searchPath.last { selectedChatRoute = active }
            homePath = []
            searchPath = []
        } else if let route = selectedChatRoute {
            selectedTab = .home
            homePath = [route]
        }
    }
}
