import XCTest

@MainActor
final class PairingInvitationUITests: XCTestCase {
    private func invitation(_ relay: String) throws -> URL {
        let binary = String(repeating: "A", count: 43)
        let envelope: [String: Any] = [
            "v": 1, "route": binary, "hostX25519": binary, "hostFingerprint": binary,
            "secret": binary, "relays": [relay],
            "expiresAt": ISO8601DateFormatter().string(from: Date().addingTimeInterval(110))
        ]
        let data = try JSONSerialization.data(withJSONObject: envelope)
        let encoded = data.base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        return try XCTUnwrap(URL(string: "moltis-pair:" + encoded))
    }

    func testOpenInvitationReviewsPublicDetailsOnly() throws {
        let app = XCUIApplication()
        let binary = String(repeating: "A", count: 43)
        app.open(try invitation("https://relay.example"))
        XCTAssertTrue(app.staticTexts["https://relay.example"].waitForExistence(timeout: 8))
        XCTAssertFalse(app.buttons["Pair with Mac"].exists)
        let fingerprint = Array(repeating: "00000000", count: 8).joined(separator: " ")
        XCTAssertTrue(app.staticTexts[fingerprint].exists)
        XCTAssertFalse(app.debugDescription.contains(binary))
        app.buttons["Done"].tap()
        XCTAssertTrue(app.staticTexts["https://relay.example"].waitForNonExistence(timeout: 4))
    }

    func testSupportedInviteWaitsForConsent() throws {
        let app = XCUIApplication()
        app.open(try invitation("https://sfo3.relay.sheprd.org"))
        XCTAssertTrue(app.buttons["Done"].waitForExistence(timeout: 8))
        if #available(iOS 26, *) {
            XCTAssertTrue(app.buttons["Pair with Mac"].exists)
        } else {
            XCTAssertFalse(app.buttons["Pair with Mac"].exists)
        }
        XCTAssertFalse(app.buttons["Cancel"].exists)
        app.buttons["Done"].tap()
    }

    func testMalformedLinkShowsAnError() throws {
        let app = XCUIApplication()
        app.open(try XCTUnwrap(URL(string: "moltis-pair:invalid")))
        XCTAssertTrue(app.alerts.staticTexts["This pairing invitation is invalid."].waitForExistence(timeout: 8))
    }
}
