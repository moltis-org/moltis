import Foundation
import os

@MainActor
final class ChatStore: ObservableObject {
    @Published var messages: [ChatMessage] = []
    @Published var isStreaming = false
    @Published var activeToolCalls: [ToolCallInfo] = []
    @Published private(set) var currentSessionKey: String = "main"
    @Published private(set) var sessionReady = false
    @Published private(set) var historyIncomplete = false
    private(set) var selectionRevision = UUID()
    var selection: SavedSessionSelection?
    @Published var draftMessage = ""
    @Published var attachment: ChatAttachment?
    @Published private(set) var sending = false
    @Published var currentThinkingText: String?
    @Published var peekResult: PeekResult?

    weak var connectionStore: ConnectionStore?
    private let logger = Logger(subsystem: "org.moltis.ios", category: "chat")
    private let liveActivityManager = LiveActivityManager()
    var liveActivitiesEnabled = true {
        didSet { if !liveActivitiesEnabled { liveActivityManager.dismiss() } }
    }
    private var currentRunId: String?
    private(set) var streamingMessageId: UUID?
    private var restoringEvents: [ChatEventPayload]?
    private var pendingTurnToolCalls: [ToolCallInfo] = []
    private var pendingThinkingText: String?
    var demoTranscripts: [String: [ChatMessage]] = [:]
    var demoReplyTask: Task<Void, Never>?

    init(connectionStore: ConnectionStore) {
        self.connectionStore = connectionStore
    }

    var canAcceptSend: Bool {
        connectionStore?.state.isConnected == true && sessionReady && !sending
    }

    // MARK: - Send message

    func sendMessage() async {
        if connectionStore?.isDemoMode == true {
            await sendDemoMessage()
            return
        }
        let submitted = draftMessage
        let text = submitted.trimmingCharacters(in: .whitespacesAndNewlines)
        let file = attachment
        guard let connectionStore, let server = connectionStore.server, connectionStore.state.isConnected,
              sessionReady, !sending, !text.isEmpty || file != nil else { return }
        let revision = selectionRevision
        let key = currentSessionKey
        sending = true
        defer { if revision == selectionRevision { sending = false } }
        do {
            let params = try await file?.parameters(
                text: text, session: key, server: server, httpClient: connectionStore.httpClient,
                relayAccess: connectionStore.relayAccess
            ) ?? ["text": AnyCodable(text), "sessionKey": AnyCodable(key)]
            guard revision == selectionRevision else { return }
            if liveActivitiesEnabled {
                liveActivityManager.startActivity()
            }
            let response = try await connectionStore.wsClient.send(method: "chat.send", params: params)
            acknowledgeSend(response, submitted: submitted, file: file, revision: revision)
        } catch {
            handleSendFailure(error, revision: revision)
        }
    }

    func acknowledgeSend(_ response: RPCResponse, submitted: String, file: ChatAttachment?, revision: UUID) {
        // A disconnect can invalidate this revision before the RPC throws.
        // Keep the draft until acceptance, without clearing edits made in flight.
        guard revision == selectionRevision else { return }
        switch ChatSendReceipt(response) {
        case .rejected:
            handleSendFailure(AuthError.serverError(0, "The gateway declined this message."), revision: revision)
            return
        case .queued:
            liveActivityManager.dismiss()
        case .started(let runID):
            let text = submitted.trimmingCharacters(in: .whitespacesAndNewlines)
            recordUserMessage(text, runID: runID, attachmentName: file?.name)
        }
        if draftMessage == submitted { draftMessage = "" }
        if attachment?.id == file?.id { attachment = nil }
    }

    func handleSendFailure(_ error: Error, revision: UUID) {
        guard revision == selectionRevision else { return }
        logger.error("Failed to send message: \(error.localizedDescription)")
        messages.append(ChatMessage(role: .error, text: error.localizedDescription))
        liveActivityManager.endActivity(success: false)
    }

    func abortGeneration() async {
        if connectionStore?.isDemoMode == true {
            abortDemoGeneration()
            return
        }
        guard let wsClient = connectionStore?.wsClient else { return }
        let revision = selectionRevision
        let replyID = streamingMessageId
        do {
            let params: [String: AnyCodable] = [
                "sessionKey": AnyCodable(currentSessionKey)
            ]
            let response = try await wsClient.send(method: "chat.abort", params: params)
            if let payload = response.payload,
               let dict = payload.value as? [String: Any],
               dict["aborted"] as? Bool == true {
                acknowledgeAbort(for: revision, replyID: replyID)
            }
        } catch {
            logger.error("Failed to abort: \(error.localizedDescription)")
        }
    }

    func acknowledgeAbort(for revision: UUID, replyID: UUID?) {
        guard revision == selectionRevision, replyID == streamingMessageId else { return }
        finishReply(success: false)
    }

    func connectionLost() {
        demoReplyTask?.cancel()
        demoReplyTask = nil
        demoTranscripts.removeAll()
        selectionRevision = UUID()
        restoringEvents = nil
        sending = false
        sessionReady = false
        historyIncomplete = false
        // The terminal event may never arrive, even if we rejoin this session.
        liveActivityManager.dismiss()
        resetReply()
    }

    private func finishReply(success: Bool) {
        resetReply()
        liveActivityManager.endActivity(success: success)
    }

    private func resetReply() {
        if let index = replyIndex {
            let now = Date()
            for toolIdx in messages[index].toolCalls.indices where messages[index].toolCalls[toolIdx].endedAt == nil {
                messages[index].toolCalls[toolIdx].endedAt = now
            }
            messages[index].isStreaming = false
            if messages[index].text.isEmpty { messages.remove(at: index) }
        }
        isStreaming = false
        streamingMessageId = nil
        currentRunId = nil
        currentThinkingText = nil
        activeToolCalls.removeAll()
        pendingTurnToolCalls.removeAll()
        pendingThinkingText = nil
    }

    // MARK: - Slash command actions

    func sendQuickText(_ text: String) async {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !sending else { return }
        draftMessage = trimmed
        await sendMessage()
    }

    func compactSession() async {
        if connectionStore?.isDemoMode == true {
            compactDemoSession()
            return
        }
        guard let wsClient = connectionStore?.wsClient, sessionReady else { return }
        let revision = selectionRevision
        do {
            let params: [String: AnyCodable] = ["sessionKey": AnyCodable(currentSessionKey)]
            let response = try await wsClient.send(method: "chat.compact", params: params)
            guard revision == selectionRevision else { return }
            if response.ok == true {
                messages.append(ChatMessage(role: .system, text: "Conversation context compacted."))
            } else {
                let errText = response.error?.message ?? "Could not compact session."
                messages.append(ChatMessage(role: .error, text: errText))
            }
        } catch {
            guard revision == selectionRevision else { return }
            logger.error("Failed to compact session: \(error.localizedDescription)")
            messages.append(ChatMessage(role: .error, text: error.localizedDescription))
        }
    }

    func clearSession() async {
        if connectionStore?.isDemoMode == true {
            clearDemoSession()
            return
        }
        guard let wsClient = connectionStore?.wsClient, sessionReady else { return }
        let revision = selectionRevision
        do {
            let params: [String: AnyCodable] = ["sessionKey": AnyCodable(currentSessionKey)]
            let response = try await wsClient.send(method: "chat.clear", params: params)
            guard revision == selectionRevision else { return }
            if response.ok == true {
                historyIncomplete = false
                messages.removeAll()
                finishReply(success: false)
            } else {
                let errText = response.error?.message ?? "Could not clear session."
                messages.append(ChatMessage(role: .error, text: errText))
            }
        } catch {
            guard revision == selectionRevision else { return }
            logger.error("Failed to clear session: \(error.localizedDescription)")
            messages.append(ChatMessage(role: .error, text: error.localizedDescription))
        }
    }
}

// MARK: - Event handling

extension ChatStore {
    func handleChatEvent(_ payload: ChatEventPayload) {
        guard payload.sessionKey == currentSessionKey, let state = payload.state else { return }

        if restoringEvents != nil {
            restoringEvents?.append(payload)
            return
        }
        if let runID = payload.runId, let activeID = currentRunId, runID != activeID,
           state == .final_ || state == .aborted || state == .error { return }

        switch state {
        case .userMessage:
            receiveUserMessage(payload)
        case .delta:
            appendDelta(payload)
        case .final_:
            receiveFinal(payload)
        case .error:
            receiveError(payload.error?.message ?? payload.message ?? "Unknown error")
        case .aborted:
            finishReply(success: false)
        case .sessionCleared:
            historyIncomplete = false
            messages.removeAll()
            finishReply(success: false)
        default:
            handleProgress(state, payload)
        }
    }

    private func receiveUserMessage(_ payload: ChatEventPayload) {
        guard let text = payload.text, !text.isEmpty else { return }
        recordUserMessage(text, runID: payload.runId)
        connectionStore?.sessionStore.updatePreview(for: currentSessionKey, preview: text, model: nil)
    }

    private func handleProgress(_ state: ChatEventState, _ payload: ChatEventPayload) {
        switch state {
        case .thinking:
            beginReply(payload)
            liveActivityManager.updateStep(.thinking, stepNumber: 1)
        case .thinkingText:
            recordThinkingText(payload.text)
            liveActivityManager.updateStep(.reasoning, stepNumber: 1)
        case .toolCallStart:
            guard let id = payload.toolCallId, let name = payload.name else { return }
            let tool = ToolCallInfo.from(toolCallId: id, name: name, input: payload.input?.value)
            activeToolCalls.append(tool)
            recordToolCallStart(tool)
            liveActivityManager.updateStep(.tool, stepNumber: activeToolCalls.count + 1)
        case .toolCallEnd:
            activeToolCalls.removeAll { $0.id == payload.toolCallId }
            recordToolCallEnd(id: payload.toolCallId)
        case .notice:
            if let title = payload.title, let message = payload.message {
                messages.append(ChatMessage(role: .system, text: "\(title): \(message)"))
            }
        case .retrying:
            liveActivityManager.updateStep(.retrying, stepNumber: 1)
        default:
            break
        }
    }

    private var replyIndex: Int? {
        guard let id = streamingMessageId else { return nil }
        return messages.lastIndex { $0.id == id }
    }

    private func appendDelta(_ payload: ChatEventPayload) {
        guard let text = payload.text, !text.isEmpty else { return }
        beginReply(payload)
        guard let index = replyIndex else { return }
        if messages[index].text.isEmpty {
            liveActivityManager.updateStep(.writing, stepNumber: activeToolCalls.count + 2)
        }
        messages[index].text += text
        syncSessionPreview(sessionKey: payload.sessionKey, message: messages[index])
    }

    private func receiveFinal(_ payload: ChatEventPayload) {
        if let text = payload.text, !text.isEmpty { beginReply(payload) }
        if let index = replyIndex {
            if let text = payload.text, !text.isEmpty { messages[index].text = text }
            messages[index].inputTokens = payload.inputTokens
            messages[index].outputTokens = payload.outputTokens
            messages[index].durationMs = payload.durationMs
            messages[index].model = payload.model ?? messages[index].model
            messages[index].provider = payload.provider ?? messages[index].provider
            syncSessionPreview(sessionKey: payload.sessionKey, message: messages[index])
        }
        finishReply(success: true)
    }

    private func receiveError(_ message: String) {
        if let index = replyIndex {
            messages[index].text = message
            messages[index].role = .error
        } else {
            messages.append(ChatMessage(role: .error, text: message))
        }
        finishReply(success: false)
    }

    private func beginReply(_ payload: ChatEventPayload) {
        if let messageID = streamingMessageId,
           currentRunId == nil || payload.runId == nil || currentRunId == payload.runId {
            if currentRunId == nil, let index = messages.firstIndex(where: { $0.id == messageID }) {
                messages[index].runID = payload.runId
            }
            currentRunId = payload.runId ?? currentRunId
            return
        }
        currentRunId = payload.runId
        isStreaming = true
        if let runID = payload.runId,
           let index = messages.lastIndex(where: { $0.role == .assistant && $0.runID == runID }) {
            streamingMessageId = messages[index].id
            messages[index].isStreaming = true
            flushPendingTurnData(into: index)
        } else {
            let message = ChatMessage(
                runID: payload.runId, role: .assistant, text: "", isStreaming: true,
                provider: payload.provider, model: payload.model,
                toolCalls: pendingTurnToolCalls, thinkingText: pendingThinkingText
            )
            pendingTurnToolCalls.removeAll()
            pendingThinkingText = nil
            streamingMessageId = message.id
            messages.append(message)
        }
    }

    private func recordThinkingText(_ text: String?) {
        currentThinkingText = text
        guard let text, !text.isEmpty else { return }
        if let index = replyIndex {
            messages[index].thinkingText = text
        } else {
            pendingThinkingText = text
        }
    }

    private func recordToolCallStart(_ tool: ToolCallInfo) {
        if let index = replyIndex {
            if !messages[index].toolCalls.contains(where: { $0.id == tool.id }) {
                messages[index].toolCalls.append(tool)
            }
        } else if !pendingTurnToolCalls.contains(where: { $0.id == tool.id }) {
            pendingTurnToolCalls.append(tool)
        }
    }

    private func recordToolCallEnd(id: String?) {
        guard let id else { return }
        let now = Date()
        if let index = replyIndex,
           let toolIdx = messages[index].toolCalls.lastIndex(where: { $0.id == id }) {
            messages[index].toolCalls[toolIdx].endedAt = now
        } else if let toolIdx = pendingTurnToolCalls.lastIndex(where: { $0.id == id }) {
            pendingTurnToolCalls[toolIdx].endedAt = now
        }
    }

    private func flushPendingTurnData(into index: Int) {
        if !pendingTurnToolCalls.isEmpty {
            for tool in pendingTurnToolCalls where !messages[index].toolCalls.contains(where: { $0.id == tool.id }) {
                messages[index].toolCalls.append(tool)
            }
            pendingTurnToolCalls.removeAll()
        }
        if let thinking = pendingThinkingText {
            messages[index].thinkingText = thinking
            pendingThinkingText = nil
        }
    }

    // MARK: - Private

    private func recordUserMessage(_ text: String, runID: String?, attachmentName: String? = nil) {
        if let runID, let index = messages.lastIndex(where: { $0.role == .user && $0.runID == runID }) {
            if let attachmentName { messages[index].attachments = [attachmentName] }
            return
        }
        var message = ChatMessage(runID: runID, role: .user, text: text)
        if let attachmentName { message.attachments = [attachmentName] }
        if let runID, let index = messages.firstIndex(where: { $0.runID == runID }) {
            messages.insert(message, at: index)
        } else {
            messages.append(message)
        }
    }

    private func syncSessionPreview(sessionKey: String?, message: ChatMessage) {
        guard message.role == .assistant else { return }
        let key = sessionKey ?? currentSessionKey
        connectionStore?.sessionStore.updatePreview(
            for: key,
            preview: message.text,
            model: message.model
        )
    }
}

// MARK: - Session restoration

extension ChatStore {
    func beginSessionRestore(key: String) {
        selectionRevision = UUID()
        restoringEvents = []
        sending = false
        sessionReady = false
        historyIncomplete = false
        if currentSessionKey != key {
            liveActivityManager.dismiss()
            draftMessage = ""
            attachment = nil
            messages.removeAll()
        }
        connectionStore?.approvals.select(key, serverID: selection?.serverID)
        connectionStore?.modelStore.restoreSession(key: key, model: nil)
        currentSessionKey = key
        peekResult = nil
        resetReply()
    }

    static func needsFullHistory(_ result: [String: Any]) -> Bool {
        // Scoped relays send entry, history and replying without truncation metadata.
        // Only trust a snapshot that explicitly reports a complete transcript.
        let truncated = result["historyTruncated"] as? Bool
        let dropped = result["historyDroppedCount"] as? Int
        return (truncated == nil && dropped == nil) || truncated == true || (dropped ?? 0) > 0
    }

    func switchSession(key: String) async {
        if connectionStore?.isDemoMode == true {
            switchDemoSession(key: key)
            return
        }
        guard let wsClient = connectionStore?.wsClient else { return }
        beginSessionRestore(key: key)
        let revision = selectionRevision
        do {
            let params: [String: AnyCodable] = ["key": AnyCodable(key)]
            let response = try await wsClient.send(method: "sessions.switch", params: params)
            guard revision == selectionRevision else { return }
            guard let result = response.payload?.value as? [String: Any],
                  let history = result["history"] as? [[String: Any]] else {
                throw AuthError.serverError(0, "Missing session history")
            }
            var restored = history
            if Self.needsFullHistory(result) {
                // Show the snapshot immediately. Keep buffering events until the full read settles.
                messages = history.compactMap(ChatMessage.init(history:))
                let full = try? await wsClient.send(
                    method: "chat.history", params: ["sessionKey": AnyCodable(key)]
                )
                guard revision == selectionRevision else { return }
                if let rows = full?.payload?.value as? [[String: Any]] {
                    restored = rows
                } else {
                    historyIncomplete = true
                }
            }
            installHistory(restored, replying: result["replying"] as? Bool == true,
                           thinkingText: result["thinkingText"] as? String)
            let entry = result["entry"] as? [String: Any]
            connectionStore?.modelStore.restoreSession(
                key: key,
                model: entry?["model"] as? String,
                externalAgentKind: entry?["externalAgentKind"] as? String
                    ?? entry?["external_agent_kind"] as? String
            )
            selection?.save(key)
            sessionReady = true
            await connectionStore?.approvals.refresh()
        } catch {
            guard revision == selectionRevision else { return }
            replayRestoreEvents()
            messages.append(ChatMessage(role: .error, text: error.localizedDescription))
            logger.error("Failed to switch session: \(error.localizedDescription)")
        }
    }

    func installHistory(_ history: [[String: Any]], replying: Bool, thinkingText: String?) {
        messages = history.compactMap(ChatMessage.init(history:))
        let ended = restoringEvents?.contains {
            $0.state == .final_ || $0.state == .error || $0.state == .aborted || $0.state == .sessionCleared
        } == true
        replayRestoreEvents()
        if !replying, !isStreaming { liveActivityManager.dismiss() }
        guard replying, !ended, streamingMessageId == nil else { return }
        let reply = ChatMessage(role: .assistant, text: "", isStreaming: true)
        messages.append(reply)
        streamingMessageId = reply.id
        isStreaming = true
        currentThinkingText = currentThinkingText ?? thinkingText
    }

    // The gateway reads history before sampling replying. A completed run can appear
    // in both the snapshot and the live stream, or only in the stream.
    private func replayRestoreEvents() {
        let events = restoringEvents ?? []
        restoringEvents = nil
        guard !events.isEmpty else { return }
        let persisted = Set(messages.compactMap { $0.role == .assistant ? $0.runID : nil })
        for event in events {
            if let id = event.runId, persisted.contains(id),
               event.state == .thinking || event.state == .delta { continue }
            handleChatEvent(event)
        }
    }

    // MARK: - Peek

    func applyDemoSessionState(key: String, messages: [ChatMessage]) {
        demoReplyTask?.cancel()
        demoReplyTask = nil
        selectionRevision = UUID()
        currentSessionKey = key
        self.messages = messages
        historyIncomplete = false
        sessionReady = true
        sending = false
        isStreaming = false
        streamingMessageId = nil
        currentThinkingText = nil
        activeToolCalls.removeAll()
        draftMessage = ""
        attachment = nil
        peekResult = nil
    }

    func setDemoStreaming(_ active: Bool, messageId: UUID? = nil) {
        isStreaming = active
        streamingMessageId = messageId
    }

    func setDemoSending(_ active: Bool) {
        sending = active
    }

    func peekSession() async {
        if connectionStore?.isDemoMode == true { return }
        guard let wsClient = connectionStore?.wsClient else { return }
        let revision = selectionRevision
        do {
            let params = ["sessionKey": AnyCodable(currentSessionKey)]
            let response = try await wsClient.send(method: "chat.peek", params: params)
            guard selectionRevision == revision else { return }
            peekResult = (response.payload?.value as? [String: Any]).map(PeekResult.init)
        } catch {
            guard selectionRevision == revision else { return }
            logger.error("Failed to peek: \(error.localizedDescription)")
            peekResult = nil
        }
    }
}
