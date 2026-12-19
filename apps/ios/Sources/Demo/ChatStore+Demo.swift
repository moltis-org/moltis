import Foundation

extension ChatStore {
    private struct DemoReplyJob {
        let chunks: [String]
        let fullText: String
        let replyId: UUID
        let sessionKey: String
        let modelId: String
        let revision: UUID
    }

    func seedDemo(transcripts: [String: [ChatMessage]]) {
        demoTranscripts = transcripts
        switchDemoSession(key: "main")
    }

    func switchDemoSession(key: String) {
        if isStreaming || demoReplyTask != nil {
            abortDemoGeneration()
        } else if !messages.isEmpty {
            demoTranscripts[currentSessionKey] = messages
        }
        let restored = demoTranscripts[key] ?? []
        applyDemoSessionState(key: key, messages: restored)
        connectionStore?.sessionStore.markSessionRead(key)
        let sessionModel = connectionStore?.sessionStore.sessions
            .first(where: { $0.key == key })?.model
            ?? DemoFixtures.defaultModelId
        connectionStore?.modelStore.restoreSession(key: key, model: sessionModel)
    }

    func sendDemoMessage() async {
        let trimmed = draftMessage.trimmingCharacters(in: .whitespacesAndNewlines)
        let file = attachment
        guard sessionReady, !sending, !trimmed.isEmpty || file != nil else { return }

        let key = currentSessionKey
        let revision = selectionRevision
        let promptText = trimmed.isEmpty ? "Sent attachment" : trimmed
        draftMessage = ""
        attachment = nil

        var userMessage = ChatMessage(role: .user, text: promptText)
        if let file { userMessage.attachments = [file.name] }
        messages.append(userMessage)
        demoTranscripts[key] = messages

        let modelId = connectionStore?.modelStore.selectedModelId ?? DemoFixtures.defaultModelId
        let modelInfo = connectionStore?.modelStore.models.first { $0.id == modelId }
        connectionStore?.sessionStore.recordDemoActivity(
            for: key, preview: promptText, model: modelId,
            messageCount: messages.count, titleIfDefault: promptText
        )

        let replyText = DemoReplyGenerator.reply(for: promptText, modelName: modelInfo?.name ?? modelId)
        let replyMessage = ChatMessage(
            role: .assistant, text: "", isStreaming: true,
            provider: modelInfo?.provider ?? "Demo", model: modelId
        )
        messages.append(replyMessage)
        setDemoSending(true)
        setDemoStreaming(true, messageId: replyMessage.id)

        let job = DemoReplyJob(
            chunks: Self.demoChunks(for: replyText), fullText: replyText,
            replyId: replyMessage.id, sessionKey: key, modelId: modelId, revision: revision
        )
        demoReplyTask?.cancel()
        demoReplyTask = Task { @MainActor [weak self] in
            await self?.streamDemoReply(job)
        }
    }

    func abortDemoGeneration() {
        demoReplyTask?.cancel()
        demoReplyTask = nil
        if let replyId = streamingMessageId,
           let idx = messages.lastIndex(where: { $0.id == replyId }) {
            messages[idx].isStreaming = false
            if messages[idx].text.isEmpty {
                messages.remove(at: idx)
            }
        }
        setDemoStreaming(false, messageId: nil)
        setDemoSending(false)
        demoTranscripts[currentSessionKey] = messages
    }

    func compactDemoSession() {
        guard sessionReady else { return }
        messages.append(
            ChatMessage(role: .system, text: "Conversation context compacted (Demo Mode).")
        )
        demoTranscripts[currentSessionKey] = messages
    }

    func clearDemoSession() {
        guard sessionReady else { return }
        abortDemoGeneration()
        messages.removeAll()
        demoTranscripts[currentSessionKey] = []
        connectionStore?.sessionStore.recordDemoActivity(
            for: currentSessionKey,
            preview: nil,
            model: nil,
            messageCount: 0,
            titleIfDefault: nil
        )
    }

    // MARK: - Helpers

    private func streamDemoReply(_ job: DemoReplyJob) async {
        for chunk in job.chunks {
            try? await Task.sleep(for: .milliseconds(24))
            guard !Task.isCancelled, selectionRevision == job.revision else { return }
            guard let idx = messages.lastIndex(where: { $0.id == job.replyId }) else { return }
            messages[idx].text += chunk
        }
        guard !Task.isCancelled, selectionRevision == job.revision else { return }
        if let idx = messages.lastIndex(where: { $0.id == job.replyId }) {
            messages[idx].text = job.fullText
            messages[idx].isStreaming = false
            messages[idx].inputTokens = max(120, job.fullText.count * 2)
            messages[idx].outputTokens = max(48, job.fullText.count / 3)
            messages[idx].durationMs = 340
        }
        setDemoStreaming(false, messageId: nil)
        setDemoSending(false)
        demoReplyTask = nil
        demoTranscripts[job.sessionKey] = messages
        connectionStore?.sessionStore.recordDemoActivity(
            for: job.sessionKey,
            preview: job.fullText,
            model: job.modelId,
            messageCount: messages.count,
            titleIfDefault: nil
        )
    }

    private static func demoChunks(for text: String) -> [String] {
        let words = text.split(separator: " ", omittingEmptySubsequences: false)
        guard !words.isEmpty else { return [text] }
        let strideSize = max(3, words.count / 10)
        var chunks: [String] = []
        var idx = 0
        while idx < words.count {
            let end = min(idx + strideSize, words.count)
            let piece = words[idx..<end].joined(separator: " ")
            chunks.append(end < words.count ? piece + " " : piece)
            idx = end
        }
        return chunks
    }
}
