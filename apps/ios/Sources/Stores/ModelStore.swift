import Foundation
import os

@MainActor
final class ModelStore: ObservableObject {
    @Published var models: [ModelInfo] = []
    @Published private(set) var selectedModelId: String?
    @Published var isLoading = false

    private var currentSessionKey: String = "main"

    private weak var connectionStore: ConnectionStore?
    private let logger = Logger(subsystem: "org.moltis.ios", category: "models")

    init(connectionStore: ConnectionStore) {
        self.connectionStore = connectionStore
    }

    // MARK: - Demo mode

    func seedDemo(models: [ModelInfo], selectedModelId: String?) {
        self.models = models
        self.selectedModelId = selectedModelId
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

    func restoreSession(key: String, model: String?) {
        currentSessionKey = key
        selectedModelId = model
    }

    // MARK: - Set model

    func selectModel(id: String) async {
        let key = currentSessionKey
        if connectionStore?.isDemoMode == true {
            selectedModelId = id
            return
        }
        guard let connectionStore, connectionStore.canChangeModel else { return }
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
