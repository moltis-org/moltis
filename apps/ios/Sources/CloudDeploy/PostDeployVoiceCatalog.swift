import Foundation

// MARK: - Voice Provider Catalog

enum OnboardingVoiceKind: String, CaseIterable, Identifiable, Sendable {
    case tts
    case stt

    var id: String { rawValue }

    var title: String {
        switch self {
        case .tts: "Text-to-Speech"
        case .stt: "Speech-to-Text"
        }
    }
}

struct OnboardingVoiceProvider: Identifiable, Equatable, Sendable {
    let id: String
    let kind: OnboardingVoiceKind
    let displayName: String
    let description: String
    let isCloud: Bool
    let icon: OnboardingBrandIconSpec
    let placeholder: String
    let keyURL: String?
    let keyURLLabel: String?
    let hint: String?
    let supportsBaseURL: Bool
    let counterpartID: String?

    init(
        id: String,
        kind: OnboardingVoiceKind,
        displayName: String,
        description: String,
        isCloud: Bool = true,
        icon: OnboardingBrandIconSpec,
        placeholder: String = "API key",
        keyURL: String? = nil,
        keyURLLabel: String? = nil,
        hint: String? = nil,
        supportsBaseURL: Bool = false,
        counterpartID: String? = nil
    ) {
        self.id = id
        self.kind = kind
        self.displayName = displayName
        self.description = description
        self.isCloud = isCloud
        self.icon = icon
        self.placeholder = placeholder
        self.keyURL = keyURL
        self.keyURLLabel = keyURLLabel
        self.hint = hint
        self.supportsBaseURL = supportsBaseURL
        self.counterpartID = counterpartID
    }
}

extension PostDeployOnboardingCatalog {
    static let ttsProviders: [OnboardingVoiceProvider] = [
        OnboardingVoiceProvider(
            id: "elevenlabs",
            kind: .tts,
            displayName: "ElevenLabs",
            description: "Lowest latency (~75ms), natural voices. Same key enables Scribe STT.",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-elevenlabs",
                fallbackSymbol: "waveform",
                hexColor: 0x18181B
            ),
            placeholder: "xi_…",
            keyURL: "https://elevenlabs.io/app/settings/api-keys",
            keyURLLabel: "elevenlabs.io",
            hint: "Also enables ElevenLabs Scribe for speech-to-text.",
            counterpartID: "elevenlabs-stt"
        ),
        OnboardingVoiceProvider(
            id: "openai-tts",
            kind: .tts,
            displayName: "OpenAI TTS",
            description: "High quality voices; shares API key with OpenAI & Whisper.",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-openai",
                fallbackSymbol: "speaker.wave.2.fill",
                hexColor: 0x10A37F
            ),
            placeholder: "sk-…",
            keyURL: "https://platform.openai.com/api-keys",
            keyURLLabel: "platform.openai.com",
            supportsBaseURL: true
        ),
        OnboardingVoiceProvider(
            id: "google-tts",
            kind: .tts,
            displayName: "Google Cloud TTS",
            description: "220+ voices, 40+ languages, WaveNet & Neural2.",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-google",
                fallbackSymbol: "speaker.wave.3.fill",
                hexColor: 0x4285F4
            ),
            placeholder: "Google Cloud API key",
            keyURL: "https://console.cloud.google.com/apis/credentials",
            keyURLLabel: "console.cloud.google.com",
            counterpartID: "google"
        ),
        OnboardingVoiceProvider(
            id: "piper",
            kind: .tts,
            displayName: "Piper (Self-Hosted)",
            description: "Fast local neural TTS, no cloud key required.",
            isCloud: false,
            icon: OnboardingBrandIconSpec(assetName: nil, fallbackSymbol: "cpu", hexColor: 0x0D9488)
        ),
        OnboardingVoiceProvider(
            id: "coqui",
            kind: .tts,
            displayName: "Coqui TTS (Self-Hosted)",
            description: "Open-source deep-learning TTS server.",
            isCloud: false,
            icon: OnboardingBrandIconSpec(assetName: nil, fallbackSymbol: "server.rack", hexColor: 0x6366F1),
            supportsBaseURL: true
        )
    ]

    static let sttProviders: [OnboardingVoiceProvider] = [
        OnboardingVoiceProvider(
            id: "whisper",
            kind: .stt,
            displayName: "OpenAI Whisper",
            description: "Accurate multi-language transcription; shares OpenAI API key.",
            icon: OnboardingBrandIconSpec(assetName: "brand-openai", fallbackSymbol: "mic.fill", hexColor: 0x10A37F),
            placeholder: "sk-…",
            keyURL: "https://platform.openai.com/api-keys",
            keyURLLabel: "platform.openai.com",
            supportsBaseURL: true
        ),
        OnboardingVoiceProvider(
            id: "elevenlabs-stt",
            kind: .stt,
            displayName: "ElevenLabs Scribe",
            description: "90+ languages with word timestamps. Shares ElevenLabs key.",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-elevenlabs",
                fallbackSymbol: "mic.fill",
                hexColor: 0x18181B
            ),
            placeholder: "xi_…",
            keyURL: "https://elevenlabs.io/app/settings/api-keys",
            keyURLLabel: "elevenlabs.io",
            hint: "Uses the same API key as ElevenLabs TTS.",
            counterpartID: "elevenlabs"
        ),
        OnboardingVoiceProvider(
            id: "groq",
            kind: .stt,
            displayName: "Groq Whisper",
            description: "Ultra-fast Whisper inference on Groq hardware.",
            icon: OnboardingBrandIconSpec(assetName: "brand-groq", fallbackSymbol: "bolt.fill", hexColor: 0xF55036),
            placeholder: "gsk_…",
            keyURL: "https://console.groq.com/keys",
            keyURLLabel: "console.groq.com"
        ),
        OnboardingVoiceProvider(
            id: "deepgram",
            kind: .stt,
            displayName: "Deepgram Nova-3",
            description: "Fast and accurate speech recognition with Nova-3.",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-deepgram",
                fallbackSymbol: "waveform.path.ecg",
                hexColor: 0x13EF93
            ),
            placeholder: "Deepgram API key",
            keyURL: "https://console.deepgram.com/api-keys",
            keyURLLabel: "console.deepgram.com"
        ),
        OnboardingVoiceProvider(
            id: "google",
            kind: .stt,
            displayName: "Google Speech-to-Text",
            description: "125+ languages via Google Cloud Speech.",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-google",
                fallbackSymbol: "mic.badge.plus",
                hexColor: 0x4285F4
            ),
            placeholder: "Google Cloud API key",
            keyURL: "https://console.cloud.google.com/apis/credentials",
            keyURLLabel: "console.cloud.google.com",
            counterpartID: "google-tts"
        ),
        OnboardingVoiceProvider(
            id: "mistral",
            kind: .stt,
            displayName: "Mistral Voxtral",
            description: "Fast Voxtral transcription with 13-language support.",
            icon: OnboardingBrandIconSpec(assetName: "brand-mistral", fallbackSymbol: "waveform", hexColor: 0xFA520F),
            placeholder: "Mistral API key",
            keyURL: "https://console.mistral.ai/api-keys/",
            keyURLLabel: "console.mistral.ai"
        ),
        OnboardingVoiceProvider(
            id: "whisper-local",
            kind: .stt,
            displayName: "Whisper Local Server",
            description: "OpenAI-compatible server (faster-whisper, whisper.cpp, LocalAI).",
            isCloud: false,
            icon: OnboardingBrandIconSpec(assetName: nil, fallbackSymbol: "server.rack", hexColor: 0x0EA5E9),
            supportsBaseURL: true
        ),
        OnboardingVoiceProvider(
            id: "whisper-cli",
            kind: .stt,
            displayName: "Whisper CLI",
            description: "Local offline transcription via whisper-cli binary.",
            isCloud: false,
            icon: OnboardingBrandIconSpec(assetName: nil, fallbackSymbol: "terminal", hexColor: 0x64748B)
        ),
        OnboardingVoiceProvider(
            id: "sherpa-onnx",
            kind: .stt,
            displayName: "Sherpa ONNX",
            description: "Local offline speech recognition via ONNX runtime.",
            isCloud: false,
            icon: OnboardingBrandIconSpec(assetName: nil, fallbackSymbol: "cpu", hexColor: 0x8B5CF6)
        ),
        OnboardingVoiceProvider(
            id: "voxtral-local",
            kind: .stt,
            displayName: "Voxtral Local (vLLM)",
            description: "Run Mistral Voxtral locally via vLLM server.",
            isCloud: false,
            icon: OnboardingBrandIconSpec(assetName: "brand-mistral", fallbackSymbol: "cpu", hexColor: 0xFA520F),
            supportsBaseURL: true
        )
    ]
}
