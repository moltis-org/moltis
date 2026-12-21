import Foundation

// MARK: - providers.available

/// How a gateway provider authenticates (`authType` in `providers.available`).
/// Unknown values decode as `.other` so a newer gateway never breaks the list.
enum GatewayProviderAuthType: Hashable, Sendable {
    case apiKey
    case oauth
    case local
    case other(String)

    init(rawValue: String) {
        switch rawValue {
        case "api-key": self = .apiKey
        case "oauth": self = .oauth
        case "local": self = .local
        default: self = .other(rawValue)
        }
    }
}

extension GatewayProviderAuthType: Decodable {
    init(from decoder: Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }
}

/// One row of the gateway's `providers.available` RPC.
struct GatewayProvider: Decodable, Identifiable, Hashable, Sendable {
    let name: String
    let displayName: String
    let authType: GatewayProviderAuthType
    var configured: Bool
    var isCustom: Bool
    var keyOptional: Bool
    var requiresModel: Bool

    var id: String { name }

    init(
        name: String,
        displayName: String,
        authType: GatewayProviderAuthType,
        configured: Bool,
        isCustom: Bool = false,
        keyOptional: Bool = false,
        requiresModel: Bool = false
    ) {
        self.name = name
        self.displayName = displayName
        self.authType = authType
        self.configured = configured
        self.isCustom = isCustom
        self.keyOptional = keyOptional
        self.requiresModel = requiresModel
    }

    private enum CodingKeys: String, CodingKey {
        case name, displayName, authType, configured, isCustom, keyOptional, requiresModel
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = try container.decode(String.self, forKey: .name)
        displayName = try container.decodeIfPresent(String.self, forKey: .displayName) ?? name
        authType = try container.decodeIfPresent(GatewayProviderAuthType.self, forKey: .authType)
            ?? .apiKey
        configured = try container.decodeIfPresent(Bool.self, forKey: .configured) ?? false
        isCustom = try container.decodeIfPresent(Bool.self, forKey: .isCustom) ?? false
        keyOptional = try container.decodeIfPresent(Bool.self, forKey: .keyOptional) ?? false
        requiresModel = try container.decodeIfPresent(Bool.self, forKey: .requiresModel) ?? false
    }

    /// Name shown to people. Subscriptions use their consumer product name.
    var title: String {
        switch name {
        case "openai-codex": "ChatGPT (Codex)"
        case "github-copilot": "GitHub Copilot"
        default: displayName
        }
    }

    var membershipSubtitle: String {
        switch name {
        case "openai-codex": "ChatGPT Plus, Pro or Team subscription"
        case "github-copilot": "Copilot Individual, Business or Enterprise"
        default: "Sign in with your subscription"
        }
    }

    var symbol: String {
        switch name {
        case "openai-codex": "bubble.left.and.text.bubble.right.fill"
        case "github-copilot": "chevron.left.forwardslash.chevron.right"
        default:
            switch authType {
            case .oauth: "person.badge.key.fill"
            case .local: "desktopcomputer"
            case .apiKey, .other: "key.fill"
            }
        }
    }

    var keyPlaceholder: String {
        switch name {
        case "anthropic": "sk-ant-..."
        case "openai": "sk-proj-..."
        case "openrouter": "sk-or-..."
        case "gemini": "AIza..."
        case "groq": "gsk_..."
        case "xai": "xai-..."
        default: keyOptional ? "Optional" : "API key"
        }
    }
}

/// `providers.available` split into the sections shown on Model Providers.
struct ProviderGroups: Equatable {
    var memberships: [GatewayProvider] = []
    var apiKeys: [GatewayProvider] = []
    var local: [GatewayProvider] = []

    init(_ providers: [GatewayProvider]) {
        for provider in providers {
            switch provider.authType {
            case .oauth: memberships.append(provider)
            case .local: local.append(provider)
            case .apiKey, .other: apiKeys.append(provider)
            }
        }
    }

    var configuredAPIKeys: [GatewayProvider] { apiKeys.filter(\.configured) }
    var configuredMemberships: [GatewayProvider] { memberships.filter(\.configured) }
    var configuredCount: Int { (memberships + apiKeys + local).filter(\.configured).count }

    /// Providers offered in the "Add API key" picker, filtered by a search query.
    func addableAPIKeys(matching query: String) -> [GatewayProvider] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let candidates = apiKeys.filter { !$0.isCustom }
        guard !trimmed.isEmpty else { return candidates }
        return candidates.filter {
            $0.title.localizedCaseInsensitiveContains(trimmed)
                || $0.name.localizedCaseInsensitiveContains(trimmed)
        }
    }

    /// Short summary for the settings row that opens Model Providers.
    var summary: String? {
        let configured = (memberships + apiKeys + local).filter(\.configured).map(\.title)
        guard let first = configured.first else { return nil }
        return configured.count == 1 ? first : "\(first) +\(configured.count - 1)"
    }
}

// MARK: - providers.oauth.*

/// Response of `providers.oauth.start`.
struct ProviderOAuthStartResponse: Decodable, Equatable {
    var alreadyAuthenticated: Bool?
    var authUrl: String?
    var deviceFlow: Bool?
    var userCode: String?
    var verificationUri: String?
    var verificationUriComplete: String?

    var flow: ProviderOAuthFlow? {
        if alreadyAuthenticated == true { return .alreadyAuthenticated }
        if deviceFlow == true, let userCode, !userCode.isEmpty {
            let raw = verificationUriComplete ?? verificationUri
            return .deviceCode(userCode: userCode, verificationURL: raw.flatMap(URL.init(string:)))
        }
        if let authUrl, let url = URL(string: authUrl) { return .browser(url) }
        return nil
    }
}

enum ProviderOAuthFlow: Equatable {
    case alreadyAuthenticated
    /// Browser sign-in. The redirect may land on the gateway's localhost
    /// callback, so the person can paste the final URL back.
    case browser(URL)
    case deviceCode(userCode: String, verificationURL: URL?)
}

/// Response of `providers.oauth.status`.
struct ProviderOAuthStatusResponse: Decodable {
    var authenticated: Bool
}

/// A membership sign-in currently shown in the sheet.
struct ProviderSignIn: Identifiable, Equatable {
    enum Phase: Equatable {
        case starting
        case waiting(ProviderOAuthFlow)
        case completing
        case succeeded
        case failed(String)
    }

    let provider: GatewayProvider
    var phase: Phase = .starting

    var id: String { provider.name }
}
