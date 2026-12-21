import SwiftUI
import UIKit

struct ChatView: View {
    @EnvironmentObject var modelStore: ModelStore
    @EnvironmentObject var sessionStore: SessionStore
    @EnvironmentObject var chatStore: ChatStore
    @EnvironmentObject var connectionStore: ConnectionStore
    @EnvironmentObject var settingsStore: SettingsStore
    @EnvironmentObject var locationSharingStore: LocationSharingStore
    @EnvironmentObject var authManager: AuthManager
    @EnvironmentObject private var notifications: SessionNotifications

    @Environment(\.moltisAssistantStore) private var envAssistantStore
    @Environment(\.moltisOpenTalk) private var envOpenTalk

    var embeddedInNavigation: Bool = false
    var assistantStore: AssistantStore?
    var availableSkills: [ComposerChoice] = []
    var onOpenTalk: (() -> Void)?

    @FocusState private var isInputFocused: Bool
    @State private var isSessionDrawerOpen = false
    @State private var showModelPicker = false
    @State private var showSettings = false
    @State private var showFallbackTalkSheet = false
    @State private var dismissedNextStepMessageID: UUID?
    @State private var isLatestPromptVisible = true
    @State private var scrollToPromptID: UUID?

    private var resolvedSkills: [ComposerChoice] {
        if !availableSkills.isEmpty { return availableSkills }
        let store = assistantStore ?? envAssistantStore ?? connectionStore.assistantStore
        return ComposerChoice.from(skills: store.skills)
    }

    private var currentSpaceName: String? {
        guard let session = sessionStore.sessions.first(where: { $0.key == chatStore.currentSessionKey }),
              let projectId = session.projectId else {
            return nil
        }
        return sessionStore.projects[projectId]
    }

    private var latestUserMessage: ChatMessage? {
        chatStore.messages.last {
            $0.role == .user && !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
    }

    private var activeNextSteps: [NextStepSuggestion] {
        guard let last = chatStore.messages.last,
              last.role == .assistant,
              !last.isStreaming,
              dismissedNextStepMessageID != last.id else {
            return []
        }
        return NextStepParser.extract(from: last.text).suggestions
    }

    var body: some View {
        if embeddedInNavigation {
            chatContent
        } else {
            NavigationStack {
                chatContent
                    .toolbar(.hidden, for: .navigationBar)
            }
        }
    }

    private var chatContent: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                VStack(spacing: 0) {
                    promptTitleRibbon
                    transcriptSection
                    SessionApprovalView(store: connectionStore.approvals)
                    nextStepsSection
                    ComposerBar(
                        isFocused: $isInputFocused,
                        skills: resolvedSkills,
                        onExecuteCommand: { executeSlashCommand($0) },
                        onOpenTalk: { triggerTalk() }
                    )
                }

                if !embeddedInNavigation, isSessionDrawerOpen {
                    Color.black.opacity(0.38)
                        .ignoresSafeArea()
                        .contentShape(Rectangle())
                        .onTapGesture {
                            withAnimation { isSessionDrawerOpen = false }
                        }

                    ChatSessionsDrawerView {
                        withAnimation { isSessionDrawerOpen = false }
                    }
                    .frame(width: min(geometry.size.width * 0.84, 340))
                    .transition(.move(edge: .leading).combined(with: .opacity))
                }
            }
        }
        .onChange(of: notifications.opened, initial: true) { openNotificationSession() }
        .onChange(of: chatStore.sessionReady) { openNotificationSession() }
        .onChange(of: chatStore.currentSessionKey) {
            isLatestPromptVisible = true
            dismissedNextStepMessageID = nil
        }
        .animation(.easeInOut(duration: MoltisTokens.Motion.push), value: isSessionDrawerOpen)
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
        .fullScreenCover(isPresented: $showFallbackTalkSheet) {
            TalkView {
                showFallbackTalkSheet = false
            }
            .environmentObject(connectionStore)
            .environmentObject(assistantStore ?? envAssistantStore ?? connectionStore.assistantStore)
        }
    }

    private var transcriptSection: some View {
        ZStack(alignment: .top) {
            messageList

            if let prompt = latestUserMessage, !isLatestPromptVisible {
                PinnedPromptPill(prompt: prompt.text) {
                    UIImpactFeedbackGenerator(style: .light).impactOccurred()
                    scrollToPromptID = prompt.id
                }
                .padding(.top, MoltisTokens.Space.sm)
                .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .animation(.snappy(duration: MoltisTokens.Motion.quick), value: isLatestPromptVisible)
    }

    @ViewBuilder
    private var nextStepsSection: some View {
        if !activeNextSteps.isEmpty, let lastID = chatStore.messages.last?.id {
            NextStepPillsView(
                suggestions: activeNextSteps,
                onSend: { suggestion in
                    dismissedNextStepMessageID = lastID
                    Task { await chatStore.sendQuickText(suggestion.text) }
                },
                onEdit: { suggestion in
                    dismissedNextStepMessageID = lastID
                    chatStore.draftMessage = suggestion.text
                    isInputFocused = true
                },
                onDismiss: {
                    withAnimation(.easeOut(duration: MoltisTokens.Motion.leave)) {
                        dismissedNextStepMessageID = lastID
                    }
                }
            )
            .padding(.horizontal, MoltisTokens.Space.lg)
            .padding(.bottom, MoltisTokens.Space.xs)
            .transition(.move(edge: .bottom).combined(with: .opacity))
        }
    }

    private var promptTitleRibbon: some View {
        PromptTitleRibbonView(
            showsDrawerButton: !embeddedInNavigation,
            showsSettingsButton: !embeddedInNavigation,
            modelName: selectedModelDisplay.model,
            providerName: selectedModelDisplay.provider,
            canChangeModel: connectionStore.canChangeModel,
            spaceName: currentSpaceName,
            onOpenDrawer: {
                isInputFocused = false
                if sessionStore.sessions.isEmpty {
                    Task { await sessionStore.loadSessions() }
                }
                withAnimation { isSessionDrawerOpen = true }
            },
            onOpenModelPicker: {
                isInputFocused = false
                showModelPicker = true
            },
            onOpenTalk: {
                isInputFocused = false
                triggerTalk()
            },
            onOpenSettings: {
                isInputFocused = false
                showSettings = true
            }
        )
    }

    private func openNotificationSession() {
        guard let route = notifications.takeRoute(
            for: chatStore.selection?.serverID, ready: chatStore.sessionReady
        ) else { return }
        withAnimation { isSessionDrawerOpen = false }
        showSettings = false
        showModelPicker = false
        if chatStore.currentSessionKey != route.key {
            Task { await chatStore.switchSession(key: route.key) }
        }
    }
}

// MARK: - Actions & message list

extension ChatView {
    private var selectedModelDisplay: (model: String, provider: String?) {
        if let agent = modelStore.boundAgent {
            return (agent.name, "Coding agent")
        }
        guard let id = modelStore.selectedModelId else {
            return connectionStore.canChangeModel ? ("Choose model", nil) : ("Default", authManager.activeServer?.name)
        }
        if let selected = modelStore.models.first(where: { $0.id == id }) {
            return (selected.name, selected.provider)
        }
        let parts = id.components(separatedBy: "::")
        guard parts.count >= 2 else { return (id, nil) }
        return (parts.dropFirst().joined(separator: "::"), parts[0])
    }

    private func triggerTalk() {
        if let onOpenTalk {
            onOpenTalk()
        } else if let envOpenTalk {
            envOpenTalk()
        } else {
            showFallbackTalkSheet = true
        }
    }

    private func executeSlashCommand(_ choice: ComposerChoice) {
        switch choice.title.lowercased() {
        case "/compact":
            Task { await chatStore.compactSession() }
        case "/clear":
            Task { await chatStore.clearSession() }
        case "/new":
            Task {
                if let key = await sessionStore.createSession() {
                    await chatStore.switchSession(key: key)
                    await sessionStore.loadSessions()
                }
            }
        default:
            Task { await chatStore.sendQuickText(choice.insertText) }
        }
    }
    private var messageList: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: MoltisTokens.Space.lg) {
                    if chatStore.historyIncomplete {
                        Button("Retry loading earlier messages") {
                            Task { await chatStore.switchSession(key: chatStore.currentSessionKey) }
                        }
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(MoltisTokens.Brand.accentInk)
                        .disabled(!chatStore.sessionReady || chatStore.sending || chatStore.isStreaming)
                    }

                    ForEach(chatStore.messages) { message in
                        MessageBubble(
                            message: message,
                            agentName: connectionStore.agentName,
                            agentEmoji: connectionStore.agentEmoji,
                            showToolCalls: settingsStore.showToolCalls,
                            liveThinkingText: message.isStreaming ? chatStore.currentThinkingText : nil
                        )
                        .id(message.id)
                        .onAppear {
                            if message.id == latestUserMessage?.id {
                                isLatestPromptVisible = true
                            }
                        }
                        .onDisappear {
                            if message.id == latestUserMessage?.id {
                                isLatestPromptVisible = false
                            }
                        }
                    }

                    if chatStore.isStreaming && chatStore.messages.last?.isStreaming != true {
                        StreamingIndicator()
                    }
                }
                .padding(.horizontal, MoltisTokens.Space.lg)
                .padding(.vertical, MoltisTokens.Space.md)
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
            .onChange(of: scrollToPromptID) { _, targetID in
                guard let targetID else { return }
                withAnimation(.snappy(duration: MoltisTokens.Motion.quick)) {
                    proxy.scrollTo(targetID, anchor: .top)
                }
                scrollToPromptID = nil
            }
        }
    }
}
