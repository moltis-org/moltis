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

    func testNotificationWaitsForMatchingReadyServerAndOpensOnce() {
        let notifications = SessionNotifications()
        let route = SessionRoute(serverID: UUID(), key: "session:secondary")
        notifications.opened = route
        XCTAssertNil(notifications.takeRoute(for: UUID(), ready: true))
        XCTAssertNil(notifications.takeRoute(for: route.serverID, ready: false))
        XCTAssertEqual(notifications.takeRoute(for: route.serverID, ready: true), route)
        XCTAssertNil(notifications.takeRoute(for: route.serverID, ready: true))
    }

    func testNotificationKindsDoNotReplaceOneAnotherOrExposeContent() throws {
        let server = ServerConnection(name: "Work", url: try XCTUnwrap(URL(string: "https://example.invalid")))
        let approval = SessionAlert.approval.request(server: server, key: "a/b", eventID: "id")
        let reply = SessionAlert.reply.request(server: server, key: "a/b", eventID: "id")
        XCTAssertNotEqual(approval.identifier, reply.identifier)
        XCTAssertEqual(approval.content.threadIdentifier, reply.content.threadIdentifier)
        XCTAssertEqual(approval.content.body, "Work")
        XCTAssertEqual(approval.content.title, "Command approval requested")
        let route = SessionRoute(serverID: server.id, key: "a/b")
        XCTAssertEqual(approval.content.userInfo as? [String: String], route.userInfo)
        let other = SessionAlert.approval.request(server: server, key: "a", eventID: "b/id")
        XCTAssertNotEqual(approval.identifier, other.identifier)
    }

    func testApprovalCleanupAfterReconnectNeedsNoPriorRequestsAndStaysInSession() {
        let host = UUID()
        let key = "session:one/two"
        let resolved = SessionAlert.identifier(serverID: host, key: key, kind: .approval, eventID: "done:1")
        let pending = SessionAlert.identifier(serverID: host, key: key, kind: .approval, eventID: "open")
        let alerts: Set<String> = [
            resolved, pending,
            SessionAlert.identifier(serverID: host, key: key, kind: .reply, eventID: "done:1"),
            SessionAlert.identifier(serverID: UUID(), key: key, kind: .approval, eventID: "done:1"),
            SessionAlert.identifier(serverID: host, key: "session:one", kind: .approval, eventID: "done:1")
        ]
        XCTAssertEqual(SessionAlert.resolvedApprovals(
            in: alerts, serverID: host, key: key, pendingIDs: ["open"]
        ), [resolved])
        XCTAssertEqual(SessionAlert.resolvedApprovals(
            in: alerts, serverID: host, key: key, pendingIDs: []
        ), [resolved, pending])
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

    func testScopedRelaySnapshotWithoutTruncationMetadataRequiresFullHistory() {
        let snapshot: [String: Any] = [
            "entry": ["key": "session:a"],
            "history": [["role": "user", "content": "recent"]],
            "replying": false
        ]
        XCTAssertTrue(ChatStore.needsFullHistory(snapshot))
    }

    func testExplicitHistoryMetadataControlsSecondRead() {
        XCTAssertFalse(ChatStore.needsFullHistory(["historyTruncated": false]))
        XCTAssertFalse(ChatStore.needsFullHistory(["historyDroppedCount": 0]))
        XCTAssertTrue(ChatStore.needsFullHistory(["historyTruncated": false, "historyDroppedCount": 1]))
        XCTAssertFalse(ChatStore.needsFullHistory(["historyTruncated": false, "historyDroppedCount": 0]))
        XCTAssertTrue(ChatStore.needsFullHistory(["historyTruncated": true]))
        XCTAssertTrue(ChatStore.needsFullHistory(["historyDroppedCount": 10]))
    }

    func testFullHistoryReplacesSnapshotAndReplaysInFlightEventsOnce() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        chat.beginSessionRestore(key: "main")
        chat.messages = [ChatMessage(role: .user, text: "recent")]
        let event = #"{"sessionKey":"main","state":"final","runId":"r1","text":"reply"}"#
        let payload = try JSONDecoder().decode(ChatEventPayload.self, from: Data(event.utf8))
        XCTAssertEqual(payload.state, .final)
        chat.handleChatEvent(payload)
        chat.installHistory([
            ["role": "user", "content": "older"],
            ["role": "user", "content": "recent"],
            ["role": "assistant", "content": "reply", "run_id": "r1"]
        ], replying: true, thinkingText: nil)
        XCTAssertEqual(chat.messages.map(\.text), ["older", "recent", "reply"])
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

    func testFailedSendPreservesDraftAndEditsInOriginalComposer() {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let revision = chat.selectionRevision
        let rejected = AuthError.serverError(0, "No model")
        chat.draftMessage = " exact draft "
        chat.handleSendFailure(rejected, revision: revision)
        XCTAssertEqual(chat.draftMessage, " exact draft ")
        XCTAssertEqual(chat.messages.last?.role, .error)
        chat.draftMessage = "newer edit"
        chat.handleSendFailure(rejected, revision: revision)
        XCTAssertEqual(chat.draftMessage, "newer edit")
        chat.beginSessionRestore(key: "other")
        chat.handleSendFailure(rejected, revision: revision)
        XCTAssertTrue(chat.draftMessage.isEmpty)
        XCTAssertTrue(chat.messages.isEmpty)
    }

    func testOnlyMatchingAcknowledgmentCanClearDraftAndPick() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let file = try ChatAttachment(name: "note.txt", data: Data("note".utf8))
        let response = Data(#"{"type":"res","ok":true,"payload":{"runId":"r1"}}"#.utf8)
        let ack = try JSONDecoder().decode(RPCResponse.self, from: response)
        let old = chat.selectionRevision
        chat.draftMessage = " first "
        chat.attachment = file
        chat.connectionLost()
        chat.acknowledgeSend(ack, submitted: " first ", file: file, revision: old)
        XCTAssertTrue(chat.messages.isEmpty)
        XCTAssertEqual(chat.draftMessage, " first ")
        XCTAssertEqual(chat.attachment?.id, file.id)
        chat.draftMessage = "newer edit"
        chat.acknowledgeSend(ack, submitted: " first ", file: file, revision: chat.selectionRevision)
        XCTAssertEqual(chat.draftMessage, "newer edit")
        XCTAssertNil(chat.attachment)
        XCTAssertEqual(chat.messages.map(\.text), ["first"])
        XCTAssertEqual(chat.messages.first?.attachments, ["note.txt"])
    }

    func testBlockedTurnKeepsDraftAndFileWhileQueuedTurnConsumesThem() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let file = try ChatAttachment(name: "note.txt", data: Data([1]))
        chat.draftMessage = "caption"
        chat.attachment = file
        func receive(_ payload: String) throws {
            let wire = #"{"type":"res","ok":true,"payload":\#(payload)}"#
            let ack = try JSONDecoder().decode(RPCResponse.self, from: Data(wire.utf8))
            chat.acknowledgeSend(ack, submitted: "caption", file: file, revision: chat.selectionRevision)
        }
        try receive(#"{"ok":false,"rejected":true,"reason":"private hook detail"}"#)
        XCTAssertEqual(chat.draftMessage, "caption")
        XCTAssertEqual(chat.attachment?.id, file.id)
        XCTAssertEqual(chat.messages.map(\.role), [.error])
        XCTAssertFalse(try XCTUnwrap(chat.messages.first).text.contains("private hook detail"))
        try receive(#"{"ok":true,"queued":true,"mode":"collect"}"#)
        XCTAssertTrue(chat.draftMessage.isEmpty)
        XCTAssertNil(chat.attachment)
        XCTAssertEqual(chat.messages.map(\.role), [.error])
    }

    func testLossDuringReplyStopsLiveStateAndPreservesUnacknowledgedDraft() throws {
        let connection = ConnectionStore()
        let chat = connection.chatStore
        let revision = chat.selectionRevision
        chat.draftMessage = " keep this "
        chat.attachment = try ChatAttachment(name: "note.txt", data: Data("note".utf8))
        let pick = try XCTUnwrap(chat.attachment?.id)
        let delta = #"{"sessionKey":"main","state":"delta","runId":"r1","text":"partial"}"#
        chat.handleChatEvent(try JSONDecoder().decode(ChatEventPayload.self, from: Data(delta.utf8)))
        XCTAssertTrue(chat.isStreaming)
        chat.connectionLost()
        chat.handleSendFailure(CancellationError(), revision: revision)
        XCTAssertFalse(chat.isStreaming)
        XCTAssertNil(chat.streamingMessageId)
        XCTAssertEqual(chat.messages.map(\.text), ["partial"])
        XCTAssertFalse(try XCTUnwrap(chat.messages.first).isStreaming)
        chat.beginSessionRestore(key: "main")
        chat.installHistory([["role": "assistant", "run_id": "r1", "content": "complete"]],
                            replying: false, thinkingText: nil)
        XCTAssertEqual(chat.messages.map(\.text), ["complete"])
        XCTAssertEqual(chat.draftMessage, " keep this ")
        XCTAssertEqual(chat.attachment?.id, pick)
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
