import Foundation
import os

/// ACP coding agents the gateway can install and sign in to (`external_agents.catalog`).
/// Live updates arrive through the `external_agents.changed` event.
@MainActor
final class CodingAgentStore: ObservableObject {
    @Published private(set) var agents: [ManagedAgent] = []
    @Published private(set) var isLoading = false
    @Published private(set) var hasLoaded = false
    /// The gateway predates `external_agents.catalog`.
    @Published private(set) var unsupported = false
    @Published var problem: String?
    /// Agents whose Install button was just tapped, before the gateway reports progress.
    @Published private(set) var startingInstalls: Set<String> = []
    /// Agent open in the sign-in sheet.
    @Published var authAgentID: String?
    /// Set when the sheet's sign-in finished, so the sheet can confirm it.
    @Published private(set) var authCompletedName: String?

    private var authInFlight = false
    /// Whether the gateway has reported the current attempt in progress.
    private var authAttemptStarted = false
    private weak var connectionStore: ConnectionStore?
    private var demoTasks: [String: Task<Void, Never>] = [:]
    private let logger = Logger(subsystem: "org.moltis.ios", category: "coding-agents")

    init(connectionStore: ConnectionStore) {
        self.connectionStore = connectionStore
    }

    private var isDemoMode: Bool { connectionStore?.isDemoMode == true }

    var currentAuthAgent: ManagedAgent? {
        guard let authAgentID else { return nil }
        return agents.first { $0.id == authAgentID }
    }

    var hasActiveWork: Bool {
        !startingInstalls.isEmpty || agents.contains(where: \.hasActiveWork)
    }

    var readyCount: Int { agents.filter { $0.status == .ready }.count }

    /// Membership agents first, then the rest, each in catalog order.
    var groups: ManagedAgentGroups { ManagedAgentGroups(agents) }

    /// Short summary for the settings row.
    var summary: String? {
        guard hasLoaded, !unsupported else { return nil }
        if readyCount > 0 { return "\(readyCount) ready" }
        let installed = agents.filter(\.installed).count
        return installed > 0 ? "\(installed) installed" : "Set up"
    }

    // MARK: - Demo / lifecycle

    func seedDemo(agents: [ManagedAgent]) {
        demoTasks.values.forEach { $0.cancel() }
        demoTasks = [:]
        self.agents = agents
        hasLoaded = true
        unsupported = false
        problem = nil
        startingInstalls = []
        dismissAuthSheet()
    }

    func reset() {
        demoTasks.values.forEach { $0.cancel() }
        demoTasks = [:]
        agents = []
        hasLoaded = false
        unsupported = false
        problem = nil
        startingInstalls = []
        dismissAuthSheet()
    }

    // MARK: - Load

    func refresh() async {
        if isDemoMode { return }
        guard let client = connectionStore?.wsClient,
              connectionStore?.state.isConnected == true else { return }
        if !hasLoaded { isLoading = true }
        defer { isLoading = false }
        do {
            let catalog = try await client.request("external_agents.catalog", as: ManagedAgentCatalog.self)
            unsupported = false
            replaceAll(catalog.agents)
            hasLoaded = true
        } catch let error where error.isUnknownRPCMethod {
            unsupported = true
            hasLoaded = true
            agents = []
        } catch {
            // Keep the last snapshot on transient failures, but surface the first one.
            if !hasLoaded { problem = error.rpcMessage }
            logger.debug("external_agents.catalog failed: \(error.localizedDescription)")
        }
    }

    /// Refresh while the screen is visible. Events normally keep the list
    /// current; polling is a fallback while an install or sign-in runs.
    func follow() async {
        while !Task.isCancelled {
            await refresh()
            let active = hasActiveWork || authAgentID != nil
            try? await Task.sleep(for: .seconds(active ? 2 : 20))
        }
    }

    /// Apply one agent from `external_agents.changed` or an RPC response.
    func apply(_ agent: ManagedAgent) {
        if let index = agents.firstIndex(where: { $0.id == agent.id }) {
            agents[index] = agent
        } else {
            agents.append(agent)
        }
        settle(agent)
    }

    func handleChangedEvent(_ data: Data) {
        guard let event = try? JSONDecoder().decode(ManagedAgentChangedEvent.self, from: data) else {
            logger.debug("Ignoring undecodable external_agents.changed payload")
            return
        }
        apply(event.agent)
    }

    // MARK: - Actions

    func install(_ agent: ManagedAgent) async {
        problem = nil
        startingInstalls.insert(agent.id)
        if isDemoMode {
            demoInstall(agent.id)
            return
        }
        guard let client = connectionStore?.wsClient else { return }
        do {
            _ = try await client.send(method: "external_agents.install", params: ["id": AnyCodable(agent.id)])
            await refresh()
        } catch {
            startingInstalls.remove(agent.id)
            problem = "Could not install \(agent.name): \(error.rpcMessage)"
        }
    }

    func openAuth(for agent: ManagedAgent) {
        problem = nil
        authCompletedName = nil
        authInFlight = agent.auth?.isInProgress == true
        authAttemptStarted = authInFlight
        authAgentID = agent.id
    }

    /// Open the sign-in sheet for a membership agent, installing it first when needed.
    func beginMembership(_ agent: ManagedAgent) async {
        openAuth(for: agent)
        guard !agent.installed, agent.installable, !agent.isInstalling,
              !startingInstalls.contains(agent.id) else { return }
        await install(agent)
    }

    func dismissAuthSheet() {
        authAgentID = nil
        authInFlight = false
        authCompletedName = nil
    }

    /// Marks a new sign-in attempt as pending until the gateway answers it.
    func beginAuthAttempt() {
        problem = nil
        authInFlight = true
        authAttemptStarted = false
    }

    /// Applies the `auth.start` response, which belongs to the current attempt
    /// even when the login already finished and it carries `succeeded`.
    func applyAuthStartResponse(_ agent: ManagedAgent) {
        if agent.id == authAgentID { authAttemptStarted = true }
        apply(agent)
    }

    func startAuth(agentID: String, methodID: String) async {
        beginAuthAttempt()
        if isDemoMode {
            demoStartAuth(agentID: agentID, methodID: methodID)
            return
        }
        // The start response belongs to this attempt even when the login
        // already finished (it may carry `succeeded` with no progress step).
        await mutate(agentID: agentID, method: "external_agents.auth.start", params: [
            "id": AnyCodable(agentID), "methodId": AnyCodable(methodID)
        ], startsAttempt: true)
    }

    /// Submit a pasted authorization code or API key. The caller clears its field.
    func submitAuth(agentID: String, code: String) async {
        let trimmed = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        problem = nil
        authInFlight = true
        if isDemoMode {
            demoFinishAuth(agentID: agentID)
            return
        }
        await mutate(agentID: agentID, method: "external_agents.auth.submit", params: [
            "id": AnyCodable(agentID), "code": AnyCodable(trimmed)
        ])
    }

    func cancelAuth(agentID: String) async {
        problem = nil
        authInFlight = false
        if isDemoMode {
            demoTasks[agentID]?.cancel()
            update(agentID) { $0.auth = nil }
            return
        }
        guard let client = connectionStore?.wsClient else { return }
        do {
            _ = try await client.send(method: "external_agents.auth.cancel", params: ["id": AnyCodable(agentID)])
            await refresh()
        } catch {
            problem = error.rpcMessage
        }
    }

    // MARK: - Private

    private func mutate(
        agentID: String, method: String, params: [String: AnyCodable], startsAttempt: Bool = false
    ) async {
        guard let client = connectionStore?.wsClient else { return }
        do {
            let agent = try await client.request(method, params: params, as: ManagedAgent.self)
            if startsAttempt { applyAuthStartResponse(agent) } else { apply(agent) }
        } catch {
            problem = error.rpcMessage
        }
    }

    private func replaceAll(_ latest: [ManagedAgent]) {
        agents = latest
        latest.forEach(settle)
    }

    private func settle(_ agent: ManagedAgent) {
        if agent.installed || agent.install.state != .idle {
            startingInstalls.remove(agent.id)
        }
        guard authInFlight, agent.id == authAgentID else { return }
        // Judge the current attempt by its own outcome. `authenticated` alone
        // can still be true from earlier credentials while a new sign-in or key
        // replacement fails, and a stale `succeeded` from an earlier attempt
        // may arrive before this attempt has started. The attempt counts as
        // started once the gateway reports it in progress or answers
        // `auth.start` (which may already say `succeeded`).
        switch agent.auth {
        case .inProgress:
            authAttemptStarted = true
        case .succeeded where authAttemptStarted:
            authInFlight = false
            authCompletedName = agent.name
            Task { await connectionStore?.modelStore.loadExternalAgents() }
        case .failed:
            authInFlight = false
        default:
            break
        }
    }

    private func update(_ id: String, _ change: (inout ManagedAgent) -> Void) {
        guard let index = agents.firstIndex(where: { $0.id == id }) else { return }
        var agent = agents[index]
        change(&agent)
        apply(agent)
    }
}

// MARK: - Demo simulation

private extension CodingAgentStore {
    func demoInstall(_ id: String) {
        update(id) { $0.install = ManagedAgentInstall(state: .running, detail: "Installing with npm…") }
        demoTasks[id] = Task { [weak self] in
            try? await Task.sleep(for: .seconds(2))
            guard !Task.isCancelled else { return }
            self?.update(id) {
                $0.install = ManagedAgentInstall(state: .succeeded)
                $0.installed = true
                $0.version = "1.0.0"
            }
        }
    }

    func demoStartAuth(agentID: String, methodID: String) {
        guard let method = agents.first(where: { $0.id == agentID })?.authMethods.first(where: { $0.id == methodID })
        else { return }
        let progress: ManagedAgentAuthState.InProgress
        switch method.kind {
        case .apiKey:
            progress = .init(
                methodId: methodID, instructions: "Paste an API key. It is sent to your gateway only.",
                expectsCode: true, codeLabel: "API key"
            )
        case .deviceCode:
            progress = .init(
                methodId: methodID, url: "https://github.com/login/device", userCode: "WDJB-MJHT",
                instructions: "Open the sign-in page and enter this code.", expectsCode: false
            )
            demoTasks[agentID] = Task { [weak self] in
                try? await Task.sleep(for: .seconds(8))
                guard !Task.isCancelled else { return }
                self?.demoFinishAuth(agentID: agentID)
            }
        case .oauth, .other:
            progress = .init(
                methodId: methodID, url: "https://claude.ai/oauth/authorize",
                instructions: "Sign in, then paste the code shown at the end.",
                expectsCode: true, codeLabel: "Authorization code"
            )
        }
        update(agentID) { $0.auth = .inProgress(progress) }
    }

    func demoFinishAuth(agentID: String) {
        update(agentID) {
            $0.auth = .succeeded
            $0.authenticated = true
        }
    }
}
