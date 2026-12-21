import Foundation

/// Persisted pending droplet bootstrap credentials stored in device-only Keychain
/// so interrupted pairing can be resumed after app relaunch or network loss.
struct PendingCloudDeployment: Codable, Equatable, Identifiable, Sendable {
    let dropletID: Int
    let serverName: String
    let region: String
    let customDomain: String?
    var publicIP: String?
    let bootstrapSecret: String
    let createdAt: Date

    var id: Int { dropletID }

    var resolvedServerURL: String? {
        if let customDomain, !customDomain.isEmpty {
            return "https://\(customDomain)"
        }
        if let publicIP, !publicIP.isEmpty {
            return "https://\(publicIP.replacingOccurrences(of: ".", with: "-")).sslip.io"
        }
        return nil
    }

    /// Decodes a persisted list of pending deployments, falling back to the legacy
    /// single-deployment Keychain format so in-flight records upgrade seamlessly.
    static func decodeList(from data: Data) -> [PendingCloudDeployment] {
        let decoder = JSONDecoder()
        if let list = try? decoder.decode([PendingCloudDeployment].self, from: data) {
            return list
        }
        if let single = try? decoder.decode(PendingCloudDeployment.self, from: data) {
            return [single]
        }
        return []
    }

    static func upserting(
        _ pending: PendingCloudDeployment,
        into existing: [PendingCloudDeployment]
    ) -> [PendingCloudDeployment] {
        var result = existing.filter { $0.dropletID != pending.dropletID }
        result.insert(pending, at: 0)
        return result
    }

    static func updatingIP(
        _ ipAddress: String,
        for dropletID: Int,
        in existing: [PendingCloudDeployment]
    ) -> [PendingCloudDeployment]? {
        guard let index = existing.firstIndex(where: { $0.dropletID == dropletID }),
              existing[index].publicIP != ipAddress else {
            return nil
        }
        var updated = existing
        updated[index].publicIP = ipAddress
        return updated
    }

    static func removing(
        dropletID: Int,
        from existing: [PendingCloudDeployment]
    ) -> [PendingCloudDeployment] {
        existing.filter { $0.dropletID != dropletID }
    }
}

/// Zero-touch Moltis credentials returned once over Let's Encrypt HTTPS.
struct MoltisBootstrapInfo: Codable, Equatable, Sendable {
    let serverName: String
    let serverURL: String
    let apiKey: String
    let adminPassword: String?

    init(serverName: String, serverURL: String, apiKey: String, adminPassword: String? = nil) {
        self.serverName = serverName
        self.serverURL = serverURL
        self.apiKey = apiKey
        self.adminPassword = adminPassword
    }

    enum CodingKeys: String, CodingKey {
        case serverName = "server_name"
        case serverURL = "server_url"
        case apiKey = "api_key"
        case adminPassword = "admin_password"
    }
}

/// Execution state of one server-side bootstrap step reported by `/bootstrap/status`.
enum BootstrapStepState: String, Codable, Equatable, Sendable {
    case pending
    case running
    case done
    case failed
    case unknown

    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        self = Self(rawValue: raw) ?? .unknown
    }
}

/// One server-side setup step reported directly by the droplet's cloud-init.
struct BootstrapStep: Codable, Equatable, Identifiable, Sendable {
    let id: String
    let label: String
    let state: BootstrapStepState
}

/// Live provisioning status fetched from `GET https://<domain>/bootstrap/status`.
struct BootstrapStatus: Codable, Equatable, Sendable {
    let phase: String
    let message: String
    let progress: Int
    let steps: [BootstrapStep]
    let error: String?

    init(
        phase: String,
        message: String = "",
        progress: Int = 0,
        steps: [BootstrapStep] = [],
        error: String? = nil
    ) {
        self.phase = phase
        self.message = message
        self.progress = progress
        self.steps = steps
        self.error = error
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        phase = try container.decode(String.self, forKey: .phase)
        message = try container.decodeIfPresent(String.self, forKey: .message) ?? ""
        progress = try container.decodeIfPresent(Int.self, forKey: .progress) ?? 0
        steps = try container.decodeIfPresent([BootstrapStep].self, forKey: .steps) ?? []
        error = try container.decodeIfPresent(String.self, forKey: .error)
    }
}

/// Named step shown while deploying a Moltis cloud droplet.
enum CloudDeployStep: Equatable, Sendable {
    case creatingDroplet
    case waitingForIP(name: String)
    case bootingAndInstalling(ip: String, serverURL: String, status: BootstrapStatus? = nil)
    case waitingForGateway(ip: String, serverURL: String, status: BootstrapStatus? = nil)
    case connecting

    var bootstrapStatus: BootstrapStatus? {
        switch self {
        case let .bootingAndInstalling(_, _, status), let .waitingForGateway(_, _, status):
            status
        default:
            nil
        }
    }

    var address: String? {
        switch self {
        case let .bootingAndInstalling(ip, serverURL, _), let .waitingForGateway(ip, serverURL, _):
            "\(ip) · \(serverURL)"
        default:
            nil
        }
    }

    var title: String {
        if let msg = bootstrapStatus?.message.trimmingCharacters(in: .whitespacesAndNewlines),
           !msg.isEmpty {
            return msg
        }
        switch self {
        case .creatingDroplet:
            return "Creating DigitalOcean droplet…"
        case let .waitingForIP(name):
            return "Waiting for \(name) public IP…"
        case let .bootingAndInstalling(ip, _, _):
            return "Installing Docker, Caddy & Moltis on \(ip)…"
        case .waitingForGateway:
            return "Gateway is online — provisioning API key…"
        case .connecting:
            return "Saving credentials & connecting…"
        }
    }

    var progress: Double {
        switch self {
        case .creatingDroplet:
            return 0.12
        case .waitingForIP:
            return 0.25
        case let .bootingAndInstalling(_, _, status):
            if let status {
                return 0.28 + 0.64 * (Double(min(max(status.progress, 0), 100)) / 100.0)
            }
            return 0.38
        case let .waitingForGateway(_, _, status):
            if let status {
                return max(0.78, 0.28 + 0.64 * (Double(min(max(status.progress, 0), 100)) / 100.0))
            }
            return 0.84
        case .connecting:
            return 0.95
        }
    }
}
