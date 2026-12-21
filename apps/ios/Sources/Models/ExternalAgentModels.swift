import Foundation

// MARK: - external_agents.catalog

/// Install progress of one managed ACP coding agent on the gateway host.
enum ManagedAgentInstallState: Hashable, Sendable {
    case idle
    case running
    case failed
    case succeeded
    case other(String)

    init(rawValue: String) {
        switch rawValue {
        case "idle": self = .idle
        case "running": self = .running
        case "failed": self = .failed
        case "succeeded": self = .succeeded
        default: self = .other(rawValue)
        }
    }
}

extension ManagedAgentInstallState: Decodable {
    init(from decoder: Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }
}

struct ManagedAgentInstall: Decodable, Hashable, Sendable {
    var state: ManagedAgentInstallState
    var detail: String?

    init(state: ManagedAgentInstallState = .idle, detail: String? = nil) {
        self.state = state
        self.detail = detail
    }

    private enum CodingKeys: String, CodingKey { case state, detail }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        state = try container.decodeIfPresent(ManagedAgentInstallState.self, forKey: .state) ?? .idle
        detail = try container.decodeIfPresent(String.self, forKey: .detail)
    }
}

enum ManagedAgentAuthKind: Hashable, Sendable {
    case oauth
    case deviceCode
    case apiKey
    case other(String)

    init(rawValue: String) {
        switch rawValue {
        case "oauth": self = .oauth
        case "device_code": self = .deviceCode
        case "api_key": self = .apiKey
        default: self = .other(rawValue)
        }
    }

    var symbol: String {
        switch self {
        case .oauth: "safari"
        case .deviceCode: "number.square"
        case .apiKey: "key.fill"
        case .other: "person.badge.key"
        }
    }
}

extension ManagedAgentAuthKind: Decodable {
    init(from decoder: Decoder) throws {
        self.init(rawValue: try decoder.singleValueContainer().decode(String.self))
    }
}

struct ManagedAgentAuthMethod: Decodable, Hashable, Identifiable, Sendable {
    let id: String
    let name: String
    var description: String?
    var kind: ManagedAgentAuthKind

    init(id: String, name: String, description: String? = nil, kind: ManagedAgentAuthKind) {
        self.id = id
        self.name = name
        self.description = description
        self.kind = kind
    }

    private enum CodingKeys: String, CodingKey { case id, name, description, kind }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        name = try container.decodeIfPresent(String.self, forKey: .name) ?? id
        description = try container.decodeIfPresent(String.self, forKey: .description)
        kind = try container.decodeIfPresent(ManagedAgentAuthKind.self, forKey: .kind) ?? .other("")
    }
}

/// Sign-in progress for one agent, tagged by `phase`.
enum ManagedAgentAuthState: Hashable, Sendable {
    struct InProgress: Hashable, Sendable {
        var methodId: String
        var url: String?
        var userCode: String?
        var instructions: String
        var expectsCode: Bool
        var codeLabel: String?
    }

    case inProgress(InProgress)
    case failed(message: String)
    case succeeded
    case unknown(String)

    var isInProgress: Bool {
        if case .inProgress = self { return true }
        return false
    }
}

extension ManagedAgentAuthState: Decodable {
    private enum CodingKeys: String, CodingKey {
        case phase, methodId, url, userCode, instructions, expectsCode, codeLabel, message
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let phase = try container.decodeIfPresent(String.self, forKey: .phase) ?? ""
        switch phase {
        case "in_progress":
            self = .inProgress(InProgress(
                methodId: try container.decodeIfPresent(String.self, forKey: .methodId) ?? "",
                url: try container.decodeIfPresent(String.self, forKey: .url),
                userCode: try container.decodeIfPresent(String.self, forKey: .userCode),
                instructions: try container.decodeIfPresent(String.self, forKey: .instructions) ?? "",
                expectsCode: try container.decodeIfPresent(Bool.self, forKey: .expectsCode) ?? false,
                codeLabel: try container.decodeIfPresent(String.self, forKey: .codeLabel)
            ))
        case "failed":
            self = .failed(
                message: try container.decodeIfPresent(String.self, forKey: .message) ?? "Sign-in failed."
            )
        case "succeeded":
            self = .succeeded
        default:
            self = .unknown(phase)
        }
    }
}

/// One ACP coding agent the gateway can install and sign in to.
struct ManagedAgent: Decodable, Hashable, Identifiable, Sendable {
    let id: String
    var name: String
    var kinds: [String]
    var installed: Bool
    var installable: Bool
    var authenticated: Bool
    var version: String?
    var loginHint: String?
    /// Subscription the agent signs in with (e.g. "ChatGPT Plus/Pro"); nil for API-key-only agents.
    var membership: String?
    var authMethods: [ManagedAgentAuthMethod]
    var install: ManagedAgentInstall
    var auth: ManagedAgentAuthState?

    init(
        id: String,
        name: String,
        kinds: [String] = [],
        installed: Bool,
        installable: Bool,
        authenticated: Bool,
        version: String? = nil,
        loginHint: String? = nil,
        membership: String? = nil,
        authMethods: [ManagedAgentAuthMethod] = [],
        install: ManagedAgentInstall = ManagedAgentInstall(),
        auth: ManagedAgentAuthState? = nil
    ) {
        self.id = id
        self.name = name
        self.kinds = kinds
        self.installed = installed
        self.installable = installable
        self.authenticated = authenticated
        self.version = version
        self.loginHint = loginHint
        self.membership = membership
        self.authMethods = authMethods
        self.install = install
        self.auth = auth
    }

    private enum CodingKeys: String, CodingKey {
        case id, name, kinds, installed, installable, authenticated, version, loginHint, membership
        case authMethods, install, auth
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        name = try container.decodeIfPresent(String.self, forKey: .name) ?? id
        kinds = try container.decodeIfPresent([String].self, forKey: .kinds) ?? []
        installed = try container.decodeIfPresent(Bool.self, forKey: .installed) ?? false
        installable = try container.decodeIfPresent(Bool.self, forKey: .installable) ?? false
        authenticated = try container.decodeIfPresent(Bool.self, forKey: .authenticated) ?? false
        version = try container.decodeIfPresent(String.self, forKey: .version)
        loginHint = try container.decodeIfPresent(String.self, forKey: .loginHint)
        // Lenient: a missing, null or non-string value means "no membership".
        let membership = try? container.decodeIfPresent(String.self, forKey: .membership)
        self.membership = membership?.isEmpty == false ? membership : nil
        authMethods = try container.decodeIfPresent([ManagedAgentAuthMethod].self, forKey: .authMethods) ?? []
        install = try container.decodeIfPresent(ManagedAgentInstall.self, forKey: .install) ?? ManagedAgentInstall()
        auth = try container.decodeIfPresent(ManagedAgentAuthState.self, forKey: .auth)
    }

    var isInstalling: Bool { install.state == .running }

    var isMembership: Bool { membership != nil }

    /// Product name people know the subscription by.
    var membershipTitle: String {
        switch id {
        case "codex": "ChatGPT"
        case "claude": "Claude"
        case "antigravity": "Antigravity"
        case "copilot": "GitHub Copilot"
        case "gemini": "Gemini"
        case "kimi": "Kimi"
        case "muse": "Muse"
        default: name
        }
    }

    /// Whether an install or sign-in is running and the screen should keep refreshing.
    var hasActiveWork: Bool { isInstalling || auth?.isInProgress == true }

    var status: ManagedAgentStatus {
        if isInstalling { return .installing }
        if !installed { return install.state == .failed ? .installFailed : .notInstalled }
        if auth?.isInProgress == true { return .signingIn }
        return authenticated ? .ready : .signInRequired
    }
}

enum ManagedAgentStatus: Equatable {
    case notInstalled
    case installing
    case installFailed
    case signInRequired
    case signingIn
    case ready

    var label: String {
        switch self {
        case .notInstalled: "Not installed"
        case .installing: "Installing"
        case .installFailed: "Install failed"
        case .signInRequired: "Sign in required"
        case .signingIn: "Signing in"
        case .ready: "Ready"
        }
    }
}

/// Response of `external_agents.catalog`.
struct ManagedAgentCatalog: Decodable {
    var agents: [ManagedAgent]
}

/// Catalog split into membership agents and the rest, both in catalog order.
struct ManagedAgentGroups: Equatable {
    var memberships: [ManagedAgent] = []
    var others: [ManagedAgent] = []

    init(_ agents: [ManagedAgent]) {
        for agent in agents {
            if agent.isMembership { memberships.append(agent) } else { others.append(agent) }
        }
    }
}

/// Payload of the `external_agents.changed` gateway event.
struct ManagedAgentChangedEvent: Decodable {
    var agent: ManagedAgent
}

// MARK: - external_agents.list (chat backend picker)

/// One row of `external_agents.list`, used to bind a chat to an ACP agent.
struct ExternalAgentInfo: Decodable, Hashable, Identifiable, Sendable {
    let kind: String
    var name: String
    var installed: Bool
    var isAcp: Bool
    var version: String?
    var models: [String]
    var efforts: [String]

    var id: String { kind }

    init(
        kind: String,
        name: String,
        installed: Bool,
        isAcp: Bool,
        version: String? = nil,
        models: [String] = [],
        efforts: [String] = []
    ) {
        self.kind = kind
        self.name = name
        self.installed = installed
        self.isAcp = isAcp
        self.version = version
        self.models = models
        self.efforts = efforts
    }

    private enum CodingKeys: String, CodingKey {
        case kind, name, installed, isAcp, version, models, efforts
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        kind = try container.decode(String.self, forKey: .kind)
        name = try container.decodeIfPresent(String.self, forKey: .name) ?? kind
        installed = try container.decodeIfPresent(Bool.self, forKey: .installed) ?? false
        isAcp = try container.decodeIfPresent(Bool.self, forKey: .isAcp) ?? false
        version = try container.decodeIfPresent(String.self, forKey: .version)
        models = try container.decodeIfPresent([String].self, forKey: .models) ?? []
        efforts = try container.decodeIfPresent([String].self, forKey: .efforts) ?? []
    }

    /// Agents offered in the chat picker.
    var isSelectable: Bool { installed && isAcp }

    /// Model id prefix the gateway stores on sessions bound to an external agent.
    static let modelPrefix = "external-agent::"

    /// Agent kind encoded in a session model id such as `external-agent::acp-claude::opus`.
    static func kind(fromModelId modelId: String?) -> String? {
        guard let modelId, modelId.hasPrefix(modelPrefix) else { return nil }
        let rest = modelId.dropFirst(modelPrefix.count)
        let kind = rest.components(separatedBy: "::").first ?? ""
        return kind.isEmpty ? nil : kind
    }
}

/// Response of `external_agents.bind`.
struct ExternalAgentBindResponse: Decodable {
    var kind: String?
    var modelId: String?
}
