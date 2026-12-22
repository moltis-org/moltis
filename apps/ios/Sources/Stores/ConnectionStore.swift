import Foundation
import os

// MARK: - Connection store

@MainActor
final class ConnectionStore: ObservableObject {
    @Published var state: ConnectionState = .disconnected
    @Published private(set) var isDemoMode = false
    @Published var serverVersion: String?
    @Published var serverHost: String?
    @Published var agentName: String?
    @Published var agentEmoji: String?
    @Published private var features: HelloOkPayload.Features?

    @Published private(set) var canImportHistory = false

    var canOrganizeChats: Bool {
        isDemoMode || (state.isConnected && features?.methods?.contains("sessions.organize") == true)
    }
    var canListProjects: Bool {
        isDemoMode || (state.isConnected && features?.methods?.contains("projects.list") == true)
    }
    var canCreateProject: Bool {
        isDemoMode || (state.isConnected && features?.methods?.contains("projects.upsert") == true)
    }
    var canChangeModel: Bool { isDemoMode || (state.isConnected && features?.canChangeModel == true) }
    var canDeleteSession: Bool { isDemoMode || (state.isConnected && features?.canDeleteSession == true) }

    let wsClient = MoltisWSClient()
    let graphqlClient = MoltisGraphQLClient()

    // Each TCP connection can consume a relay tunnel. Reuse one HTTP pool for
    // Apollo and uploads so concurrent refreshes leave room for live sockets.
    private(set) var httpClient = makeHTTPClient()

    private static func makeHTTPClient() -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpMaximumConnectionsPerHost = 1
        configuration.httpShouldSetCookies = false
        return URLSession(configuration: configuration)
    }

    private let logger = Logger(subsystem: "org.moltis.ios", category: "connection")

    lazy var approvals = ApprovalStore(client: wsClient)
    lazy var chatStore: ChatStore = ChatStore(connectionStore: self)
    lazy var sessionStore: SessionStore = SessionStore(connectionStore: self)
    lazy var modelStore: ModelStore = ModelStore(connectionStore: self)
    lazy var assistantStore = AssistantStore(connectionStore: self)
    lazy var providerStore = ProviderStore(connectionStore: self)
    lazy var codingAgentStore = CodingAgentStore(connectionStore: self)

    private(set) var server: ServerConnection?
    private var initialSelection: String?
    private var autoReconnect = true
    private(set) var relayAccess: RelayAccess?
    private var connectionAttempt = UUID()
    private var relayProxy: RelayProxy?

    // MARK: - Connect

    func connect(
        to server: ServerConnection, authManager: AuthManager,
        autoReconnect: Bool = true, relayAccess: RelayAccess? = nil
    ) async {
        guard state != .revoked else { return }
        isDemoMode = false
        canImportHistory = false
        state = .connecting
        self.autoReconnect = autoReconnect
        self.relayAccess = server.isRelay ? .chat : relayAccess
        if self.server?.id != server.id {
            sessionStore.reset()
            assistantStore.reset()
            providerStore.reset()
            codingAgentStore.reset()
        }
        assistantStore.configure(serverId: server.id)
        self.server = server
        var server = server
        if server.isRelay {
            do {
                guard #available(iOS 26, *), let pair = RelayPair.load(id: server.id) else {
                    throw RelayError.unsupported
                }
                let proxy = try RelayProxy()
                relayProxy?.stop()
                relayProxy = proxy
                server.url = try await proxy.start(pair: pair)
                guard relayProxy === proxy, !Task.isCancelled else { return }
                self.server = server
            } catch {
                guard self.server?.id == server.id, !Task.isCancelled else { return }
                state = .error(error.localizedDescription)
                return
            }
        }
        let selection = SavedSessionSelection(serverID: server.id)
        initialSelection = selection.key
        chatStore.selection = selection
        await graphqlClient.configure(server: server, httpClient: httpClient)
        await wsClient.onStateChange { [weak self] state in
            Task { @MainActor in self?.applyWSState(state) }
        }
        await wsClient.onEvent { [weak self] event, payload in
            Task { @MainActor in self?.handleEvent(event: event, payload: payload) }
        }
        await wsClient.onPayloadEvent { [weak self] event, data in
            Task { @MainActor in self?.handlePayloadEvent(event: event, data: data) }
        }
        guard !Task.isCancelled else { return }
        await openSocket(server, authManager: authManager)
    }

    func setAutoReconnect(_ enabled: Bool) async {
        autoReconnect = enabled
        await wsClient.setAutoReconnect(enabled)
    }

    func retry(authManager: AuthManager) async {
        guard let server, state.canRetry else { return }
        if server.isRelay && server.url.scheme == "moltis-relay" {
            await connect(to: server, authManager: authManager, autoReconnect: autoReconnect)
            return
        }
        state = .connecting
        await openSocket(server, authManager: authManager)
    }

    func resume(authManager: AuthManager) async {
        switch state {
        case .connected:
            await approvals.refresh()
        case .reconnecting, .disconnected:
            if autoReconnect { await retry(authManager: authManager) }
        case .connecting, .error, .revoked:
            break
        }
    }

    private func openSocket(_ server: ServerConnection, authManager: AuthManager) async {
        let attempt = UUID()
        connectionAttempt = attempt
        do {
            let hello = try await wsClient.connect(
                to: server, autoReconnect: autoReconnect, relayAccess: relayAccess
            )
            guard connectionAttempt == attempt else { return }
            serverVersion = hello.server?.version
            serverHost = hello.server?.host
            guard relayAccess == nil, hello.features?.methods?.contains("agent.identity.get") != false else { return }
            await fetchIdentity()
            guard connectionAttempt == attempt else { return }
            authManager.updateServerEmoji(agentEmoji, for: server.id)
        } catch {
            guard connectionAttempt == attempt, !Task.isCancelled, state == .connecting else { return }
            let userMessage = await connectionFailureMessage(
                error: error,
                server: server
            )
            guard connectionAttempt == attempt, state == .connecting else { return }
            logger.error("Connection failed: \(userMessage, privacy: .private)")
            state = .error(userMessage)
        }
    }

    func disconnect() async {
        connectionAttempt = UUID()
        isDemoMode = false
        canImportHistory = false
        server = nil
        sessionStore.reset()
        assistantStore.reset()
        providerStore.reset()
        codingAgentStore.reset()
        chatStore.connectionLost()
        await wsClient.disconnect()
        if let proxy = relayProxy {
            httpClient.invalidateAndCancel()
            httpClient = Self.makeHTTPClient()
            await graphqlClient.clear()
            proxy.stop()
            relayProxy = nil
        }
        state = .disconnected
        serverVersion = nil
        serverHost = nil
        agentName = nil
        agentEmoji = nil
    }

    private func applyWSState(_ wsState: ConnectionState) {
        guard state != .revoked, server != nil else { return }
        let wasConnected = state.isConnected
        state = wsState
        if !wsState.isConnected {
            features = nil
            canImportHistory = false
        }
        if wsState == .revoked {
            connectionAttempt = UUID()
            if let server { SessionNotifications.clear(serverID: server.id) }
            server = nil
            sessionStore.reset()
            assistantStore.reset()
            providerStore.reset()
            codingAgentStore.reset()
            approvals.select(nil)
            chatStore.connectionLost()
            httpClient.invalidateAndCancel()
            relayProxy?.stop()
            relayProxy = nil
            Task { await graphqlClient.clear() }
        } else if !wsState.isConnected {
            chatStore.connectionLost()
            approvals.select(nil)
        } else if !wasConnected {
            onReconnected()
        }
    }

    /// Reload data after a successful reconnection.
    private func onReconnected() {
        let key = initialSelection ?? chatStore.currentSessionKey
        let attempt = connectionAttempt
        Task {
            let hello = await wsClient.connectedServer
            guard connectionAttempt == attempt, state.isConnected else { return }
            features = hello?.features
            canImportHistory = hello?.auth?.scopes?.contains("operator.admin") == true
                && features?.methods?.contains("history.import") == true
            initialSelection = nil
            await chatStore.switchSession(key: key)
            await sessionStore.loadSessions()
            await modelStore.loadModels()
            Task { await modelStore.loadExternalAgents() }
            Task { await assistantStore.refreshAll() }
            // Location sharing reconnection is handled by MoltisApp via
            // .onChange(of: connectionStore.state).
        }
    }

    // MARK: - Event dispatch

    private func handleEvent(event: String, payload: ChatEventPayload) {
        guard state != .revoked else { return }
        switch event {
        case "chat":
            if payload.state == .final, let runID = payload.runId, let key = payload.sessionKey, let server {
                SessionNotifications.post(.reply, server: server, key: key, eventID: runID)
            }
            chatStore.handleChatEvent(payload)
        case "exec.approval.requested", "exec.approval.resolved":
            if let id = payload.requestId, let key = payload.sessionKey, let server {
                if event == "exec.approval.requested" {
                    SessionNotifications.post(.approval, server: server, key: key, eventID: id)
                } else {
                    SessionNotifications.clearApproval(serverID: server.id, key: key, requestID: id)
                }
            }
            Task { await approvals.refresh() }
        case "session", "projects.changed":
            sessionStore.scheduleRefresh(projects: event == "projects.changed")
            if event == "projects.changed" {
                Task { await assistantStore.refreshSpaces() }
            }
        case "models.updated":
            Task { await modelStore.loadModels() }
        default:
            break
        }
    }

    // MARK: - Identity

    private func fetchIdentity() async {
        do {
            let response = try await wsClient.send(method: "agent.identity.get")
            if let payload = response.payload,
               let dict = payload.value as? [String: Any] {
                agentName = dict["name"] as? String
                agentEmoji = dict["emoji"] as? String
            }
        } catch {
            logger.debug("Could not fetch identity: \(error.localizedDescription)")
        }
    }
}

extension ConnectionStore {
    func startDemo() {
        connectionAttempt = UUID()
        isDemoMode = true
        canImportHistory = false
        server = nil
        relayAccess = nil
        state = .connected
        serverVersion = "demo"
        serverHost = "demo.moltis.local"
        agentName = DemoFixtures.identity.name
        agentEmoji = DemoFixtures.identity.emoji

        let now = Date()
        sessionStore.seedDemo(
            sessions: DemoFixtures.makeSessions(now: now),
            projects: DemoFixtures.makeProjectLabels()
        )
        modelStore.seedDemo(
            models: DemoFixtures.models,
            selectedModelId: DemoFixtures.defaultModelId,
            externalAgents: DemoFixtures.externalAgents
        )
        providerStore.seedDemo(providers: DemoFixtures.providers)
        codingAgentStore.seedDemo(agents: DemoFixtures.managedAgents)
        assistantStore.seedDemo(now: now)
        chatStore.seedDemo(transcripts: DemoFixtures.makeTranscripts(now: now))
    }

    private func connectionFailureMessage(error: Error, server: ServerConnection) async -> String {
        if server.isRelay { return RelayError.offline.localizedDescription }
        let nsError = error as NSError
        let domain = nsError.domain
        let code = nsError.code
        logger.error("Connection failure domain=\(domain, privacy: .public) code=\(code)")

        if let authError = error as? AuthError {
            switch authError {
            case .noApiKey:
                return "No API key was found for this server. Re-run Check Connection and sign in again."
            case .invalidCredentials:
                return "Saved credentials were rejected. Re-run Check Connection and sign in again."
            default:
                break
            }
        }

        if error.localizedDescription.lowercased().contains("protocol mismatch") {
            return "Client/server protocol mismatch. Update the iOS app and restart the Moltis gateway."
        }

        if isCertificateTrustError(nsError) {
            return "TLS certificate is not trusted yet. Download and trust the Moltis Local CA for this server."
        }

        if relayAccess == nil, isSocketNotConnectedError(nsError) {
            if let diagnostic = await websocketPreflightDiagnostic(server: server) {
                return diagnostic
            }
            return "WebSocket disconnected before handshake. Check that this iPhone can reach the server."
        }

        return error.localizedDescription
    }

    private func isSocketNotConnectedError(_ error: NSError) -> Bool {
        error.domain == NSPOSIXErrorDomain && error.code == 57
    }

    private func isCertificateTrustError(_ error: NSError) -> Bool {
        guard error.domain == NSURLErrorDomain else { return false }
        return [
            NSURLErrorServerCertificateHasBadDate,
            NSURLErrorServerCertificateUntrusted,
            NSURLErrorServerCertificateHasUnknownRoot,
            NSURLErrorServerCertificateNotYetValid,
            NSURLErrorSecureConnectionFailed
        ].contains(error.code)
    }

    private func websocketPreflightDiagnostic(server: ServerConnection) async -> String? {
        guard let apiKey = server.apiKey else {
            return "No API key available for WebSocket authentication."
        }

        var request = URLRequest(url: server.baseURL.appendingPathComponent("api/gon"))
        request.httpMethod = "GET"
        request.timeoutInterval = 8
        request.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")

        do {
            let (_, response) = try await httpClient.data(for: request)
            guard let http = response as? HTTPURLResponse else {
                return "Server did not return a valid HTTP response while validating WebSocket credentials."
            }
            switch http.statusCode {
            case 200:
                return "HTTP responded, but WebSocket setup failed. Check the network path to the server."
            case 401, 403:
                return "Server rejected the saved credentials. Re-run Check Connection and sign in again."
            default:
                return "Server validation failed with HTTP \(http.statusCode)."
            }
        } catch {
            let message = (error as NSError).localizedDescription
            return "Could not validate server reachability before WebSocket connect (\(message))."
        }
    }
}
