import Darwin
import Foundation

package struct HelperError: LocalizedError {
    let message: String
    package init(_ message: String) { self.message = message }
    package var errorDescription: String? { message }
}

private func systemError(_ operation: String) -> HelperError {
    HelperError("\(operation): \(String(cString: strerror(errno)))")
}

// Relative addressing also works when the user's data directory exceeds sun_path.
private func withAddress<T>(_ body: (UnsafePointer<sockaddr>, socklen_t) throws -> T) rethrows -> T {
    var address = sockaddr_un()
    address.sun_family = sa_family_t(AF_UNIX)
    let path = Array("supervisor.sock".utf8) + [0]
    withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path) }
    let length = socklen_t(MemoryLayout<sockaddr_un>.size)
    address.sun_len = UInt8(length)
    return try withUnsafePointer(to: &address) {
        try $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { try body($0, length) }
    }
}

private func stream() throws -> Int32 {
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { throw systemError("socket") }
    return fd
}

let maxGuestReply = 12 * 1024 * 1024

func sendBytes(_ fd: Int32, _ data: Data) throws {
    try data.withUnsafeBytes { bytes in
        guard let base = bytes.baseAddress else { return }
        var offset = 0
        while offset < bytes.count {
            let n = write(fd, base.advanced(by: offset), bytes.count - offset)
            if n < 0 && errno == EINTR { continue }
            guard n > 0 else { throw systemError("write") }
            offset += n
        }
    }
}

private func readBytes(_ fd: Int32, limit: Int, deadline: DispatchTime? = nil) throws -> Data {
    var result = Data()
    var buffer = [UInt8](repeating: 0, count: 512)
    while result.count <= limit {
        if let deadline {
            let now = DispatchTime.now().uptimeNanoseconds
            guard now < deadline.uptimeNanoseconds else { throw HelperError("Control request timed out") }
            let millis = Int32((deadline.uptimeNanoseconds - now + 999_999) / 1_000_000)
            var event = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            let ready = poll(&event, 1, millis)
            if ready < 0 && errno == EINTR { continue }
            guard ready > 0 else { throw HelperError("Control request timed out") }
        }
        let n = read(fd, &buffer, buffer.count)
        if n < 0 && errno == EINTR { continue }
        guard n >= 0 else { throw systemError("read") }
        if n == 0 { return result }
        result.append(contentsOf: buffer.prefix(n))
    }
    throw HelperError("Oversized control message")
}

private func setTimeouts(_ fd: Int32) throws {
    var timeout = timeval(tv_sec: 15, tv_usec: 0)
    for option in [SO_RCVTIMEO, SO_SNDTIMEO] {
        guard setsockopt(fd, SOL_SOCKET, option, &timeout, socklen_t(MemoryLayout.size(ofValue: timeout))) == 0 else {
            throw systemError("setsockopt")
        }
    }
}

func callSupervisor(_ command: String) throws -> Data {
    let fd = try stream()
    defer { close(fd) }
    try setTimeouts(fd)
    guard withAddress({ connect(fd, $0, $1) }) == 0 else { throw systemError("connect") }
    try sendBytes(fd, Data(command.utf8))
    shutdown(fd, SHUT_WR)
    let data = try readBytes(fd, limit: maxGuestReply)
    guard !data.isEmpty else { throw HelperError("Supervisor disconnected") }
    return data
}

final class ControlSocket {
    private let fd: Int32
    private let lock: Int32

    init() throws {
        let lock = open("supervisor.lock", O_CREAT | O_RDWR | O_NOFOLLOW, 0o600)
        guard lock >= 0 else { throw systemError("open lock") }
        guard flock(lock, LOCK_EX | LOCK_NB) == 0 else {
            close(lock)
            throw HelperError("Guest already supervised")
        }
        do {
            let fd = try stream()
            do {
                if unlink("supervisor.sock") < 0 && errno != ENOENT { throw systemError("remove stale socket") }
                guard withAddress({ bind(fd, $0, $1) }) == 0 else { throw systemError("bind") }
                guard listen(fd, 8) == 0 else { throw systemError("listen") }
            } catch {
                close(fd)
                throw error
            }
            self.fd = fd
            self.lock = lock
        } catch {
            close(lock)
            throw error
        }
    }

    deinit {
        close(fd)
        unlink("supervisor.sock")
        close(lock)
    }

    func listenForCommands(_ handle: @escaping (String, @escaping (Data) -> Void) -> Void) {
        // A partial frame must never monopolize the accept loop. Bound both
        // the number of peers and the total time allowed to submit a request.
        let slots = DispatchSemaphore(value: 8)
        let commands = DispatchQueue(label: "machine-host.commands")
        DispatchQueue.global(qos: .userInitiated).async {
            while true {
                let peer = accept(self.fd, nil, nil)
                if peer < 0 && errno == EINTR { continue }
                guard peer >= 0 else { exit(EXIT_FAILURE) }
                guard slots.wait(timeout: .now()) == .success else {
                    close(peer)
                    continue
                }
                let deadline = DispatchTime.now() + 2
                DispatchQueue.global(qos: .userInitiated).async {
                    do {
                        try setTimeouts(peer)
                        let bytes = try readBytes(peer, limit: 65536, deadline: deadline)
                        let command = String(decoding: bytes, as: UTF8.self)
                        // Serialize complete commands through acknowledgement.
                        // Neither network reads nor writes occupy the control queue.
                        commands.async {
                            let done = DispatchSemaphore(value: 0)
                            DispatchQueue.main.async {
                                handle(command) { response in
                                    done.signal()
                                    DispatchQueue.global().async {
                                        try? sendBytes(peer, response)
                                        close(peer)
                                        slots.signal()
                                    }
                                }
                            }
                            done.wait()
                        }
                    } catch {
                        // A malformed or disconnected client affects only its own request.
                        close(peer)
                        slots.signal()
                    }
                }
            }
        }
    }
}
