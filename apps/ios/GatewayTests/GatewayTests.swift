@testable import Moltis
import XCTest

@MainActor
final class GatewayTests: XCTestCase {
    func testIdentitySaveAfterTimeout() async throws {
        #if !targetEnvironment(simulator)
        throw URLError(.unsupportedURL)
        #endif
        let environment = ProcessInfo.processInfo.environment
        let port = try XCTUnwrap(environment["MOLTIS_TEST_PORT"].flatMap(UInt16.init))
        let control = try XCTUnwrap(environment["MOLTIS_RESTART_PORT"].flatMap(UInt16.init))
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:\(port)"))
        let server = ServerConnection(name: "Onboarding", url: url)
        let token = try XCTUnwrap(environment["MOLTIS_TEST_TOKEN"])
        XCTAssertTrue(server.saveApiKey(token))
        defer { server.deleteApiKey() }

        func setPaused(_ paused: Bool) async throws {
            let action = paused ? "pause" : "resume"
            let endpoint = try XCTUnwrap(URL(string: "http://127.0.0.1:\(control)/\(action)"))
            var request = URLRequest(url: endpoint, timeoutInterval: 5)
            request.httpMethod = "POST"
            let (_, response) = try await URLSession.shared.data(for: request)
            XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 204)
        }

        let manager = AuthManager()
        let model = PostDeployOnboardingModel(server: server, initialStep: .identity)
        defer { model.cleanup() }
        model.userName = "Alex"
        model.assistantName = "Finch"
        model.userTimezone = "America/Los_Angeles"
        let entries = model.identityPayload()
        try await setPaused(true)
        let start = ContinuousClock.now
        await model.saveIdentityAndContinue(authManager: manager)
        let duration = start.duration(to: .now)
        try await setPaused(false)
        XCTAssertLessThan(duration, .seconds(25))
        XCTAssertTrue(try XCTUnwrap(model.errorMessage).contains("Save & Continue"))
        XCTAssertFalse(model.identitySaved)
        XCTAssertFalse(model.isBusy)
        XCTAssertEqual(model.step, .identity)
        XCTAssertEqual(entries, model.identityPayload())

        await model.saveIdentityAndContinue(authManager: manager)
        XCTAssertNil(model.errorMessage)
        XCTAssertTrue(model.identitySaved)
        XCTAssertFalse(model.isBusy)
        XCTAssertEqual(model.step, .models)

        try await model.ensureWSConnected()
        let reply = try await model.wsClient.send(method: "agent.identity.get")
        let saved = try XCTUnwrap(reply.payload?.value as? [String: Any])
        for field in ["name", "emoji", "user_name", "user_timezone"] {
            XCTAssertEqual(saved[field] as? String, entries[field], field)
        }
    }

    func testSavedHostRestoresSessionOverNewSocket() async throws {
        #if !targetEnvironment(simulator)
        throw URLError(.unsupportedURL)
        #endif
        let environment = ProcessInfo.processInfo.environment
        let port = try XCTUnwrap(environment["MOLTIS_TEST_PORT"].flatMap(UInt16.init))
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:\(port)"))
        let server = ServerConnection(name: "Integration", url: url)
        let selection = SavedSessionSelection(serverID: server.id)
        let key = "session:" + UUID().uuidString.lowercased()
        let token = try XCTUnwrap(environment["MOLTIS_TEST_TOKEN"])
        guard server.saveApiKey(token) else { return XCTFail("Disposable simulator credential was not saved") }
        defer {
            server.deleteApiKey()
            selection.remove()
        }

        let turn = "/sh printf ios-session-test"
        let second = try await recoverApproval(server: server, key: key, turn: turn)
        try await restartAndRetry(second, key: key, turn: turn)
        await second.disconnect()
    }

    private func recoverApproval(server: ServerConnection, key: String, turn: String) async throws -> ConnectionStore {
        let first = ConnectionStore()
        await first.connect(to: server, authManager: AuthManager())
        try await waitForSession("main", in: first)
        await first.chatStore.switchSession(key: key)
        XCTAssertTrue(first.chatStore.sessionReady, "New session was not selected")
        let sessions = try await first.graphqlClient.fetchSessions()
        XCTAssertTrue(sessions.contains { $0.key == key }, "GraphQL did not list the selected session")
        await first.sessionStore.loadSessions()
        XCTAssertTrue(first.canOrganizeChats)
        await first.sessionStore.organize(key, newProject: "Reading list")
        await first.sessionStore.organize(key, pin: true)
        let updated = try await first.graphqlClient.fetchSessions()
        let chat = try XCTUnwrap(updated.first { $0.key == key })
        XCTAssertEqual(chat.pinned, true)
        XCTAssertNotNil(chat.projectId)
        XCTAssertEqual(updated.first?.key, key)
        await first.sessionStore.organize(key)
        let moved = try await first.graphqlClient.fetchSessions()
        XCTAssertNil(moved.first { $0.key == key }?.projectId)
        XCTAssertEqual(moved.first { $0.key == key }?.pinned, true)
        first.chatStore.draftMessage = turn
        await first.chatStore.sendMessage()
        let deadline = ContinuousClock.now + .seconds(10)
        while first.approvals.requests.isEmpty, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(50))
        }
        let approval = try XCTUnwrap(first.approvals.requests.first)
        XCTAssertEqual("/sh " + approval.command, turn)
        XCTAssertEqual(approval.sessionKey, key)
        // Lose the first connection while the gateway is waiting for a decision.
        await first.disconnect()

        let second = ConnectionStore()
        await second.connect(to: server, authManager: AuthManager())
        try await waitForSession(key, in: second)
        let restored = try await second.graphqlClient.fetchSessions()
        XCTAssertEqual(restored.first { $0.key == key }?.pinned, true)
        await second.approvals.refresh()
        let recovered = try XCTUnwrap(second.approvals.requests.first)
        XCTAssertEqual(recovered, approval)
        await second.approvals.resolve(recovered, decision: .approved)
        XCTAssertTrue(second.approvals.requests.isEmpty, "Allowed request remained pending")
        let completion = ContinuousClock.now + .seconds(8)
        var stdout: String?
        while stdout == nil, ContinuousClock.now < completion {
            let history = try await second.wsClient.send(
                method: "chat.history", params: ["sessionKey": AnyCodable(key)]
            )
            let rows = try XCTUnwrap(history.payload?.value as? [[String: Any]])
            stdout = rows.compactMap { ($0["result"] as? [String: Any])?["stdout"] as? String }.last
            if stdout == nil { try await Task.sleep(for: .milliseconds(50)) }
        }
        XCTAssertEqual(stdout, "ios-session-test")
        XCTAssertEqual(second.chatStore.messages.filter { $0.role == .user && $0.text == turn }.count, 1)
        return second
    }

    private func restartAndRetry(_ second: ConnectionStore, key: String, turn: String) async throws {
        let environment = ProcessInfo.processInfo.environment
        // Restart the actual gateway under the open socket. Keep the same client alive.
        let restartPort = try XCTUnwrap(environment["MOLTIS_RESTART_PORT"].flatMap(UInt16.init))
        let control = try XCTUnwrap(URL(string: "http://127.0.0.1:\(restartPort)/restart"))
        let previous = await second.wsClient.connectedServer?.server?.connId
        XCTAssertNotNil(previous)
        var restart = URLRequest(url: control)
        restart.httpMethod = "POST"
        let (_, response) = try await URLSession.shared.data(for: restart)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 204)
        let recovery = ContinuousClock.now + .seconds(20)
        while ContinuousClock.now < recovery {
            let current = await second.wsClient.connectedServer?.server?.connId
            if current != nil, current != previous, second.chatStore.sessionReady { break }
            try await Task.sleep(for: .milliseconds(50))
        }
        let current = await second.wsClient.connectedServer?.server?.connId
        XCTAssertNotNil(current)
        XCTAssertNotEqual(previous, current)
        try await waitForSession(key, in: second)
        XCTAssertEqual(second.chatStore.messages.filter { $0.role == .user && $0.text == turn }.count, 1)

        second.chatStore.draftMessage = "/sh printf second-approval"
        await second.chatStore.sendMessage()
        let secondDeadline = ContinuousClock.now + .seconds(8)
        while second.approvals.requests.isEmpty, ContinuousClock.now < secondDeadline {
            try await Task.sleep(for: .milliseconds(50))
        }
        let next = try XCTUnwrap(second.approvals.requests.first)
        XCTAssertEqual(next.command, "printf second-approval")
        await second.approvals.resolve(next, decision: .denied)
        XCTAssertTrue(second.approvals.requests.isEmpty, "Denied request remained pending")
        let other = SavedSessionSelection(serverID: UUID())
        XCTAssertEqual(other.key, "main")
        try await verifyManualRetry(second, key: key, restart: restart, turn: turn)
    }

    private func verifyManualRetry(
        _ connection: ConnectionStore, key: String, restart: URLRequest, turn: String
    ) async throws {
        await connection.setAutoReconnect(false)
        let previous = await connection.wsClient.connectedServer?.server?.connId
        XCTAssertNotNil(previous)
        let (_, response) = try await URLSession.shared.data(for: restart)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 204)
        let deadline = ContinuousClock.now + .seconds(8)
        while connection.state.isConnected, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(50))
        }
        guard case .error = connection.state else { return XCTFail("Expected an offline saved host") }
        let auth = AuthManager()
        await connection.resume(authManager: auth)
        XCTAssertFalse(connection.state.isConnected)
        XCTAssertFalse(connection.chatStore.sessionReady)
        XCTAssertTrue(connection.approvals.requests.isEmpty, "Disconnected host retained pending requests")
        XCTAssertEqual(connection.chatStore.selection?.key, key)
        await connection.retry(authManager: auth)
        try await waitForSession(key, in: connection)
        let current = await connection.wsClient.connectedServer?.server?.connId
        XCTAssertNotNil(current)
        XCTAssertNotEqual(current, previous)
        XCTAssertEqual(connection.chatStore.messages.filter { $0.role == .user && $0.text == turn }.count, 1)
    }

    private func waitForSession(_ key: String, in connection: ConnectionStore) async throws {
        let deadline = ContinuousClock.now + .seconds(8)
        while ContinuousClock.now < deadline {
            if connection.chatStore.sessionReady && connection.chatStore.currentSessionKey == key { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("Session did not restore: " + connection.state.statusText)
    }
}
