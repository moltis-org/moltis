import CryptoKit
import Foundation

/// Stored together in a device-only Keychain item. The invitation and the
/// separate node token are never needed to open a chat connection.
struct RelayPair: Codable, CustomDebugStringConvertible {
    let route: Data
    let identity: Data
    let device: Data
    let dial: Data
    let bearer: String
    var debugDescription: String { "RelayPair(redacted)" }

    static func load(id: UUID) -> RelayPair? {
        guard let data = KeychainHelper.load(key: key(id)) else { return nil }
        return try? JSONDecoder().decode(Self.self, from: data)
    }

    static func key(_ id: UUID) -> String { "sheprd-\(id.uuidString)" }

    private struct Grant: Decodable {
        let grantId: String
        let device: String
        let scopes: [String]
        let bearer: String
        let token: String
        let session: String

        func verify(deviceKey: Data) throws {
            let verifier = SHA256.hash(data: Data(token.utf8)).map { String(format: "%02x", $0) }.joined()
            let receipt = Data.relayDigest(Data("moltis/relay/grant/v1\0\(verifier)".utf8))
            guard device == deviceKey.relayText, session == "main", grantId == receipt.relayText,
                  scopes.sorted() == ["operator.read", "operator.write"],
                  bearer.hasPrefix("mk_"), bearer.utf8.count > 16,
                  bearer.utf8.allSatisfy({ (33...126).contains($0) }) else { throw RelayError.invalid }
        }
    }
}

@available(iOS 26, *)
extension RelayPair {
    static func supports(_ invitation: PairingInvitation) -> Bool {
        invitation.relays.map(\.absoluteString) == ["https://\(RelayStream.host)"]
    }

    private static func invitationKey(_ secret: Data) throws -> P256.Signing.PrivateKey {
        let seed = Data("sheprd-relay/pairing-dial/v1\0".utf8) + secret
        for index in UInt8.min...UInt8.max {
            let material = Data.relayDigest(seed + Data([index]))
            if let key = try? P256.Signing.PrivateKey(rawRepresentation: material) { return key }
        }
        throw RelayError.invalid
    }

    static func enroll(
        _ invitation: PairingInvitation,
        compare: @escaping @MainActor (String) async throws -> Void
    ) async throws -> ServerConnection {
        try invitation.requireValid(at: Date())
        guard supports(invitation) else { throw RelayError.unsupported }
        let stream = try RelayStream(route: invitation.route)
        let expiry = Task {
            try await Task.sleep(for: .seconds(max(0, min(120, invitation.expiresAt.timeIntervalSinceNow))))
            stream.close()
        }
        defer {
            expiry.cancel()
            stream.close()
        }
        return try await withTaskCancellationHandler {
            let device = Curve25519.KeyAgreement.PrivateKey()
            let dial = P256.Signing.PrivateKey()
            let code = try await stream.open(
                key: invitationKey(invitation.secret), handshake: RelayHandshake(device: device, invitation: invitation)
            )
            try await stream.write(dial.publicKey.compressedRepresentation)
            let comparison = try PairingComparison(
                invitation: invitation, code: code, verifiedHostFingerprint: invitation.hostFingerprint
            )
            try Task.checkCancellation()
            try await compare(comparison.displayCode(for: invitation, at: Date()))
            let identity = try await stream.readExactly(1216)
            guard identity.prefix(32) == invitation.hostKey,
                  RelayHandshake.fingerprint(identity) == invitation.hostFingerprint else {
                throw PairingInvitation.Failure.identityChanged
            }
            _ = try MLKEM768.PublicKey(rawRepresentation: identity.dropFirst(32))
            let length = try await stream.readExactly(2).reduce(0) { $0 * 256 + Int($1) }
            guard (1...4096).contains(length) else { throw RelayError.invalid }
            let grant = try JSONDecoder().decode(Grant.self, from: try await stream.readExactly(length))
            try grant.verify(deviceKey: device.publicKey.rawRepresentation)
            let pair = Self(route: invitation.route, identity: identity, device: device.rawRepresentation,
                            dial: dial.rawRepresentation, bearer: grant.bearer)
            return try await pair.activate(invitation, receipt: Data(grant.grantId.utf8), stream: stream)
        } onCancel: {
            stream.close()
        }
    }

    private func activate(
        _ invitation: PairingInvitation, receipt: Data, stream: RelayStream
    ) async throws -> ServerConnection {
        try Task.checkCancellation()
        try invitation.requireValid(at: Date())
        let id = UUID()
        guard let url = URL(string: "moltis-relay://\(id.uuidString)") else { throw RelayError.invalid }
        let name = "Sheprd Relay · \(invitation.hostFingerprint.relayText.prefix(8))"
        var server = ServerConnection(id: id, name: name, url: url)
        server.keychainKey = Self.key(id)
        let encoded = try JSONEncoder().encode(self)
        guard KeychainHelper.save(key: server.keychainKey, data: encoded, deviceOnly: true) else {
            throw RelayError.storage
        }
        do {
            try await stream.write(receipt)
            guard try await stream.readExactly(receipt.count) == receipt else { throw RelayError.invalid }
            return server
        } catch {
            server.deleteApiKey()
            throw RelayError.interrupted
        }
    }
}
