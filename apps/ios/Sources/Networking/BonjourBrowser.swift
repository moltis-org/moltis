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

    var caCertURL: URL? {
        guard port < UInt16.max else { return nil }
        var components = URLComponents()
        components.scheme = "http"
        components.host = host
        components.port = Int(port) + 1
        components.path = "/certs/ca.pem"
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
    private static let defaultGatewayPort: UInt16 = 65085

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
            let blocked = Self.isLocalNetworkDenied(error)
            localNetworkBlocked = blocked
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

            if let host = Self.normalizedAdvertisedHostname(advertisedHostname) {
                let port = advertisedPort ?? Self.defaultGatewayPort
                upsertServer(
                    DiscoveredServer(
                        id: name,
                        name: name,
                        host: host,
                        port: port,
                        version: version
                    )
                )

                // TXT `hostname` + `port` gives us everything we need without
                // forcing a TCP resolve that can fail on some IPv6 link-local paths.
                if advertisedPort != nil {
                    continue
                }
            }

            // Already resolved and no TXT update pending — skip duplicate TCP resolve.
            if servers.contains(where: { $0.id == name }) || connections[name] != nil {
                continue
            }

            resolve(
                endpoint: result.endpoint,
                name: name,
                version: version,
                advertisedHostname: advertisedHostname
            )
        }

        // Remove servers that disappeared.
        servers.removeAll { !seen.contains($0.id) }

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
                   case .hostPort(let host, let port) = innerEndpoint {
                    let hostString = Self.preferredHost(
                        advertisedHostname: advertisedHostname,
                        resolvedHost: host
                    )

                    let server = DiscoveredServer(
                        id: name,
                        name: name,
                        host: hostString,
                        port: port.rawValue,
                        version: version
                    )
                    Task { @MainActor [weak self] in
                        self?.upsertServer(server)
                    }
                }

                conn.cancel()
                Task { @MainActor [weak self] in
                    self?.connections.removeValue(forKey: name)
                }
            case .failed(let error):
                let detail = error.localizedDescription
                self.logger.warning("Bonjour resolve failed for \(name, privacy: .public): \(detail, privacy: .public)")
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
            !raw.isEmpty else {
            return nil
        }
        return UInt16(raw)
    }

    nonisolated private static func preferredHost(
        advertisedHostname: String?,
        resolvedHost: NWEndpoint.Host
    ) -> String {
        if let host = normalizedAdvertisedHostname(advertisedHostname) {
            return host
        }
        return normalizedResolvedHost(rawHostString(for: resolvedHost))
    }

    nonisolated static func normalizedAdvertisedHostname(_ hostname: String?) -> String? {
        guard var host = hostname?.trimmingCharacters(in: .whitespacesAndNewlines),
              !host.isEmpty else {
            return nil
        }

        if host.hasSuffix(".") {
            host.removeLast()
        }

        if !host.contains(".") {
            host += ".local"
        }

        return host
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
