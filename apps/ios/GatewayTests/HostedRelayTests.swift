@testable import Moltis
import XCTest

actor RelayChatEvents {
    private var deltas: Set<String> = []
    private var finals: Set<String> = []

    func record(_ event: ChatEventPayload) {
        guard let id = event.runId, let text = event.text, !text.isEmpty else { return }
        if event.state == .delta { deltas.insert(id) }
        if event.state == .final_ { finals.insert(id) }
    }

    func finished(_ id: String) -> Bool {
        deltas.contains(id) && finals.contains(id)
    }
}

@MainActor
final class HostedRelayTests: XCTestCase {
    func testSeededSessionStreamsOverRelay() async throws {
        #if !targetEnvironment(simulator)
        throw URLError(.unsupportedURL)
        #endif
        let env = ProcessInfo.processInfo.environment
        let port = try XCTUnwrap(env["MOLTIS_TEST_PORT"].flatMap(UInt16.init))
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:\(port)"))
        let key = try XCTUnwrap(env["MOLTIS_TEST_SESSION"])
        let server = ServerConnection(name: "Hosted test relay", url: url)
        let selection = SavedSessionSelection(serverID: server.id)
        let token = try XCTUnwrap(env["MOLTIS_TEST_TOKEN"])
        guard server.saveApiKey(token) else { return XCTFail("Disposable simulator credential was not saved") }
        selection.save(key)
        defer {
            selection.remove()
            server.deleteApiKey()
        }

        let connection = ConnectionStore()
        let events = RelayChatEvents()
        await connection.wsClient.onEvent { name, event in
            guard name == "chat", event.sessionKey == key else { return }
            Task { await events.record(event) }
        }
        await connection.connect(to: server, authManager: AuthManager(), relayAccess: .chat)
        let sessions = try await connection.graphqlClient.fetchSessions()
        XCTAssertTrue(sessions.contains { $0.key == key })
        let selectionDeadline = ContinuousClock.now + .seconds(15)
        while !connection.chatStore.sessionReady && ContinuousClock.now < selectionDeadline {
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTAssertTrue(connection.chatStore.sessionReady)
        XCTAssertEqual(connection.chatStore.currentSessionKey, key)
        XCTAssertFalse(connection.chatStore.messages.isEmpty)

        let response = try await connection.wsClient.send(method: "chat.send", params: [
            "sessionKey": AnyCodable(key),
            "text": AnyCodable("Reply with one short greeting. Use no tools.")
        ])
        let result = try XCTUnwrap(response.payload?.value as? [String: Any])
        let runID = try XCTUnwrap(result["runId"] as? String)
        let deadline = ContinuousClock.now + .seconds(85)
        while !(await events.finished(runID)) && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(100))
        }
        let finished = await events.finished(runID)
        XCTAssertTrue(finished, "Expected a nonempty delta and final event for the acknowledged run")
        XCTAssertTrue(connection.chatStore.messages.contains {
            $0.role == .assistant && $0.runID == runID && !$0.text.isEmpty && !$0.isStreaming
        })
        await connection.disconnect()
    }
}
