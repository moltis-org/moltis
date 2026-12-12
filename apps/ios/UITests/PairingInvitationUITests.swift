import XCTest

@MainActor
final class PairingInvitationUITests: XCTestCase {
    func testOpenInvitationReviewsPublicDetailsOnly() throws {
        let app = XCUIApplication()
        let binary = String(repeating: "A", count: 43)
        let envelope: [String: Any] = [
            "v": 1, "route": binary, "hostX25519": binary, "hostFingerprint": binary,
            "secret": binary, "relays": ["https://relay.example"],
            "expiresAt": ISO8601DateFormatter().string(from: Date().addingTimeInterval(110))
        ]
        let data = try JSONSerialization.data(withJSONObject: envelope)
        let encoded = data.base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        app.open(try XCTUnwrap(URL(string: "moltis-pair:" + encoded)))
        XCTAssertTrue(app.staticTexts["https://relay.example"].waitForExistence(timeout: 8))
        let fingerprint = Array(repeating: "00000000", count: 8).joined(separator: " ")
        XCTAssertTrue(app.staticTexts[fingerprint].exists)
        XCTAssertFalse(app.debugDescription.contains(binary))
        app.buttons["Done"].tap()
        XCTAssertTrue(app.staticTexts["https://relay.example"].waitForNonExistence(timeout: 4))
    }

    func testMalformedLinkShowsAnError() throws {
        let app = XCUIApplication()
        app.open(try XCTUnwrap(URL(string: "moltis-pair:invalid")))
        XCTAssertTrue(app.alerts.staticTexts["This pairing invitation is invalid."].waitForExistence(timeout: 8))
    }
}
