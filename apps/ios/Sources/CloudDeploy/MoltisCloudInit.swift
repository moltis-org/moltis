import Foundation
import Security

/// Renders a hardened Ubuntu 24.04 `#cloud-config` user-data payload that
/// provisions a self-hosted Moltis assistant behind automatic Let's Encrypt
/// HTTPS (Caddy), with native Docker sandboxing, persistent `/data` storage,
/// optional pre-pulled sandbox & headless browser images, and zero-touch
/// API-key bootstrap.
enum MoltisCloudInit {
    static let caddyImage = "caddy:2-alpine"
    static let moltisImage = "ghcr.io/moltis-org/moltis:latest"
    static let sandboxImage = "ubuntu:25.10"
    static let browserImage = "docker.io/browserless/chrome"
    static let dockerNetworkSubnet = "172.28.0.0/24"
    static let caddyStaticIP = "172.28.0.2"
    static let moltisStaticIP = "172.28.0.3"
    static let trustedProxies = "172.28.0.2/32,127.0.0.1/32"

    enum ValidationError: Error, LocalizedError, Equatable {
        case invalidServerName(String)
        case invalidDomain(String)
        case invalidBootstrapSecret
        case missingPasskeyPage

        var errorDescription: String? {
            switch self {
            case let .invalidServerName(name):
                "Invalid server name '\(name)'. Use lowercase letters, numbers, and hyphens."
            case let .invalidDomain(domain):
                "Invalid custom domain '\(domain)'."
            case .invalidBootstrapSecret:
                "Invalid bootstrap secret."
            case .missingPasskeyPage:
                "The app is missing its passkey registration page."
            }
        }
    }

    struct Params: Equatable, Sendable {
        let serverName: String
        let customDomain: String?
        let bootstrapSecret: String
        let deviceName: String
        let prepullSandboxImage: Bool
        let enableHeadlessBrowser: Bool

        init(
            serverName: String,
            customDomain: String? = nil,
            bootstrapSecret: String,
            deviceName: String = "iPhone",
            prepullSandboxImage: Bool = true,
            enableHeadlessBrowser: Bool = false
        ) {
            self.serverName = serverName
            self.customDomain = customDomain
            self.bootstrapSecret = bootstrapSecret
            self.deviceName = deviceName
            self.prepullSandboxImage = prepullSandboxImage
            self.enableHeadlessBrowser = enableHeadlessBrowser
        }
    }

    static func normalizeServerName(_ raw: String) throws -> String {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789-")
        guard !name.isEmpty,
              name.count <= 63,
              !name.hasPrefix("-"),
              !name.hasSuffix("-"),
              name.unicodeScalars.allSatisfy({ allowed.contains($0) })
        else {
            throw ValidationError.invalidServerName(raw)
        }
        return name
    }

    static func normalizeDomain(_ raw: String?) throws -> String? {
        guard let raw else { return nil }
        let trimmed = raw
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "."))
            .lowercased()
        if trimmed.isEmpty { return nil }
        let labels = trimmed.split(separator: ".", omittingEmptySubsequences: false)
        let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789-")
        let valid = trimmed.count <= 253 && labels.count >= 2 && labels.allSatisfy { label in
            !label.isEmpty
                && label.count <= 63
                && !label.hasPrefix("-")
                && !label.hasSuffix("-")
                && label.unicodeScalars.allSatisfy { allowed.contains($0) }
        }
        guard valid else { throw ValidationError.invalidDomain(raw) }
        return trimmed
    }

    static func validateBootstrapSecret(_ raw: String) throws -> String {
        let allowed = CharacterSet(
            charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_"
        )
        guard raw.count >= 16,
              raw.count <= 256,
              raw.unicodeScalars.allSatisfy({ allowed.contains($0) })
        else {
            throw ValidationError.invalidBootstrapSecret
        }
        return raw
    }

    static func sanitizeDeviceLabel(_ raw: String) -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: " ._-"))
        let cleaned = String(
            raw.unicodeScalars.filter { $0.isASCII && allowed.contains($0) }
        ).trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.isEmpty { return "iPhone" }
        return String(cleaned.prefix(48))
    }

    static func randomSecret() -> String {
        DigitalOceanOAuth.randomURLSafe(byteCount: 32)
    }

    static func defaultServerName(region: String) -> String {
        var bytes = [UInt8](repeating: 0, count: 2)
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        let suffix = String(format: "%02x%02x", bytes[0], bytes[1])
        let clean = region.lowercased().filter { $0.isASCII && ($0.isLetter || $0.isNumber) }
        return "moltis-\(clean.isEmpty ? "cloud" : clean)-\(suffix)"
    }

    static func render(_ params: Params) throws -> String {
        let serverName = try normalizeServerName(params.serverName)
        let domain = try normalizeDomain(params.customDomain) ?? ""
        let secret = try validateBootstrapSecret(params.bootstrapSecret)
        let deviceLabel = sanitizeDeviceLabel(params.deviceName)

        let composeB64 = Data(composeYAML.utf8).base64EncodedString()
        let caddyB64 = Data(caddyfile.utf8).base64EncodedString()
        guard let page = Bundle.main.url(forResource: "MoltisPasskey", withExtension: "html") else {
            throw ValidationError.missingPasskeyPage
        }
        let passkeyB64 = try Data(contentsOf: page).base64EncodedString()
        let setupB64 = Data(
            setupScript(
                serverName: serverName,
                domain: domain,
                bootstrapSecret: secret,
                deviceLabel: deviceLabel,
                prepullSandboxImage: params.prepullSandboxImage,
                enableHeadlessBrowser: params.enableHeadlessBrowser
            ).utf8
        ).base64EncodedString()

        return """
        #cloud-config
        ssh_pwauth: false
        write_files:
          - path: /opt/moltis/compose.yml
            permissions: "0644"
            encoding: b64
            content: \(composeB64)
          - path: /opt/moltis/Caddyfile
            permissions: "0644"
            encoding: b64
            content: \(caddyB64)
          - path: /opt/moltis/ios-passkey.html
            permissions: "0644"
            encoding: b64
            content: \(passkeyB64)
          - path: /opt/moltis/setup.sh
            permissions: "0700"
            encoding: b64
            content: \(setupB64)

        runcmd:
          - /opt/moltis/setup.sh
        """
    }

    static var composeYAML: String {
        """
        name: moltis

        services:
          moltis:
            image: \(moltisImage)
            restart: unless-stopped
            user: "0:0"
            command: ["--bind", "0.0.0.0", "--port", "13131", "--no-tls"]
            ports:
              - "127.0.0.1:13131:13131"
            env_file: .env
            environment:
              MOLTIS_NO_TLS: "true"
              MOLTIS_BEHIND_PROXY: "true"
              MOLTIS_TRUSTED_PROXIES: "\(trustedProxies)"
              MOLTIS_EXTERNAL_URL: "https://${MOLTIS_DOMAIN:?set MOLTIS_DOMAIN}"
              MOLTIS_DEPLOY_PLATFORM: "digitalocean"
              MOLTIS_CONFIG_DIR: "/data/config"
              MOLTIS_DATA_DIR: "/data"
              MOLTIS_TOOLS__BROWSER__CONTAINER_HOST: "host.docker.internal"
            extra_hosts:
              - "host.docker.internal:host-gateway"
            networks:
              moltis-net:
                ipv4_address: \(moltisStaticIP)
            volumes:
              - moltis-data:/data
              # Coding agents (claude, codex, ...) install under ~/.local and keep
              # their sign-ins in ~/.claude, ~/.codex, etc. Persist /root so they
              # survive container re-creation on image updates.
              - moltis-home:/root
              - /var/run/docker.sock:/var/run/docker.sock
            logging:
              driver: local
              options: { max-size: "10m", max-file: "3" }

          caddy:
            image: \(caddyImage)
            restart: unless-stopped
            ports:
              - "80:80"
              - "443:443"
            environment:
              MOLTIS_DOMAIN: ${MOLTIS_DOMAIN:?set MOLTIS_DOMAIN}
              BOOTSTRAP_SECRET: ${BOOTSTRAP_SECRET:?set BOOTSTRAP_SECRET}
            networks:
              moltis-net:
                ipv4_address: \(caddyStaticIP)
            volumes:
              - ./Caddyfile:/etc/caddy/Caddyfile:ro
              - ./ios-passkey.html:/srv/ios-passkey.html:ro
              - ./bootstrap:/bootstrap:ro
              - caddy-data:/data
              - caddy-config:/config
            cap_drop: [ALL]
            cap_add: [NET_BIND_SERVICE]
            security_opt: ["no-new-privileges:true"]

        networks:
          moltis-net:
            driver: bridge
            ipam:
              config:
                - subnet: \(dockerNetworkSubnet)

        volumes:
          moltis-data:
          moltis-home:
          caddy-data:
          caddy-config:
        """
    }
}

extension MoltisCloudInit {
    private static let passkeyPolicy = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; "
        + "frame-ancestors 'none'; base-uri 'none'; form-action 'none'"

    static let caddyfile = """
    {$MOLTIS_DOMAIN} {
    \theader {
    \t\tStrict-Transport-Security "max-age=31536000"
    \t\t-Server
    \t}
    \thandle /ios-passkey.html {
    \t\theader Cache-Control "no-store"
    \t\theader X-Moltis-Passkey "1"
    \t\theader Referrer-Policy "no-referrer"
    \t\theader Content-Security-Policy "\(passkeyPolicy)"
    \t\troot * /srv
    \t\tfile_server
    \t}
    \troute /bootstrap* {
    \t\t@bootstrap_info {
    \t\t\tpath /bootstrap/info
    \t\t\theader Authorization "Bearer {$BOOTSTRAP_SECRET}"
    \t\t}
    \t\thandle @bootstrap_info {
    \t\t\theader Cache-Control "no-store"
    \t\t\theader Content-Type "application/json"
    \t\t\trewrite * /info.json
    \t\t\troot * /bootstrap
    \t\t\tfile_server
    \t\t}
    \t\t@bootstrap_status {
    \t\t\tpath /bootstrap/status
    \t\t\theader Authorization "Bearer {$BOOTSTRAP_SECRET}"
    \t\t}
    \t\thandle @bootstrap_status {
    \t\t\theader Cache-Control "no-store"
    \t\t\theader Content-Type "application/json"
    \t\t\trewrite * /status.json
    \t\t\troot * /bootstrap
    \t\t\tfile_server
    \t\t}
    \t\thandle {
    \t\t\trespond 404
    \t\t}
    \t}
    \treverse_proxy moltis:13131
    }
    """
}
