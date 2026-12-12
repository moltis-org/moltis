import Foundation

enum AgentError: String, Error {
    case invalid, accessibility, screen_recording, failed
}

// Both endpoints limit the frame before allocating. The port is reachable
// only via virtio, and only connections from the hypervisor are accepted.
enum Transport {
    static func listener() throws -> Int32 {
        let fd = socket(AF_VSOCK, SOCK_STREAM, 0)
        guard fd >= 0 else { throw AgentError.failed }
        var addr = sockaddr_vm()
        addr.svm_len = UInt8(MemoryLayout<sockaddr_vm>.size)
        addr.svm_family = sa_family_t(AF_VSOCK)
        addr.svm_cid = UInt32(VMADDR_CID_ANY)
        addr.svm_port = 7470
        let bound = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, socklen_t(MemoryLayout<sockaddr_vm>.size))
            }
        }
        guard bound == 0, listen(fd, 4) == 0 else {
            close(fd)
            throw AgentError.failed
        }
        return fd
    }

    static func hostConnection(_ listener: Int32) throws -> Int32? {
        var addr = sockaddr_vm()
        var length = socklen_t(MemoryLayout<sockaddr_vm>.size)
        let fd = withUnsafeMutablePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                accept(listener, $0, &length)
            }
        }
        guard fd >= 0 else {
            if errno == EINTR { return nil }
            throw AgentError.failed
        }
        var timeout = timeval(tv_sec: 5, tv_usec: 0)
        guard length == MemoryLayout<sockaddr_vm>.size, addr.svm_family == AF_VSOCK,
              addr.svm_cid == UInt32(VMADDR_CID_HOST),
              setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size)) == 0,
              setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size)) == 0 else {
            close(fd)
            return nil
        }
        return fd
    }

    private static func readBytes(_ fd: Int32, count: Int) throws -> Data {
        var bytes = Data(count: count)
        try bytes.withUnsafeMutableBytes { buffer in
            guard let start = buffer.baseAddress else { throw AgentError.invalid }
            var offset = 0
            while offset < count {
                let n = read(fd, start.advanced(by: offset), count - offset)
                if n < 0 && errno == EINTR { continue }
                guard n > 0 else { throw AgentError.invalid }
                offset += n
            }
        }
        return bytes
    }

    static func request(_ fd: Int32) throws -> GuestInput {
        let size = try readBytes(fd, count: 4).reduce(0) { $0 << 8 | Int($1) }
        guard (1...65536).contains(size) else { throw AgentError.invalid }
        return try JSONDecoder().decode(GuestInput.self, from: readBytes(fd, count: size))
    }

    static func reply(_ fd: Int32, data: Data) throws {
        guard data.count <= 12 * 1024 * 1024 else { throw AgentError.failed }
        var length = UInt32(data.count).bigEndian
        let frame = Data(bytes: &length, count: 4) + data
        try frame.withUnsafeBytes { bytes in
            guard let start = bytes.baseAddress else { throw AgentError.failed }
            var offset = 0
            while offset < bytes.count {
                let n = write(fd, start.advanced(by: offset), bytes.count - offset)
                if n < 0 && errno == EINTR { continue }
                guard n > 0 else { throw AgentError.failed }
                offset += n
            }
        }
    }
}
