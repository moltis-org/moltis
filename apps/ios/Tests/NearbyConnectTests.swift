@testable import Moltis
import Network
import XCTest

@MainActor
final class NearbyConnectTests: XCTestCase {
    private let studio = DiscoveredServer(
        id: "studio",
        name: "Fabien's Mac Studio",
        host: "studio.local",
        port: 1313,
        version: "20261218"
    )
    private let laptop = DiscoveredServer(
        id: "mbp",
        name: "MacBook Pro",
        host: "mbp.local",
        port: 65085,
        version: "20261218"
    )

    // MARK: - NearbyProximitySelection

    func testActiveServerReturnsFirstDiscoveredImmediately() {
        let selection = NearbyProximitySelection()
        XCTAssertNil(selection.activeServer(in: []))
        XCTAssertEqual(selection.activeServer(in: [studio]), studio)
        XCTAssertEqual(selection.activeServer(in: [studio, laptop]), studio)
    }

    func testDismissAllHidesCurrentServersUntilNewOneArrives() {
        var selection = NearbyProximitySelection()
        selection.dismissAll(in: [studio])

        XCTAssertNil(selection.activeServer(in: [studio]))
        // A newly discovered server surfaces immediately even while an earlier one stays dismissed.
        XCTAssertEqual(selection.activeServer(in: [studio, laptop]), laptop)
    }

    func testReopenClearsDismissalsAndOptionallySelectsServer() {
        var selection = NearbyProximitySelection()
        selection.dismissAll(in: [studio, laptop])
        XCTAssertNil(selection.activeServer(in: [studio, laptop]))

        selection.reopen(selecting: laptop.id)
        XCTAssertEqual(selection.activeServer(in: [studio, laptop]), laptop)

        selection.dismissAll(in: [studio, laptop])
        selection.reopen()
        XCTAssertEqual(selection.activeServer(in: [studio, laptop]), studio)
    }

    func testSelectSwitchesBetweenMultipleNearbyServers() {
        var selection = NearbyProximitySelection()
        selection.select(laptop.id)
        XCTAssertEqual(selection.activeServer(in: [studio, laptop]), laptop)

        selection.select(studio.id)
        XCTAssertEqual(selection.activeServer(in: [studio, laptop]), studio)
    }

    func testReconcilePrunesDisappearedServersSoReturningServerPopsUpAgain() {
        var selection = NearbyProximitySelection()
        selection.dismissAll(in: [studio])
        XCTAssertNil(selection.activeServer(in: [studio]))

        // Server goes offline on the LAN.
        selection.reconcile(with: [])
        XCTAssertTrue(selection.dismissedServerIDs.isEmpty)

        // When it comes back online, it surfaces again.
        XCTAssertEqual(selection.activeServer(in: [studio]), studio)
    }

    func testReconcileClearsSelectedServerWhenItDisappears() {
        var selection = NearbyProximitySelection()
        selection.select(laptop.id)
        XCTAssertEqual(selection.activeServer(in: [studio, laptop]), laptop)

        selection.reconcile(with: [studio])
        XCTAssertNil(selection.selectedServerID)
        XCTAssertEqual(selection.activeServer(in: [studio]), studio)
    }

    // MARK: - DiscoveredServer & BonjourBrowser helpers

    func testDiscoveredServerURLsAndDisplayAddress() {
        XCTAssertEqual(studio.displayAddress, "studio.local:1313")
        XCTAssertEqual(studio.url?.absoluteString, "https://studio.local:1313")
        XCTAssertEqual(studio.caCertURL?.absoluteString, "http://studio.local:1314/certs/ca.pem")

        let maxPort = DiscoveredServer(id: "max", name: "Max", host: "max.local", port: UInt16.max, version: nil)
        XCTAssertNil(maxPort.caCertURL)
    }

    func testNormalizedAdvertisedHostname() {
        XCTAssertEqual(BonjourBrowser.normalizedAdvertisedHostname("studio"), "studio.local")
        XCTAssertEqual(BonjourBrowser.normalizedAdvertisedHostname("studio.local."), "studio.local")
        XCTAssertEqual(BonjourBrowser.normalizedAdvertisedHostname("  mac.home.arpa. "), "mac.home.arpa")
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("   "))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname(nil))
    }

    func testNormalizedResolvedHostStripsIPv6ScopeAndTrailingDot() {
        XCTAssertEqual(BonjourBrowser.normalizedResolvedHost("fe80::1%en0"), "fe80::1")
        XCTAssertEqual(BonjourBrowser.normalizedResolvedHost("studio.local."), "studio.local")
    }

    func testLocalNetworkDeniedDetection() {
        let denied = NWError.dns(-65570)
        XCTAssertTrue(BonjourBrowser.isLocalNetworkDenied(denied))

        let other = NWError.dns(-65537)
        XCTAssertFalse(BonjourBrowser.isLocalNetworkDenied(other))
    }

    // MARK: - ConnectURLHelper

    func testNormalizeURLAddsHTTPSWhenMissing() {
        XCTAssertEqual(ConnectURLHelper.normalizeURL("moltis.example.com"), "https://moltis.example.com")
        XCTAssertEqual(ConnectURLHelper.normalizeURL("  https://a.example:8443  "), "https://a.example:8443")
        XCTAssertEqual(ConnectURLHelper.normalizeURL("http://localhost:1313"), "http://localhost:1313")
    }

    func testCertificateTrustErrorDetection() {
        let untrusted = NSError(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateUntrusted)
        XCTAssertTrue(ConnectURLHelper.isCertificateTrustError(untrusted))

        let unknownRoot = NSError(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateHasUnknownRoot)
        XCTAssertTrue(ConnectURLHelper.isCertificateTrustError(unknownRoot))

        let timedOut = NSError(domain: NSURLErrorDomain, code: NSURLErrorTimedOut)
        XCTAssertFalse(ConnectURLHelper.isCertificateTrustError(timedOut))
    }

    func testPasskeyDomainAssociationErrorMessage() throws {
        let url = try XCTUnwrap(URL(string: "https://studio.local:1313"))
        let mismatch = NSError(
            domain: "ASAuthorizationError",
            code: 1001,
            userInfo: [NSLocalizedDescriptionKey: "Application is not associated with domain studio.local"]
        )
        let message = ConnectURLHelper.passkeyDomainAssociationErrorMessage(mismatch, serverURL: url)
        XCTAssertEqual(
            message,
            "Passkey sign-in is not available for studio.local in this iOS app. Use Password instead."
        )

        let generic = NSError(
            domain: "ASAuthorizationError",
            code: 1000,
            userInfo: [NSLocalizedDescriptionKey: "Cancelled"]
        )
        XCTAssertNil(ConnectURLHelper.passkeyDomainAssociationErrorMessage(generic, serverURL: url))
    }
}
