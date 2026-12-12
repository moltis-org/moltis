import Foundation
import Virtualization

/// An opt-in, single-boot hardware test. The production supervisor owns normal sessions.
@main
@MainActor
final class Probe: NSObject, @preconcurrency VZVirtualMachineDelegate {
    private var stopped = false
    private var failure: Error?

    func guestDidStop(_ virtualMachine: VZVirtualMachine) {
        stopped = true
    }

    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        failure = error
        stopped = true
    }

    static func main() {
        do {
            try Probe().run()
        } catch {
            FileHandle.standardError.write(Data("Linux probe failed: \(error.localizedDescription)\n".utf8))
            exit(1)
        }
    }

    private func run() throws {
        let args = CommandLine.arguments
        guard args.count == 5, ["check", "admit", "boot"].contains(args[1]) else {
            throw ProbeFailure("usage: probe check|admit|boot BUNDLE LEASE_DIRECTORY SEED_ISO")
        }
        let guest = LinuxGuest(bundle: URL(fileURLWithPath: args[2]), cpuCount: 2,
                               memoryBytes: 2 << 30, capabilities: [])
        var lease: GuestLease?
        if args[1] != "check" {
            let store = try GuestLeaseStore(directory: URL(fileURLWithPath: args[3]), headroomBytes: 16 << 30)
            let request = GuestRequest(sessionID: UUID().uuidString, requiresMac: false, requiredCapabilities: [])
            lease = try store.reserve(request, candidates: [guest.candidate]) {
                let host = try HostCapacity.read(externalMacGuests: nil)
                print("Available before reservations: \(host.availableBytes) bytes")
                return host
            }
        }
        defer { withExtendedLifetime(lease) {} }

        let configuration = try guest.configuration(for: lease)
        let seed = try VZDiskImageStorageDeviceAttachment(url: URL(fileURLWithPath: args[4]), readOnly: true)
        configuration.storageDevices.append(VZVirtioBlockDeviceConfiguration(attachment: seed))
        configuration.networkDevices = []
        let log = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: log) }
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = try VZFileSerialPortAttachment(url: log, append: false)
        configuration.serialPorts = [serial]
        try configuration.validate()
        print("Validated offline EFI configuration, \(configuration.cpuCount) CPUs, \(configuration.memorySize) bytes RAM")
        guard args[1] == "boot", lease != nil else { return }

        let vm = VZVirtualMachine(configuration: configuration)
        defer { withExtendedLifetime(vm) {} }
        vm.delegate = self
        let start = ProcessInfo.processInfo.systemUptime
        var previous = start
        var longestInterval = 0.0
        var minimumAvailable = UInt64.max
        vm.start { result in
            if case let .failure(error) = result {
                self.failure = error
                self.stopped = true
            }
        }
        while !stopped {
            let now = ProcessInfo.processInfo.systemUptime
            longestInterval = max(longestInterval, now - previous)
            previous = now
            if let host = try? HostCapacity.read(externalMacGuests: nil) {
                minimumAvailable = min(minimumAvailable, host.availableBytes)
            }
            if now - start > 210 {
                throw ProbeFailure("Guest did not shut down within 210 seconds")
            }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
        }
        if let failure { throw failure }
        print("Boot to shutdown: \(ProcessInfo.processInfo.systemUptime - start) seconds")
        print("Longest host sampling interval (target 0.1s): \(longestInterval) seconds")
        if minimumAvailable != UInt64.max { print("Minimum available: \(minimumAvailable) bytes") }
        let handle = try FileHandle(forReadingFrom: log)
        defer { try? handle.close() }
        let data = try handle.read(upToCount: 1024 * 1024) ?? Data()
        let lines = String(decoding: data, as: UTF8.self).split(whereSeparator: \.isNewline)
        let inventory = lines.filter { $0.hasPrefix("MOLTIS_") }
        guard inventory.first == "MOLTIS_BEGIN aarch64", inventory.last == "MOLTIS_END" else {
            throw ProbeFailure("Guest stopped without a complete ARM64 tool inventory")
        }
        for line in inventory where line.utf8.allSatisfy({ (32...126).contains($0) }) { print(line) }
    }
}

private struct ProbeFailure: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}
