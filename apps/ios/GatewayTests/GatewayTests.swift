import XCTest
@testable import Moltis

@MainActor
final class GatewayTests: XCTestCase {
    func testSavedHostRestoresSessionOverNewSocket() async throws {
        let environment = ProcessInfo.processInfo.environment
        let port = try XCTUnwrap(environment["MOLTIS_TEST_PORT"].flatMap(UInt16.init))
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:\(port)"))
        let server = ServerConnection(name: "Integration", url: url)
        let selection = SavedSessionSelection(serverID: server.id)
        let key = "session:" + UUID().uuidString.lowercased()
        let token = try XCTUnwrap(environment["MOLTIS_TEST_TOKEN"])
        XCTAssertTrue(server.saveApiKey(token))
        defer {
            server.deleteApiKey()
            selection.remove()
        }

        let first = ConnectionStore()
        await first.connect(to: server, authManager: AuthManager())
        try await waitForSession("main", in: first)
        await first.chatStore.switchSession(key: key)
        XCTAssertTrue(first.chatStore.sessionReady)
        let sessions = try await first.graphqlClient.fetchSessions()
        XCTAssertTrue(sessions.contains { $0.key == key })
        await first.disconnect()

        let second = ConnectionStore()
        await second.connect(to: server, authManager: AuthManager())
        try await waitForSession(key, in: second)
        let other = SavedSessionSelection(serverID: UUID())
        XCTAssertEqual(other.key, "main")
        await second.disconnect()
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
