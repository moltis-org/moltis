import dnssd
import Foundation
import Network
import os

struct DiscoveredServer: Identifiable, Hashable {
    let id: String
    let name: String
    let host: String
    let port: UInt16
    let version: String?

    var displayAddress: String {
        "\(host):\(port)"
    }

    var url: URL? {
        var components = URLComponents()
        components.scheme = "https"
        components.host = host
        components.port = Int(port)
        return components.url
    }
}

@MainActor
final class BonjourBrowser: ObservableObject {
    @Published private(set) var servers: [DiscoveredServer] = []
    @Published private(set) var isSearching = false
    @Published private(set) var localNetworkBlocked = false

    private let logger = Logger(subsystem: "org.moltis.ios", category: "bonjour")
    private var browser: NWBrowser?
    private var connections: [String: NWConnection] = [:]
    private var resolvedIDs: Set<String> = []

    func start() {
        guard browser == nil else { return }

        let params = NWParameters.tcp
        params.includePeerToPeer = true

        let browser = NWBrowser(
            for: .bonjourWithTXTRecord(type: "_moltis._tcp", domain: nil),
            using: params
        )

        browser.browseResultsChangedHandler = { [weak self] results, _ in
            Task { @MainActor [weak self] in
                self?.handleResults(results)
            }
        }

        browser.stateUpdateHandler = { [weak self] state in
            Task { @MainActor [weak self] in
                self?.handleBrowserState(state)
            }
        }

        isSearching = true
        localNetworkBlocked = false
        browser.start(queue: .main)
        self.browser = browser
    }

    func stop(clearServers: Bool = true) {
        browser?.cancel()
        browser = nil
        isSearching = false
        for conn in connections.values {
            conn.cancel()
        }
        connections.removeAll()
        if clearServers {
            servers.removeAll()
            resolvedIDs.removeAll()
        }
    }

    func restart() {
        stop(clearServers: false)
        start()
    }

    private func handleBrowserState(_ state: NWBrowser.State) {
        switch state {
        case .ready:
            isSearching = true
            localNetworkBlocked = false
            logger.info("Bonjour browse ready")
        case .waiting(let error):
            localNetworkBlocked = Self.isLocalNetworkDenied(error)
            logger.warning("Bonjour browse waiting: \(error.localizedDescription, privacy: .public)")
        case .failed(let error):
            isSearching = false
            localNetworkBlocked = Self.isLocalNetworkDenied(error)
            logger.error("Bonjour browse failed: \(error.localizedDescription, privacy: .public)")
        case .cancelled:
            isSearching = false
            logger.debug("Bonjour browse cancelled")
        default:
            break
        }
    }

    private func handleResults(_ results: Set<NWBrowser.Result>) {
        var seen = Set<String>()

        for result in results {
            guard case .service(let name, _, _, _) = result.endpoint else { continue }

            seen.insert(name)

            let txtRecord: NWTXTRecord? = {
                if case .bonjour(let txt) = result.metadata { return txt }
                return nil
            }()

            let version = Self.txtValue(for: "version", in: txtRecord)
            let advertisedHostname = Self.txtValue(for: "hostname", in: txtRecord)
            let advertisedPort = Self.txtPort(in: txtRecord)

            // Only publish directly from TXT when BOTH a safe `.local` hostname
            // and an explicit port are present. Otherwise resolve the real port
            // from the mDNS SRV/endpoint so non-default ports are never guessed.
            if let host = Self.normalizedAdvertisedHostname(advertisedHostname),
               let port = advertisedPort {
                upsertServer(
                    DiscoveredServer(
                        id: name,
                        name: name,
                        host: host,
                        port: port,
                        version: version
                    )
                )
                resolvedIDs.insert(name)
                if let conn = connections.removeValue(forKey: name) {
                    conn.cancel()
                }
                continue
            }

            if resolvedIDs.contains(name) || connections[name] != nil {
                continue
            }

            resolve(
                endpoint: result.endpoint,
                name: name,
                version: version,
                advertisedHostname: advertisedHostname
            )
        }

        // Remove servers that disappeared and prune resolved/pending tracking.
        servers.removeAll { !seen.contains($0.id) }
        resolvedIDs.formIntersection(seen)

        let staleConnections = Set(connections.keys).subtracting(seen)
        for key in staleConnections {
            connections[key]?.cancel()
            connections.removeValue(forKey: key)
        }
    }

    private func resolve(
        endpoint: NWEndpoint,
        name: String,
        version: String?,
        advertisedHostname: String?
    ) {
        let conn = NWConnection(to: endpoint, using: .tcp)

        conn.stateUpdateHandler = { [weak self] state in
            guard let self else { return }
            switch state {
            case .ready:
                if let innerEndpoint = conn.currentPath?.remoteEndpoint,
                   case .hostPort(let host, let port) = innerEndpoint,
                   let hostString = Self.preferredLocalHost(
                       advertisedHostname: advertisedHostname,
                       resolvedHost: host
                   ) {
                    let server = DiscoveredServer(
                        id: name,
                        name: name,
                        host: hostString,
                        port: port.rawValue,
                        version: version
                    )
                    Task { @MainActor [weak self] in
                        self?.upsertServer(server)
                        self?.resolvedIDs.insert(name)
                    }
                }

                conn.cancel()
                Task { @MainActor [weak self] in
                    self?.connections.removeValue(forKey: name)
                }
            case .failed(let error):
                let detail = error.localizedDescription
                self.logger.warning(
                    "Bonjour resolve failed for \(name, privacy: .public): \(detail, privacy: .public)"
                )
                conn.cancel()
                Task { @MainActor [weak self] in
                    self?.connections.removeValue(forKey: name)
                }
            case .cancelled:
                Task { @MainActor [weak self] in
                    self?.connections.removeValue(forKey: name)
                }
            default:
                break
            }
        }

        connections[name] = conn
        conn.start(queue: .main)
    }

    private func upsertServer(_ server: DiscoveredServer) {
        if let index = servers.firstIndex(where: { $0.id == server.id }) {
            if servers[index] != server {
                servers[index] = server
            }
            return
        }
        servers.append(server)
    }
}

extension BonjourBrowser {
    nonisolated static func isLocalNetworkDenied(_ error: NWError) -> Bool {
        if case .dns(let dnsError) = error {
            return dnsError == kDNSServiceErr_PolicyDenied
        }
        return false
    }

    nonisolated private static func txtValue(for key: String, in record: NWTXTRecord?) -> String? {
        guard let record, let entry = record.getEntry(for: key) else { return nil }
        switch entry {
        case .string(let value):
            return value
        case .data(let data):
            return String(data: data, encoding: .utf8)
        case .none, .empty:
            return nil
        @unknown default:
            return nil
        }
    }

    nonisolated private static func txtPort(in record: NWTXTRecord?) -> UInt16? {
        guard let raw = txtValue(for: "port", in: record)?
            .trimmingCharacters(in: .whitespacesAndNewlines),
            !raw.isEmpty,
            let port = UInt16(raw),
            port > 0 else {
            return nil
        }
        return port
    }

    nonisolated private static func preferredLocalHost(
        advertisedHostname: String?,
        resolvedHost: NWEndpoint.Host
    ) -> String? {
        if let host = normalizedAdvertisedHostname(advertisedHostname) {
            return host
        }
        let resolved = normalizedResolvedHost(rawHostString(for: resolvedHost))
        return isLocalNetworkHost(resolved) ? resolved : nil
    }

    /// Accepts only single-label mDNS hostnames (normalized to `<label>.local`)
    /// or `<label>.local` names. Rejects arbitrary dotted public domains such as
    /// `moltis.evil.com` so a LAN advertiser cannot redirect discovery to a
    /// remote internet host with a public TLS certificate.
    nonisolated static func normalizedAdvertisedHostname(_ hostname: String?) -> String? {
        guard var host = hostname?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !host.isEmpty else {
            return nil
        }

        if host.hasSuffix(".") {
            host.removeLast()
        }

        let label: String
        if host.hasSuffix(".local") {
            label = String(host.dropLast(".local".count))
        } else if !host.contains(".") {
            label = host
        } else {
            return nil
        }

        guard isValidDNSLabel(label) else {
            return nil
        }

        return "\(label).local"
    }

    /// Validates that a resolved host stays strictly on the local network:
    /// a `.local` hostname, RFC 1918 / link-local IPv4 address, or link-local /
    /// unique-local IPv6 address.
    nonisolated static func isLocalNetworkHost(_ host: String) -> Bool {
        let lower = host.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.hasSuffix(".local") {
            let label = String(lower.dropLast(".local".count))
            return isValidDNSLabel(label)
        }
        if isPrivateIPv4(lower) || isPrivateIPv6(lower) {
            return true
        }
        return false
    }

    nonisolated private static func isValidDNSLabel(_ label: String) -> Bool {
        guard !label.isEmpty, label.count <= 63 else { return false }
        guard let first = label.first, let last = label.last,
              first != "-", last != "-" else {
            return false
        }
        return label.unicodeScalars.allSatisfy { scalar in
            (scalar.value >= 97 && scalar.value <= 122) // a-z
                || (scalar.value >= 48 && scalar.value <= 57) // 0-9
                || scalar.value == 45 // -
        }
    }

    nonisolated private static func isPrivateIPv4(_ address: String) -> Bool {
        let octets = address.split(separator: ".", omittingEmptySubsequences: false).compactMap { UInt8($0) }
        guard octets.count == 4 else { return false }
        let first = octets[0]
        let second = octets[1]
        if first == 10 { return true }
        if first == 172, (16...31).contains(second) { return true }
        if first == 192, second == 168 { return true }
        if first == 169, second == 254 { return true }
        return false
    }

    nonisolated private static func isPrivateIPv6(_ address: String) -> Bool {
        var stripped = address
        if stripped.hasPrefix("["), stripped.hasSuffix("]") {
            stripped = String(stripped.dropFirst().dropLast())
        }
        guard stripped.contains(":") else { return false }
        return stripped.hasPrefix("fe80:")
            || stripped.hasPrefix("fc")
            || stripped.hasPrefix("fd")
    }

    nonisolated private static func rawHostString(for host: NWEndpoint.Host) -> String {
        switch host {
        case .ipv4(let addr): "\(addr)"
        case .ipv6(let addr): "\(addr)"
        case .name(let value, _): value
        @unknown default: "\(host)"
        }
    }

    nonisolated static func normalizedResolvedHost(_ host: String) -> String {
        var value = host.trimmingCharacters(in: .whitespacesAndNewlines)
        if let scopeIndex = value.firstIndex(of: "%") {
            value = String(value[..<scopeIndex])
        }
        if value.hasSuffix(".") {
            value.removeLast()
        }
        return value
    }
}
