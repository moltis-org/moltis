import Foundation
import os

/// Gateway model providers (`providers.available`): API keys and membership sign-ins.
@MainActor
final class ProviderStore: ObservableObject {
    @Published private(set) var providers: [GatewayProvider] = []
    @Published private(set) var isLoading = false
    @Published private(set) var hasLoaded = false
    @Published var errorMessage: String?
    @Published var statusMessage: String?
    @Published private(set) var actionInFlight: Set<String> = []
    @Published var signIn: ProviderSignIn?

    private weak var connectionStore: ConnectionStore?
    private var pollTask: Task<Void, Never>?
    private let logger = Logger(subsystem: "org.moltis.ios", category: "providers")

    init(connectionStore: ConnectionStore) {
        self.connectionStore = connectionStore
    }

    var groups: ProviderGroups { ProviderGroups(providers) }

    private var isDemoMode: Bool { connectionStore?.isDemoMode == true }

    // MARK: - Demo mode

    func seedDemo(providers: [GatewayProvider]) {
        self.providers = providers
        hasLoaded = true
        errorMessage = nil
        statusMessage = nil
        signIn = nil
    }

    func reset() {
        pollTask?.cancel()
        pollTask = nil
        providers = []
        hasLoaded = false
        errorMessage = nil
        statusMessage = nil
        actionInFlight = []
        signIn = nil
    }

    // MARK: - Load

    func load() async {
        if isDemoMode { return }
        guard let client = connectionStore?.wsClient else { return }
        isLoading = true
        defer { isLoading = false }
        do {
            providers = try await client.request("providers.available", as: [GatewayProvider].self)
            hasLoaded = true
        } catch {
            logger.error("providers.available failed: \(error.localizedDescription)")
            errorMessage = "Could not load providers: \(error.rpcMessage)"
        }
    }

    // MARK: - API keys

    @discardableResult
    func saveKey(provider: GatewayProvider, apiKey: String, model: String? = nil) async -> Bool {
        let key = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedModel = model?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let model: String? = trimmedModel.isEmpty ? nil : trimmedModel
        guard !key.isEmpty || provider.keyOptional else { return false }
        // Providers without model discovery add no models until one is set.
        if provider.requiresModel, !provider.configured, model == nil {
            errorMessage = "\(provider.title) needs a model ID."
            return false
        }
        return await perform(token: "save-\(provider.name)", failure: "Could not save \(provider.title) key") {
            if self.isDemoMode {
                self.markConfigured(provider.name, true)
                self.statusMessage = "Saved \(provider.title) key (Demo Mode, nothing was sent)."
                return
            }
            guard let client = self.connectionStore?.wsClient else { return }
            _ = try await client.send(method: "providers.save_key", params: Self.saveKeyParams(
                provider: provider.name, apiKey: key, model: model
            ))
            self.statusMessage = "Saved \(provider.title) key."
            await self.reloadAfterChange()
        }
    }

    /// `providers.save_key` params; `model` is sent only when chosen.
    nonisolated static func saveKeyParams(provider: String, apiKey: String, model: String?) -> [String: AnyCodable] {
        var params: [String: AnyCodable] = [
            "provider": AnyCodable(provider),
            "apiKey": AnyCodable(apiKey)
        ]
        if let model { params["model"] = AnyCodable(model) }
        return params
    }

    /// Removes an API key, or signs out of a membership (deletes its OAuth tokens).
    @discardableResult
    func remove(provider: GatewayProvider) async -> Bool {
        await perform(token: "remove-\(provider.name)", failure: "Could not remove \(provider.title)") {
            if self.isDemoMode {
                self.markConfigured(provider.name, false)
                self.statusMessage = "Removed \(provider.title) (Demo Mode)."
                return
            }
            guard let client = self.connectionStore?.wsClient else { return }
            _ = try await client.send(method: "providers.remove_key", params: [
                "provider": AnyCodable(provider.name)
            ])
            self.statusMessage = "Removed \(provider.title)."
            await self.reloadAfterChange()
        }
    }

    // MARK: - Membership sign-in (providers.oauth.*)

    func startSignIn(_ provider: GatewayProvider) async {
        pollTask?.cancel()
        signIn = ProviderSignIn(provider: provider, phase: .starting)
        if isDemoMode {
            signIn?.phase = .waiting(Self.demoFlow(for: provider))
            return
        }
        guard let client = connectionStore?.wsClient else { return }
        var params: [String: AnyCodable] = ["provider": AnyCodable(provider.name)]
        if let redirect = gatewayCallbackURL {
            params["redirectUri"] = AnyCodable(redirect.absoluteString)
        }
        do {
            let response = try await client.request(
                "providers.oauth.start", params: params, as: ProviderOAuthStartResponse.self
            )
            guard signIn?.id == provider.name else { return }
            guard let flow = response.flow else {
                signIn?.phase = .failed("The gateway did not return a sign-in link.")
                return
            }
            if flow == .alreadyAuthenticated {
                await finishSignIn(provider)
                return
            }
            signIn?.phase = .waiting(flow)
            beginPolling(provider)
        } catch {
            guard signIn?.id == provider.name else { return }
            signIn?.phase = .failed(error.rpcMessage)
        }
    }

    /// Submit the redirect URL (or `code#state`) the browser landed on.
    @discardableResult
    func completeSignIn(callback: String) async -> Bool {
        guard let current = signIn else { return false }
        let trimmed = callback.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        let previous = current.phase
        signIn?.phase = .completing
        if isDemoMode {
            await finishSignIn(current.provider)
            return true
        }
        guard let client = connectionStore?.wsClient else { return false }
        do {
            _ = try await client.send(method: "providers.oauth.complete", params: [
                "provider": AnyCodable(current.provider.name),
                "callback": AnyCodable(trimmed)
            ])
            await finishSignIn(current.provider)
            return true
        } catch {
            guard signIn?.id == current.id else { return false }
            signIn?.phase = previous
            errorMessage = error.rpcMessage
            return false
        }
    }

    /// Check once whether the gateway received tokens (used after returning from the browser).
    func checkSignInStatus() async {
        guard let current = signIn, !isDemoMode else { return }
        if await isAuthenticated(current.provider) { await finishSignIn(current.provider) }
    }

    func cancelSignIn() {
        pollTask?.cancel()
        pollTask = nil
        signIn = nil
    }

    // MARK: - Private

    /// Gateway OAuth callback for direct connections. Relay tunnels end inside
    /// this app, so the browser could not reach them.
    private var gatewayCallbackURL: URL? {
        guard let server = connectionStore?.server, !server.isRelay else { return nil }
        return server.baseURL.appendingPathComponent("auth/callback")
    }

    private func beginPolling(_ provider: GatewayProvider) {
        pollTask?.cancel()
        pollTask = Task { [weak self] in
            for _ in 0..<150 {
                try? await Task.sleep(for: .seconds(2))
                guard !Task.isCancelled, let self, self.signIn?.id == provider.name else { return }
                if case .completing = self.signIn?.phase { continue }
                if await self.isAuthenticated(provider) {
                    await self.finishSignIn(provider)
                    return
                }
            }
        }
    }

    private func isAuthenticated(_ provider: GatewayProvider) async -> Bool {
        guard let client = connectionStore?.wsClient else { return false }
        let status = try? await client.request(
            "providers.oauth.status",
            params: ["provider": AnyCodable(provider.name)],
            as: ProviderOAuthStatusResponse.self
        )
        return status?.authenticated == true
    }

    private func finishSignIn(_ provider: GatewayProvider) async {
        pollTask?.cancel()
        pollTask = nil
        guard signIn?.id == provider.name else { return }
        signIn?.phase = .succeeded
        markConfigured(provider.name, true)
        statusMessage = "Signed in to \(provider.title)."
        if !isDemoMode { await reloadAfterChange() }
    }

    private func reloadAfterChange() async {
        await load()
        await connectionStore?.modelStore.loadModels()
    }

    private func markConfigured(_ name: String, _ configured: Bool) {
        guard let index = providers.firstIndex(where: { $0.name == name }) else { return }
        providers[index].configured = configured
    }

    private func perform(
        token: String, failure: String, _ body: () async throws -> Void
    ) async -> Bool {
        guard !actionInFlight.contains(token) else { return false }
        actionInFlight.insert(token)
        errorMessage = nil
        statusMessage = nil
        defer { actionInFlight.remove(token) }
        do {
            try await body()
            return true
        } catch {
            errorMessage = "\(failure): \(error.rpcMessage)"
            return false
        }
    }

    static func demoFlow(for provider: GatewayProvider) -> ProviderOAuthFlow {
        if provider.name == "github-copilot" {
            return .deviceCode(userCode: "MOLT-1234", verificationURL: URL(string: "https://github.com/login/device"))
        }
        return .browser(URL(string: "https://auth.openai.com/oauth/authorize") ?? URL(fileURLWithPath: "/"))
    }
}
