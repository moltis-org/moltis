import Foundation
import Virtualization

// Sheprd guest-agent v1: one length-prefixed JSON request and reply per vsock
// connection. The VZ connection must stay alive while its descriptor is in use.
final class GuestAgentExchange {
    private var completed = false
    private var connection: VZVirtioSocketConnection?

    func run(device: VZVirtioSocketDevice, input: GuestInput, completion: @escaping (Result<Data, Error>, Bool) -> Void) {
        let finish: (Result<Data, Error>) -> Void = { result in
            guard !self.completed else { return }
            self.completed = true
            let sent = self.connection != nil
            if let connection = self.connection { shutdown(connection.fileDescriptor, SHUT_RDWR) }
            self.connection = nil
            completion(result, sent)
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) {
            finish(.failure(HelperError("Guest agent timed out")))
        }
        device.connect(toPort: 7470) { result in
            guard !self.completed else { return }
            do {
                let connection = try result.get()
                self.connection = connection
                DispatchQueue.global(qos: .userInitiated).async {
                    let reply = Result { try Self.exchange(connection, input) }
                    DispatchQueue.main.async { finish(reply) }
                }
            } catch { finish(.failure(error)) }
        }
    }

    private static func exchange(_ connection: VZVirtioSocketConnection, _ input: GuestInput) throws -> Data {
        let fd = connection.fileDescriptor
        let body = try JSONEncoder().encode(input)
        var count = UInt32(body.count).bigEndian
        try sendBytes(fd, Data(bytes: &count, count: 4) + body)
        let header = try readExactly(fd, count: 4)
        let length = header.reduce(0) { ($0 << 8) | Int($1) }
        guard (1...maxGuestReply).contains(length) else { throw HelperError("Invalid guest reply length") }
        let reply = try readExactly(fd, count: length)
        struct Ack: Decodable { let ok: Bool }
        _ = try JSONDecoder().decode(Ack.self, from: reply)
        return reply
    }

    private static func readExactly(_ fd: Int32, count: Int) throws -> Data {
        var data = Data(count: count)
        try data.withUnsafeMutableBytes { buffer in
            guard let base = buffer.baseAddress else { throw HelperError("Missing receive buffer") }
            var offset = 0
            while offset < count {
                let n = read(fd, base.advanced(by: offset), count - offset)
                if n < 0 && errno == EINTR { continue }
                guard n > 0 else { throw HelperError("Guest agent disconnected") }
                offset += n
            }
        }
        return data
    }
}
