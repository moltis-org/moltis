import XCTest
@testable import Moltis

@MainActor
final class SessionTests: XCTestCase {
    func testSelectionSurvivesRelaunchAndIsScopedToHost() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let laptop = SavedSessionSelection(serverID: UUID(), defaults: defaults)
        let remote = SavedSessionSelection(serverID: UUID(), defaults: defaults)

        XCTAssertEqual(laptop.key, "main")
        laptop.save("session:phone")
        XCTAssertEqual(remote.key, "main")
        remote.save("session:remote")
        let restored = SavedSessionSelection(serverID: laptop.serverID, defaults: defaults)
        XCTAssertEqual(restored.key, "session:phone")
        restored.remove()
        XCTAssertEqual(laptop.key, "main")
        XCTAssertEqual(remote.key, "session:remote")
    }

    func testNotificationRoutesDistinguishHostsWithTheSameSessionKey() {
        let first = SessionRoute(serverID: UUID(), key: "session:one/two")
        let second = SessionRoute(serverID: UUID(), key: first.key)
        XCTAssertEqual(SessionRoute(userInfo: first.userInfo), first)
        XCTAssertNotEqual(SessionRoute(userInfo: second.userInfo), first)
        XCTAssertNil(SessionRoute(userInfo: ["sessionKey": first.key]))
        XCTAssertNil(SessionRoute(userInfo: ["serverID": first.serverID.uuidString, "sessionKey": ""]))
    }

    func testDuplicateRunEchoIsSuppressedButIdenticalTurnsSurvive() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        for id in ["one", "one", "two"] {
            let data = Data(#"{"sessionKey":"main","state":"user_message","text":"same","runId":"\#(id)"}"#.utf8)
            chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: data))
        }
        XCTAssertEqual(chat.messages.map(\.text), ["same", "same"])
    }

    func testLateAbortResponseLeavesNewSessionStreaming() async throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let old = chat.selectionRevision
        await chat.switchSession(key: "session:other")
        let data = Data(#"{"sessionKey":"session:other","state":"thinking","runId":"next"}"#.utf8)
        chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: data))
        chat.acknowledgeAbort(for: old)
        XCTAssertTrue(chat.isStreaming)
        chat.acknowledgeAbort(for: chat.selectionRevision)
        XCTAssertFalse(chat.isStreaming)
    }

    func testForeignStreamCannotMutateSelectedTranscript() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        func deliver(_ json: String) throws {
            chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(json.utf8)))
        }
        try deliver(#"{"sessionKey":"main","state":"thinking","runId":"a"}"#)
        try deliver(#"{"sessionKey":"main","state":"delta","text":"hello"}"#)
        try deliver(#"{"sessionKey":"other","state":"delta","text":"private"}"#)
        try deliver(#"{"sessionKey":"other","state":"final","text":"other reply"}"#)
        try deliver(#"{"sessionKey":"other","state":"session_cleared"}"#)
        XCTAssertEqual(chat.messages.map(\.text), ["hello"])
        XCTAssertTrue(chat.isStreaming)
        try deliver(#"{"sessionKey":"main","state":"final","text":"hello again"}"#)
        XCTAssertEqual(chat.messages.map(\.text), ["hello again"])
        XCTAssertFalse(chat.isStreaming)
    }
}
