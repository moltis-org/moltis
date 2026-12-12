@testable import Moltis
import XCTest

final class RelayContractTests: XCTestCase {
    func testOneByteDocumentSizeRemainsAnIntegerInTheRequest() throws {
        let document: [String: Any] = [
            "size_bytes": 1, "mime_type": "text/plain", "display_name": "é.txt", "stored_filename": "a.txt"
        ]
        let request = RPCRequest(method: "chat.send", params: [
            "sessionKey": AnyCodable("session:a"),
            "_document_files": AnyCodable([document]),
            "content": AnyCodable([["type": "text", "text": "caption"]])
        ])
        let data = Data(try request.encoded(maxPayload: nil).utf8)
        let frame = try JSONDecoder().decode([String: AnyCodable].self, from: data)
        let params = try XCTUnwrap(frame["params"]?.value as? [String: Any])
        let files = try XCTUnwrap(params["_document_files"] as? [[String: Any]])
        XCTAssertEqual(files.first?["size_bytes"] as? Int, 1)
        XCTAssertEqual(params["sessionKey"] as? String, "session:a")
    }

    func testLimitChecksFinalEncodedFrameIncludingMultibyteText() throws {
        let request = RPCRequest(method: "chat.send", params: ["sessionKey": "main", "text": "é\n\""])
        let length = try request.encoded(maxPayload: nil).utf8.count
        XCTAssertNoThrow(try request.encoded(maxPayload: length))
        XCTAssertThrowsError(try request.encoded(maxPayload: length - 1))
        let large = RPCRequest(method: "chat.send", params: ["text": String(repeating: "é", count: 262_144)])
        XCTAssertThrowsError(try large.encoded(maxPayload: nil))
    }

    func testOnlyRelaySupportedImagesAreInlined() throws {
        let image = try ChatAttachment(name: "image.png", data: Data([1]))
        let other = try ChatAttachment(name: "image.tiff", data: Data([1]))
        XCTAssertTrue(other.canInlineImage(relayAccess: nil))
        for access in [RelayAccess.chat, .chatAndApprovals] {
            XCTAssertTrue(image.canInlineImage(relayAccess: access))
            XCTAssertFalse(other.canInlineImage(relayAccess: access))
        }
    }

    func testRPCSuccessIsSeparateFromChatAcceptance() throws {
        func receipt(_ payload: String) throws -> ChatSendReceipt {
            let wire = #"{"type":"res","ok":true,"payload":\#(payload)}"#
            return ChatSendReceipt(try JSONDecoder().decode(RPCResponse.self, from: Data(wire.utf8)))
        }
        XCTAssertEqual(try receipt(#"{"ok":true,"runId":"one"}"#), .started("one"))
        XCTAssertEqual(try receipt(#"{"ok":true,"queued":true,"mode":"collect"}"#), .queued)
        XCTAssertEqual(try receipt(#"{"ok":false,"rejected":true,"reason":"Message rejected"}"#), .rejected)
        XCTAssertEqual(try receipt(#"{"ok":false,"runId":"one"}"#), .rejected)
        XCTAssertEqual(try receipt(#"{"rejected":true,"queued":true}"#), .rejected)
        XCTAssertEqual(try receipt("{}"), .rejected)
    }

    func testSessionMutationRequiresAdvertisedMethod() {
        let relay = HelloOkPayload.Features(methods: ["sessions.switch", "chat.send"], events: ["chat"])
        XCTAssertFalse(relay.canChangeModel)
        XCTAssertFalse(relay.canDeleteSession)
        let direct = HelloOkPayload.Features(methods: ["sessions.patch", "sessions.delete"], events: nil)
        XCTAssertTrue(direct.canChangeModel)
        XCTAssertTrue(direct.canDeleteSession)
    }

    func testApprovalSignalsAndSanitizedChatErrorDecodeWithoutPrivateFields() throws {
        for name in ["exec.approval.requested", "exec.approval.resolved"] {
            let wire = #"{"type":"event","event":"\#(name)","payload":{"sessionKey":"main","requestId":"req"}}"#
            let frame = try JSONDecoder().decode(RPCResponse.self, from: Data(wire.utf8))
            let data = try JSONEncoder().encode(frame.payload)
            let signal = try JSONDecoder().decode(ChatEventPayload.self, from: data)
            XCTAssertEqual(signal.sessionKey, "main")
            XCTAssertEqual(signal.requestId, "req")
            XCTAssertNil(signal.state)
        }
        let error = #"{"state":"error","message":"chat failed","sessionKey":"main","runId":"one"}"#
        let event = try JSONDecoder().decode(ChatEventPayload.self, from: Data(error.utf8))
        XCTAssertEqual(event.state, .error)
        XCTAssertEqual(event.message, "chat failed")
        XCTAssertNil(event.error)
    }
}
