import Foundation
import GuestCapacity

enum ControlOwner: String, Codable { case agent, human }

struct SessionCommand: Codable {
    let session: String
    let action: String
    let generation: UUID?
    let input: GuestInput?
}

struct GuestInput: Codable {
    enum Operation: String, Codable { case hello, screenshot, click, key, type }
    let op: Operation
    let x: Double?
    let y: Double?
    let key: String?
    let modifiers: [String]?
    let text: String?
}

final class GuestSession {
    let id: String
    let managed: Bool
    private let candidate: GuestCandidate
    private let store: GuestLeaseStore
    private(set) var lease: GuestLease?
    private(set) var owner = ControlOwner.agent
    private(set) var generation = UUID()

    init(root: URL, memory: UInt64) throws {
        let env = ProcessInfo.processInfo.environment
        managed = env["MOLTIS_GUEST_SESSION"] != nil
        id = env["MOLTIS_GUEST_SESSION"] ?? root.path
        candidate = GuestCandidate(guestID: root.path, os: .macOS, capabilities: [], memoryBytes: memory)
        let defaultData = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".moltis")
        let data = env["MOLTIS_GUEST_DATA_DIR"].map { URL(fileURLWithPath: $0) } ?? defaultData
        let headroom = UInt64(env["MOLTIS_GUEST_HEADROOM_MIB"] ?? "2048")
        guard let headroom, headroom > 0, headroom <= UInt64.max >> 20 else {
            throw HelperError("Invalid host memory headroom")
        }
        store = try GuestLeaseStore(directory: data.appendingPathComponent("guest-capacity"), headroomBytes: headroom << 20)
    }

    func reserve() throws {
        let request = GuestRequest(sessionID: id, requiresMac: true, requiredCapabilities: [])
        lease = try store.reserve(request, candidates: [candidate]) { running in
            // Apple launches an XPC process per VZ VM. As in Sheprd, count
            // all such processes conservatively when the guest OS is unknown.
            let ps = Process()
            ps.executableURL = URL(fileURLWithPath: "/bin/ps")
            ps.arguments = ["-axo", "comm="]
            let pipe = Pipe()
            ps.standardOutput = pipe
            try ps.run()
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            ps.waitUntilExit()
            guard ps.terminationStatus == 0, !data.isEmpty else { throw GuestWaitReason.macCapacityUnknown }
            let count = String(decoding: data, as: UTF8.self).split(separator: "\n").filter {
                $0.split(separator: "/").last == "com.apple.Virtualization.VirtualMachine"
            }.count
            return try HostCapacity.read(externalMacGuests: max(0, count - running))
        }
        owner = .agent
        generation = UUID()
    }

    func release() {
        lease = nil
        generation = UUID()
        owner = .agent
    }

    func transfer(to next: ControlOwner, expected: UUID?) throws {
        guard lease != nil, expected == generation else { throw HelperError("Stale guest control generation") }
        if owner != next {
            owner = next
            generation = UUID()
        }
    }
}
