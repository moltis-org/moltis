@testable import Moltis
import XCTest

final class CloudInitTests: XCTestCase {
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
        let page = try XCTUnwrap(files["/opt/moltis/ios-passkey.html"])
        XCTAssertTrue(page.contains("navigator.credentials.create"))
        XCTAssertTrue(page.contains("moltis://passkey/"))
        XCTAssertFalse(page.contains(secret))
        XCTAssertFalse(page.contains("/api/auth/"))
        XCTAssertLessThan(cloudInit.utf8.count, 64 * 1024)
        assertComposeAndCaddyHardening(
            compose: try XCTUnwrap(files["/opt/moltis/compose.yml"]),
            caddy: try XCTUnwrap(files["/opt/moltis/Caddyfile"])
        )
        let setup = try XCTUnwrap(files["/opt/moltis/setup.sh"])
        try assertGatewayWaitBeforePairing(setup)
        assertSetupScriptHardening(setup: setup, secret: secret)
    }

    private func assertComposeAndCaddyHardening(compose: String, caddy: String) {
        let composeChecks = [
            "ghcr.io/moltis-org/moltis:latest",
            "MOLTIS_NO_TLS: \"true\"",
            "MOLTIS_BEHIND_PROXY: \"true\"",
            "MOLTIS_TRUSTED_PROXIES: \"\(MoltisCloudInit.trustedProxies)\"",
            "MOLTIS_EXTERNAL_URL: \"https://${MOLTIS_DOMAIN:?set MOLTIS_DOMAIN}\"",
            "MOLTIS_TOOLS__BROWSER__CONTAINER_HOST: \"host.docker.internal\"",
            "host.docker.internal:host-gateway",
            "ipv4_address: \(MoltisCloudInit.moltisStaticIP)",
            "ipv4_address: \(MoltisCloudInit.caddyStaticIP)",
            "subnet: \(MoltisCloudInit.dockerNetworkSubnet)",
            "MOLTIS_DEPLOY_PLATFORM: \"digitalocean\"",
            "/var/run/docker.sock:/var/run/docker.sock",
            "moltis-data:/data",
            "moltis-home:/root",
            "caddy:2-alpine",
            "./ios-passkey.html:/srv/ios-passkey.html:ro",
            "BOOTSTRAP_SECRET"
        ]
        for expected in composeChecks {
            XCTAssertTrue(compose.contains(expected), "compose.yml missing: \(expected)")
        }
        XCTAssertFalse(compose.contains("mk_"))

        for expected in [
            "{$MOLTIS_DOMAIN}",
            "path /bootstrap/info",
            "path /bootstrap/status",
            "handle /ios-passkey.html",
            "header X-Moltis-Passkey \"1\"",
            "header Authorization \"Bearer {$BOOTSTRAP_SECRET}\"",
            "Cache-Control \"no-store\"",
            "reverse_proxy moltis:13131"
        ] {
            XCTAssertTrue(caddy.contains(expected), "Caddyfile missing: \(expected)")
        }
    }

    private func assertGatewayWaitBeforePairing(_ setup: String) throws {
        // A cold browser image pull on a Starter droplet can exceed 90 seconds.
        let beforePairing = try XCTUnwrap(setup.range(of: "STEP_ID=\"pair\"")).lowerBound
        let startup = setup[..<beforePairing]
        XCTAssertTrue(startup.contains("report_at=$((SECONDS + 300))"))
        XCTAssertTrue(startup.contains("give_up_at=$((SECONDS + 3600))"))
        XCTAssertTrue(startup.contains("until curl -fsS --max-time 2 http://127.0.0.1:13131/health"))
        XCTAssertTrue(startup.contains("if (( SECONDS >= give_up_at )); then"))
        XCTAssertTrue(startup.contains("if (( reported == 0 && SECONDS >= report_at )); then"))
        XCTAssertTrue(startup.contains("write_status moltis failed"))
        XCTAssertTrue(startup.contains("exit 1"))
        // A late start must clear the reported failure so Resume Pairing can succeed.
        let clearError = try XCTUnwrap(startup.range(of: "rm -f /opt/moltis/bootstrap/steps/_error"))
        let gatewayDone = try XCTUnwrap(startup.range(of: "write_status moltis done"))
        XCTAssertLessThan(clearError.lowerBound, gatewayDone.lowerBound)
        XCTAssertEqual(setup.components(separatedBy: "http://127.0.0.1:13131/health").count, 2)
    }

    private func assertSetupScriptHardening(setup: String, secret: String) {
        let caddyIngressRule = "DOCKER-USER -d \(MoltisCloudInit.caddyStaticIP) -p tcp -m multiport --dports 80,443"
        let setupChecks = [
            "fallocate -l 2G /swapfile",
            "vm.swappiness=10",
            "ufw default deny incoming",
            "ufw allow 22/tcp",
            "ufw allow 80/tcp",
            "ufw allow 443/tcp",
            "ufw allow in from \(MoltisCloudInit.moltisStaticIP) to \"$DOCKER_GW\" port 32768:60999",
            "ufw --force enable",
            "DOCKER-USER -d 169.254.169.254 -j REJECT",
            caddyIngressRule,
            "iptables -A DOCKER-USER -j DROP",
            "moltis-docker-firewall.service",
            "SERVER_NAME='moltis-nyc3-test'",
            "CUSTOM_DOMAIN='ai.example.com'",
            "BOOTSTRAP_SECRET='\(secret)'",
            "MOLTIS_PASSWORD=$(openssl rand",
            "\"admin_password\": os.environ[\"MOLTIS_PW\"]",
            "0o600",
            ".sslip.io",
            "/api/auth/login",
            "/api/auth/api-keys",
            "--on-active=15m",
            "rm -rf /opt/moltis/bootstrap",
            "PREPULL_SANDBOX='1'",
            "ENABLE_BROWSER='1'"
        ]
        for expected in setupChecks {
            XCTAssertTrue(setup.contains(expected), "setup.sh missing: \(expected)")
        }
        XCTAssertFalse(setup.contains("dop_v1_"))
    }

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
