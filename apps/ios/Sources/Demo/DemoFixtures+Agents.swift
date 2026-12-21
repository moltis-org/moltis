import Foundation

/// Demo Mode memberships, API-key providers and ACP coding agents.
/// Nothing here talks to a gateway.
extension DemoFixtures {
    static let providers: [GatewayProvider] = [
        GatewayProvider(name: "openai-codex", displayName: "OpenAI Codex", authType: .oauth, configured: false),
        GatewayProvider(name: "github-copilot", displayName: "GitHub Copilot", authType: .oauth, configured: true),
        GatewayProvider(name: "anthropic", displayName: "Anthropic", authType: .apiKey, configured: true),
        GatewayProvider(name: "openai", displayName: "OpenAI", authType: .apiKey, configured: true),
        GatewayProvider(name: "gemini", displayName: "Google Gemini", authType: .apiKey, configured: true),
        GatewayProvider(name: "groq", displayName: "Groq", authType: .apiKey, configured: false),
        GatewayProvider(name: "xai", displayName: "xAI (Grok)", authType: .apiKey, configured: false),
        GatewayProvider(name: "deepseek", displayName: "DeepSeek", authType: .apiKey, configured: false),
        GatewayProvider(name: "mistral", displayName: "Mistral", authType: .apiKey, configured: false),
        GatewayProvider(name: "openrouter", displayName: "OpenRouter", authType: .apiKey, configured: false),
        GatewayProvider(
            name: "ollama", displayName: "Ollama", authType: .local, configured: false, keyOptional: true
        )
    ]

    static let externalAgents: [ExternalAgentInfo] = [
        ExternalAgentInfo(kind: "acp-claude", name: "Claude Code", installed: true, isAcp: true, version: "2.1.3"),
        ExternalAgentInfo(kind: "acp-gemini", name: "Gemini CLI", installed: true, isAcp: true, version: "0.21.0"),
        ExternalAgentInfo(kind: "acp-codex", name: "Codex", installed: false, isAcp: true)
    ]

    static let managedAgents: [ManagedAgent] = [
        ManagedAgent(
            id: "acp-claude", name: "Claude Code", kinds: ["acp-claude"],
            installed: true, installable: true, authenticated: true, version: "2.1.3",
            loginHint: "Run `claude /login` on the gateway host.",
            authMethods: [
                ManagedAgentAuthMethod(
                    id: "claude-ai", name: "Claude subscription",
                    description: "Pro or Max plan", kind: .oauth
                ),
                ManagedAgentAuthMethod(id: "anthropic-api-key", name: "Anthropic API key", kind: .apiKey)
            ]
        ),
        ManagedAgent(
            id: "acp-gemini", name: "Gemini CLI", kinds: ["acp-gemini"],
            installed: true, installable: true, authenticated: false, version: "0.21.0",
            loginHint: "Run `gemini` on the gateway host and choose Login with Google.",
            authMethods: [
                ManagedAgentAuthMethod(
                    id: "oauth-personal", name: "Google account",
                    description: "Gemini subscription or free tier", kind: .oauth
                ),
                ManagedAgentAuthMethod(id: "gemini-api-key", name: "Gemini API key", kind: .apiKey)
            ]
        ),
        ManagedAgent(
            id: "acp-codex", name: "Codex", kinds: ["acp-codex", "codex"],
            installed: false, installable: true, authenticated: false,
            loginHint: "Run `codex login` on the gateway host.",
            authMethods: [
                ManagedAgentAuthMethod(
                    id: "chatgpt", name: "ChatGPT account", description: "Plus, Pro or Team", kind: .oauth
                ),
                ManagedAgentAuthMethod(id: "openai-api-key", name: "OpenAI API key", kind: .apiKey)
            ]
        ),
        ManagedAgent(
            id: "acp-copilot", name: "GitHub Copilot CLI", kinds: ["acp-copilot"],
            installed: false, installable: true, authenticated: false,
            authMethods: [ManagedAgentAuthMethod(id: "github", name: "GitHub device login", kind: .deviceCode)],
            install: ManagedAgentInstall(state: .failed, detail: "npm exited with status 1: EACCES")
        )
    ]
}
