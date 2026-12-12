@testable import Moltis
import XCTest

@MainActor
final class AttachmentTests: XCTestCase {
    func testInlineImageUsesMultimodalBlocksAndSurvivesHistory() async throws {
        let server = ServerConnection(name: "Images", url: try XCTUnwrap(URL(string: "https://example.invalid")))
        let image = try ChatAttachment(name: "diagram.png", data: Data([137, 80, 78, 71]))
        let params = try await image.parameters(
            text: "Describe", session: "chat:1", server: server, httpClient: .shared
        )
        let blocks = try XCTUnwrap(params["content"]?.value as? [[String: Any]])
        XCTAssertEqual(blocks.count, 2)
        let url = try XCTUnwrap(blocks.last?["image_url"] as? [String: String])
        XCTAssertEqual(url["url"], "data:image/png;base64,iVBORw==")
        XCTAssertNil(params["_document_files"])
        XCTAssertEqual(params["sessionKey"]?.value as? String, "chat:1")
        let row = try XCTUnwrap(ChatMessage(history: ["role": "user", "content": blocks]))
        XCTAssertEqual(row.text, "Describe")
        XCTAssertEqual(row.attachments, ["Image"])
    }

    func testHTTPPoolIsBoundedAndIsolatedByHost() {
        let first = ConnectionStore()
        let second = ConnectionStore()
        XCTAssertFalse(first.httpClient === second.httpClient)
        XCTAssertEqual(first.httpClient.configuration.httpMaximumConnectionsPerHost, 1)
    }

    func testDocumentReadAndSelectionIsolation() async throws {
        let file = FileManager.default.temporaryDirectory.appending(component: UUID().uuidString + ".txt")
        let bytes = Data("Scoped document".utf8)
        try bytes.write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        let attachment = try await ChatAttachment.read(file)
        XCTAssertEqual(attachment.data, bytes)
        XCTAssertEqual(attachment.mimeType, "text/plain")
        let connection = ConnectionStore()
        let chat = connection.chatStore
        chat.attachment = attachment
        chat.beginSessionRestore(key: "main")
        XCTAssertEqual(chat.attachment?.id, attachment.id)
        chat.beginSessionRestore(key: "other")
        XCTAssertNil(chat.attachment)
    }

    func testRejectsEmptyOversizedAndUnsafeFiles() {
        XCTAssertThrowsError(try ChatAttachment(name: "empty", data: Data()))
        XCTAssertThrowsError(try ChatAttachment(name: "large", data: Data(count: ChatAttachment.limit + 1)))
        for name in ["", "../other", "dir\\file", "a\r\nb"] {
            XCTAssertThrowsError(try ChatAttachment(name: name, data: Data([1])))
        }
    }

    func testRetryOfSamePickUsesFreshRelayUploadName() throws {
        let file = try ChatAttachment(name: "private note.txt", data: Data("note".utf8))
        let base = try XCTUnwrap(URL(string: "https://example.invalid"))
        let names = try (0..<2).map { _ in
            let request = try file.uploadRequest(baseURL: base, session: "session:a")
            XCTAssertEqual(request.httpMethod, "POST")
            XCTAssertEqual(request.url?.path, "/api/sessions/session:a/upload")
            XCTAssertEqual(request.value(forHTTPHeaderField: "Content-Type"), file.mimeType)
            let name = try XCTUnwrap(request.value(forHTTPHeaderField: "X-Filename"))
            XCTAssertTrue(name.hasSuffix(".txt"))
            XCTAssertNotNil(UUID(uuidString: String(name.dropLast(4))))
            return name
        }
        XCTAssertNotEqual(names[0], names[1])
    }
}
