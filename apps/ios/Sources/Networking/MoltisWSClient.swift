import Foundation
import os
import UIKit

// MARK: - WebSocket client

actor MoltisWSClient {
    typealias EventHandler = @Sendable (String, ChatEventPayload) -> Void
    typealias StateHandler = @Sendable (ConnectionState) -> Void
    typealias PayloadEventHandler = @Sendable (String, Data) -> Void

    private let logger = Logger(subsystem: "org.moltis.ios", category: "ws")

    private var webSocketTask: URLSessionWebSocketTask?
    private var session: URLSession?
    private var server: ServerConnection?
    private var apiKey: String?
    private var relayAccess: RelayAccess?

    private(set) var state: ConnectionState = .disconnected
    private var pendingRequests: [String: CheckedContinuation<RPCResponse, Error>] = [:]
    private var pendingRequestMethods: [String: String] = [:]
    private var eventHandlers: [EventHandler] = []
    private var payloadEventHandlers: [PayloadEventHandler] = []
    private var stateHandlers: [StateHandler] = []
    private var receiveTask: Task<Void, Never>?
    private var reconnectTask: Task<Void, Never>?
    private var reconnectAttempts = 0
    private var shouldReconnect = false
    private var helloPayload: HelloOkPayload?

    var connectedServer: HelloOkPayload? { helloPayload }

    // MARK: - Event registration

    func onEvent(_ handler: @escaping EventHandler) {
        eventHandlers.append(handler)
    }

    /// Receive the raw JSON payload of non-chat events so stores can decode concrete shapes.
    func onPayloadEvent(_ handler: @escaping PayloadEventHandler) {
        payloadEventHandlers.append(handler)
    }

    func onStateChange(_ handler: @escaping StateHandler) {
        stateHandlers.append(handler)
        handler(state)
    }

    // MARK: - Connect

    func connect(
        to server: ServerConnection, autoReconnect: Bool = true, relayAccess: RelayAccess? = nil
    ) async throws -> HelloOkPayload {
        guard state != .revoked else { throw AuthError.invalidCredentials }
        disconnect()

        self.server = server
        self.relayAccess = relayAccess
        self.shouldReconnect = autoReconnect
        self.reconnectAttempts = 0
        updateState(.connecting)

        guard let apiKey = server.apiKey else {
            updateState(.error("No API key"))
            throw AuthError.noApiKey
        }

        self.apiKey = apiKey
        return try await performConnect(server: server, apiKey: apiKey)
    }

    private func performConnect(
        server: ServerConnection,
        apiKey: String
    ) async throws -> HelloOkPayload {
        logger.info("Opening WebSocket")
        let configuration = URLSessionConfiguration.default
        if relayAccess != nil { configuration.httpShouldSetCookies = false }
        let session = URLSession(configuration: configuration)
        self.session = session

        var request = URLRequest(url: server.wsURL)
        request.timeoutInterval = TimeInterval(MoltisProtocol.handshakeTimeoutMs) / 1000.0
        request.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")

        let task = session.webSocketTask(with: request)
        self.webSocketTask = task
        task.resume()

        // Start receive loop
        receiveTask = Task { [weak self] in
            await self?.receiveLoop(on: task)
        }

        let connectParams = await Self.connectParams(apiKey: apiKey)
        guard task === webSocketTask else { throw CancellationError() }
        let response = try await sendRequest(method: "connect", params: connectParams)
        guard task === webSocketTask else { throw CancellationError() }

        guard response.ok == true, let payload = response.payload else {
            let errorMsg = response.error?.message ?? "Connection rejected"
            updateState(.error(errorMsg))
            throw AuthError.serverError(0, errorMsg)
        }

        // Decode hello-ok payload
        let jsonData = try JSONEncoder().encode(payload)
        let hello = try JSONDecoder().decode(HelloOkPayload.self, from: jsonData)
        guard hello.type == "hello-ok", hello.auth?.role == "operator",
              relayAccess?.matches(hello.auth) != false else {
            disconnect()
            updateState(.error("Unexpected operator role or access scopes"))
            throw AuthError.invalidCredentials
        }
        self.helloPayload = hello
        updateState(.connected)
        reconnectAttempts = 0

        logger.info("Connected to \(server.url.absoluteString) (v\(hello.server?.version ?? "?"))")
        return hello
    }

    @MainActor
    private static func connectParams(apiKey: String) -> ConnectParams {
        let deviceName = UIDevice.current.name
        let vendorId = UIDevice.current.identifierForVendor?.uuidString ?? UUID().uuidString
        let appVersion = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
            ?? "1.0.0"

        return ConnectParams(
            minProtocol: MoltisProtocol.version,
            maxProtocol: MoltisProtocol.version,
            client: .init(
                id: "ios",
                displayName: deviceName,
                version: appVersion,
                platform: "ios",
                mode: "operator",
                instanceId: vendorId
            ),
            auth: .init(api_key: apiKey),
            locale: Locale.current.identifier,
            role: "operator"
        )
    }

    // MARK: - Disconnect

    func setAutoReconnect(_ enabled: Bool) {
        guard server != nil else { return }
        shouldReconnect = enabled
        if !enabled, case .reconnecting = state {
            reconnectTask?.cancel()
            reconnectTask = nil
            updateState(.disconnected)
        }
    }

    func disconnect() {
        shouldReconnect = false
        server = nil
        apiKey = nil
        reconnectTask?.cancel()
        reconnectTask = nil
        receiveTask?.cancel()
        receiveTask = nil
        webSocketTask?.cancel(with: .normalClosure, reason: nil)
        webSocketTask = nil
        session?.invalidateAndCancel()
        session = nil
        helloPayload = nil
        updateState(.disconnected)

        failPendingRequests()
    }

    private func failPendingRequests() {
        for (_, continuation) in pendingRequests {
            continuation.resume(throwing: CancellationError())
        }
        pendingRequests.removeAll()
        pendingRequestMethods.removeAll()
    }
}

// MARK: - Send RPC

extension MoltisWSClient {
    func send(method: String, params: [String: AnyCodable]? = nil) async throws -> RPCResponse {
        try await sendRequest(method: method, params: params)
    }

    private func sendRequest<P: Encodable>(
        method: String,
        params: P?
    ) async throws -> RPCResponse {
        guard let webSocketTask, webSocketTask.state == .running else {
            throw AuthError.serverError(0, "WebSocket not connected")
        }

        logger.debug("RPC -> \(method, privacy: .public)")

        let request = RPCRequest(method: method, params: params)
        let requestId = request.id
        let text = try request.encoded(maxPayload: helloPayload?.policy?.maxPayload)
        let message = URLSessionWebSocketTask.Message.string(text)

        let response = try await withCheckedThrowingContinuation { continuation in
            pendingRequests[requestId] = continuation
            pendingRequestMethods[requestId] = method
            Task {
                do {
                    try await webSocketTask.send(message)
                } catch {
                    pendingRequestMethods.removeValue(forKey: requestId)
                    pendingRequests.removeValue(forKey: requestId)?.resume(throwing: error)
                }
            }
        }

        if response.ok == false || response.error != nil {
            let code = response.error?.code ?? "unknown"
            let message = response.error?.message ?? "Unknown RPC error"
            throw AuthError.serverError(0, "[\(code)] \(message)")
        }

        return response
    }

    // MARK: - Receive loop

    private func receiveLoop(on webSocketTask: URLSessionWebSocketTask) async {
        while !Task.isCancelled {
            do {
                let message = try await webSocketTask.receive()
                guard webSocketTask === self.webSocketTask else { return }
                switch message {
                case .string(let text):
                    handleMessage(text)
                case .data(let data):
                    if let text = String(data: data, encoding: .utf8) {
                        handleMessage(text)
                    }
                @unknown default:
                    break
                }
            } catch {
                guard !Task.isCancelled, webSocketTask === self.webSocketTask else { return }
                let code = webSocketTask.closeCode.rawValue
                session?.invalidateAndCancel()
                self.webSocketTask = nil
                helloPayload = nil
                failPendingRequests()
                await handleLoss(closeCode: code, error: error)
                return
            }
        }
    }

    private func handleMessage(_ text: String) {
        guard let data = text.data(using: .utf8) else { return }

        do {
            let frame = try JSONDecoder().decode(RPCResponse.self, from: data)

            switch frame.type {
            case .res:
                guard let id = frame.id, let continuation = pendingRequests.removeValue(forKey: id) else { return }
                let method = pendingRequestMethods.removeValue(forKey: id) ?? "unknown"
                if frame.ok == false || frame.error != nil {
                    let code = frame.error?.code ?? "unknown"
                    logger.error("RPC failed method=\(method, privacy: .public) code=\(code)")
                }
                continuation.resume(returning: frame)
            case .event:
                try deliverEvent(frame)
            case nil:
                // Unknown or unrecognized frame type — ignore silently.
                break
            }
        } catch {
            logger.warning("Could not decode WebSocket frame: \(error.localizedDescription)")
        }
    }

    private func deliverEvent(_ frame: RPCResponse) throws {
        guard let name = frame.event, name != "tick" else { return }
        let approval = name == "exec.approval.requested" || name == "exec.approval.resolved"
        if approval, helloPayload?.auth?.permitsApprovals != true { return }
        let payload: ChatEventPayload
        if name == "chat" || approval {
            guard let value = frame.payload else { return }
            payload = try JSONDecoder().decode(ChatEventPayload.self, from: JSONEncoder().encode(value))
        } else {
            payload = .empty
        }
        for handler in eventHandlers { handler(name, payload) }
        guard name != "chat", !approval, !payloadEventHandlers.isEmpty, let value = frame.payload,
              let data = try? JSONEncoder().encode(value) else { return }
        for handler in payloadEventHandlers { handler(name, data) }
    }

    // MARK: - Reconnect

    private func handleLoss(closeCode: Int, error: Error) async {
        let next = state.afterLoss(
            closeCode: closeCode, autoReconnect: shouldReconnect,
            attempts: reconnectAttempts, message: error.localizedDescription
        )
        if next == .revoked {
            let revokedServer = server
            let revokedKey = apiKey
            server = nil
            apiKey = nil
            shouldReconnect = false
            reconnectTask?.cancel()
            reconnectTask = nil
            updateState(.revoked)
            await MainActor.run {
                // A delayed close must not delete a replacement sign-in.
                if let revokedServer, let revokedKey, revokedServer.apiKey == revokedKey {
                    revokedServer.deleteApiKey()
                }
            }
            return
        }
        updateState(next)
        guard case .reconnecting(_, let delay) = next, reconnectTask == nil else { return }
        reconnectTask = Task { [weak self] in
            guard let self else { return }

            try? await Task.sleep(for: .seconds(delay))

            guard !Task.isCancelled else { return }
            await self.attemptReconnect()
        }
    }

    private func attemptReconnect() async {
        guard shouldReconnect, case .reconnecting = state, let server, let apiKey else { return }

        reconnectAttempts += 1
        reconnectTask = nil
        updateState(.connecting)

        let attempt = reconnectAttempts
        logger.info("Reconnecting (attempt \(attempt))")

        do {
            _ = try await performConnect(server: server, apiKey: apiKey)
        } catch {
            guard case .connecting = state else { return }
            logger.warning("Reconnect failed with code \((error as NSError).code)")
            await handleLoss(closeCode: 0, error: error)
        }
    }

    private func updateState(_ newState: ConnectionState) {
        state = newState
        for handler in stateHandlers {
            handler(newState)
        }
    }
}
