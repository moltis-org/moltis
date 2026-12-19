import Darwin
import Foundation

/// Request parameters for creating a Moltis droplet on DigitalOcean.
struct CreateDropletRequest: Sendable {
    let name: String
    let region: String
    let size: String
    let sshKeys: [Int]
    let userData: String
}

/// Pure `URLSession` HTTPS client for DigitalOcean API v2 and the newly-deployed
/// droplet's authenticated `/bootstrap/status` and `/bootstrap/info` endpoints.
struct DigitalOceanClient: Sendable {
    enum Failure: Error, LocalizedError, Equatable {
        case invalidToken
        case unauthorized
        case api(status: Int, message: String)
        case noPublicIP
        case bootstrapFailed(String)
        case bootstrapTimeout
        case invalidResponse

        var errorDescription: String? {
            switch self {
            case .invalidToken:
                "Enter a valid DigitalOcean API token."
            case .unauthorized:
                "DigitalOcean rejected the API token. Check that it has Read & Write scopes."
            case let .api(status, message):
                "DigitalOcean error (\(status)): \(message)"
            case .noPublicIP:
                "The droplet did not receive a public IP address in time."
            case let .bootstrapFailed(message):
                "Server setup failed: \(message)"
            case .bootstrapTimeout:
                "The server did not finish bootstrapping in time. Check the droplet console."
            case .invalidResponse:
                "DigitalOcean returned an unexpected response."
            }
        }
    }

    let baseURLString: String
    private let session: URLSession

    init(baseURLString: String = DigitalOceanConstants.apiBase, session: URLSession = .shared) {
        self.baseURLString = baseURLString.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        self.session = session
    }

    func fetchCatalog(token: String) async throws -> DigitalOceanCatalog {
        let cleaned = try Self.cleanToken(token)
        async let sizesResp: SizesResponse = getJSON("/sizes?per_page=200", token: cleaned)
        async let regionsResp: RegionsResponse = getJSON("/regions?per_page=200", token: cleaned)
        let keysResp = try? await getJSON("/account/keys?per_page=200", token: cleaned) as KeysResponse
        let tag = DigitalOceanConstants.serverTag
        let dropletsResp = try? await getJSON("/droplets?tag_name=\(tag)&per_page=100", token: cleaned)
            as DropletsResponse

        let sizes = try await sizesResp.sizes
        let regions = try await regionsResp.regions.filter(\.available).sorted { $0.slug < $1.slug }
        return DigitalOceanCatalog(
            sizes: sizes,
            regions: regions.isEmpty ? DigitalOceanRegion.defaults : regions,
            sshKeys: keysResp?.sshKeys ?? [],
            droplets: dropletsResp?.droplets.map(\.summary) ?? []
        )
    }

    func createDroplet(token: String, request: CreateDropletRequest) async throws -> DropletSummary {
        let cleaned = try Self.cleanToken(token)
        let body = CreateDropletBody(
            name: request.name,
            region: request.region,
            size: request.size,
            image: DigitalOceanConstants.dropletImage,
            monitoring: true,
            tags: [DigitalOceanConstants.serverTag],
            sshKeys: request.sshKeys,
            userData: request.userData
        )
        let resp: DropletResponse = try await postJSON("/droplets", body: body, token: cleaned)
        return resp.droplet.summary
    }

    func getDroplet(token: String, id: Int) async throws -> DropletSummary {
        let cleaned = try Self.cleanToken(token)
        let resp: DropletResponse = try await getJSON("/droplets/\(id)", token: cleaned)
        return resp.droplet.summary
    }

    func destroyDroplet(token: String, id: Int) async throws {
        let cleaned = try Self.cleanToken(token)
        var req = URLRequest(url: try endpoint("/droplets/\(id)"))
        req.httpMethod = "DELETE"
        req.setValue("Bearer \(cleaned)", forHTTPHeaderField: "Authorization")
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else { throw Failure.invalidResponse }
        if http.statusCode == 204 || http.statusCode == 200 || http.statusCode == 404 { return }
        throw Self.apiError(status: http.statusCode, data: data)
    }

    func waitForPublicIP(token: String, dropletID: Int) async throws -> DropletSummary {
        for _ in 0..<60 {
            try Task.checkCancellation()
            let droplet = try await getDroplet(token: token, id: dropletID)
            if droplet.status == "active", droplet.ipv4 != nil {
                return droplet
            }
            try await Task.sleep(for: .seconds(3))
        }
        throw Failure.noPublicIP
    }

    func pollBootstrap(
        serverURL: String,
        bootstrapSecret: String,
        expectedIP: String? = nil,
        onGatewayUp: @Sendable () -> Void,
        onStatus: @Sendable (BootstrapStatus) -> Void = { _ in }
    ) async throws -> MoltisBootstrapInfo {
        let trimmed = serverURL.hasSuffix("/") ? String(serverURL.dropLast()) : serverURL
        guard let healthURL = URL(string: "\(trimmed)/health"),
              let infoURL = URL(string: "\(trimmed)/bootstrap/info"),
              let statusURL = URL(string: "\(trimmed)/bootstrap/status")
        else { throw Failure.invalidResponse }

        let authHeader = "Bearer \(bootstrapSecret)"
        var gatewaySeen = false
        var lastStatus: BootstrapStatus?

        for _ in 0..<140 {
            try Task.checkCancellation()
            if let expectedIP, let host = infoURL.host {
                let resolved = await Task.detached(priority: .utility) {
                    Self.resolveHostIPs(host)
                }.value
                if resolved.isEmpty {
                    try await Task.sleep(for: .seconds(3))
                    continue
                }
                try Self.verifyResolvedIPs(host: host, expectedIP: expectedIP, resolved: resolved)
            }
            if let info = await fetchBootstrapInfo(url: infoURL, authHeader: authHeader) {
                return info
            }
            if let status = await fetchBootstrapStatus(url: statusURL, authHeader: authHeader) {
                if status.phase == "failed" {
                    throw Failure.bootstrapFailed(Self.failureMessage(from: status))
                }
                if lastStatus != status {
                    lastStatus = status
                    onStatus(status)
                }
            }
            if !gatewaySeen, await checkGatewayHealth(url: healthURL) {
                gatewaySeen = true
                onGatewayUp()
            }
            try await Task.sleep(for: .seconds(3))
        }
        throw Failure.bootstrapTimeout
    }

    static func cleanToken(_ raw: String) throws -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= 512, !trimmed.contains(where: \.isWhitespace) else {
            throw Failure.invalidToken
        }
        return trimmed
    }

    static func verifyResolvedIPs(host: String, expectedIP: String, resolved: [String]) throws {
        if let mismatched = resolved.first(where: { $0 != expectedIP }) {
            throw Failure.bootstrapFailed(
                "DNS for \(host) resolved to \(mismatched), expected droplet IP \(expectedIP)."
            )
        }
    }
}

private extension DigitalOceanClient {
    func fetchBootstrapInfo(url: URL, authHeader: String) async -> MoltisBootstrapInfo? {
        var req = URLRequest(url: url)
        req.timeoutInterval = 8
        req.setValue(authHeader, forHTTPHeaderField: "Authorization")
        guard let (data, resp) = try? await session.data(for: req),
              let http = resp as? HTTPURLResponse,
              http.statusCode == 200,
              let info = try? JSONDecoder().decode(MoltisBootstrapInfo.self, from: data),
              !info.apiKey.isEmpty,
              !info.serverURL.isEmpty
        else { return nil }
        return info
    }

    func fetchBootstrapStatus(url: URL, authHeader: String) async -> BootstrapStatus? {
        var req = URLRequest(url: url)
        req.timeoutInterval = 8
        req.setValue(authHeader, forHTTPHeaderField: "Authorization")
        guard let (data, resp) = try? await session.data(for: req),
              let http = resp as? HTTPURLResponse,
              http.statusCode == 200
        else { return nil }
        return try? JSONDecoder().decode(BootstrapStatus.self, from: data)
    }

    func checkGatewayHealth(url: URL) async -> Bool {
        var req = URLRequest(url: url)
        req.timeoutInterval = 8
        guard let (_, resp) = try? await session.data(for: req),
              let http = resp as? HTTPURLResponse
        else { return false }
        return http.statusCode == 200
    }

    static func failureMessage(from status: BootstrapStatus) -> String {
        let errMsg = status.error?.trimmingCharacters(in: .whitespacesAndNewlines)
        let fallback = status.message.trimmingCharacters(in: .whitespacesAndNewlines)
        if let errMsg, !errMsg.isEmpty { return errMsg }
        return fallback.isEmpty ? "cloud-init reported a failure" : fallback
    }

    static func resolveHostIPs(_ host: String) -> [String] {
        var hints = addrinfo(
            ai_flags: 0,
            ai_family: AF_UNSPEC,
            ai_socktype: SOCK_STREAM,
            ai_protocol: 0,
            ai_addrlen: 0,
            ai_canonname: nil,
            ai_addr: nil,
            ai_next: nil
        )
        var result: UnsafeMutablePointer<addrinfo>?
        guard getaddrinfo(host, nil, &hints, &result) == 0, let first = result else {
            return []
        }
        defer { freeaddrinfo(first) }
        var ips: [String] = []
        var cursor: UnsafeMutablePointer<addrinfo>? = first
        while let current = cursor {
            if let addr = current.pointee.ai_addr {
                var buf = [CChar](repeating: 0, count: Int(NI_MAXHOST))
                if getnameinfo(
                    addr,
                    current.pointee.ai_addrlen,
                    &buf,
                    socklen_t(buf.count),
                    nil,
                    0,
                    NI_NUMERICHOST
                ) == 0 {
                    let ip = String(cString: buf)
                    if !ip.isEmpty { ips.append(ip) }
                }
            }
            cursor = current.pointee.ai_next
        }
        return ips
    }

    func endpoint(_ path: String) throws -> URL {
        guard let url = URL(string: baseURLString + path) else {
            throw Failure.invalidResponse
        }
        return url
    }

    func getJSON<T: Decodable>(_ path: String, token: String) async throws -> T {
        var req = URLRequest(url: try endpoint(path))
        req.timeoutInterval = 20
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else { throw Failure.invalidResponse }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.apiError(status: http.statusCode, data: data)
        }
        return try JSONDecoder().decode(T.self, from: data)
    }

    func postJSON<Body: Encodable, T: Decodable>(_ path: String, body: Body, token: String) async throws -> T {
        var req = URLRequest(url: try endpoint(path))
        req.httpMethod = "POST"
        req.timeoutInterval = 20
        req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONEncoder().encode(body)
        let (data, response) = try await session.data(for: req)
        guard let http = response as? HTTPURLResponse else { throw Failure.invalidResponse }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.apiError(status: http.statusCode, data: data)
        }
        return try JSONDecoder().decode(T.self, from: data)
    }

    static func apiError(status: Int, data: Data) -> Failure {
        if status == 401 || status == 403 { return .unauthorized }
        let msg = (try? JSONDecoder().decode(DigitalOceanErrorBody.self, from: data))?.message ?? "HTTP \(status)"
        return .api(status: status, message: msg)
    }
}

private struct DigitalOceanErrorBody: Decodable { let message: String? }

private struct SizesResponse: Decodable { let sizes: [DropletSize] }
private struct RegionsResponse: Decodable { let regions: [DigitalOceanRegion] }
private struct KeysResponse: Decodable {
    let sshKeys: [DigitalOceanSSHKey]
    enum CodingKeys: String, CodingKey { case sshKeys = "ssh_keys" }
}
private struct DropletsResponse: Decodable { let droplets: [RawDroplet] }
private struct DropletResponse: Decodable { let droplet: RawDroplet }

private struct CreateDropletBody: Encodable {
    let name: String
    let region: String
    let size: String
    let image: String
    let monitoring: Bool
    let tags: [String]
    let sshKeys: [Int]
    let userData: String

    enum CodingKeys: String, CodingKey {
        case name, region, size, image, monitoring, tags
        case sshKeys = "ssh_keys"
        case userData = "user_data"
    }
}

private struct RawDroplet: Decodable {
    let id: Int
    let name: String
    let status: String
    let memory: Int?
    let vcpus: Int?
    let sizeSlug: String?
    let createdAt: String?
    let region: RawDropletRegion?
    let networks: RawDropletNetworks?

    enum CodingKeys: String, CodingKey {
        case id, name, status, memory, vcpus, region, networks
        case sizeSlug = "size_slug"
        case createdAt = "created_at"
    }

    var summary: DropletSummary {
        DropletSummary(
            id: id,
            name: name,
            status: status,
            region: region?.slug ?? "",
            sizeSlug: sizeSlug ?? "",
            vcpus: vcpus ?? 0,
            memoryMB: memory ?? 0,
            ipv4: networks?.v4?.first(where: { $0.type == "public" })?.ipAddress,
            createdAt: createdAt ?? ""
        )
    }
}

private struct RawDropletRegion: Decodable { let slug: String }
private struct RawDropletNetworks: Decodable { let v4: [RawDropletNet]? }
private struct RawDropletNet: Decodable {
    let ipAddress: String
    let type: String
    enum CodingKeys: String, CodingKey {
        case type
        case ipAddress = "ip_address"
    }
}
