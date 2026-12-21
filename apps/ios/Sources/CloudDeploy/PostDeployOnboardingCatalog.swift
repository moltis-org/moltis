import Foundation
import SwiftUI

// MARK: - Brand Icon Spec

/// Vector brand asset + tint used for providers, voice services, and channels.
struct OnboardingBrandIconSpec: Equatable, Sendable {
    let assetName: String?
    let fallbackSymbol: String
    let hexColor: UInt32

    var color: Color { MoltisTokens.rgb(hexColor) }
}

// MARK: - Language Model Provider Catalog

enum OnboardingProviderCategory: String, CaseIterable, Sendable {
    case membership
    case popularAPIKey
    case moreAPIKey
}

enum OnboardingProviderAuthMode: String, Equatable, Sendable {
    case oauthDeviceFlow
    case oauthBrowser
    case copilotEnterprise
    case apiKey
}

struct OnboardingLLMProvider: Identifiable, Equatable, Sendable {
    let id: String
    let serverProviderID: String
    let displayName: String
    let subtitle: String
    let category: OnboardingProviderCategory
    let authMode: OnboardingProviderAuthMode
    let icon: OnboardingBrandIconSpec
    let placeholder: String
    let keyURL: String?
    let keyURLLabel: String?
    let defaultBaseURL: String?
    let supportsBaseURL: Bool
    let requiresModel: Bool

    init(
        id: String,
        serverProviderID: String? = nil,
        displayName: String,
        subtitle: String,
        category: OnboardingProviderCategory,
        authMode: OnboardingProviderAuthMode = .apiKey,
        icon: OnboardingBrandIconSpec,
        placeholder: String = "API key",
        keyURL: String? = nil,
        keyURLLabel: String? = nil,
        defaultBaseURL: String? = nil,
        supportsBaseURL: Bool = false,
        requiresModel: Bool = false
    ) {
        self.id = id
        self.serverProviderID = serverProviderID ?? id
        self.displayName = displayName
        self.subtitle = subtitle
        self.category = category
        self.authMode = authMode
        self.icon = icon
        self.placeholder = placeholder
        self.keyURL = keyURL
        self.keyURLLabel = keyURLLabel
        self.defaultBaseURL = defaultBaseURL
        self.supportsBaseURL = supportsBaseURL
        self.requiresModel = requiresModel
    }
}

struct OnboardingACPAgent: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let subtitle: String
    let icon: OnboardingBrandIconSpec
    var installed: Bool
}

// MARK: - Static LLM & Identity Catalog

enum PostDeployOnboardingCatalog {
    static let emojiPresets = ["🤖", "✨", "🦊", "🦉", "⚡️", "🧠", "🛸", "🐙"]

    static let themePresets = [
        "Direct & concise",
        "Warm & friendly",
        "Wise owl",
        "Witty robot"
    ]

    static let membershipProviders: [OnboardingLLMProvider] = [
        OnboardingLLMProvider(
            id: "github-copilot",
            displayName: "GitHub Copilot",
            subtitle: "Sign in with GitHub device code — no API key needed",
            category: .membership,
            authMode: .oauthDeviceFlow,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-github-copilot",
                fallbackSymbol: "person.badge.key.fill",
                hexColor: 0x24292F
            )
        ),
        OnboardingLLMProvider(
            id: "github-copilot-enterprise",
            serverProviderID: "github-copilot",
            displayName: "GitHub Copilot Enterprise",
            subtitle: "GHE Cloud / Enterprise Copilot or custom proxy endpoint",
            category: .membership,
            authMode: .copilotEnterprise,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-github-copilot",
                fallbackSymbol: "building.2.fill",
                hexColor: 0x1F6FEB
            ),
            placeholder: "ghu_… or PAT / Enterprise token",
            defaultBaseURL: "https://copilot-api.example.ghe.com/v1",
            supportsBaseURL: true
        ),
        OnboardingLLMProvider(
            id: "openai-codex",
            displayName: "OpenAI Codex (ChatGPT)",
            subtitle: "Sign in with your ChatGPT Plus / Pro membership",
            category: .membership,
            authMode: .oauthBrowser,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-openai",
                fallbackSymbol: "sparkles",
                hexColor: 0x10A37F
            )
        ),
        OnboardingLLMProvider(
            id: "kimi-code-oauth",
            serverProviderID: "kimi-code",
            displayName: "Kimi Code Membership",
            subtitle: "Sign in with Kimi Code device authorization",
            category: .membership,
            authMode: .oauthDeviceFlow,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-moonshot",
                fallbackSymbol: "moon.stars.fill",
                hexColor: 0x6366F1
            )
        )
    ]

    static let popularAPIKeyProviders: [OnboardingLLMProvider] = [
        OnboardingLLMProvider(
            id: "anthropic",
            displayName: "Anthropic",
            subtitle: "Claude Sonnet 4 & Opus",
            category: .popularAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-anthropic", fallbackSymbol: "sparkles", hexColor: 0xD97757),
            placeholder: "sk-ant-…",
            keyURL: "https://console.anthropic.com/settings/keys",
            keyURLLabel: "Anthropic Console",
            defaultBaseURL: "https://api.anthropic.com"
        ),
        OnboardingLLMProvider(
            id: "openai",
            displayName: "OpenAI",
            subtitle: "GPT-5, GPT-4o & o3 reasoning",
            category: .popularAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-openai", fallbackSymbol: "cpu", hexColor: 0x10A37F),
            placeholder: "sk-…",
            keyURL: "https://platform.openai.com/api-keys",
            keyURLLabel: "OpenAI Platform",
            defaultBaseURL: "https://api.openai.com/v1",
            supportsBaseURL: true
        ),
        OnboardingLLMProvider(
            id: "gemini",
            displayName: "Google Gemini",
            subtitle: "Gemini 2.5 Pro & Flash",
            category: .popularAPIKey,
            icon: OnboardingBrandIconSpec(assetName: "brand-gemini", fallbackSymbol: "sparkle", hexColor: 0x4285F4),
            placeholder: "AIza…",
            keyURL: "https://aistudio.google.com/app/apikey",
            keyURLLabel: "Google AI Studio",
            defaultBaseURL: "https://generativelanguage.googleapis.com/v1beta/openai"
        ),
        OnboardingLLMProvider(
            id: "openrouter",
            displayName: "OpenRouter",
            subtitle: "100+ models with one API key",
            category: .popularAPIKey,
            icon: OnboardingBrandIconSpec(
                assetName: "brand-openrouter",
                fallbackSymbol: "arrow.triangle.branch",
                hexColor: 0x6366F1
            ),
            placeholder: "sk-or-…",
            keyURL: "https://openrouter.ai/settings/keys",
            keyURLLabel: "OpenRouter Settings",
            defaultBaseURL: "https://openrouter.ai/api/v1",
            supportsBaseURL: true
        )
    ]

    static var allLLMProviders: [OnboardingLLMProvider] {
        membershipProviders + popularAPIKeyProviders + moreAPIKeyProviders
    }

    static let defaultACPAgents: [OnboardingACPAgent] = [
        OnboardingACPAgent(
            id: "claude",
            name: "Claude Code",
            subtitle: "Anthropic ACP coding agent",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-anthropic",
                fallbackSymbol: "terminal.fill",
                hexColor: 0xD97757
            ),
            installed: false
        ),
        OnboardingACPAgent(
            id: "codex",
            name: "Codex CLI",
            subtitle: "OpenAI ACP coding agent",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-openai",
                fallbackSymbol: "terminal.fill",
                hexColor: 0x10A37F
            ),
            installed: false
        ),
        OnboardingACPAgent(
            id: "gemini",
            name: "Gemini CLI",
            subtitle: "Google ACP coding agent",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-gemini",
                fallbackSymbol: "terminal.fill",
                hexColor: 0x4285F4
            ),
            installed: false
        ),
        OnboardingACPAgent(
            id: "opencode",
            name: "OpenCode",
            subtitle: "Open-source ACP coding agent",
            icon: OnboardingBrandIconSpec(
                assetName: "brand-opencode",
                fallbackSymbol: "terminal.fill",
                hexColor: 0x111827
            ),
            installed: false
        )
    ]

    static func iconForACPAgent(kind: String) -> OnboardingBrandIconSpec {
        let lower = kind.lowercased()
        if lower.contains("claude") {
            return OnboardingBrandIconSpec(
                assetName: "brand-anthropic",
                fallbackSymbol: "terminal.fill",
                hexColor: 0xD97757
            )
        }
        if lower.contains("codex") || lower.contains("openai") {
            return OnboardingBrandIconSpec(
                assetName: "brand-openai",
                fallbackSymbol: "terminal.fill",
                hexColor: 0x10A37F
            )
        }
        if lower.contains("gemini") {
            return OnboardingBrandIconSpec(
                assetName: "brand-gemini",
                fallbackSymbol: "terminal.fill",
                hexColor: 0x4285F4
            )
        }
        if lower.contains("opencode") {
            return OnboardingBrandIconSpec(
                assetName: "brand-opencode",
                fallbackSymbol: "terminal.fill",
                hexColor: 0x111827
            )
        }
        return OnboardingBrandIconSpec(assetName: "brand-acp", fallbackSymbol: "terminal.fill", hexColor: 0x6366F1)
    }
}
