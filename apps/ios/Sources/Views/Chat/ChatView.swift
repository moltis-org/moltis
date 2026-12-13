import SwiftUI

struct ChatView: View {
    @EnvironmentObject var modelStore: ModelStore
    @EnvironmentObject var sessionStore: SessionStore
    @EnvironmentObject var chatStore: ChatStore
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var settingsStore: SettingsStore
    @EnvironmentObject var locationSharingStore: LocationSharingStore
    @EnvironmentObject var authManager: AuthManager

    @EnvironmentObject private var notifications: SessionNotifications

    @FocusState private var isInputFocused: Bool
    @State private var isSessionDrawerOpen = false
    @State private var projectTarget: String?
    @State private var projectName = ""
    @State private var sessionSearchText = ""
    @State private var searchDebounceTask: Task<Void, Never>?
    @State private var showModelPicker = false
    @State private var showSettings = false

    var body: some View {
        NavigationStack {
            GeometryReader { geometry in
                ZStack(alignment: .leading) {
                    VStack(spacing: 0) {
                        topBar

                        // Message list
                        messageList

                        // Tool call banner
                        if settingsStore.showToolCalls, let toolCall = chatStore.activeToolCalls.first {
                            ToolCallBanner(toolCall: toolCall)
                        }

                        // Thinking text
                        if let thinkingText = chatStore.currentThinkingText,
                           chatStore.isStreaming {
                            Text(thinkingText)
                                .font(.caption)
                                .italic()
                                .foregroundStyle(.orange)
                                .lineLimit(2)
                                .padding(.horizontal, 16)
                                .padding(.vertical, 4)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }

                        SessionApprovalView(store: connectionStore.approvals)

                        AttachmentPreview()
                        inputBar
                    }

                    if isSessionDrawerOpen {
                        Color.black.opacity(0.38)
                            .ignoresSafeArea()
                            .contentShape(Rectangle())
                            .onTapGesture {
                                closeSessionDrawer()
                            }

                        sessionsDrawer
                            .frame(width: min(geometry.size.width * 0.84, 340))
                            .transition(.move(edge: .leading).combined(with: .opacity))
                    }
                }
            }
            .onChange(of: notifications.opened, initial: true) { openNotificationSession() }
            .onChange(of: chatStore.sessionReady) { openNotificationSession() }
            .toolbar(.hidden, for: .navigationBar)
            .animation(.easeInOut(duration: 0.22), value: isSessionDrawerOpen)
            .sheet(isPresented: $showModelPicker) {
                NavigationStack {
                    ModelPickerView()
                        .environmentObject(modelStore)
                }
            }
            .sheet(isPresented: $showSettings) {
                SettingsView()
                    .environmentObject(connectionStore)
                    .environmentObject(settingsStore)
                    .environmentObject(locationSharingStore)
                    .environmentObject(authManager)
            }
        }
    }

    private func openNotificationSession() {
        guard let route = notifications.takeRoute(
            for: chatStore.selection?.serverID, ready: chatStore.sessionReady
        ) else { return }
        closeSessionDrawer()
        showSettings = false
        showModelPicker = false
        if chatStore.currentSessionKey != route.key {
            Task { await chatStore.switchSession(key: route.key) }
        }
    }

    private var topBar: some View {
        HStack(spacing: 10) {
            circleTopButton(systemImage: "line.3.horizontal") {
                isInputFocused = false
                if sessionStore.sessions.isEmpty {
                    Task { await sessionStore.loadSessions() }
                }
                withAnimation {
                    isSessionDrawerOpen = true
                }
            }

            Button {
                isInputFocused = false
                showModelPicker = true
            } label: {
                ModelPickerLabel(server: authManager.activeServer?.name, editable: connectionStore.canChangeModel)
            }
            .buttonStyle(.plain)
            .disabled(!connectionStore.canChangeModel)

            circleTopButton(systemImage: "gearshape") {
                isInputFocused = false
                showSettings = true
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 8)
        .padding(.bottom, 6)
    }

    private func circleTopButton(systemImage: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.headline)
                .foregroundStyle(.primary)
                .frame(width: 40, height: 40)
                .background(.ultraThinMaterial)
                .clipShape(Circle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Session drawer

extension ChatView {
    private var visibleSessions: [ChatSession] {
        sessionStore.sessions.filter { !$0.archived }
    }

    private func closeSessionDrawer() {
        withAnimation {
            isSessionDrawerOpen = false
        }
        sessionSearchText = ""
    }

    private func selectSession(_ session: ChatSession) {
        Task {
            await chatStore.switchSession(key: session.key)
            closeSessionDrawer()
        }
    }

    private func createSession() {
        Task {
            if let key = await sessionStore.createSession() {
                await chatStore.switchSession(key: key)
                await sessionStore.loadSessions()
            }
            closeSessionDrawer()
        }
    }

    private var sessionsDrawer: some View {
        VStack(spacing: 0) {
            HStack {
                Menu {
                    ForEach(authManager.servers) { server in
                        Button {
                            authManager.switchServer(server)
                        } label: {
                            let selected = server.id == authManager.activeServer?.id
                            Label(server.name, systemImage: selected ? "checkmark" : "server.rack")
                        }
                        .disabled(!server.hasCredential)
                    }
                } label: {
                    Label(authManager.activeServer?.name ?? "Sessions", systemImage: "server.rack")
                        .font(.headline)
                }
                .accessibilityLabel("Choose session server")
                Spacer()
                Button {
                    createSession()
                } label: {
                    Image(systemName: "plus")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.primary)
                        .frame(width: 32, height: 32)
                        .background(.quaternary.opacity(0.5))
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 16)
            .padding(.top, 18)
            .padding(.bottom, 10)

            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                TextField("Search sessions", text: $sessionSearchText)
                    .font(.subheadline)
                    .textInputAutocapitalization(.never)
                    .disableAutocorrection(true)
                if !sessionSearchText.isEmpty {
                    Button {
                        sessionSearchText = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .background(Color(uiColor: .systemGray5))
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .padding(.horizontal, 12)
            .padding(.bottom, 12)
            .onChange(of: sessionSearchText) { _, query in
                searchDebounceTask?.cancel()
                let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
                searchDebounceTask = Task {
                    if !trimmed.isEmpty {
                        try? await Task.sleep(for: .milliseconds(300))
                        guard !Task.isCancelled else { return }
                    }
                    await sessionStore.searchSessions(query: trimmed)
                }
            }

            ScrollView {
                LazyVStack(spacing: 2) {
                    ForEach(visibleSessions) { session in
                        Button {
                            selectSession(session)
                        } label: {
                            SessionRow(
                                session: session,
                                isActive: session.key == chatStore.currentSessionKey,
                                project: session.projectId.flatMap { sessionStore.projects[$0] }
                            )
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .contextMenu {
                            SessionActions(session: session) { projectTarget = session.key }
                        }
                    }
                }
                .padding(.horizontal, 8)
            }

            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(.regularMaterial)
        .shadow(color: .black.opacity(0.2), radius: 20, x: 0, y: 8)
        .alert("New project", isPresented: Binding(
            get: { projectTarget != nil }, set: { if !$0 { projectTarget = nil } }
        ), presenting: projectTarget) { key in
            TextField("Project name", text: $projectName)
            Button("Cancel", role: .cancel) { projectName = "" }
            Button("Create and move") {
                Task { [projectName] in await sessionStore.organize(key, newProject: projectName) }
                projectName = ""
            }.disabled(projectName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .alert("Could not update chat", isPresented: Binding(
            get: { sessionStore.organizationError != nil }, set: { if !$0 { sessionStore.organizationError = nil } }
        )) { Button("OK") {} } message: { Text(sessionStore.organizationError ?? "") }
        .onAppear {
            Task { await sessionStore.loadSessions() }
        }
    }
}

// MARK: - Message list

extension ChatView {
    private var messageList: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 12) {
                    if chatStore.historyIncomplete {
                        Button("Retry loading earlier messages") {
                            Task { await chatStore.switchSession(key: chatStore.currentSessionKey) }
                        }
                        .disabled(!chatStore.sessionReady || chatStore.sending || chatStore.isStreaming)
                    }
                    ForEach(chatStore.messages) { message in
                        MessageBubble(
                            message: message,
                            agentName: connectionStore.agentName
                        )
                        .id(message.id)
                    }

                    if chatStore.isStreaming && chatStore.messages.last?.isStreaming != true {
                        StreamingIndicator()
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
            }
            .scrollDismissesKeyboard(.interactively)
            .simultaneousGesture(
                TapGesture().onEnded {
                    isInputFocused = false
                }
            )
            .onChange(of: chatStore.messages.count) {
                if let lastId = chatStore.messages.last?.id {
                    proxy.scrollTo(lastId, anchor: .bottom)
                }
            }
            .onChange(of: chatStore.messages.last?.text) {
                if let lastId = chatStore.messages.last?.id,
                   chatStore.messages.last?.isStreaming == true {
                    proxy.scrollTo(lastId, anchor: .bottom)
                }
            }
        }
    }

    // MARK: - Input bar

    private var inputBar: some View {
        let controlSize: CGFloat = 46
        let trimmedDraft = chatStore.draftMessage.trimmingCharacters(
            in: .whitespacesAndNewlines
        )
        let canSend = connectionStore.state.isConnected && chatStore.sessionReady && !chatStore.sending
            && (!trimmedDraft.isEmpty || chatStore.attachment != nil)

        return HStack(spacing: 8) {
            AttachmentPicker()
            TextField("Message...", text: $chatStore.draftMessage, axis: .vertical)
                .textFieldStyle(.plain)
                .lineLimit(1...5)
                .focused($isInputFocused)
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .frame(minHeight: controlSize)
                .background(.quaternary.opacity(0.45))
                .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
                .onSubmit {
                    Task { await chatStore.sendMessage() }
                }

            if chatStore.isStreaming {
                Button {
                    Task { await chatStore.abortGeneration() }
                } label: {
                    Image(systemName: "stop.fill")
                        .font(.headline.weight(.semibold))
                        .foregroundStyle(.white)
                        .frame(width: controlSize, height: controlSize)
                        .background(Color.red)
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
            } else {
                Button {
                    Task { await chatStore.sendMessage() }
                } label: {
                    Image(systemName: "arrow.up")
                        .font(.headline.weight(.semibold))
                        .foregroundStyle(canSend ? .white : .secondary)
                        .frame(width: controlSize, height: controlSize)
                        .background(canSend ? Color.blue : Color(uiColor: .systemGray5))
                        .clipShape(Circle())
                }
                .buttonStyle(.plain)
                .disabled(!canSend)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(.bar)
    }
}
