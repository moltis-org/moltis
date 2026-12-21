import Foundation

extension RPCResponse {
    /// Decode the response payload into a concrete Codable shape.
    func decodePayload<Payload: Decodable>(_ type: Payload.Type = Payload.self) throws -> Payload {
        guard let payload else { throw AuthError.serverError(0, "Missing response payload") }
        return try JSONDecoder().decode(Payload.self, from: JSONEncoder().encode(payload))
    }
}

extension MoltisWSClient {
    /// Send an RPC and decode its payload into `Payload`.
    func request<Payload: Decodable>(
        _ method: String,
        params: [String: AnyCodable]? = nil,
        as type: Payload.Type = Payload.self
    ) async throws -> Payload {
        try await send(method: method, params: params).decodePayload(Payload.self)
    }
}

extension Error {
    /// The gateway does not know this RPC (older gateway build).
    var isUnknownRPCMethod: Bool {
        let text = localizedDescription
        return text.contains("UNKNOWN_METHOD") || text.localizedCaseInsensitiveContains("unknown method")
    }

    /// Gateway error text without the transport prefix and `[CODE]` tag.
    var rpcMessage: String {
        guard case .serverError(_, let message)? = self as? AuthError else { return localizedDescription }
        guard message.hasPrefix("["), let close = message.firstIndex(of: "]") else { return message }
        let rest = message[message.index(after: close)...].trimmingCharacters(in: .whitespaces)
        return rest.isEmpty ? message : rest
    }
}
