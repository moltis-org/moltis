import Foundation

/// The one-use secret lives only for the lifetime of the pairing sheet.
struct PairingInvitation: Identifiable, CustomDebugStringConvertible {
    var debugDescription: String { "PairingInvitation(redacted)" }
    let secret: Data
    let hostKey: Data
    let route: Data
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
              let route = Self.decode(envelope.route), route.count == 32,
              let host = Self.decode(envelope.hostX25519), host.count == 32,
              let secret = Self.decode(envelope.secret), secret.count == 32
        else { throw Failure.invalid }
        self.route = route
        hostKey = host
        self.secret = secret

        relays = try envelope.relays.map { raw in
            guard !raw.contains("%"), !raw.hasSuffix(":"), !raw.hasSuffix(":/"),
                  let parts = URLComponents(string: raw), parts.scheme?.lowercased() == "https",
                  let host = parts.host, !host.isEmpty, parts.user == nil, parts.password == nil,
                  parts.percentEncodedPath.isEmpty || parts.percentEncodedPath == "/",
                  parts.query == nil, parts.fragment == nil,
                  parts.port.map({ (1...65535).contains($0) }) ?? true,
                  let url = parts.url else { throw Failure.invalid }
            return url
        }
        let expiry = try Self.parseExpiry(envelope.expiresAt)
        guard expiry > now else { throw Failure.expired }
        expiresAt = expiry
        hostFingerprint = fingerprint
    }

    func requireValid(at date: Date) throws {
        guard expiresAt > date else { throw Failure.expired }
    }

    // ISO8601DateFormatter accepts a valid prefix even when another offset follows it.
    private static func parseExpiry(_ value: String) throws -> Date {
        let utc = #/([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2})(\.[0-9]{1,9})?(?:Z|\+00:00)/#
        guard let match = value.wholeMatch(of: utc) else { throw Failure.invalid }
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
        guard let date = formatter.date(from: String(match.1)) else { throw Failure.invalid }
        guard let fraction = match.2 else { return date }
        guard let seconds = Double(fraction) else { throw Failure.invalid }
        return date.addingTimeInterval(seconds)
    }

    static func decode(_ value: String) -> Data? {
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
