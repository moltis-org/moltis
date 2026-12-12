import Foundation

struct SessionApproval: Identifiable, Decodable, Equatable {
    let id: String
    let command: String
    let sessionKey: String

    private enum CodingKeys: String, CodingKey {
        case id, command
        case sessionKey = "session_key"
    }
}

enum ApprovalDecision: String {
    case approved, denied
}

@MainActor
final class ApprovalStore: ObservableObject {
    @Published private(set) var requests: [SessionApproval] = []
    @Published private(set) var resolving: Set<String> = []
    @Published private(set) var errorMessage: String?

    private let client: MoltisWSClient
    private var selectedKey: String?
    private var serverID: UUID?
    private var revision = UUID()

    init(client: MoltisWSClient) {
        self.client = client
    }

    func select(_ key: String?, serverID: UUID? = nil) {
        revision = UUID()
        self.serverID = serverID
        selectedKey = key
        requests = []
        resolving = []
        errorMessage = nil
    }

    func refresh() async {
        guard let key = selectedKey else { return }
        let refreshID = UUID()
        revision = refreshID
        do {
            let hello = await client.connectedServer
            guard refreshID == revision, hello?.auth?.permitsApprovals == true else { return }
            let response = try await client.send(
                method: "exec.approval.request", params: ["sessionKey": AnyCodable(key)]
            )
            struct Pending: Decodable { let requests: [SessionApproval] }
            let data = try JSONEncoder().encode(response.payload)
            let pending = try JSONDecoder().decode(Pending.self, from: data)
            guard refreshID == revision else { return }
            let current = pending.requests.filter { $0.sessionKey == key }
            if let serverID {
                for old in requests where !current.contains(old) {
                    SessionNotifications.clearApproval(serverID: serverID, key: old.sessionKey, requestID: old.id)
                }
            }
            requests = current
            errorMessage = nil
        } catch {
            guard refreshID == revision else { return }
            errorMessage = error.localizedDescription
        }
    }

    func resolve(_ request: SessionApproval, decision: ApprovalDecision) async {
        let hello = await client.connectedServer
        guard hello?.auth?.permitsApprovals == true,
              request.sessionKey == selectedKey, requests.contains(request),
              resolving.insert(request.id).inserted else { return }
        defer { resolving.remove(request.id) }
        do {
            _ = try await client.send(method: "exec.approval.resolve", params: [
                "requestId": AnyCodable(request.id),
                "decision": AnyCodable(decision.rawValue)
            ])
            await refresh()
        } catch {
            guard request.sessionKey == selectedKey else { return }
            errorMessage = error.localizedDescription
        }
    }
}
