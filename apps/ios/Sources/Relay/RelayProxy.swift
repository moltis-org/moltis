import CryptoKit
import Foundation
import Network

/// Adapt URLSession's HTTP and WebSocket connections to one encrypted stream
/// each. Only an ephemeral loopback port exists, and only while this host is active.
@MainActor
final class RelayProxy {
    private let listener: NWListener
    private var connections: [UUID: Task<Void, Never>] = [:]

    init() throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        parameters.requiredInterfaceType = .loopback
        listener = try NWListener(using: parameters)
    }

    func stop() {
        listener.cancel()
        for task in connections.values { task.cancel() }
        connections.removeAll()
    }

    deinit {
        if listener.state != .cancelled { listener.cancel() }
        for task in connections.values { task.cancel() }
    }

    @available(iOS 26, *)
    func start(pair: RelayPair) async throws -> URL {
        let (states, updates) = AsyncStream<NWListener.State>.makeStream()
        listener.stateUpdateHandler = { updates.yield($0) }
        listener.newConnectionHandler = { [weak self] connection in
            Task { @MainActor in
                guard let self, self.connections.count < 4, self.listener.state == .ready else {
                    connection.cancel()
                    return
                }
                let id = UUID()
                self.connections[id] = Task { [weak self] in
                    await Self.bridge(connection, pair: pair)
                    self?.connections[id] = nil
                }
            }
        }
        listener.start(queue: .global(qos: .userInitiated))
        defer { updates.finish() }
        for await state in states {
            switch state {
            case .ready:
                guard let port = listener.port,
                      let url = URL(string: "http://127.0.0.1:\(port.rawValue)") else { throw RelayError.invalid }
                return url
            case .failed, .cancelled, .waiting: throw RelayError.offline
            default: continue
            }
        }
        throw CancellationError()
    }

    @available(iOS 26, *)
    nonisolated private static func bridge(_ connection: NWConnection, pair: RelayPair) async {
        connection.start(queue: .global(qos: .userInitiated))
        defer { connection.cancel() }
        do {
            let stream = try RelayStream(route: pair.route)
            defer { stream.close() }
            try await withTaskCancellationHandler {
                try await withThrowingTaskGroup(of: Void.self) { group in
                    defer { group.cancelAll() }
                    group.addTask {
                        try await Task.sleep(for: .seconds(25))
                        connection.cancel()
                        stream.close()
                        throw RelayError.offline
                    }
                    group.addTask {
                        let header = try await connection.authenticatedRequest(bearer: pair.bearer)
                        _ = try await stream.open(
                            key: P256.Signing.PrivateKey(rawRepresentation: pair.dial),
                            handshake: RelayHandshake(pair: pair)
                        )
                        try await stream.write(header)
                    }
                    try await group.next()
                }
                try await withThrowingTaskGroup(of: Void.self) { group in
                    defer {
                        group.cancelAll()
                        connection.cancel()
                        stream.close()
                    }
                    group.addTask { try await stream.keepAlive() }
                    group.addTask {
                        while !Task.isCancelled { try await stream.write(try await connection.bytes()) }
                    }
                    group.addTask {
                        while !Task.isCancelled { try await connection.write(try await stream.read()) }
                    }
                    try await group.next()
                }
            } onCancel: {
                connection.cancel()
                stream.close()
            }
        } catch {
            // A failed dial is a dropped connection. The normal client owns retry policy.
        }
    }
}

private extension NWConnection {
    func bytes(maximum: Int = RelayRecords.limit) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            receive(minimumIncompleteLength: 1, maximumLength: maximum) { data, _, _, error in
                if let data, !data.isEmpty {
                    continuation.resume(returning: data)
                } else {
                    continuation.resume(throwing: error ?? RelayError.closed)
                }
            }
        }
    }

    func authenticatedRequest(bearer: String) async throws -> Data {
        var buffer = Data()
        let delimiter = Data("\r\n\r\n".utf8)
        while buffer.count < RelayRecords.limit {
            let chunk = try await bytes(maximum: RelayRecords.limit - buffer.count)
            buffer.append(chunk)
            if let end = buffer.range(of: delimiter) {
                guard let head = String(data: buffer[..<end.lowerBound], encoding: .utf8) else {
                    throw RelayError.invalid
                }
                let lines = head.components(separatedBy: "\r\n")
                let headers = lines.filter { $0.lowercased().hasPrefix("authorization:") }
                guard headers.count == 1,
                      headers.first?.dropFirst("authorization:".count).trimmingCharacters(in: .whitespaces)
                        == "Bearer \(bearer)" else { throw RelayError.invalid }
                return buffer
            }
        }
        throw RelayError.invalid
    }

    func write(_ data: Data) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            send(content: data, completion: .contentProcessed { error in
                if let error { continuation.resume(throwing: error) } else { continuation.resume() }
            })
        }
    }
}
