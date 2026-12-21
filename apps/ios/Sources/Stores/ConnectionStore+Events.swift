import Foundation

extension ConnectionStore {
    /// Events whose payloads decode into concrete types outside `ChatEventPayload`.
    func handlePayloadEvent(event: String, data: Data) {
        guard state != .revoked, !isDemoMode else { return }
        switch event {
        case "external_agents.changed":
            codingAgentStore.handleChangedEvent(data)
            Task { await modelStore.loadExternalAgents() }
        default:
            break
        }
    }
}
