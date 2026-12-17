import Foundation
import GuestCapacity
import Virtualization

/// Compile alongside the real supervisor session on a combined checkout.
/// Neither side starts a VM. Both must contend for the same authenticated session.
@main
struct SessionHandoff {
    @MainActor
    static func main() throws {
        let args = CommandLine.arguments
        guard args.count == 3 else { throw HelperError("Supply the test data directory and Linux bundle") }
        let root = URL(fileURLWithPath: args[1])
        let host = try MachineHost(directory: root.path, session: "linux-offline",
            ledger: root.appendingPathComponent("guest-capacity"), headroom: 16 << 30,
            cpus: 2, memory: 2 << 30, disk: 64 << 30, network: .none,
            restore: nil, media: { nil }, setupGuide: "")
        let session = try GuestSession(root: root, host: host)
        guard session.managed, session.id == "linux-offline" else { throw HelperError("Unexpected session binding") }
        let store = try GuestLeaseStore(directory: root.appendingPathComponent("guest-capacity"),
                                        headroomBytes: 16 << 30)
        let linux = LinuxSessionGuest(bundle: URL(fileURLWithPath: args[2]), cpuCount: 2, memoryBytes: 2 << 30)
        let request = GuestRequest(sessionID: session.id, requiresMac: false, requiredCapabilities: [])
        do {
            let lease = try linux.reserve(request, using: store)
            defer { withExtendedLifetime(lease) {} }
            let vm = try linux.machine(for: lease)
            guard vm.state == .stopped else { throw HelperError("Unexpected Linux machine state") }
            do {
                try session.reserve()
                throw HelperError("Mac claimed the Linux session")
            } catch GuestWaitReason.sessionBusy {
                print("Mac refused the active Linux session")
            }
        }
        try session.reserve()
        defer { session.release() }
        do {
            _ = try linux.reserve(request, using: store)
            throw HelperError("Linux claimed the Mac session")
        } catch GuestWaitReason.sessionBusy {
            print("Mac acquired the released session and Linux refused the duplicate")
        }
    }
}
