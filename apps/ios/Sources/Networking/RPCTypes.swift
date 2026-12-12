import Foundation

// MARK: - Protocol constants

enum MoltisProtocol {
    static let version = 4
    static let maxPayloadBytes = 524_288
    static let tickIntervalMs = 30_000
    static let handshakeTimeoutMs = 10_000
}

// MARK: - Connection state

enum ConnectionState: Sendable, Equatable {
    case disconnected
    case connecting
    case reconnecting(attempt: Int, nextRetryIn: TimeInterval)
    case connected
    case error(String)
    case revoked

    var canRetry: Bool {
        switch self {
        case .disconnected, .reconnecting, .error: return true
        case .connecting, .connected, .revoked: return false
        }
    }

    func afterLoss(closeCode: Int, autoReconnect: Bool, attempts: Int, message: String) -> Self {
        // Only an accepted operator hello authenticates a close on this socket.
        if self == .revoked || (self == .connected && closeCode == 4003) { return .revoked }
        guard autoReconnect else { return .error(message) }
        let delay = min(pow(1.5, Double(attempts)), 5.0)
        return .reconnecting(attempt: attempts + 1, nextRetryIn: delay)
    }

    var isConnected: Bool {
        if case .connected = self { return true }
        return false
    }

    var isDisconnected: Bool {
        if case .disconnected = self { return true }
        return false
    }

    var statusText: String {
        switch self {
        case .disconnected: return "Disconnected"
        case .connecting: return "Connecting..."
        case .reconnecting(let attempt, let nextRetryIn):
            let seconds = max(1, Int(nextRetryIn.rounded(.up)))
            return "Server unavailable. Retrying in \(seconds)s (attempt \(attempt))..."
        case .connected: return "Connected"
        case .revoked: return "Device access revoked"
        case .error(let msg): return "Error: \(msg)"
        }
    }
}

// MARK: - Frame types

enum RPCFrameType: String {
    case res
    case event
}

// Encode params directly. An intermediate JSONSerialization object bridges
// numeric 0 and 1 to NSNumber, where a Bool cast can change their wire type.
struct RPCRequest<Params: Encodable>: Encodable {
    let type = "req"
    let id = UUID().uuidString
    let method: String
    let params: Params?

    func encoded(maxPayload: Int?) throws -> String {
        let data = try JSONEncoder().encode(self)
        guard data.count <= (maxPayload ?? MoltisProtocol.maxPayloadBytes) else {
            throw URLError(.dataLengthExceedsMaximum)
        }
        guard let text = String(data: data, encoding: .utf8) else { throw URLError(.cannotDecodeContentData) }
        return text
    }
}

enum ChatSendReceipt: Equatable {
    case started(String)
    case queued
    case rejected

    init(_ response: RPCResponse) {
        // The RPC itself can succeed even when a MessageReceived hook blocks the turn.
        guard response.ok == true, let payload = response.payload?.value as? [String: Any],
              payload["ok"] as? Bool != false, payload["rejected"] as? Bool != true else {
            self = .rejected
            return
        }
        if let runID = payload["runId"] as? String, !runID.isEmpty {
            self = .started(runID)
        } else {
            self = payload["queued"] as? Bool == true ? .queued : .rejected
        }
    }
}

struct RPCResponse: Decodable {
    let type: RPCFrameType?
    let id: String?
    let ok: Bool?
    let payload: AnyCodable?
    let error: RPCError?
    // Event fields
    let event: String?
    let seq: UInt64?

    private enum CodingKeys: String, CodingKey {
        case type, id, ok, payload, error, event, seq
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        // Decode type as String then map to RPCFrameType — unknown types become nil
        // instead of throwing a decode error.
        let typeString = try container.decodeIfPresent(String.self, forKey: .type)
        self.type = typeString.flatMap { RPCFrameType(rawValue: $0) }
        self.id = try container.decodeIfPresent(String.self, forKey: .id)
        self.ok = try container.decodeIfPresent(Bool.self, forKey: .ok)
        self.payload = try container.decodeIfPresent(AnyCodable.self, forKey: .payload)
        self.error = try container.decodeIfPresent(RPCError.self, forKey: .error)
        self.event = try container.decodeIfPresent(String.self, forKey: .event)
        self.seq = try container.decodeIfPresent(UInt64.self, forKey: .seq)
    }
}

struct RPCError: Decodable {
    let code: String
    let message: String
    let retryable: Bool?
    let retryAfterMs: Int?
}

// MARK: - Hello-OK payload

enum RelayAccess: Equatable, Sendable {
    case chat
    case chatAndApprovals

    func matches(_ auth: HelloOkPayload.AuthInfo?) -> Bool {
        guard auth?.role == "operator", let scopes = auth?.scopes else { return false }
        var expected: Set<String> = ["operator.read", "operator.write"]
        if self == .chatAndApprovals { expected.insert("operator.approvals") }
        return scopes.count == expected.count && Set(scopes) == expected
    }
}

struct HelloOkPayload: Decodable {
    let type: String?
    let `protocol`: Int?
    let server: ServerInfo?
    let features: Features?
    let auth: AuthInfo?
    let policy: PolicyInfo?

    struct ServerInfo: Decodable {
        let version: String?
        let commit: String?
        let host: String?
        let connId: String?
    }

    struct Features: Decodable {
        let methods: [String]?
        let events: [String]?

        var canChangeModel: Bool { methods?.contains("sessions.patch") == true }
        var canDeleteSession: Bool { methods?.contains("sessions.delete") == true }
    }

    struct AuthInfo: Decodable {
        let role: String?
        let scopes: [String]?

        var permitsApprovals: Bool {
            guard role == "operator", let scopes else { return false }
            return scopes.contains("operator.approvals") || scopes.contains("operator.admin")
        }
    }

    struct PolicyInfo: Decodable {
        let maxPayload: Int?
        let tickIntervalMs: Int?
    }
}

// MARK: - Connect params

struct ConnectParams: Encodable {
    let minProtocol: Int
    let maxProtocol: Int
    let client: ClientInfo
    let auth: AuthParam
    let locale: String
    let role: String

    struct ClientInfo: Encodable {
        let id: String
        let displayName: String
        let version: String
        let platform: String
        let mode: String
        let instanceId: String
    }

    struct AuthParam: Encodable {
        // swiftlint:disable:next identifier_name
        let api_key: String
    }
}

// MARK: - AnyCodable helper

struct AnyCodable: Codable, Equatable {
    let value: Any

    init(_ value: Any) {
        self.value = value
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            value = NSNull()
        } else if let bool = try? container.decode(Bool.self) {
            value = bool
        } else if let int = try? container.decode(Int.self) {
            value = int
        } else if let double = try? container.decode(Double.self) {
            value = double
        } else if let string = try? container.decode(String.self) {
            value = string
        } else if let array = try? container.decode([AnyCodable].self) {
            value = array.map(\.value)
        } else if let dict = try? container.decode([String: AnyCodable].self) {
            value = dict.mapValues(\.value)
        } else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unsupported type"
            )
        }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch value {
        case is NSNull:
            try container.encodeNil()
        case let bool as Bool:
            try container.encode(bool)
        case let int as Int:
            try container.encode(int)
        case let double as Double:
            try container.encode(double)
        case let string as String:
            try container.encode(string)
        case let array as [Any]:
            try container.encode(array.map { AnyCodable($0) })
        case let dict as [String: Any]:
            try container.encode(dict.mapValues { AnyCodable($0) })
        default:
            throw EncodingError.invalidValue(
                value,
                EncodingError.Context(
                    codingPath: container.codingPath,
                    debugDescription: "Unsupported type: \(type(of: value))"
                )
            )
        }
    }

    static func == (lhs: AnyCodable, rhs: AnyCodable) -> Bool {
        switch (lhs.value, rhs.value) {
        case (is NSNull, is NSNull):
            return true
        case let (lhs as Bool, rhs as Bool):
            return lhs == rhs
        case let (lhs as Int, rhs as Int):
            return lhs == rhs
        case let (lhs as Double, rhs as Double):
            return lhs == rhs
        case let (lhs as String, rhs as String):
            return lhs == rhs
        default:
            return false
        }
    }
}
