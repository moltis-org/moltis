@testable import Moltis
import XCTest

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

    func testDeltaCanStartStreamAndRepeatedFinalReusesRun() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        for json in [
            #"{"sessionKey":"main","state":"delta","runId":"r1","text":"hi"}"#,
            #"{"sessionKey":"main","state":"final","runId":"r1","text":"hi there"}"#,
            #"{"sessionKey":"main","state":"final","runId":"r1","text":"hi there"}"#
        ] {
            chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(json.utf8)))
        }
        XCTAssertEqual(chat.messages.map(\.text), ["hi there"])
        XCTAssertEqual(chat.messages.first?.runID, "r1")
        XCTAssertFalse(chat.isStreaming)
    }

    func testFinalDuringRestoreWinsOverStaleReplyingAndDeduplicatesHistory() throws {
        for persisted in [false, true] {
            let connection = ConnectionStore()
            let chat = connection.chatStore
            chat.beginSessionRestore(key: "main")
            for json in [
                #"{"sessionKey":"main","state":"user_message","runId":"r1","text":"hello"}"#,
                #"{"sessionKey":"main","state":"delta","runId":"r1","text":"hi"}"#,
                #"{"sessionKey":"main","state":"final","runId":"r1","text":"hi there"}"#
            ] {
                chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(json.utf8)))
            }
            var history = [["role": "user", "content": "hello", "run_id": "r1"]]
            if persisted { history.append(["role": "assistant", "content": "hi there", "run_id": "r1"]) }
            chat.installHistory(history, replying: true, thinkingText: "stale")
            XCTAssertEqual(chat.messages.map(\.text), ["hello", "hi there"])
            XCTAssertFalse(chat.isStreaming)
            XCTAssertNil(chat.currentThinkingText)
        }
    }

    func testRestoreKeepsNewStreamAndDropsEventsFromSupersededSession() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        for key in ["old", "new"] {
            chat.beginSessionRestore(key: key)
            let json = #"{"sessionKey":"\#(key)","state":"delta","runId":"r1","text":"\#(key)"}"#
            chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(json.utf8)))
        }
        chat.installHistory([], replying: true, thinkingText: nil)
        XCTAssertEqual(chat.messages.map(\.text), ["new"])
        XCTAssertTrue(chat.isStreaming)
    }

    func testFailedSendRestoresDraftOnlyInOriginalEmptyComposer() {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let revision = chat.selectionRevision
        let rejected = AuthError.serverError(0, "No model")
        chat.handleSendFailure(rejected, submitted: " exact draft ", revision: revision)
        XCTAssertEqual(chat.draftMessage, " exact draft ")
        chat.draftMessage = "newer edit"
        chat.handleSendFailure(rejected, submitted: "stale", revision: revision)
        XCTAssertEqual(chat.draftMessage, "newer edit")
        chat.beginSessionRestore(key: "other")
        chat.handleSendFailure(rejected, submitted: "private", revision: revision)
        XCTAssertTrue(chat.draftMessage.isEmpty)
        XCTAssertTrue(chat.messages.isEmpty)
    }

    func testLateAbortCannotStopNextReplyInSameSession() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let revision = chat.selectionRevision
        let first = #"{"sessionKey":"main","state":"thinking","runId":"a"}"#
        chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(first.utf8)))
        let oldReply = try XCTUnwrap(chat.streamingMessageId)
        for json in [
            #"{"sessionKey":"main","state":"aborted","runId":"a"}"#,
            #"{"sessionKey":"main","state":"delta","runId":"b","text":"new reply"}"#,
            #"{"sessionKey":"main","state":"aborted","runId":"a"}"#
        ] {
            chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(json.utf8)))
        }
        chat.acknowledgeAbort(for: revision, replyID: oldReply)
        XCTAssertEqual(chat.messages.map(\.text), ["new reply"])
        XCTAssertTrue(chat.isStreaming)
    }

    func testLateAbortResponseLeavesNewSessionStreaming() async throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let old = chat.selectionRevision
        await chat.switchSession(key: "session:other")
        let data = Data(#"{"sessionKey":"session:other","state":"thinking","runId":"next"}"#.utf8)
        chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: data))
        chat.acknowledgeAbort(for: old, replyID: nil)
        XCTAssertTrue(chat.isStreaming)
        chat.acknowledgeAbort(for: chat.selectionRevision, replyID: chat.streamingMessageId)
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
