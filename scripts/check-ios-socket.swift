// Run on macOS with RPCTypes.swift as described in apps/ios/README.md.
// Exercise real close frames and unannounced loss without credentials or an app build.
import Network

func observedClose(code: UInt16?) async throws -> Int {
    let parameters = NWParameters.tcp
    parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
    parameters.defaultProtocolStack.applicationProtocols.insert(NWProtocolWebSocket.Options(), at: 0)
    let listener = try NWListener(using: parameters)
    let queue = DispatchQueue(label: "ios-close-test")
    listener.newConnectionHandler = { connection in
        connection.start(queue: queue)
        connection.receiveMessage { _, _, _, error in
            guard error == nil, let code else {
                connection.cancel()
                return
            }
            let frame = NWProtocolWebSocket.Metadata(opcode: .close)
            frame.closeCode = .privateCode(code)
            let context = NWConnection.ContentContext(identifier: "close", metadata: [frame])
            connection.send(content: Data("device revoked".utf8), contentContext: context,
                            completion: .contentProcessed { _ in
                connection.receiveMessage { _, _, _, _ in connection.cancel() }
            })
        }
    }
    listener.start(queue: queue)
    defer { listener.cancel() }
    let deadline = ContinuousClock.now + .seconds(5)
    while (listener.port?.rawValue ?? 0) == 0, ContinuousClock.now < deadline {
        try await Task.sleep(for: .milliseconds(10))
    }
    guard let port = listener.port, port.rawValue != 0, let url = URL(string: "ws://127.0.0.1:\(port)") else {
        throw URLError(.cannotConnectToHost)
    }
    let session = URLSession(configuration: .ephemeral)
    defer { session.invalidateAndCancel() }
    let task = session.webSocketTask(with: URLRequest(url: url, timeoutInterval: 5))
    task.resume()
    try await task.send(.string("close"))
    do {
        _ = try await task.receive()
    } catch {
        return task.closeCode.rawValue
    }
    throw URLError(.badServerResponse)
}

func check(_ condition: Bool, _ description: String) {
    guard condition else {
        print("FAIL", description)
        exit(1)
    }
}

func checkClosePolicy() async throws {
    let authenticated = ConnectionState.connected
    let revoked = try await observedClose(code: 4003)
    let other = try await observedClose(code: 4004)
    let dropped = try await observedClose(code: nil)
    check(revoked == 4003 && other == 4004 && dropped != 4003, "Foundation close codes")
    for enabled in [true, false] {
        let terminal = authenticated.afterLoss(
            closeCode: revoked, autoReconnect: enabled, attempts: 0, message: "closed"
        )
        check(terminal == .revoked && !terminal.canRetry, "revocation must suppress both retry paths")
        check(!terminal.afterLoss(closeCode: dropped, autoReconnect: true, attempts: 0, message: "").canRetry,
              "late failure cannot reactivate a revoked session")
        for (initial, code) in [(ConnectionState.connecting, revoked), (authenticated, other), (authenticated, dropped)] {
            let state = initial.afterLoss(closeCode: code, autoReconnect: enabled, attempts: 0, message: "device revoked")
            check(state.canRetry, "ordinary loss must allow manual retry")
            check(state == (enabled ? .reconnecting(attempt: 1, nextRetryIn: 1) : .error("device revoked")),
                  "retry follows the saved preference, never the close reason text")
        }
    }
    print("PASS authenticated 4003, pre-auth 4003, other close and dropped socket")
}

func checkScopes() {
    let chat = ["operator.read", "operator.write"]
    let both = chat + ["operator.approvals"]
    let basic = HelloOkPayload.AuthInfo(role: "operator", scopes: chat)
    let approved = HelloOkPayload.AuthInfo(role: "operator", scopes: both.reversed())
    check(RelayAccess.chat.matches(basic) && !basic.permitsApprovals, "chat scope")
    check(RelayAccess.chatAndApprovals.matches(approved) && approved.permitsApprovals, "approval scope")
    check(!RelayAccess.chat.matches(approved) && !RelayAccess.chatAndApprovals.matches(basic), "wrong access")
    for scopes in [nil, [], ["operator.write"], chat + ["operator.read"], both + ["operator.admin"]] {
        let invalid = HelloOkPayload.AuthInfo(role: "operator", scopes: scopes)
        check(!RelayAccess.chat.matches(invalid) && !RelayAccess.chatAndApprovals.matches(invalid), "invalid scopes")
    }
    let node = HelloOkPayload.AuthInfo(role: "node", scopes: both)
    check(!RelayAccess.chatAndApprovals.matches(node) && !node.permitsApprovals, "node access")
    print("PASS exact operator scope sets and approval eligibility")
}

do {
    try await checkClosePolicy()
    checkScopes()
} catch {
    print("FAIL host WebSocket check", error.localizedDescription)
    exit(1)
}
