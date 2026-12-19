import Foundation

enum ServerTrustState: Equatable {
    case unknown
    case checking
    case trusted
    case needsCA
    case unavailable
}

/// Manages which discovered nearby Moltis server should rise in the floating
/// proximity card, while remembering dismissed servers until they vanish or
/// the user explicitly re-opens the nearby card.
struct NearbyProximitySelection: Equatable {
    private(set) var dismissedServerIDs: Set<String> = []
    private(set) var selectedServerID: String?

    /// Returns the server to display in the proximity card, or `nil` when no
    /// non-dismissed nearby servers are available.
    func activeServer(in servers: [DiscoveredServer]) -> DiscoveredServer? {
        let visible = servers.filter { !dismissedServerIDs.contains($0.id) }
        guard !visible.isEmpty else { return nil }
        if let selectedServerID,
           let match = visible.first(where: { $0.id == selectedServerID }) {
            return match
        }
        return visible.first
    }

    mutating func select(_ serverID: String) {
        dismissedServerIDs.remove(serverID)
        selectedServerID = serverID
    }

    mutating func dismissAll(in servers: [DiscoveredServer]) {
        for server in servers {
            dismissedServerIDs.insert(server.id)
        }
        selectedServerID = nil
    }

    mutating func reopen(selecting serverID: String? = nil) {
        dismissedServerIDs.removeAll()
        if let serverID {
            selectedServerID = serverID
        }
    }

    /// Prunes dismissed and selected IDs for servers that are no longer
    /// advertised on the local network so returning servers pop back up.
    mutating func reconcile(with servers: [DiscoveredServer]) {
        let currentIDs = Set(servers.map(\.id))
        dismissedServerIDs.formIntersection(currentIDs)
        if let selectedServerID, !currentIDs.contains(selectedServerID) {
            self.selectedServerID = nil
        }
    }
}

/// Shared URL normalization and TLS / passkey error helpers used by both the
/// proximity card and manual server connection sheet.
enum ConnectURLHelper {
    static func normalizeURL(_ input: String) -> String {
        var url = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if !url.hasPrefix("http://") && !url.hasPrefix("https://") {
            url = "https://\(url)"
        }
        return url
    }

    static func isCertificateTrustError(_ error: Error) -> Bool {
        let nsError = error as NSError
        guard nsError.domain == NSURLErrorDomain else { return false }
        return [
            NSURLErrorServerCertificateHasBadDate,
            NSURLErrorServerCertificateUntrusted,
            NSURLErrorServerCertificateHasUnknownRoot,
            NSURLErrorServerCertificateNotYetValid,
            NSURLErrorSecureConnectionFailed
        ].contains(nsError.code)
    }

    static func passkeyDomainAssociationErrorMessage(_ error: Error, serverURL: URL) -> String? {
        let description = (error as NSError).localizedDescription.lowercased()
        guard description.contains("not associated with domain") else {
            return nil
        }
        let host = serverURL.host ?? "this server"
        return "Passkey sign-in is not available for \(host) in this iOS app. Use Password instead."
    }
}
