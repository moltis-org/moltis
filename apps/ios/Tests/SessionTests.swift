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
