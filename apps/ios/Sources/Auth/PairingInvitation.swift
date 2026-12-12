import Foundation

/// The displayable part of an invitation. The preview never retains the enrollment secret.
struct PairingInvitation: Identifiable {
    let id = UUID()
    let relays: [URL]
    let hostFingerprint: Data
    let expiresAt: Date

    enum Failure: LocalizedError {
        case invalid, unsupported, expired, identityChanged

        var errorDescription: String? {
            switch self {
            case .identityChanged: return "The host identity changed. Cancel pairing and check the host."
            case .invalid: return "This pairing invitation is invalid."
            case .unsupported: return "This invitation requires a different version of Moltis."
            case .expired: return "This invitation expired. Create another on the host."
            }
        }
    }

    init(_ text: String, now: Date = Date()) throws {
        let prefix = "moltis-pair:"
        guard text.utf8.count <= 8192, text.hasPrefix(prefix),
              let bytes = Self.decode(String(text.dropFirst(prefix.count))),
              let envelope = try? JSONDecoder().decode(PairingEnvelope.self, from: bytes) else { throw Failure.invalid }
        guard envelope.version == 1 else { throw Failure.unsupported }
        guard (1...3).contains(envelope.relays.count),
              let fingerprint = Self.decode(envelope.hostFingerprint), fingerprint.count == 32,
              [envelope.route, envelope.hostX25519, envelope.secret].allSatisfy({ Self.decode($0)?.count == 32 })
        else { throw Failure.invalid }

        relays = try envelope.relays.map { raw in
            guard let parts = URLComponents(string: raw), parts.scheme?.lowercased() == "https",
                  let host = parts.host, !host.isEmpty, parts.user == nil, parts.password == nil,
                  parts.percentEncodedPath.isEmpty || parts.percentEncodedPath == "/",
                  parts.query == nil, parts.fragment == nil,
                  parts.port.map({ (1...65535).contains($0) }) ?? true,
                  let url = parts.url else { throw Failure.invalid }
            return url
        }
        let timestamp = ISO8601DateFormatter()
        timestamp.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let fractional = timestamp.date(from: envelope.expiresAt)
        timestamp.formatOptions = [.withInternetDateTime]
        guard envelope.expiresAt.hasSuffix("Z") || envelope.expiresAt.hasSuffix("+00:00"),
              let expiry = fractional ?? timestamp.date(from: envelope.expiresAt) else { throw Failure.invalid }
        guard expiry > now else { throw Failure.expired }
        expiresAt = expiry
        hostFingerprint = fingerprint
    }

    func requireValid(at date: Date) throws {
        guard expiresAt > date else { throw Failure.expired }
    }

    private static func decode(_ value: String) -> Data? {
        guard !value.isEmpty, !value.contains("=") else { return nil }
        let base64 = value.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        let padding = String(repeating: "=", count: (4 - base64.utf8.count % 4) % 4)
        guard let data = Data(base64Encoded: base64 + padding) else { return nil }
        let canonical = data.base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        return canonical == value ? data : nil
    }
}

private struct PairingEnvelope: Decodable {
    enum CodingKeys: String, CodingKey {
        case version = "v"
        case relays, route, hostX25519, hostFingerprint, secret, expiresAt
    }
    let version: Int
    let relays: [String]
    let route: String
    let hostX25519: String
    let hostFingerprint: String
    let secret: String
    let expiresAt: String
}

/// Only the authenticated handshake can supply a comparison code.
/// The invitation secret and fingerprint cannot be used to derive it locally.
struct PairingComparison {
    private let code: String
    private let invitationID: UUID

    init(invitation: PairingInvitation, code: String, verifiedHostFingerprint: Data) throws {
        guard code.utf8.count == 6, code.utf8.allSatisfy({ (48...57).contains($0) }),
              verifiedHostFingerprint.count == 32 else { throw PairingInvitation.Failure.invalid }
        guard verifiedHostFingerprint == invitation.hostFingerprint else {
            throw PairingInvitation.Failure.identityChanged
        }
        self.code = code
        invitationID = invitation.id
    }

    func displayCode(for invitation: PairingInvitation, at date: Date) throws -> String {
        try invitation.requireValid(at: date)
        guard invitation.id == invitationID else { throw PairingInvitation.Failure.identityChanged }
        return code
    }
}
