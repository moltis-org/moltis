import Foundation
import Virtualization

/// An opt-in, single-boot hardware test. The production supervisor owns normal sessions.
@main
@MainActor
final class Probe: NSObject, @preconcurrency VZVirtualMachineDelegate {
    // The offline inventory run grew the bundle by 4.1 MiB at peak. This is a
    // write estimate for this probe only, separate from the image's logical size.
    private let inventoryGrowthBytes: UInt64 = 8 << 20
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
        if args.count >= 5, args[1] == "handoff" {
            try handoff(bundle: URL(fileURLWithPath: args[2]), leases: URL(fileURLWithPath: args[3]),
                        session: args[4], requirements: Set(args.dropFirst(5)))
            return
        }
        guard args.count == 5, ["check", "admit", "boot", "boot-browser"].contains(args[1]) else {
            throw ProbeFailure("usage: probe check|admit|boot|boot-browser BUNDLE LEASE_DIRECTORY SEED_ISO")
        }
        let guest = LinuxGuest(bundle: URL(fileURLWithPath: args[2]), cpuCount: 2,
                               memoryBytes: 2 << 30, capabilities: [], diskGrowthBytes: inventoryGrowthBytes)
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
        guard ["boot", "boot-browser"].contains(args[1]), lease != nil else { return }

        let vm = VZVirtualMachine(configuration: configuration)
        defer { withExtendedLifetime(vm) {} }
        vm.delegate = self
        let start = ProcessInfo.processInfo.systemUptime
        var previous = start
        var longestInterval = 0.0
        var minimumAvailable = UInt64.max
        vm.start { result in
            switch result {
            case .success:
                print("VZ started after \(ProcessInfo.processInfo.systemUptime - start) seconds")
            case let .failure(error):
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
        guard let inventory = LinuxInventory.records(in: data) else {
            throw ProbeFailure("Incomplete ARM64 inventory in \(data.count) serial bytes")
        }
        try LinuxToolEvidence.record(inventory, in: guest.bundle)
        for line in inventory { print(line) }
        if args[1] == "boot-browser" {
            guard let browser = LinuxInventory.renderedBrowser(in: inventory) else {
                throw ProbeFailure("Supply an ARM64 image with a working Chromium or Firefox installation.")
            }
            print("\(browser) rendered a local page. Verify guest-agent control before enabling browser routing.")
        }
    }

    /// Exercise the production lease and machine handoff, stopping before VM.start.
    private func handoff(bundle: URL, leases: URL, session: String, requirements: Set<String>) throws {
        let guest = LinuxSessionGuest(bundle: bundle, cpuCount: 2, memoryBytes: 2 << 30,
                                      diskGrowthBytes: inventoryGrowthBytes)
        let store = try GuestLeaseStore(directory: leases, headroomBytes: 16 << 30)
        let request = GuestRequest(sessionID: session, requiresMac: requirements.contains("--requires-mac"),
                                   requiredCapabilities: requirements.subtracting(["--requires-mac"]))
        do {
            let lease = try guest.reserve(request, using: store)
            let machine = try guest.machine(for: lease)
            guard machine.state == .stopped else { throw ProbeFailure("Unexpected machine state") }
            print("Stopped Linux machine prepared with lease \(lease.reservation.leaseID)")
        } catch let reason as GuestWaitReason {
            let response = ["waitReason": reason.code, "requestError": reason.message(for: request)]
            FileHandle.standardOutput.write(try JSONEncoder().encode(response) + Data([10]))
            throw reason
        }
    }
}

private struct ProbeFailure: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}
