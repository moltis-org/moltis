@testable import Moltis
import XCTest

final class PairingInvitationTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)
    private let binary = String(repeating: "A", count: 43)

    private func parse(_ fields: [String: Any] = [:]) throws -> PairingInvitation {
        let envelope: [String: Any] = [
            "v": 1, "route": binary, "hostX25519": binary, "hostFingerprint": binary,
            "secret": binary, "relays": ["https://relay.example"], "expiresAt": "2027-01-15T08:01:00.123Z"
        ]
        let json = try JSONSerialization.data(withJSONObject: envelope.merging(fields) { _, new in new })
        let encoded = json.base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        return try PairingInvitation("moltis-pair:" + encoded, now: now)
    }

    func testVersionOnePreview() throws {
        let invitation = try parse()
        XCTAssertEqual(invitation.relays.map(\.absoluteString), ["https://relay.example"])
        XCTAssertEqual(invitation.hostFingerprint, Data(repeating: 0, count: 32))
        XCTAssertEqual(invitation.expiresAt.timeIntervalSince(now), 60.123, accuracy: 0.001)
    }

    func testComparisonRequiresLiveInvitationMatchingPinAndSixASCIIDigits() throws {
        let invitation = try parse()
        let pin = invitation.hostFingerprint
        let challenge = try PairingComparison(invitation: invitation, code: "001234", verifiedHostFingerprint: pin)
        XCTAssertEqual(try challenge.displayCode(for: invitation, at: now), "001234")
        XCTAssertThrowsError(try challenge.displayCode(for: invitation, at: invitation.expiresAt))
        let changed = Data(repeating: 1, count: 32)
        XCTAssertThrowsError(try PairingComparison(
            invitation: invitation, code: "001234", verifiedHostFingerprint: changed
        ))
        XCTAssertThrowsError(try challenge.displayCode(for: parse(), at: now))
        for invalid in ["", "12345", "1234567", "１２３４５６", "12345a", "12345 "] {
            XCTAssertThrowsError(try PairingComparison(
                invitation: invitation, code: invalid, verifiedHostFingerprint: pin
            ))
        }
        XCTAssertThrowsError(try PairingComparison(
            invitation: invitation, code: "001234", verifiedHostFingerprint: Data()
        ))
    }

    func testRelayFixtureUTCOffset() throws {
        let invitation = try parse(["expiresAt": "2027-01-15T08:01:00.123+00:00"])
        XCTAssertEqual(invitation.expiresAt.timeIntervalSince(now), 60.123, accuracy: 0.001)
        XCTAssertThrowsError(try parse(["expiresAt": "2027-01-15T09:01:00+01:00"]))
    }

    func testExpiryMustBeOneCompleteUTCInstant() throws {
        for malformed in [
            "2027-01-15T08:01:00ZjunkZ", "2027-01-15T08:01:00-08:00Z",
            "2027-01-15T08:01:00.123Z+00:00", "2027-02-31T08:01:00Z"
        ] {
            XCTAssertThrowsError(try parse(["expiresAt": malformed]))
        }
        let instant = try parse(["expiresAt": "2027-01-15T08:01:00Z"])
        XCTAssertEqual(instant.expiresAt.timeIntervalSince(now), 60)
    }

    func testRelayPreviewRejectsEscapedAuthorityDelimitersAndEmptyPorts() throws {
        for host in ["a%40b", "a%2Fb", "a%00b", "a%23b", "a%3Ab", "relay.example:", "relay.example:/"] {
            XCTAssertThrowsError(try parse(["relays": ["https://" + host]]))
        }
        let origins = ["https://relay.example:8443", "https://[::1]:8443/"]
        XCTAssertEqual(try parse(["relays": origins]).relays.map(\.absoluteString), origins)
    }

    func testRejectsMalformedExpiredAndUnknownInvitations() {
        for fields: [String: Any] in [
            ["v": 2], ["secret": "bad"], ["route": binary + "="], ["hostFingerprint": "x"],
            ["hostX25519": String(repeating: "/", count: 43)], ["relays": []],
            ["relays": Array(repeating: "https://example.org", count: 4)],
            ["relays": ["https://user@example.org"]], ["relays": ["http://example.org"]],
            ["relays": ["https://example.org/path"]], ["relays": ["https://example.org?param=1"]],
            ["expiresAt": "2027-01-15T08:00:00Z"]
        ] {
            XCTAssertThrowsError(try parse(fields))
        }
    }
}
