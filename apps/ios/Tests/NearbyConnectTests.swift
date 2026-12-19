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

        selection.reconcile(with: [])
        XCTAssertTrue(selection.dismissedServerIDs.isEmpty)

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

    // MARK: - DiscoveredServer & BonjourBrowser security helpers

    func testDiscoveredServerURLAndDisplayAddress() {
        XCTAssertEqual(studio.displayAddress, "studio.local:1313")
        XCTAssertEqual(studio.url?.absoluteString, "https://studio.local:1313")
    }

    func testNormalizedAdvertisedHostnameAcceptsLocalAndRejectsPublicDomains() {
        XCTAssertEqual(BonjourBrowser.normalizedAdvertisedHostname("studio"), "studio.local")
        XCTAssertEqual(BonjourBrowser.normalizedAdvertisedHostname("Studio-01.local."), "studio-01.local")
        XCTAssertEqual(BonjourBrowser.normalizedAdvertisedHostname("  mbp.local  "), "mbp.local")

        // Reject public/non-.local domains and invalid labels to prevent LAN redirection attacks.
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("moltis.evil.com"))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("sub.studio.local"))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("mac.home.arpa"))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("192.168.1.5"))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("-leading-dash"))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("trailing-dash-"))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname("   "))
        XCTAssertNil(BonjourBrowser.normalizedAdvertisedHostname(nil))
    }

    func testIsLocalNetworkHostRestrictsToLocalAndPrivateAddresses() {
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("studio.local"))
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("10.0.0.42"))
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("172.16.0.1"))
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("172.31.255.1"))
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("192.168.1.15"))
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("169.254.10.20"))
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("fe80::1"))
        XCTAssertTrue(BonjourBrowser.isLocalNetworkHost("fd12:3456::1"))

        XCTAssertFalse(BonjourBrowser.isLocalNetworkHost("moltis.evil.com"))
        XCTAssertFalse(BonjourBrowser.isLocalNetworkHost("8.8.8.8"))
        XCTAssertFalse(BonjourBrowser.isLocalNetworkHost("172.15.0.1"))
        XCTAssertFalse(BonjourBrowser.isLocalNetworkHost("172.32.0.1"))
        XCTAssertFalse(BonjourBrowser.isLocalNetworkHost("2606:4700:4700::1111"))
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

    func testCertificateTrustErrorDetectionExcludesGenericSecureConnectionFailure() {
        let untrusted = NSError(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateUntrusted)
        XCTAssertTrue(ConnectURLHelper.isCertificateTrustError(untrusted))

        let unknownRoot = NSError(domain: NSURLErrorDomain, code: NSURLErrorServerCertificateHasUnknownRoot)
        XCTAssertTrue(ConnectURLHelper.isCertificateTrustError(unknownRoot))

        let genericTLS = NSError(domain: NSURLErrorDomain, code: NSURLErrorSecureConnectionFailed)
        XCTAssertFalse(ConnectURLHelper.isCertificateTrustError(genericTLS))

        let timedOut = NSError(domain: NSURLErrorDomain, code: NSURLErrorTimedOut)
        XCTAssertFalse(ConnectURLHelper.isCertificateTrustError(timedOut))
    }

    func testMatchingSavedServerRequiresMatchingHostPortAndCredential() throws {
        let savedURL = try XCTUnwrap(URL(string: "https://studio.local:1313"))
        let saved = ServerConnection(name: "My Studio", url: savedURL)
        let keyless = ServerConnection(name: "No Key", url: savedURL)
        let wrongPortURL = try XCTUnwrap(URL(string: "https://studio.local:9999"))
        let wrongPort = ServerConnection(name: "Wrong Port", url: wrongPortURL)
        let credentialedIDs: Set<UUID> = [saved.id, wrongPort.id]

        XCTAssertNil(
            ConnectURLHelper.matchingSavedServer(
                for: studio,
                in: [keyless, wrongPort],
                hasCredential: { credentialedIDs.contains($0.id) }
            )
        )
        XCTAssertEqual(
            ConnectURLHelper.matchingSavedServer(
                for: studio,
                in: [keyless, wrongPort, saved],
                hasCredential: { credentialedIDs.contains($0.id) }
            )?.id,
            saved.id
        )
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
