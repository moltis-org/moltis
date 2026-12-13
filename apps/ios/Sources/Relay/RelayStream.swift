import CryptoKit
import Foundation

private struct RelayControl: Decodable {
    enum CodingKeys: String, CodingKey {
        case type = "t"
        case version, nonce, status
    }
    let type: String
    let version: Int?
    let nonce: String?
    let status: String?
}

/// Each connection carries a single byte stream. WebSocket chunks can split or
/// coalesce records independently of reads from the gateway.
@available(iOS 26, *)
actor RelayStream {
    static let host = "sfo3.relay.sheprd.org"
    private let session: URLSession
    private let socket: URLSessionWebSocketTask
    private var pending = Data()
    private var plaintext = Data()
    private var records: RelayRecords?
    private let route: Data

    init(route: Data) throws {
        self.route = route
        guard route.count == 32, let url = URL(string: "wss://\(Self.host)/v1/dial/\(route.relayText)") else {
            throw RelayError.invalid
        }
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = 20
        session = URLSession(configuration: config, delegate: RejectRedirect(), delegateQueue: nil)
        socket = session.webSocketTask(with: url)
        socket.maximumMessageSize = 65536
    }

    nonisolated func close() {
        socket.cancel(with: .goingAway, reason: nil)
        session.invalidateAndCancel()
    }

    private func control() async throws -> RelayControl {
        guard case let .string(text) = try await socket.receive() else { throw RelayError.invalid }
        return try JSONDecoder().decode(RelayControl.self, from: Data(text.utf8))
    }

    func open(key: P256.Signing.PrivateKey, handshake: RelayHandshake) async throws -> String {
        try Task.checkCancellation()
        socket.resume()
        let challenge = try await control()
        guard challenge.type == "challenge", challenge.version == 1,
              let nonce = challenge.nonce.flatMap(PairingInvitation.decode), nonce.count == 32 else {
            throw RelayError.invalid
        }
        let proof = Data("sheprd-relay/dial/v1\0\(Self.host)\0".utf8) + nonce + route
        let hello = [
            "key": key.publicKey.compressedRepresentation.relayText,
            "signature": try key.signature(for: proof).rawRepresentation.relayText
        ]
        let data = try JSONEncoder().encode(hello)
        guard let text = String(data: data, encoding: .utf8) else { throw RelayError.invalid }
        try await socket.send(.string(text))
        let reply = try await control()
        guard reply.type == "status", reply.status == "ok" else { throw RelayError.offline }
        var exchange = handshake
        try await sendPacket(exchange.first)
        let (keys, code) = try exchange.finish(try await packet())
        records = keys
        return code
    }

    private func sendPacket(_ bytes: Data) async throws {
        guard bytes.count <= Int(UInt16.max) else { throw RelayError.invalid }
        try await socket.send(.data(bytes.lengthBytes + bytes))
    }

    private func packet() async throws -> Data {
        while true {
            if pending.count >= 2 {
                let length = pending.prefix(2).reduce(0) { $0 * 256 + Int($1) }
                guard length > 0, length <= RelayRecords.limit + 272 else { throw RelayError.invalid }
                if pending.count >= length + 2 {
                    let result = Data(pending.dropFirst(2).prefix(length))
                    pending.removeFirst(length + 2)
                    return result
                }
            }
            guard case let .data(chunk) = try await socket.receive(), !chunk.isEmpty else { throw RelayError.closed }
            pending.append(chunk)
        }
    }

    func write(_ bytes: Data) async throws {
        guard let frame = try records?.encode(bytes) else { throw RelayError.invalid }
        try await sendPacket(frame)
    }

    func read() async throws -> Data {
        let frame = try await packet()
        guard let data = try records?.decode(frame) else { throw RelayError.invalid }
        return data
    }

    func readExactly(_ count: Int) async throws -> Data {
        while plaintext.count < count {
            let bytes = try await read()
            plaintext.append(bytes)
        }
        defer { plaintext.removeFirst(count) }
        return Data(plaintext.prefix(count))
    }

    func keepAlive() async throws {
        while true {
            try await Task.sleep(for: .seconds(30))
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                socket.sendPing { error in
                    if let error { continuation.resume(throwing: error) } else { continuation.resume() }
                }
            }
        }
    }
}
