import SwiftUI

extension PostDeployOnboardingCatalog {
    static let moreAPIKeyProviders: [OnboardingLLMProvider] = [
        OnboardingLLMProvider(
            id: "groq",
            displayName: "Groq",
            subtitle: "Ultra-fast LPU inference",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-groq", fallbackSymbol: "bolt.fill", hexColor: 0xF55036),
            placeholder: "gsk_…",
            keyURL: "https://console.groq.com/keys",
            keyURLLabel: "Groq Console",
            defaultBaseURL: "https://api.groq.com/openai/v1"
        ),
        OnboardingLLMProvider(
            id: "xai",
            displayName: "xAI (Grok)",
            subtitle: "Grok reasoning & vision models",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-xai", fallbackSymbol: "xmark", hexColor: 0x18181B),
            placeholder: "xai-…",
            keyURL: "https://console.x.ai/",
            keyURLLabel: "xAI Console",
            defaultBaseURL: "https://api.x.ai/v1"
        ),
        OnboardingLLMProvider(
            id: "deepseek",
            displayName: "DeepSeek",
            subtitle: "DeepSeek R1 & V3",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-deepseek",
                fallbackSymbol: "water.waves",
                hexColor: 0x4D6BFE
            ),
            placeholder: "sk-…",
            keyURL: "https://platform.deepseek.com/api_keys",
            keyURLLabel: "DeepSeek Platform",
            defaultBaseURL: "https://api.deepseek.com"
        ),
        OnboardingLLMProvider(
            id: "mistral",
            displayName: "Mistral",
            subtitle: "Mistral Large, Codestral & Pixtral",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-mistral",
                fallbackSymbol: "square.grid.3x3.fill",
                hexColor: 0xFA520F
            ),
            placeholder: "Mistral API key",
            keyURL: "https://console.mistral.ai/api-keys/",
            keyURLLabel: "Mistral Console",
            defaultBaseURL: "https://api.mistral.ai/v1",
            supportsBaseURL: true
        ),
        OnboardingLLMProvider(
            id: "fireworks",
            displayName: "Fireworks",
            subtitle: "Fast serverless open-weight models",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-fireworks", fallbackSymbol: "rays", hexColor: 0x7C3AED),
            placeholder: "fw_…",
            keyURL: "https://fireworks.ai/account/api-keys",
            keyURLLabel: "Fireworks AI",
            defaultBaseURL: "https://api.fireworks.ai/inference/v1"
        ),
        OnboardingLLMProvider(
            id: "cerebras",
            displayName: "Cerebras",
            subtitle: "Wafer-scale high-throughput inference",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-cerebras", fallbackSymbol: "cpu.fill", hexColor: 0xE11D48),
            placeholder: "csk-…",
            keyURL: "https://cloud.cerebras.ai/",
            keyURLLabel: "Cerebras Cloud",
            defaultBaseURL: "https://api.cerebras.ai/v1",
            supportsBaseURL: true
        ),
        OnboardingLLMProvider(
            id: "minimax",
            displayName: "MiniMax",
            subtitle: "MiniMax reasoning & agent models",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-minimax", fallbackSymbol: "waveform", hexColor: 0xEC4899),
            placeholder: "MiniMax API key",
            keyURL: "https://www.minimax.io/platform",
            keyURLLabel: "MiniMax Platform",
            defaultBaseURL: "https://api.minimax.io/v1",
            supportsBaseURL: true
        ),
        OnboardingLLMProvider(
            id: "moonshot",
            displayName: "Moonshot",
            subtitle: "Kimi K2 & long-context models",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-moonshot", fallbackSymbol: "moon.fill", hexColor: 0x4F46E5),
            placeholder: "sk-…",
            keyURL: "https://platform.kimi.ai/console/api-keys",
            keyURLLabel: "Kimi Platform",
            defaultBaseURL: "https://api.moonshot.ai/v1",
            supportsBaseURL: true
        ),
        OnboardingLLMProvider(
            id: "zai",
            displayName: "Z.AI",
            subtitle: "GLM general models",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-zai", fallbackSymbol: "z.square.fill", hexColor: 0x2563EB),
            placeholder: "Z.AI API key",
            keyURL: "https://z.ai/",
            keyURLLabel: "Z.AI Portal",
            defaultBaseURL: "https://api.z.ai/api/paas/v4"
        ),
        OnboardingLLMProvider(
            id: "zai-code",
            displayName: "Z.AI (Coding Plan)",
            subtitle: "GLM Coding Plan endpoint",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-zai",
                fallbackSymbol: "chevron.left.forwardslash.chevron.right",
                hexColor: 0x1D4ED8
            ),
            placeholder: "Z.AI Coding API key",
            keyURL: "https://z.ai/",
            keyURLLabel: "Z.AI Coding Plan",
            defaultBaseURL: "https://api.z.ai/api/coding/paas/v4"
        ),
        OnboardingLLMProvider(
            id: "kimi-code",
            displayName: "Kimi Code (API Key)",
            subtitle: "Dedicated Kimi coding endpoint",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-moonshot",
                fallbackSymbol: "moon.stars.fill",
                hexColor: 0x7C3AED
            ),
            placeholder: "sk-kimi-…",
            keyURL: "https://www.kimi.com/code/console",
            keyURLLabel: "Kimi Code Console",
            defaultBaseURL: "https://api.kimi.com/coding/v1"
        ),
        OnboardingLLMProvider(
            id: "venice",
            displayName: "Venice",
            subtitle: "Private, uncensored inference (BYOM)",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-venice",
                fallbackSymbol: "shield.lefthalf.filled",
                hexColor: 0x0EA5E9
            ),
            placeholder: "Venice API key",
            keyURL: "https://venice.ai/settings/api-keys",
            keyURLLabel: "Venice Settings",
            defaultBaseURL: "https://api.venice.ai/api/v1",
            supportsBaseURL: true,
            requiresModel: true
        ),
        OnboardingLLMProvider(
            id: "nearai",
            displayName: "NEAR AI Cloud",
            subtitle: "Private verifiable cloud inference",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-nearai", fallbackSymbol: "network", hexColor: 0x00C08B),
            placeholder: "NEAR AI API key",
            keyURL: "https://cloud.near.ai",
            keyURLLabel: "NEAR AI Cloud",
            defaultBaseURL: "https://cloud-api.near.ai/v1",
            supportsBaseURL: true
        ),
        OnboardingLLMProvider(
            id: "opencode-zen",
            displayName: "OpenCode Zen",
            subtitle: "Curated coding models gateway",
            category: .moreAPIKey,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-opencode",
                fallbackSymbol: "terminal.fill",
                hexColor: 0x111827
            ),
            placeholder: "OpenCode Zen API key",
            keyURL: "https://opencode.ai/zen",
            keyURLLabel: "OpenCode Zen",
            defaultBaseURL: "https://opencode.ai/zen/v1"
        )
    ]
}

/// Core cloud LLM provider enum shared with Settings provider key entry.
enum CloudProviderOption: String, CaseIterable, Identifiable {
    case anthropic
    case openai
    case openrouter
    case gemini

    var id: String { rawValue }

    var title: String {
        switch self {
        case .anthropic: "Anthropic"
        case .openai: "OpenAI"
        case .openrouter: "OpenRouter"
        case .gemini: "Google Gemini"
        }
    }

    var subtitle: String {
        switch self {
        case .anthropic: "Claude Sonnet & Opus"
        case .openai: "GPT-4o & o3 reasoning"
        case .openrouter: "100+ models with one key"
        case .gemini: "Gemini 2.5 Pro & Flash"
        }
    }

    var placeholder: String {
        switch self {
        case .anthropic: "sk-ant-…"
        case .openai: "sk-…"
        case .openrouter: "sk-or-…"
        case .gemini: "AIza…"
        }
    }

    var tint: Color {
        switch self {
        case .anthropic: MoltisTokens.Brand.accent
        case .openai: MoltisTokens.Status.idle
        case .openrouter: .purple
        case .gemini: MoltisTokens.Brand.digitalOcean
        }
    }
}
