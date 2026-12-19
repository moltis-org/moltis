import AVFoundation
import Foundation
import Speech

enum VoicePhase: Equatable {
    case starting
    case listening
    case working
    case speaking
    case muted
    case failed(String)

    var label: String {
        switch self {
        case .starting:
            return "Starting microphone"
        case .listening:
            return "Listening"
        case .working:
            return "Working"
        case .speaking:
            return "Speaking"
        case .muted:
            return "Muted"
        case .failed:
            return "Voice unavailable"
        }
    }
}

@MainActor
final class VoiceSessionController: NSObject, ObservableObject {
    @Published var phase: VoicePhase = .starting
    @Published var liveTranscript = ""
    @Published var capturedNotes: [String] = []
    @Published var captureOnlyMode = false
    @Published var speakingSpokenPrefix = ""
    @Published var speakingCurrentChunk = ""
    @Published var activeToolDescription: String?
    @Published var audioLevel: Double = 0.08
    @Published var startedAt: Date?
    @Published var notice: String?

    private let audioEngine = AVAudioEngine()
    private let speechSynthesizer = AVSpeechSynthesizer()
    private var speechRecognizer: SFSpeechRecognizer?
    private var recognitionRequest: SFSpeechAudioBufferRecognitionRequest?
    private var recognitionTask: SFSpeechRecognitionTask?
    private var silenceTask: Task<Void, Never>?

    private weak var chatStore: ChatStore?
    private weak var assistantStore: AssistantStore?
    private var waitingForReplyAfterMessageId: UUID?
    private var isEnded = false

    override init() {
        super.init()
        speechSynthesizer.delegate = self
    }

    var hasCapturedContent: Bool {
        !capturedNotes.isEmpty || !liveTranscript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var combinedCapturePreview: String {
        let live = liveTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        let pieces = live.isEmpty ? capturedNotes : capturedNotes + [live]
        return pieces.joined(separator: "\n")
    }

    // MARK: - Lifecycle

    func start(chatStore: ChatStore, assistantStore: AssistantStore) async {
        self.chatStore = chatStore
        self.assistantStore = assistantStore
        isEnded = false
        startedAt = Date()
        notice = nil
        phase = .starting

        await assistantStore.setTalkMode("active")

        let speechAuthorized = await requestSpeechAuthorization()
        guard speechAuthorized else {
            phase = .failed("Enable Speech Recognition in Settings to use Voice Talk Mode.")
            return
        }

        let micAuthorized = await requestMicrophoneAuthorization()
        guard micAuthorized else {
            phase = .failed("Enable Microphone access in Settings to talk with Moltis.")
            return
        }

        let fallbackLocale = Locale(identifier: "en-US")
        speechRecognizer = SFSpeechRecognizer(locale: Locale.current)
            ?? SFSpeechRecognizer(locale: fallbackLocale)
        guard speechRecognizer?.isAvailable == true else {
            phase = .failed("On-device speech recognition is currently unavailable.")
            return
        }

        await startListening()
    }

    func startListening() async {
        guard !isEnded else { return }
        stopRecognitionEngine()
        speechSynthesizer.stopSpeaking(at: .immediate)
        notice = nil
        activeToolDescription = nil

        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(
                .playAndRecord,
                mode: .measurement,
                options: [.defaultToSpeaker, .allowBluetoothA2DP, .duckOthers]
            )
            try session.setActive(true, options: .notifyOthersOnDeactivation)

            let request = SFSpeechAudioBufferRecognitionRequest()
            request.shouldReportPartialResults = true
            recognitionRequest = request

            let inputNode = audioEngine.inputNode
            let format = inputNode.outputFormat(forBus: 0)
            inputNode.removeTap(onBus: 0)
            inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self] buffer, _ in
                request.append(buffer)
                let level = Self.computeLevel(buffer: buffer)
                Task { @MainActor [weak self] in
                    guard let self, self.phase == .listening else { return }
                    self.audioLevel = self.audioLevel * 0.65 + level * 0.35
                }
            }

            audioEngine.prepare()
            try audioEngine.start()
            phase = .listening

            recognitionTask = speechRecognizer?.recognitionTask(with: request) { [weak self] result, error in
                Task { @MainActor [weak self] in
                    guard let self, !self.isEnded else { return }
                    if let result {
                        self.liveTranscript = result.bestTranscription.formattedString
                        self.scheduleSilenceAutoCommit()
                        if result.isFinal {
                            await self.commitLiveTranscript()
                        }
                    }
                    if let error, self.phase == .listening {
                        self.notice = error.localizedDescription
                    }
                }
            }
        } catch {
            phase = .failed("Microphone could not start: \(error.localizedDescription)")
        }
    }

    func toggleMute() async {
        switch phase {
        case .listening, .starting:
            stopRecognitionEngine()
            audioLevel = 0.04
            phase = .muted
        case .muted:
            await startListening()
        default:
            break
        }
    }

    func submitNow() async {
        silenceTask?.cancel()
        if captureOnlyMode {
            await sendCapturedNotesAndSummarize()
        } else {
            await sendTextToChat(liveTranscript)
        }
    }

    func sendCapturedNotesAndSummarize() async {
        silenceTask?.cancel()
        let live = liveTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        if !live.isEmpty {
            capturedNotes.append(live)
            liveTranscript = ""
        }
        guard !capturedNotes.isEmpty else { return }
        let bullets = capturedNotes.map { "- \($0)" }.joined(separator: "\n")
        capturedNotes.removeAll()
        let prompt = "Summarize and organize these captured voice notes:\n\n\(bullets)"
        await sendTextToChat(prompt)
    }

    func interrupt() async {
        silenceTask?.cancel()
        if phase == .working {
            await chatStore?.abortGeneration()
        }
        speechSynthesizer.stopSpeaking(at: .immediate)
        speakingSpokenPrefix = ""
        speakingCurrentChunk = ""
        waitingForReplyAfterMessageId = nil
        await startListening()
    }

    func handleChatStateChange(
        isStreaming: Bool,
        messages: [ChatMessage],
        activeToolCalls: [ToolCallInfo]
    ) {
        guard phase == .working else { return }
        activeToolDescription = activeToolCalls.first?.name

        guard !isStreaming else { return }
        guard let latestAssistant = messages.last(where: { $0.role == .assistant && !$0.text.isEmpty }) else {
            return
        }
        if let previousId = waitingForReplyAfterMessageId, latestAssistant.id == previousId {
            return
        }
        waitingForReplyAfterMessageId = latestAssistant.id
        speakReply(latestAssistant.text)
    }

    func end() async {
        isEnded = true
        silenceTask?.cancel()
        stopRecognitionEngine()
        speechSynthesizer.stopSpeaking(at: .immediate)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        await assistantStore?.setTalkMode("off")
    }
}

// MARK: - Private speech helpers

private extension VoiceSessionController {
    func scheduleSilenceAutoCommit() {
        silenceTask?.cancel()
        let current = liveTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !current.isEmpty else { return }
        silenceTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(1800))
            guard !Task.isCancelled, let self, self.phase == .listening else { return }
            await self.commitLiveTranscript()
        }
    }

    func commitLiveTranscript() async {
        let trimmed = liveTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        if captureOnlyMode {
            capturedNotes.append(trimmed)
            liveTranscript = ""
            await startListening()
        } else {
            await sendTextToChat(trimmed)
        }
    }

    func sendTextToChat(_ rawText: String) async {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let chatStore else { return }

        stopRecognitionEngine()
        liveTranscript = trimmed
        waitingForReplyAfterMessageId = chatStore.messages.last(where: { $0.role == .assistant })?.id
        phase = .working
        audioLevel = 0.22

        chatStore.draftMessage = trimmed
        await chatStore.sendMessage()

        if !chatStore.isStreaming, let lastError = chatStore.messages.last, lastError.role == .error {
            notice = lastError.text
            await startListening()
        }
    }

    func speakReply(_ rawReply: String) {
        let cleaned = Self.stripMarkdownForSpeech(rawReply)
        guard !cleaned.isEmpty else {
            Task { await startListening() }
            return
        }

        stopRecognitionEngine()
        speakingSpokenPrefix = ""
        speakingCurrentChunk = cleaned
        phase = .speaking
        audioLevel = 0.85

        do {
            let session = AVAudioSession.sharedInstance()
            try session.setCategory(.playback, mode: .spokenAudio, options: [.duckOthers])
            try session.setActive(true)
        } catch {
            notice = error.localizedDescription
        }

        let utterance = AVSpeechUtterance(string: cleaned)
        utterance.rate = AVSpeechUtteranceDefaultSpeechRate
        utterance.voice = AVSpeechSynthesisVoice(language: Locale.current.identifier)
            ?? AVSpeechSynthesisVoice(language: "en-US")
        speechSynthesizer.speak(utterance)
    }

    func stopRecognitionEngine() {
        silenceTask?.cancel()
        silenceTask = nil
        if audioEngine.isRunning {
            audioEngine.stop()
        }
        audioEngine.inputNode.removeTap(onBus: 0)
        recognitionRequest?.endAudio()
        recognitionRequest = nil
        recognitionTask?.cancel()
        recognitionTask = nil
    }

    func requestSpeechAuthorization() async -> Bool {
        await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { status in
                continuation.resume(returning: status == .authorized)
            }
        }
    }

    func requestMicrophoneAuthorization() async -> Bool {
        await AVAudioApplication.requestRecordPermission()
    }

    nonisolated static func computeLevel(buffer: AVAudioPCMBuffer) -> Double {
        guard let channelData = buffer.floatChannelData?[0] else { return 0.08 }
        let frameCount = Int(buffer.frameLength)
        guard frameCount > 0 else { return 0.08 }
        var sumSquares: Float = 0
        for idx in 0..<frameCount {
            let sample = channelData[idx]
            sumSquares += sample * sample
        }
        let rms = sqrt(sumSquares / Float(frameCount))
        return min(1.0, max(0.08, Double(rms) * 8.5))
    }
}

extension VoiceSessionController {
    static func stripMarkdownForSpeech(_ text: String) -> String {
        let withoutCode = text.replacingOccurrences(
            of: "```[\\s\\S]*?```",
            with: "Code block omitted.",
            options: .regularExpression
        )
        let withoutSymbols = withoutCode
            .replacingOccurrences(of: "[#*_`>]+", with: "", options: .regularExpression)
            .replacingOccurrences(of: "\\[([^\\]]+)\\]\\([^\\)]+\\)", with: "$1", options: .regularExpression)
        return withoutSymbols.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

extension VoiceSessionController: AVSpeechSynthesizerDelegate {
    nonisolated func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        willSpeakRangeOfSpeechString characterRange: NSRange,
        utterance: AVSpeechUtterance
    ) {
        let nsText = utterance.speechString as NSString
        guard characterRange.location != NSNotFound,
              characterRange.location + characterRange.length <= nsText.length else { return }
        let prefix = nsText.substring(to: characterRange.location)
        let remaining = nsText.substring(from: characterRange.location)
        Task { @MainActor [weak self] in
            self?.speakingSpokenPrefix = String(prefix.suffix(140))
            self?.speakingCurrentChunk = String(remaining.prefix(200))
        }
    }

    nonisolated func speechSynthesizer(
        _ synthesizer: AVSpeechSynthesizer,
        didFinish utterance: AVSpeechUtterance
    ) {
        Task { @MainActor [weak self] in
            guard let self, !self.isEnded, self.phase == .speaking else { return }
            self.liveTranscript = ""
            await self.startListening()
        }
    }
}
