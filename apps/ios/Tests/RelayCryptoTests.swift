import CryptoKit
@testable import Moltis
import XCTest

final class RelayCryptoTests: XCTestCase {
    private let key = Data(repeating: 17, count: 32)
    private let peer = Data(repeating: 3, count: 32)

    func testDirectionalRecordsRotateAndRejectTamperingReplayAndOversize() throws {
        var sender = RelayRecords(send: key, receive: peer)
        var receiver = RelayRecords(send: peer, receive: key)
        let payload = Data(repeating: 28, count: RelayRecords.limit)
        let record = try sender.encode(payload, now: .now + .seconds(601))
        XCTAssertEqual(record.count, 16 + 256 + RelayRecords.limit)
        var tampered = record
        tampered[tampered.startIndex] ^= 1
        XCTAssertThrowsError(try receiver.decode(tampered))
        XCTAssertThrowsError(try sender.decode(record))
        XCTAssertEqual(try receiver.decode(record), payload)
        XCTAssertThrowsError(try receiver.decode(record))
        XCTAssertEqual(try receiver.decode(sender.encode(Data([1]))), Data([1]))
        XCTAssertThrowsError(try sender.encode(payload + Data([1])))
    }

    func testAuthenticatedMalformedRecordsFailClosed() throws {
        for prefix: [UInt8] in [[0, 0, 1, 0, 1], [0, 2, 0], [4, 0, 0], [2, 0, 0]] {
            var cipher = RelayCipher(key)
            var records = RelayRecords(send: peer, receive: key)
            let plain = Data(prefix) + Data(count: 256 - prefix.count)
            let record = try cipher.seal(plain, authenticating: Data())
            XCTAssertThrowsError(try records.decode(record))
        }
    }

    func testNonProductionOriginCannotStartEnrollment() async throws {
        guard #available(iOS 26, *) else { return }
        let envelope: [String: Any] = [
            "v": 1, "route": key.relayText, "hostX25519": peer.relayText, "hostFingerprint": key.relayText,
            "secret": peer.relayText, "relays": ["https://sfo3.relay.sheprd.org.example"],
            "expiresAt": ISO8601DateFormatter().string(from: Date().addingTimeInterval(60))
        ]
        let raw = try JSONSerialization.data(withJSONObject: envelope)
        let invitation = try PairingInvitation("moltis-pair:" + raw.relayText)
        XCTAssertFalse(String(reflecting: invitation).contains(peer.relayText))
        do {
            _ = try await RelayPair.enroll(invitation) { _ in XCTFail("Unexpected comparison") }
            XCTFail("Unexpected pairing")
        } catch RelayError.unsupported {}
    }
}
