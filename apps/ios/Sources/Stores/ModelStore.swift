import Foundation
import os

@MainActor
final class ModelStore: ObservableObject {
    @Published var models: [ModelInfo] = []
    @Published private(set) var selectedModelId: String?
    @Published var isLoading = false
    /// ACP agents from `external_agents.list`.
    @Published private(set) var externalAgents: [ExternalAgentInfo] = []
    /// Agent kind the current chat is bound to, if any.
    @Published private(set) var boundAgentKind: String?
    @Published private(set) var isSwitchingBackend = false
    @Published var backendError: String?

    private var currentSessionKey: String = "main"

    private weak var connectionStore: ConnectionStore?
    private let logger = Logger(subsystem: "org.moltis.ios", category: "models")

    init(connectionStore: ConnectionStore) {
        self.connectionStore = connectionStore
    }

    // MARK: - Demo mode

    func seedDemo(models: [ModelInfo], selectedModelId: String?, externalAgents: [ExternalAgentInfo] = []) {
        self.models = models
        self.selectedModelId = selectedModelId
        self.externalAgents = externalAgents
        boundAgentKind = nil
        isLoading = false
    }

    // MARK: - Load models

    func loadModels() async {
        if connectionStore?.isDemoMode == true { return }
        guard let graphqlClient = connectionStore?.graphqlClient else { return }
        isLoading = true
        defer { isLoading = false }

        do {
            logger.info("Loading models via GraphQL")
            let gqlModels = try await graphqlClient.fetchModels()
            let resolvedModels = gqlModels.compactMap(ModelInfo.from)
            let droppedCount = gqlModels.count - resolvedModels.count
            let providerCount = Set(resolvedModels.map(\.provider)).count
            models = resolvedModels

            if resolvedModels.isEmpty {
                logger.warning(
                    "Model list is empty (raw=\(gqlModels.count), dropped=\(droppedCount))"
                )
            } else {
                logger.info(
                    "Loaded \(resolvedModels.count) models from \(providerCount) providers (dropped=\(droppedCount))"
                )
            }
        } catch {
            logger.error("Failed to load models: \(error.localizedDescription)")
        }
    }

    func restoreSession(key: String, model: String?, externalAgentKind: String? = nil) {
        currentSessionKey = key
        selectedModelId = model
        boundAgentKind = externalAgentKind ?? ExternalAgentInfo.kind(fromModelId: model)
    }

    // MARK: - External agents

    /// Installed ACP agents a chat can be bound to. Cron sessions cannot use them.
    var selectableAgents: [ExternalAgentInfo] {
        currentSessionKey.hasPrefix("cron:") ? [] : externalAgents.filter(\.isSelectable)
    }

    var boundAgent: ExternalAgentInfo? {
        guard let boundAgentKind else { return nil }
        return externalAgents.first { $0.kind == boundAgentKind }
            ?? ExternalAgentInfo(kind: boundAgentKind, name: boundAgentKind, installed: false, isAcp: true)
    }

    func loadExternalAgents() async {
        if connectionStore?.isDemoMode == true { return }
        guard let client = connectionStore?.wsClient else { return }
        do {
            externalAgents = try await client.request("external_agents.list", as: [ExternalAgentInfo].self)
        } catch {
            logger.debug("external_agents.list unavailable: \(error.localizedDescription)")
        }
    }

    /// Bind the current chat to an ACP coding agent (`external_agents.bind`).
    @discardableResult
    func bindAgent(_ agent: ExternalAgentInfo) async -> Bool {
        let key = currentSessionKey
        guard boundAgentKind != agent.kind, !isSwitchingBackend else { return boundAgentKind == agent.kind }
        backendError = nil
        if connectionStore?.isDemoMode == true {
            boundAgentKind = agent.kind
            selectedModelId = ExternalAgentInfo.modelPrefix + agent.kind
            return true
        }
        guard let client = connectionStore?.wsClient else { return false }
        isSwitchingBackend = true
        defer { isSwitchingBackend = false }
        do {
            let response = try await client.request(
                "external_agents.bind",
                params: ["sessionKey": AnyCodable(key), "kind": AnyCodable(agent.kind)],
                as: ExternalAgentBindResponse.self
            )
            guard currentSessionKey == key else { return true }
            boundAgentKind = response.kind ?? agent.kind
            selectedModelId = response.modelId ?? ExternalAgentInfo.modelPrefix + agent.kind
            return true
        } catch {
            backendError = "Could not switch to \(agent.name): \(error.rpcMessage)"
            return false
        }
    }

    private func unbindAgent(key: String) async -> Bool {
        guard let client = connectionStore?.wsClient else { return false }
        do {
            _ = try await client.send(method: "external_agents.unbind", params: ["sessionKey": AnyCodable(key)])
            if currentSessionKey == key { boundAgentKind = nil }
            return true
        } catch {
            backendError = "Could not leave the coding agent: \(error.rpcMessage)"
            return false
        }
    }

    // MARK: - Set model

    func selectModel(id: String) async {
        let key = currentSessionKey
        backendError = nil
        if connectionStore?.isDemoMode == true {
            boundAgentKind = nil
            selectedModelId = id
            return
        }
        guard let connectionStore, connectionStore.canChangeModel else { return }
        if boundAgentKind != nil {
            isSwitchingBackend = true
            let unbound = await unbindAgent(key: key)
            isSwitchingBackend = false
            guard unbound else { return }
        }
        do {
            let params: [String: AnyCodable] = [
                "key": AnyCodable(key),
                "model": AnyCodable(id)
            ]
            _ = try await connectionStore.wsClient.send(method: "sessions.patch", params: params)
            if currentSessionKey == key { selectedModelId = id }
        } catch {
            logger.error("Failed to set model: \(error.localizedDescription)")
        }
    }

    /// Models grouped by provider.
    var modelsByProvider: [(provider: String, models: [ModelInfo])] {
        let grouped = Dictionary(grouping: models, by: \.provider)
        return grouped
            .sorted { $0.key < $1.key }
            .map { (provider: $0.key, models: $0.value) }
    }
}
