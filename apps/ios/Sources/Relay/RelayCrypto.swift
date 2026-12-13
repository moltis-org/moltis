import CryptoKit
import Foundation

enum RelayError: LocalizedError {
    case invalid, unsupported, offline, storage, closed, interrupted

    var errorDescription: String? {
        switch self {
        case .invalid: return "Could not verify the encrypted connection. Create a new invitation on your Mac."
        case .unsupported: return "This relay or iOS version is unsupported. Try Tailscale instead."
        case .offline: return "Check that your Mac is awake and Sheprd Relay is connected."
        case .storage: return "Could not save this device in Keychain. Revoke it on the Mac before pairing again."
        case .closed: return "The pairing connection ended. Create a new invitation on your Mac."
        case .interrupted: return "Pairing was interrupted. Revoke any device listed on the Mac before trying again."
        }
    }
}

extension Data {
    var relayText: String {
        base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }

    static func relayDigest(_ bytes: Data) -> Data { Data(SHA256.hash(data: bytes)) }

    func derived(salt: Data, info: String = "", count: Int) -> Data {
        HKDF<SHA256>.deriveKey(
            inputKeyMaterial: SymmetricKey(data: self), salt: salt, info: Data(info.utf8), outputByteCount: count
        ).withUnsafeBytes { Data($0) }
    }

    var lengthBytes: Data {
        Data([UInt8(truncatingIfNeeded: count >> 8), UInt8(truncatingIfNeeded: count)])
    }
}

// One directional Noise cipher. A rekey changes only the key, never the counter.
struct RelayCipher {
    private var key: SymmetricKey
    private var sequence: UInt64 = 0

    init(_ material: Data) { key = SymmetricKey(data: material) }

    private func nonce(_ value: UInt64) throws -> ChaChaPoly.Nonce {
        let suffix = withUnsafeBytes(of: value.littleEndian) { Data($0) }
        return try ChaChaPoly.Nonce(data: Data(count: 4) + suffix)
    }

    mutating func seal(_ data: Data, authenticating hash: Data) throws -> Data {
        guard sequence < .max else { throw RelayError.invalid }
        let box = try ChaChaPoly.seal(data, using: key, nonce: nonce(sequence), authenticating: hash)
        sequence += 1
        return box.ciphertext + box.tag
    }

    mutating func open(_ data: Data, authenticating hash: Data) throws -> Data {
        guard sequence < .max, data.count >= 16 else { throw RelayError.invalid }
        let box = try ChaChaPoly.SealedBox(
            nonce: nonce(sequence), ciphertext: data.dropLast(16), tag: data.suffix(16)
        )
        let plain = try ChaChaPoly.open(box, using: key, authenticating: hash)
        sequence += 1
        return plain
    }

    mutating func rekey() throws {
        let box = try ChaChaPoly.seal(Data(count: 32), using: key, nonce: nonce(.max))
        key = SymmetricKey(data: box.ciphertext)
    }
}

struct RelayRecords {
    static let limit = 16 * 1024
    private var outbound: RelayCipher
    private var inbound: RelayCipher
    private var nextRotation = ContinuousClock.now + .seconds(600)
    private var count = 0

    init(send: Data, receive: Data) {
        outbound = RelayCipher(send)
        inbound = RelayCipher(receive)
    }

    mutating func encode(_ data: Data, now: ContinuousClock.Instant = .now) throws -> Data {
        guard data.count <= Self.limit else { throw RelayError.invalid }
        count += 1
        let rotate = now >= nextRotation || count >= 1 << 20
        var packet = Data([rotate ? 1 : 0]) + data.lengthBytes + data
        packet.append(Data(count: (256 - packet.count % 256) % 256))
        let sealed = try outbound.seal(packet, authenticating: Data())
        if rotate {
            try outbound.rekey()
            nextRotation = now + .seconds(600)
            count = 0
        }
        return sealed
    }

    mutating func decode(_ packet: Data) throws -> Data {
        let plain = Data(try inbound.open(packet, authenticating: Data()))
        guard plain.count >= 256, plain.count.isMultiple(of: 256), plain[0] <= 3 else { throw RelayError.invalid }
        let size = Int(plain[1]) * 256 + Int(plain[2])
        guard size <= Self.limit, size + 3 <= plain.count,
              plain.dropFirst(size + 3).allSatisfy({ $0 == 0 }) else { throw RelayError.invalid }
        if plain[0] & 2 != 0 { throw RelayError.closed }
        if plain[0] & 1 != 0 { try inbound.rekey() }
        return Data(plain[3..<(size + 3)])
    }
}

// Sheprd tunnel v1, Noise IKpsk2 initiator. The invitation authenticates the
// initial exchange. Subsequent streams use a fresh hybrid secret for the pinned host.
@available(iOS 26, *)
struct RelayHandshake {
    typealias PrivateKey = Curve25519.KeyAgreement.PrivateKey
    private let device: PrivateKey
    private let ephemeral = PrivateKey()
    private let secret: Data
    private var hash = Data.relayDigest(Data("Noise_IKpsk2_25519_ChaChaPoly_SHA256".utf8))
    private var chain: Data
    private(set) var first = Data()

    static func fingerprint(_ identity: Data) -> Data {
        .relayDigest(Data("sheprd-tunnel/identity/v1\0".utf8) + identity)
    }

    init(device: PrivateKey, invitation: PairingInvitation) throws {
        let secret = invitation.secret.derived(salt: Data("sheprd-tunnel/pairing/v1".utf8), info: "psk", count: 32)
        try self.init(device: device, route: invitation.route, host: invitation.hostKey,
                      pin: invitation.hostFingerprint, secret: secret, encapsulation: nil)
    }

    init(pair: RelayPair) throws {
        let publicKey = try MLKEM768.PublicKey(rawRepresentation: pair.identity.dropFirst(32))
        let result = try publicKey.encapsulate()
        try self.init(device: PrivateKey(rawRepresentation: pair.device), route: pair.route,
                      host: pair.identity.prefix(32), pin: Self.fingerprint(pair.identity),
                      secret: result.sharedSecret.withUnsafeBytes { Data($0) }, encapsulation: result.encapsulated)
    }

    private init(device: PrivateKey, route: Data, host: Data, pin: Data, secret: Data, encapsulation: Data?) throws {
        self.device = device
        self.secret = secret
        chain = hash
        let remote = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: host)
        mix(Data("sheprd-tunnel/v1\0".utf8) + Data([1, encapsulation == nil ? 2 : 1]) + route + pin)
        mix(host)
        first = ephemeral.publicKey.rawRepresentation
        mix(first)
        _ = derive(first)
        var cipher = try exchange(ephemeral, remote)
        let encryptedKey = try cipher.seal(device.publicKey.rawRepresentation, authenticating: hash)
        mix(encryptedKey)
        cipher = try exchange(device, remote)
        let payload = try cipher.seal(Data([1]) + (encapsulation ?? Data()), authenticating: hash)
        mix(payload)
        first.append(encryptedKey)
        first.append(payload)
    }

    private mutating func mix(_ bytes: Data) { hash = .relayDigest(hash + bytes) }

    private mutating func derive(_ material: Data, mixSecret: Bool = false) -> RelayCipher {
        let output = material.derived(salt: chain, count: mixSecret ? 96 : 64)
        chain = output.prefix(32)
        if mixSecret { mix(output[32..<64]) }
        return RelayCipher(output.suffix(32))
    }

    private mutating func exchange(
        _ local: PrivateKey, _ remote: Curve25519.KeyAgreement.PublicKey
    ) throws -> RelayCipher {
        let shared = try local.sharedSecretFromKeyAgreement(with: remote)
        return derive(shared.withUnsafeBytes { Data($0) })
    }

    mutating func finish(_ answer: Data) throws -> (RelayRecords, String) {
        guard answer.count == 49 else { throw RelayError.invalid }
        let remote = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: answer.prefix(32))
        mix(remote.rawRepresentation)
        _ = derive(remote.rawRepresentation)
        _ = try exchange(ephemeral, remote)
        _ = try exchange(device, remote)
        var cipher = derive(secret, mixSecret: true)
        let payload = Data(answer.dropFirst(32))
        guard try cipher.open(payload, authenticating: hash) == Data([1]) else { throw RelayError.invalid }
        mix(payload)
        let keys = Data().derived(salt: chain, count: 64)
        let digits = hash.derived(salt: Data("sheprd-tunnel/pairing-code/v1".utf8), info: "code", count: 4)
            .reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
        let records = RelayRecords(send: keys.prefix(32), receive: keys.suffix(32))
        return (records, String(format: "%06u", digits % 1_000_000))
    }
}
