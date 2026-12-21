@testable import Moltis
import XCTest

final class CloudDeployTests: XCTestCase {
    // MARK: - DigitalOcean OAuth PKCE & Stored Auth

    func testPKCEChallengeMatchesRFC7636Vector() {
        // RFC 7636 Appendix B test vector
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        XCTAssertEqual(DigitalOceanOAuth.pkceChallenge(verifier: verifier), expected)
    }

    func testBuildAuthorizeURLAndParseCallback() throws {
        let oauth = DigitalOceanOAuth()
        let url = try oauth.buildAuthorizeURL(
            clientID: "client-123",
            redirectURI: DigitalOceanOAuth.mobileRedirectURI,
            state: "state-xyz",
            challenge: "challenge-abc"
        )
        let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
        let items = Dictionary(
            uniqueKeysWithValues: (components.queryItems ?? []).compactMap { item in
                item.value.map { (item.name, $0) }
            }
        )
        XCTAssertEqual(items["client_id"], "client-123")
        XCTAssertEqual(items["redirect_uri"], "moltis://oauth/digitalocean")
        XCTAssertEqual(items["code_challenge_method"], "S256")
        XCTAssertEqual(items["state"], "state-xyz")

        let callback = try XCTUnwrap(URL(string: "moltis://oauth/digitalocean?code=auth-code-1&state=state-xyz"))
        XCTAssertEqual(try DigitalOceanOAuth.parseCallback(url: callback, expectedState: "state-xyz"), "auth-code-1")

        XCTAssertThrowsError(try DigitalOceanOAuth.parseCallback(url: callback, expectedState: "wrong-state"))

        let errorCallback = try XCTUnwrap(
            URL(string: "moltis://oauth/digitalocean?error=access_denied&state=state-xyz")
        )
        XCTAssertThrowsError(try DigitalOceanOAuth.parseCallback(url: errorCallback, expectedState: "state-xyz"))
    }

    func testStoredAuthDecodesOAuthJSONAndRawPAT() throws {
        let tokens = DigitalOceanOAuthTokens(
            clientID: "cid",
            accessToken: "acc",
            refreshToken: "ref",
            expiresAtUnix: 1_700_000_000
        )
        let oauthAuth = DigitalOceanStoredAuth.oauth(tokens)
        let encoded = try XCTUnwrap(oauthAuth.encodeStored())
        let decoded = try XCTUnwrap(DigitalOceanStoredAuth.decodeStored(encoded))
        XCTAssertEqual(decoded, oauthAuth)
        XCTAssertTrue(decoded.isOAuth)
        XCTAssertEqual(decoded.bearer, "acc")

        XCTAssertFalse(tokens.isExpiring(nowUnix: 1_699_999_000))
        XCTAssertTrue(tokens.isExpiring(nowUnix: 1_699_999_750))

        let patAuth = try XCTUnwrap(DigitalOceanStoredAuth.decodeStored("  dop_v1_example_token  "))
        XCTAssertEqual(patAuth, .personalToken("dop_v1_example_token"))
        XCTAssertFalse(patAuth.isOAuth)
        XCTAssertEqual(patAuth.bearer, "dop_v1_example_token")

        XCTAssertNil(DigitalOceanStoredAuth.decodeStored("   "))
    }

    @MainActor
    func testCancellationDetectionCoversURLSessionAndSwiftCancellation() {
        XCTAssertTrue(CloudDeployModel.isCancellationError(CancellationError()))
        XCTAssertTrue(CloudDeployModel.isCancellationError(URLError(.cancelled)))
        XCTAssertTrue(CloudDeployModel.isCancellationError(
            NSError(domain: NSURLErrorDomain, code: NSURLErrorCancelled)
        ))
        XCTAssertFalse(CloudDeployModel.isCancellationError(URLError(.timedOut)))
    }

    func testPendingCloudDeploymentRoundTripAndServerURL() throws {
        let withDomain = PendingCloudDeployment(
            dropletID: 42,
            serverName: "moltis-nyc3-ab12",
            region: "nyc3",
            customDomain: "ai.example.com",
            publicIP: "203.0.113.10",
            bootstrapSecret: "secret_0123456789abcdef",
            createdAt: Date(timeIntervalSince1970: 1_700_000_000)
        )
        let data = try JSONEncoder().encode(withDomain)
        let decoded = try JSONDecoder().decode(PendingCloudDeployment.self, from: data)
        XCTAssertEqual(decoded, withDomain)
        XCTAssertEqual(decoded.resolvedServerURL, "https://ai.example.com")

        let withSslip = PendingCloudDeployment(
            dropletID: 43,
            serverName: "moltis-sfo3-cd34",
            region: "sfo3",
            customDomain: nil,
            publicIP: "203.0.113.10",
            bootstrapSecret: "secret_0123456789abcdef",
            createdAt: Date(timeIntervalSince1970: 1_700_000_000)
        )
        XCTAssertEqual(withSslip.resolvedServerURL, "https://203-0-113-10.sslip.io")
    }

    func testPendingCloudDeploymentsPreservePerDropletCredentialsAndUpgradeLegacyPayload() throws {
        let first = PendingCloudDeployment(
            dropletID: 101,
            serverName: "moltis-nyc3-first",
            region: "nyc3",
            customDomain: nil,
            publicIP: nil,
            bootstrapSecret: "secret_first_0123456789abcd",
            createdAt: Date(timeIntervalSince1970: 1_700_000_000)
        )
        let second = PendingCloudDeployment(
            dropletID: 202,
            serverName: "moltis-sfo3-second",
            region: "sfo3",
            customDomain: "ai.example.com",
            publicIP: "198.51.100.20",
            bootstrapSecret: "secret_second_0123456789abc",
            createdAt: Date(timeIntervalSince1970: 1_700_000_100)
        )

        // Legacy single-object Keychain payload decodes cleanly as a 1-element list.
        let legacyData = try JSONEncoder().encode(first)
        XCTAssertEqual(PendingCloudDeployment.decodeList(from: legacyData), [first])

        // Adding a second pending deployment preserves the first droplet's credentials.
        let combined = PendingCloudDeployment.upserting(second, into: [first])
        XCTAssertEqual(combined.map(\.dropletID), [202, 101])
        XCTAssertEqual(combined.first { $0.dropletID == 101 }?.bootstrapSecret, first.bootstrapSecret)

        // Updating IP for droplet 101 only mutates droplet 101 and leaves droplet 202 intact.
        let updated = try XCTUnwrap(PendingCloudDeployment.updatingIP("203.0.113.10", for: 101, in: combined))
        XCTAssertEqual(updated.first { $0.dropletID == 101 }?.publicIP, "203.0.113.10")
        XCTAssertEqual(updated.first { $0.dropletID == 202 }?.publicIP, "198.51.100.20")
        XCTAssertNil(PendingCloudDeployment.updatingIP("203.0.113.10", for: 101, in: updated))

        // Removing one droplet leaves the other droplet resumable and round-trips cleanly.
        let remaining = PendingCloudDeployment.removing(dropletID: 202, from: updated)
        let encodedList = try JSONEncoder().encode(remaining)
        let decodedList = PendingCloudDeployment.decodeList(from: encodedList)
        XCTAssertEqual(decodedList.map(\.dropletID), [101])
        XCTAssertEqual(decodedList.first?.bootstrapSecret, first.bootstrapSecret)
    }

    // MARK: - Droplet Presets & Sizing

    func testPresetsMatchAssistantSpecs() {
        XCTAssertEqual(DropletPreset.starter.slug, "s-1vcpu-2gb")
        XCTAssertEqual(DropletPreset.starter.estMonthlyUSD, 12)
        XCTAssertEqual(DropletPreset.standard.slug, "s-2vcpu-4gb")
        XCTAssertEqual(DropletPreset.standard.estMonthlyUSD, 24)
        XCTAssertTrue(DropletPreset.standard.isRecommended)
        XCTAssertEqual(DropletPreset.power.slug, "s-4vcpu-8gb")
        XCTAssertEqual(DropletPreset.power.estMonthlyUSD, 48)
        XCTAssertEqual(DropletPreset.heavy.slug, "s-8vcpu-16gb")
        XCTAssertEqual(DropletPreset.heavy.estMonthlyUSD, 96)
    }

    func testDropletSizingFiltersSearchesAndResolves() {
        let sizes = [
            DropletSize(
                slug: "s-1vcpu-1gb", memoryMB: 1024, vcpus: 1, diskGB: 25,
                priceMonthly: 6, priceHourly: 0.009, regions: ["nyc3"], available: true, description: "Too small"
            ),
            DropletSize(
                slug: "s-2vcpu-4gb", memoryMB: 4096, vcpus: 2, diskGB: 80,
                priceMonthly: 24, priceHourly: 0.036, regions: ["nyc3"], available: true, description: "Basic"
            ),
            DropletSize(
                slug: "s-4vcpu-8gb", memoryMB: 8192, vcpus: 4, diskGB: 160,
                priceMonthly: 48, priceHourly: 0.071, regions: ["nyc3", "sfo3"], available: true, description: "Basic"
            ),
            DropletSize(
                slug: "c-8", memoryMB: 16384, vcpus: 8, diskGB: 100,
                priceMonthly: 168, priceHourly: 0.25, regions: ["sfo3"], available: true, description: "CPU"
            )
        ]

        // Excludes < 2 GB and filters by region
        let nyc3 = DropletSizing.sizes(in: "nyc3", from: sizes)
        XCTAssertEqual(nyc3.map(\.slug), ["s-2vcpu-4gb", "s-4vcpu-8gb"])

        // Search by preset title, vCPU, RAM, tier, and slug
        XCTAssertEqual(DropletSizing.search(nyc3, query: "Standard").map(\.slug), ["s-2vcpu-4gb"])
        XCTAssertEqual(DropletSizing.search(nyc3, query: "4 vcpu").map(\.slug), ["s-4vcpu-8gb"])
        XCTAssertEqual(DropletSizing.search(nyc3, query: "8 gb").map(\.slug), ["s-4vcpu-8gb"])
        XCTAssertEqual(
            DropletSizing.search(DropletSizing.sizes(in: "sfo3", from: sizes), query: "cpu-optimized").map(\.slug),
            ["c-8"]
        )

        // Resolution keeps exact match when available, falls back to closest when absent
        XCTAssertEqual(DropletSizing.resolve(desiredSlug: "s-2vcpu-4gb", in: "nyc3", from: sizes), "s-2vcpu-4gb")
        XCTAssertEqual(DropletSizing.resolve(desiredSlug: "s-2vcpu-4gb", in: "sfo3", from: sizes), "s-4vcpu-8gb")
        XCTAssertNil(DropletSizing.resolve(desiredSlug: "s-2vcpu-4gb", in: "ams3", from: sizes))
    }

    func testVerifyResolvedIPsRejectsMismatch() throws {
        XCTAssertNoThrow(
            try DigitalOceanClient.verifyResolvedIPs(
                host: "1-2-3-4.sslip.io", expectedIP: "1.2.3.4", resolved: ["1.2.3.4"]
            )
        )
        XCTAssertThrowsError(
            try DigitalOceanClient.verifyResolvedIPs(
                host: "1-2-3-4.sslip.io", expectedIP: "1.2.3.4", resolved: ["9.9.9.9"]
            )
        )
    }

    func testNewLiveActivityStepsPreservePrivacyInvariants() {
        for step in [MoltisActivityAttributes.Step.approvalNeeded, .deploying] {
            let state = MoltisActivityAttributes.ContentState(
                currentStep: step,
                previousStep: .starting,
                secondPreviousStep: nil,
                stepStartDate: Date(),
                stepNumber: 1
            )
            XCTAssertFalse(state.isFinished)
            XCTAssertFalse(step.icon.isEmpty)
            XCTAssertFalse(step.compactLabel.isEmpty)
        }
    }
}
