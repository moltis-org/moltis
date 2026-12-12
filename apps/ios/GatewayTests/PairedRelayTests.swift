@testable import Moltis
import UserNotifications
import XCTest

/// Only the disposable relay lifecycle fixture provides the authenticated control port.
/// No host administration credential crosses into the simulator.
@MainActor
final class PairedRelayTests: XCTestCase {
    private let env = ProcessInfo.processInfo.environment
    private let controller = URLSession(configuration: .ephemeral, delegate: RejectRedirect(), delegateQueue: nil)

    func testConfirmedGrantApprovalReconnectAndRevocation() async throws {
        try await exercise(.restricted)
    }

    func testPackagedOrdinaryOperatorLifecycle() async throws {
        try await exercise(.packagedOperator)
    }

    private func exercise(_ fixture: RelayFixture) async throws {
        #if !targetEnvironment(simulator)
        throw URLError(.unsupportedURL)
        #endif
        defer { controller.invalidateAndCancel() }
        guard fixture.accepts(env["MOLTIS_TEST_RELAY"]) else {
            return XCTFail("Unexpected relay fixture for this test")
        }
        let grant = try await confirm()
        let server = ServerConnection(name: "Paired relay", url: try loopback(grant.port))
        let key = grant.session
        let selection = SavedSessionSelection(serverID: server.id)
        selection.save(key)
        defer {
            selection.remove()
            server.deleteApiKey()
        }
        guard server.saveApiKey(grant.token) else {
            return XCTFail("Disposable simulator credential was not saved")
        }
        let connection = ConnectionStore()
        let events = RelayChatEvents()
        await connection.wsClient.onEvent { name, event in
            guard name == "chat", event.sessionKey == key else { return }
            Task { await events.record(event) }
        }
        await connection.connect(to: server, authManager: AuthManager(), relayAccess: .chatAndApprovals)
        let chat = connection.chatStore
        try await waitUntil("initial session") { chat.sessionReady && chat.currentSessionKey == key }
        let original = try await verifyOperator(connection, key: key)

        let center = UNUserNotificationCenter.current()
        let allowed = try await center.requestAuthorization(options: [.alert, .provisional])
        XCTAssertTrue(allowed)
        let defaults = UserDefaults.standard
        let previous = defaults.object(forKey: "sessionNotifications")
        defaults.set(true, forKey: "sessionNotifications")
        defer {
            defaults.set(previous, forKey: "sessionNotifications")
            SessionNotifications.clear(serverID: server.id)
        }
        let route = SessionRoute(serverID: server.id, key: key)
        switch fixture {
        case .restricted:
            try await verifyRestrictedSession(connection, route: route, selection: selection, original: original)
        case .packagedOperator:
            try await verifyPackagedOperator(
                connection, route: route, events: events, selection: selection, original: original
            )
        }
        try await revoke(connection, server: server, selection: selection, grant: grant, fixture: fixture)
    }

    private func verifyOperator(_ connection: ConnectionStore, key: String) async throws -> String {
        let hello = await connection.wsClient.connectedServer
        let original = try XCTUnwrap(hello?.server?.connId)
        XCTAssertEqual(hello?.auth?.role, "operator")
        let scopes = try XCTUnwrap(hello?.auth?.scopes)
        XCTAssertEqual(Set(scopes), ["operator.read", "operator.write", "operator.approvals"])
        let sessions = try await connection.graphqlClient.fetchSessions()
        XCTAssertTrue(sessions.contains { $0.key == key })
        XCTAssertFalse(connection.chatStore.messages.isEmpty)

        return original
    }
}

private extension PairedRelayTests {
    func verifyRestrictedSession(
        _ connection: ConnectionStore, route: SessionRoute, selection: SavedSessionSelection, original: String
    ) async throws {
        let chat = connection.chatStore
        let key = route.key
        let before = chat.messages
        XCTAssertEqual(before.map(\.role), [.user, .assistant])
        XCTAssertEqual(before.map(\.text), ["Review this file", "Ready for review"])
        XCTAssertEqual(before.map(\.runID), ["seed", "seed"])
        try await verifyRestrictedTurn(connection, route: route)
        await chat.switchSession(key: key)
        XCTAssertTrue(chat.sessionReady)
        assertTranscript(chat.messages, matches: before)
        let retained = try XCTUnwrap(chat.attachment)
        try await restart(connection, selection: selection, original: original, before: before)
        XCTAssertEqual(chat.attachment?.id, retained.id)
        XCTAssertEqual(chat.draftMessage, "Review this document")
        await chat.sendMessage()
        XCTAssertEqual(chat.messages.last?.role, .error)
        let declined = AuthError.serverError(0, "The gateway declined this message.")
        XCTAssertEqual(chat.messages.last?.text, declined.localizedDescription)
        XCTAssertEqual(chat.attachment?.id, retained.id)
        XCTAssertEqual(chat.draftMessage, "Review this document")
        await chat.switchSession(key: key)
        XCTAssertTrue(chat.sessionReady)
        assertTranscript(chat.messages, matches: before)
    }

    func restart(
        _ connection: ConnectionStore, selection: SavedSessionSelection, original: String, before: [ChatMessage]
    ) async throws {
        let chat = connection.chatStore
        let key = chat.currentSessionKey
        try await control("restart")
        try await waitUntil("new connected session", seconds: 25) {
            let current = await connection.wsClient.connectedServer?.server?.connId
            return current != nil && current != original && chat.sessionReady && connection.state.isConnected
        }
        XCTAssertEqual(chat.currentSessionKey, key)
        XCTAssertEqual(selection.key, key)
        assertTranscript(chat.messages, matches: before)
    }

    func assertTranscript(_ messages: [ChatMessage], matches before: [ChatMessage]) {
        XCTAssertEqual(messages.map(\.role), before.map(\.role))
        XCTAssertEqual(messages.map(\.text), before.map(\.text))
        XCTAssertEqual(messages.map(\.runID), before.map(\.runID))
        XCTAssertEqual(messages.map(\.attachments), before.map(\.attachments))
    }

    func revoke(
        _ connection: ConnectionStore, server: ServerConnection, selection: SavedSessionSelection,
        grant: Grant, fixture: RelayFixture
    ) async throws {
        let chat = connection.chatStore
        let key = chat.currentSessionKey
        _ = try await connection.wsClient.send(method: "chat.history", params: ["sessionKey": AnyCodable(key)])
        guard connection.state.isConnected, chat.sessionReady, await connection.wsClient.connectedServer != nil else {
            return XCTFail("Lost the operator socket before revocation")
        }
        try await control("revoke")
        try await waitUntil("active socket closure", seconds: 5) {
            !connection.state.isConnected && !chat.sessionReady
        }
        let helloAfterLoss = await connection.wsClient.connectedServer
        XCTAssertNil(helloAfterLoss)
        XCTAssertTrue(connection.approvals.requests.isEmpty)
        if fixture == .restricted {
            XCTAssertEqual(connection.state, .revoked)
            XCTAssertFalse(connection.state.canRetry)
            try await waitUntil("retired credential") { server.apiKey == nil }
            await connection.retry(authManager: AuthManager())
            XCTAssertEqual(connection.state, .revoked)
        }
        await connection.disconnect()
        // Retry with the actual revoked key. Local cleanup alone must not pass this check.
        let stale = ServerConnection(name: "Revoked", url: server.url)
        guard stale.saveApiKey(grant.token) else { return XCTFail("Could not prepare redial") }
        defer { stale.deleteApiKey() }
        let redial = MoltisWSClient()
        do {
            _ = try await redial.connect(to: stale, autoReconnect: false, relayAccess: .chatAndApprovals)
            XCTFail("Revoked device opened another authenticated socket")
        } catch AuthError.noApiKey {
            XCTFail("Redial failed before presenting the revoked key")
        } catch {
            let session = await redial.connectedServer
            XCTAssertNil(session)
        }
        await redial.disconnect()
        let graphql = MoltisGraphQLClient()
        let http = URLSession(configuration: .ephemeral)
        defer { http.invalidateAndCancel() }
        await graphql.configure(server: stale, httpClient: http)
        do {
            _ = try await graphql.fetchSessions()
            XCTFail("Revoked device could still read sessions")
        } catch {
            // A refused tunnel can surface as a transport failure before HTTP authentication.
            XCTAssertEqual(selection.key, key)
        }
    }

    struct Grant: Decodable {
        let port: UInt16
        let token: String
        let session: String
        let hostFingerprint: String
    }

    func confirm() async throws -> Grant {
        guard env["MOLTIS_TEST_TOKEN"] == nil, env["MOLTIS_TEST_PORT"] == nil else {
            throw URLError(.userAuthenticationRequired)
        }
        let code = try XCTUnwrap(env["MOLTIS_TEST_PAIRING_CODE"])
        guard code.utf8.count == 6, code.utf8.allSatisfy({ (48...57).contains($0) }) else {
            throw URLError(.cannotParseResponse)
        }
        var request = try controlRequest("confirm")
        request.httpBody = Data(code.utf8)
        let (body, response) = try await controller.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        let grant = try JSONDecoder().decode(Grant.self, from: body)
        guard grant.hostFingerprint == env["MOLTIS_TEST_HOST_FINGERPRINT"],
              grant.hostFingerprint.utf8.count == 43, !grant.session.isEmpty, !grant.token.isEmpty else {
            throw URLError(.cannotParseResponse)
        }
        let (_, replay) = try await controller.data(for: request)
        guard (replay as? HTTPURLResponse)?.statusCode == 409 else { throw URLError(.badServerResponse) }
        return grant
    }

    func verifyRestrictedTurn(_ connection: ConnectionStore, route: SessionRoute) async throws {
        let key = route.key
        do {
            _ = try await connection.wsClient.send(method: "chat.send", params: [
                "sessionKey": AnyCodable(key), "text": AnyCodable("/sh printf forbidden-ios-turn")
            ])
            XCTFail("Restricted operator could submit a shell command")
        } catch AuthError.serverError(0, let message) {
            XCTAssertEqual(message, "[FORBIDDEN] operation outside relay grant")
        }
        await connection.approvals.refresh()
        XCTAssertNil(connection.approvals.errorMessage)
        XCTAssertTrue(connection.approvals.requests.isEmpty)

        let (_, premature) = try await controller.data(for: controlRequest("approved"))
        XCTAssertEqual((premature as? HTTPURLResponse)?.statusCode, 409)
        try await control("approval")
        try await resolveApproval(connection, route: route, command: "Review test attachment")
        // The host responds only after the real pending request receives Approved.
        try await control("approved")

        let chat = connection.chatStore
        let text = "Review this document"
        let file = try ChatAttachment(name: "proof.txt", data: Data("Hello from iOS".utf8))
        chat.draftMessage = text
        chat.attachment = file
        let server = try XCTUnwrap(connection.server)
        let params = try await file.parameters(
            text: text, session: key, server: server, httpClient: connection.httpClient,
            relayAccess: connection.relayAccess
        )
        let response = try await connection.wsClient.send(method: "chat.send", params: params)
        XCTAssertEqual(response.ok, true)
        let receipt = try XCTUnwrap(response.payload?.value as? [String: Any])
        XCTAssertEqual(Set(receipt.keys), ["ok", "rejected", "reason"])
        XCTAssertEqual(receipt["ok"] as? Bool, false)
        XCTAssertEqual(receipt["rejected"] as? Bool, true)
        XCTAssertEqual(receipt["reason"] as? String, "Message rejected")
        chat.acknowledgeSend(response, submitted: text, file: file, revision: chat.selectionRevision)
        XCTAssertEqual(chat.draftMessage, text)
        XCTAssertEqual(chat.attachment?.id, file.id)
        XCTAssertEqual(chat.messages.last?.role, .error)
    }

    func resolveApproval(_ connection: ConnectionStore, route: SessionRoute, command: String) async throws {
        let key = route.key
        try await waitUntil("scoped command request") { !connection.approvals.requests.isEmpty }
        let approval = try XCTUnwrap(connection.approvals.requests.first)
        guard approval.command == command, approval.sessionKey == key else {
            return XCTFail("Refusing an unexpected command or session")
        }
        try await checkNotification(.approval, route: route, eventID: approval.id)
        await connection.approvals.resolve(approval, decision: .approved)
        try await checkNotification(.approval, route: route, eventID: approval.id, delivered: false)
        XCTAssertNil(connection.approvals.errorMessage)
        XCTAssertTrue(connection.approvals.requests.isEmpty)

        // Recreate a delivered alert left behind when resolution happened on another client.
        let server = try XCTUnwrap(connection.server)
        connection.approvals.select(nil)
        SessionNotifications.post(.approval, server: server, key: key, eventID: approval.id)
        try await checkNotification(.approval, route: route, eventID: approval.id)
        connection.approvals.select(key, serverID: server.id)
        await connection.approvals.refresh()
        XCTAssertNil(connection.approvals.errorMessage)
        try await checkNotification(.approval, route: route, eventID: approval.id, delivered: false)
    }

    func checkNotification(
        _ kind: SessionAlert, route: SessionRoute, eventID: String, delivered: Bool = true
    ) async throws {
        let identifier = SessionAlert.identifier(serverID: route.serverID, key: route.key, kind: kind, eventID: eventID)
        try await waitUntil("notification " + kind.rawValue, seconds: 6) {
            let entries = await UNUserNotificationCenter.current().deliveredNotifications()
            guard let alert = entries.first(where: { $0.request.identifier == identifier }) else { return !delivered }
            let content = alert.request.content
            return delivered && content.body == "Paired relay" && SessionRoute(userInfo: content.userInfo) == route
        }
    }

    func loopback(_ port: UInt16) throws -> URL {
        try XCTUnwrap(URL(string: "http://127.0.0.1:\(port)"))
    }

    func controlRequest(_ operation: String) throws -> URLRequest {
        let port = try XCTUnwrap(env["MOLTIS_TEST_CONTROL_PORT"].flatMap(UInt16.init))
        let token = try XCTUnwrap(env["MOLTIS_TEST_CONTROL_TOKEN"])
        var request = URLRequest(url: try loopback(port).appending(path: operation))
        request.httpMethod = "POST"
        request.timeoutInterval = 20
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        return request
    }

    func control(_ operation: String) async throws {
        let (_, response) = try await controller.data(for: controlRequest(operation))
        guard (response as? HTTPURLResponse)?.statusCode == 204 else { throw URLError(.badServerResponse) }
    }

    func waitUntil(
        _ description: String, seconds: Int = 12, condition: () async throws -> Bool
    ) async throws {
        let deadline = ContinuousClock.now + .seconds(seconds)
        while ContinuousClock.now < deadline {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTFail("Timed out waiting for " + description)
        throw URLError(.timedOut)
    }
}

private extension PairedRelayTests {
    // The legacy packaged daemon's fixture issues an ordinary operator key.
    func verifyPackagedOperator(
        _ connection: ConnectionStore, route: SessionRoute, events: RelayChatEvents,
        selection: SavedSessionSelection, original: String
    ) async throws {
        let chat = connection.chatStore
        let key = route.key
        let command = "printf ios-paired-approval"
        chat.draftMessage = "/sh " + command
        await chat.sendMessage()
        try await resolveApproval(connection, route: route, command: command)
        try await waitUntil("approved command result") {
            try await self.hasOutput(connection, key: key)
        }
        let runID = try await streamDocument(connection, events: events, route: route)
        let reply = try XCTUnwrap(chat.messages.last { $0.role == .assistant && $0.runID == runID })
        // Compare the canonical transcript on each side of the real gateway restart.
        await chat.switchSession(key: key)
        let before = chat.messages
        XCTAssertEqual(before.filter { $0.role == .user && $0.text == "/sh " + command }.count, 1)
        XCTAssertTrue(chat.sessionReady)
        XCTAssertEqual(before.filter { $0.role == .user && $0.runID == runID }.count, 1)
        let answers = before.filter { $0.role == .assistant && $0.runID == runID }
        XCTAssertEqual(answers.map(\.text), [reply.text])
        try await restart(connection, selection: selection, original: original, before: before)
        XCTAssertEqual(chat.messages.filter { $0.attachments == ["proof.txt"] }.count, 1)
        let outputSurvived = try await hasOutput(connection, key: key)
        XCTAssertTrue(outputSurvived)
    }

    func streamDocument(
        _ connection: ConnectionStore, events: RelayChatEvents, route: SessionRoute
    ) async throws -> String {
        let chat = connection.chatStore
        let text = "Reply with one short greeting. Use no tools."
        chat.draftMessage = text
        chat.attachment = try ChatAttachment(name: "proof.txt", data: Data("Hello from iOS".utf8))
        await chat.sendMessage()
        XCTAssertNil(chat.attachment)
        let sent = try XCTUnwrap(chat.messages.last { $0.role == .user && $0.text == text })
        let runID = try XCTUnwrap(sent.runID)
        try await waitUntil("nonempty acknowledged delta and final", seconds: 60) {
            await events.finished(runID) && chat.messages.contains {
                $0.role == .assistant && $0.runID == runID && !$0.text.isEmpty && !$0.isStreaming
            }
        }
        try await checkNotification(.reply, route: route, eventID: runID)
        return runID
    }

    func hasOutput(_ connection: ConnectionStore, key: String) async throws -> Bool {
        let response = try await connection.wsClient.send(
            method: "chat.history", params: ["sessionKey": AnyCodable(key)]
        )
        let rows = try XCTUnwrap(response.payload?.value as? [[String: Any]])
        return rows.contains { ($0["result"] as? [String: Any])?["stdout"] as? String == "ios-paired-approval" }
    }
}
