@testable import Moltis
import XCTest

/// The simulator receives a disposable QR and compares codes over a test-only
/// channel. All enrollment and subsequent gateway traffic use the iOS app.
@MainActor
final class NativeEnrollmentTests: XCTestCase {
    private let controls = URLSession(configuration: .ephemeral, delegate: RejectRedirect(), delegateQueue: nil)

    private func control(_ action: String, code: String? = nil) async throws -> Data {
        let env = ProcessInfo.processInfo.environment
        let token = try XCTUnwrap(env["MOLTIS_TEST_CONTROL_TOKEN"])
        let port = try XCTUnwrap(env["MOLTIS_TEST_CONTROL_PORT"].flatMap(UInt16.init))
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:\(port)/\(action)"))
        var request = URLRequest(url: url, timeoutInterval: 25)
        request.httpMethod = "POST"
        request.httpBody = code.map { Data($0.utf8) }
        request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
        let (data, response) = try await controls.data(for: request)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            throw URLError(.badServerResponse)
        }
        return data
    }

    func testPairRestoreAndRevoke() async throws {
        #if !targetEnvironment(simulator)
        throw URLError(.unsupportedURL)
        #endif
        guard #available(iOS 26, *) else { throw RelayError.unsupported }
        defer { controls.invalidateAndCancel() }
        let raw = try JSONDecoder().decode(String.self, from: try await control("invitation"))
        let invitation = try PairingInvitation(raw)
        let server = try await RelayPair.enroll(invitation) { code in
            _ = try await self.control("confirm", code: code)
        }
        let manager = AuthManager()
        manager.activatePair(server)
        defer { if server.hasCredential { manager.removeServer(server) } }
        XCTAssertTrue(server.hasCredential)
        XCTAssertNil(server.apiKey)
        XCTAssertNil(server.url.port)
        let persisted = try JSONEncoder().encode(server)
        let pair = try XCTUnwrap(RelayPair.load(id: server.id))
        XCTAssertNil(persisted.range(of: Data(pair.bearer.utf8)))
        XCTAssertNil(persisted.range(of: Data(pair.dial.base64EncodedString().utf8)))
        let first = ConnectionStore()
        try await connect(first, server: server, manager: manager)
        await first.disconnect()
        let restored = AuthManager()
        restored.loadSavedServers()
        let saved = try XCTUnwrap(restored.activeServer)
        XCTAssertEqual(saved.id, server.id)
        let second = ConnectionStore()
        try await connect(second, server: saved, manager: restored)
        _ = try await control("revoke")
        let deadline = ContinuousClock.now + .seconds(8)
        while second.state.isConnected && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertFalse(second.state.isConnected)
        await second.disconnect()
        let rejected = ConnectionStore()
        await rejected.connect(to: saved, authManager: restored, autoReconnect: false)
        XCTAssertFalse(rejected.state.isConnected)
        await rejected.disconnect()
        manager.removeServer(server)
        XCTAssertFalse(server.hasCredential)
        _ = try await control("done")
    }

    private func connect(_ client: ConnectionStore, server: ServerConnection, manager: AuthManager) async throws {
        await client.connect(to: server, authManager: manager, autoReconnect: false)
        guard client.state.isConnected else { throw RelayError.offline }
        XCTAssertEqual(client.relayAccess, .chat)
        let hello = await client.wsClient.connectedServer
        XCTAssertTrue(RelayAccess.chat.matches(hello?.auth))
        let sessions = try await client.graphqlClient.fetchSessions()
        XCTAssertTrue(sessions.contains { $0.key == "main" })
        let deadline = ContinuousClock.now + .seconds(8)
        while !client.chatStore.sessionReady && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertTrue(client.chatStore.sessionReady)
        XCTAssertEqual(client.chatStore.currentSessionKey, "main")
        let file = try ChatAttachment(name: "test.txt", data: Data(repeating: 65, count: 40_000))
        let upload = try await file.parameters(
            text: "test", session: "main", server: XCTUnwrap(client.server),
            httpClient: client.httpClient, relayAccess: client.relayAccess
        )
        XCTAssertNotNil(upload["_document_files"])
        XCTAssertTrue(client.state.isConnected)
    }
}
