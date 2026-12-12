import Foundation
import UniformTypeIdentifiers

/// A user-picked file stays local until Send. The pick ID is stable across retries.
struct ChatAttachment: Identifiable, Sendable {
    static let limit = 20 * 1024 * 1024
    let id = UUID()
    let name: String
    let mimeType: String
    let data: Data

    enum Failure: LocalizedError {
        case invalid, tooLarge, upload

        var errorDescription: String? {
            switch self {
            case .invalid: return "Choose a nonempty file with a valid name."
            case .tooLarge: return "Choose a file of 20 MB or less."
            case .upload: return "The gateway could not save this attachment."
            }
        }
    }

    init(name: String, data: Data) throws {
        guard !name.isEmpty, !name.contains("/"), !name.contains("\\"),
              name.utf8.count <= 255, name.rangeOfCharacter(from: .controlCharacters) == nil,
              !data.isEmpty else { throw Failure.invalid }
        guard data.count <= Self.limit else { throw Failure.tooLarge }
        self.name = name
        self.data = data
        let ext = (name as NSString).pathExtension
        mimeType = UTType(filenameExtension: ext)?.preferredMIMEType ?? "application/octet-stream"
    }

    static func read(_ url: URL) async throws -> Self {
        guard url.isFileURL else { throw Failure.invalid }
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        let values = try url.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
        guard values.isRegularFile == true, let size = values.fileSize else { throw Failure.invalid }
        guard size <= limit else { throw Failure.tooLarge }
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        guard let data = try file.read(upToCount: limit + 1), data.count == size else { throw Failure.invalid }
        return try Self(name: url.lastPathComponent, data: data)
    }

    func canInlineImage(relayAccess: RelayAccess?) -> Bool {
        guard mimeType.hasPrefix("image/"), data.count <= MoltisProtocol.maxPayloadBytes / 3 else { return false }
        guard relayAccess != nil else { return true }
        return ["image/png", "image/jpeg", "image/gif", "image/webp", "image/heic", "image/heif"].contains(mimeType)
    }

    func parameters(
        text: String, session: String, server: ServerConnection, httpClient: URLSession,
        relayAccess: RelayAccess? = nil
    ) async throws -> [String: AnyCodable] {
        var blocks: [[String: Any]] = [["type": "text", "text": text]]
        var params = ["sessionKey": AnyCodable(session)]
        // Leave room for JSON escaping and the prompt inside the WebSocket frame.
        if canInlineImage(relayAccess: relayAccess) {
            let url = "data:\(mimeType);base64," + data.base64EncodedString()
            blocks.append(["type": "image_url", "image_url": ["url": url]])
        } else {
            let document = try await upload(session: session, server: server, client: httpClient)
            params["_document_files"] = AnyCodable([document])
        }
        params["content"] = AnyCodable(blocks)
        return params
    }

    // The relay creates files exclusively and forgets upload authorizations on
    // reconnect. Retrying the same pick must use a fresh name for each POST.
    func uploadRequest(baseURL: URL, session: String) throws -> URLRequest {
        guard !session.isEmpty, session != ".", session != ".." else { throw Failure.invalid }
        let url = baseURL.appending(path: "api/sessions").appending(component: session).appending(path: "upload")
        let suffix = (name as NSString).pathExtension.filter { $0.isASCII && ($0.isLetter || $0.isNumber) }.prefix(16)
        let storageName = UUID().uuidString + (suffix.isEmpty ? "" : "." + suffix)
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue(mimeType, forHTTPHeaderField: "Content-Type")
        request.setValue(storageName, forHTTPHeaderField: "X-Filename")
        return request
    }

    private func upload(session: String, server: ServerConnection, client: URLSession) async throws -> [String: Any] {
        var request = try uploadRequest(baseURL: server.baseURL, session: session)
        guard let key = server.apiKey else { throw AuthError.noApiKey }
        request.setValue("Bearer " + key, forHTTPHeaderField: "Authorization")
        let (body, response) = try await client.upload(for: request, from: data, delegate: RejectRedirect())
        struct Receipt: Decodable {
            let ok: Bool
            let filename: String
            let size: Int
            let contentType: String
        }
        guard (response as? HTTPURLResponse)?.statusCode == 200,
              let receipt = try? JSONDecoder().decode(Receipt.self, from: body), receipt.ok,
              receipt.size == data.count, receipt.filename == request.value(forHTTPHeaderField: "X-Filename"),
              receipt.contentType == mimeType else { throw Failure.upload }
        return [
            "display_name": name, "stored_filename": receipt.filename,
            "size_bytes": data.count, "mime_type": mimeType
        ]
    }
}

private final class RejectRedirect: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest
    ) async -> URLRequest? {
        nil
    }
}
