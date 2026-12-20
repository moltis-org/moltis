@testable import Moltis
import XCTest

final class CloudDeployTests: XCTestCase {
    // MARK: - MoltisCloudInit Input Validation

    func testNormalizeServerNameAcceptsValidHostnames() throws {
        XCTAssertEqual(try MoltisCloudInit.normalizeServerName("  Moltis-NYC3-01 \n"), "moltis-nyc3-01")
        XCTAssertEqual(try MoltisCloudInit.normalizeServerName("a"), "a")
        XCTAssertEqual(try MoltisCloudInit.normalizeServerName("box-123"), "box-123")
    }

    func testNormalizeServerNameRejectsShellMetacharactersAndInvalidNames() {
        let invalid = [
            "",
            "   ",
            "-leading",
            "trailing-",
            "has space",
            "box;rm -rf /",
            "box$(whoami)",
            "box`id`",
            "box'quote",
            "box\"quote",
            "box|cat",
            "box&&true",
            "sub.domain",
            String(repeating: "a", count: 64)
        ]
        for candidate in invalid {
            XCTAssertThrowsError(
                try MoltisCloudInit.normalizeServerName(candidate),
                "Expected rejection for '\(candidate)'"
            )
        }
    }

    func testNormalizeDomainAcceptsValidAndEmptyInputs() throws {
        XCTAssertNil(try MoltisCloudInit.normalizeDomain(nil))
        XCTAssertNil(try MoltisCloudInit.normalizeDomain(""))
        XCTAssertNil(try MoltisCloudInit.normalizeDomain("   "))
        XCTAssertEqual(try MoltisCloudInit.normalizeDomain("AI.Example.COM."), "ai.example.com")
        XCTAssertEqual(try MoltisCloudInit.normalizeDomain("my-box.sub.example.org"), "my-box.sub.example.org")
    }

    func testNormalizeDomainRejectsInvalidHostnamesAndInjection() {
        let invalid = [
            "localhost",
            "singlelabel",
            "-bad.example.com",
            "bad-.example.com",
            "a..b.com",
            "box.example.com;id",
            "$(curl evil.test).example.com",
            "my box.example.com",
            "box_1.example.com"
        ]
        for candidate in invalid {
            XCTAssertThrowsError(
                try MoltisCloudInit.normalizeDomain(candidate),
                "Expected rejection for '\(candidate)'"
            )
        }
    }

    func testValidateBootstrapSecretRejectsWeakOrUnsafeSecrets() throws {
        let valid = MoltisCloudInit.randomSecret()
        XCTAssertEqual(try MoltisCloudInit.validateBootstrapSecret(valid), valid)
        XCTAssertThrowsError(try MoltisCloudInit.validateBootstrapSecret("short"))
        XCTAssertThrowsError(try MoltisCloudInit.validateBootstrapSecret("validlengthbut'quoted1234"))
        XCTAssertThrowsError(try MoltisCloudInit.validateBootstrapSecret("validlengthwith spaces1234"))
    }

    func testSanitizeDeviceLabelStripsUnsafeCharacters() {
        XCTAssertEqual(MoltisCloudInit.sanitizeDeviceLabel("Alice's iPhone; $(rm)"), "Alices iPhone rm")
        XCTAssertEqual(MoltisCloudInit.sanitizeDeviceLabel("!!!"), "iPhone")
    }

    // MARK: - Rendered Cloud-Init Structure

    func testRenderCloudInitContainsHardeningCaddyMoltisAndNoHardcodedSecrets() throws {
        let secret = "test_bootstrap_secret_0123456789ABCDEF"
        let cloudInit = try MoltisCloudInit.render(MoltisCloudInit.Params(
            serverName: "moltis-nyc3-test",
            customDomain: "ai.example.com",
            bootstrapSecret: secret,
            deviceName: "Test iPhone",
            prepullSandboxImage: true,
            enableHeadlessBrowser: true
        ))

        XCTAssertTrue(cloudInit.hasPrefix("#cloud-config\n"))
        XCTAssertTrue(cloudInit.contains("ssh_pwauth: false"))
        XCTAssertTrue(cloudInit.contains("- /opt/moltis/setup.sh"))

        let files = decodeWriteFiles(from: cloudInit)
        let compose = try XCTUnwrap(files["/opt/moltis/compose.yml"])
        let caddy = try XCTUnwrap(files["/opt/moltis/Caddyfile"])
        let setup = try XCTUnwrap(files["/opt/moltis/setup.sh"])

        // Compose hardening & Moltis env
        XCTAssertTrue(compose.contains("ghcr.io/moltis-org/moltis:latest"))
        XCTAssertTrue(compose.contains("MOLTIS_NO_TLS: \"true\""))
        XCTAssertTrue(compose.contains("MOLTIS_BEHIND_PROXY: \"true\""))
        XCTAssertTrue(compose.contains("MOLTIS_TRUSTED_PROXIES: \"\(MoltisCloudInit.trustedProxies)\""))
        XCTAssertTrue(compose.contains("MOLTIS_EXTERNAL_URL: \"https://${MOLTIS_DOMAIN:?set MOLTIS_DOMAIN}\""))
        XCTAssertTrue(compose.contains("MOLTIS_TOOLS__BROWSER__CONTAINER_HOST: \"host.docker.internal\""))
        XCTAssertTrue(compose.contains("host.docker.internal:host-gateway"))
        XCTAssertTrue(compose.contains("ipv4_address: \(MoltisCloudInit.moltisStaticIP)"))
        XCTAssertTrue(compose.contains("ipv4_address: \(MoltisCloudInit.caddyStaticIP)"))
        XCTAssertTrue(compose.contains("subnet: \(MoltisCloudInit.dockerNetworkSubnet)"))
        XCTAssertTrue(compose.contains("MOLTIS_DEPLOY_PLATFORM: \"digitalocean\""))
        XCTAssertTrue(compose.contains("/var/run/docker.sock:/var/run/docker.sock"))
        XCTAssertTrue(compose.contains("moltis-data:/data"))
        XCTAssertTrue(compose.contains("caddy:2-alpine"))
        XCTAssertTrue(compose.contains("BOOTSTRAP_SECRET"))
        XCTAssertFalse(compose.contains("mk_"))

        // Caddy HTTPS & protected bootstrap endpoints
        XCTAssertTrue(caddy.contains("{$MOLTIS_DOMAIN}"))
        XCTAssertTrue(caddy.contains("path /bootstrap/info"))
        XCTAssertTrue(caddy.contains("path /bootstrap/status"))
        XCTAssertTrue(caddy.contains("header Authorization \"Bearer {$BOOTSTRAP_SECRET}\""))
        XCTAssertTrue(caddy.contains("Cache-Control \"no-store\""))
        XCTAssertTrue(caddy.contains("reverse_proxy moltis:13131"))

        // Setup script UFW, swap, persistent IMDS container block, dynamic password, API key provisioning & 15m shred
        XCTAssertTrue(setup.contains("fallocate -l 2G /swapfile"))
        XCTAssertTrue(setup.contains("vm.swappiness=10"))
        XCTAssertTrue(setup.contains("ufw default deny incoming"))
        XCTAssertTrue(setup.contains("ufw allow 22/tcp"))
        XCTAssertTrue(setup.contains("ufw allow 80/tcp"))
        XCTAssertTrue(setup.contains("ufw allow 443/tcp"))
        XCTAssertTrue(
            setup.contains("ufw allow in from \(MoltisCloudInit.moltisStaticIP) to \"$DOCKER_GW\" port 32768:60999")
        )
        XCTAssertTrue(setup.contains("ufw --force enable"))
        XCTAssertTrue(setup.contains("DOCKER-USER -d 169.254.169.254 -j REJECT"))
        XCTAssertTrue(setup.contains("DOCKER-USER -d \(MoltisCloudInit.caddyStaticIP) -p tcp -m multiport --dports 80,443"))
        XCTAssertTrue(setup.contains("iptables -A DOCKER-USER -j DROP"))
        XCTAssertTrue(setup.contains("moltis-docker-firewall.service"))
        XCTAssertTrue(setup.contains("SERVER_NAME='moltis-nyc3-test'"))
        XCTAssertTrue(setup.contains("CUSTOM_DOMAIN='ai.example.com'"))
        XCTAssertTrue(setup.contains("BOOTSTRAP_SECRET='\(secret)'"))
        XCTAssertTrue(setup.contains("MOLTIS_PASSWORD=$(openssl rand"))
        XCTAssertTrue(setup.contains(".sslip.io"))
        XCTAssertTrue(setup.contains("/api/auth/login"))
        XCTAssertTrue(setup.contains("/api/auth/api-keys"))
        XCTAssertTrue(setup.contains("--on-active=15m"))
        XCTAssertTrue(setup.contains("rm -rf /opt/moltis/bootstrap"))
        XCTAssertTrue(setup.contains("PREPULL_SANDBOX='1'"))
        XCTAssertTrue(setup.contains("ENABLE_BROWSER='1'"))
        XCTAssertFalse(setup.contains("dop_v1_"))
    }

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

    // MARK: - Helpers

    private func decodeWriteFiles(from cloudInit: String) -> [String: String] {
        var result: [String: String] = [:]
        var currentPath: String?
        for line in cloudInit.components(separatedBy: .newlines) {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if trimmed.hasPrefix("- path: ") {
                currentPath = String(trimmed.dropFirst("- path: ".count))
            } else if trimmed.hasPrefix("content: "), let path = currentPath {
                let b64 = String(trimmed.dropFirst("content: ".count))
                if let data = Data(base64Encoded: b64), let text = String(data: data, encoding: .utf8) {
                    result[path] = text
                }
                currentPath = nil
            }
        }
        return result
    }
}
