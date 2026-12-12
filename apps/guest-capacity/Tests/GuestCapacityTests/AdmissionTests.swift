import Darwin
import Foundation
import GuestCapacity
import XCTest

final class AdmissionTests: XCTestCase {
    private let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    private let browser = Set(["browser"])
    private let host = HostCapacity(externalMacGuests: 2, availableBytes: 16)

    override func tearDownWithError() throws {
        if FileManager.default.fileExists(atPath: root.path) { try FileManager.default.removeItem(at: root) }
    }

    private func candidate(_ id: String, os: GuestOS = .linux, memory: UInt64 = 4) -> GuestCandidate {
        GuestCandidate(guestID: id, os: os, capabilities: browser, memoryBytes: memory)
    }

    private func request(_ session: String, mac: Bool = false, needs: Set<String> = ["browser"]) -> GuestRequest {
        GuestRequest(sessionID: session, requiresMac: mac, requiredCapabilities: needs)
    }

    func testThirdBrowserUsesLinuxAndPreviewWaitsForMac() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 4)
        let guests = [candidate("mac", os: .macOS), candidate("linux")]
        let lease = try store.reserve(request("browser"), candidates: guests) { host }
        XCTAssertEqual(lease.reservation.guest.guestID, "linux")
        try withExtendedLifetime(lease) {
            XCTAssertThrowsError(try store.reserve(request("preview", mac: true), candidates: guests) { host }) {
                XCTAssertEqual($0 as? GuestWaitReason, .macSlotsFull)
            }
            XCTAssertThrowsError(try store.reserve(request("other", needs: ["uninstalled"]), candidates: guests) { host }) {
                XCTAssertEqual($0 as? GuestWaitReason, .noCompatibleGuest)
            }
            XCTAssertThrowsError(try store.reserve(request("browser"), candidates: guests) { host }) {
                XCTAssertEqual($0 as? GuestWaitReason, .sessionBusy)
            }
        }
    }

    func testThirdSessionWaitsForSmallestLinuxGuestThenRetriesAtExactBudget() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 4)
        let ample = HostCapacity(externalMacGuests: 0, availableBytes: 32)
        let macs = [candidate("first", os: .macOS), candidate("second", os: .macOS)]
        let leases = try macs.map { mac in
            try store.reserve(request(mac.guestID, mac: true), candidates: [mac]) { ample }
        }
        try withExtendedLifetime(leases) {
            let catalog = macs + [candidate("small", memory: 2), candidate("large", memory: 8)]
            let third = request("third")
            XCTAssertThrowsError(try store.reserve(third, candidates: catalog) {
                HostCapacity(externalMacGuests: 0, availableBytes: 13)
            }) {
                XCTAssertEqual($0 as? GuestWaitReason, .memory(requiredBytes: 2, availableBytes: 1))
            }
            let admitted = try store.reserve(third, candidates: catalog) {
                HostCapacity(externalMacGuests: 0, availableBytes: 14)
            }
            XCTAssertEqual(admitted.reservation.guest.guestID, "small")
        }
    }

    func testConcurrentStartsReserveMemoryBeforeBootAndReleaseAllowsRetry() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 4)
        let lock = NSLock()
        var leases: [GuestLease] = []
        var waits: [GuestWaitReason] = []
        var unexpected: [Error] = []
        DispatchQueue.concurrentPerform(iterations: 12) { index in
            do {
                let lease = try store.reserve(request(String(index)), candidates: [candidate(String(index))]) { host }
                lock.lock()
                leases.append(lease)
                lock.unlock()
            } catch {
                lock.lock()
                if let reason = error as? GuestWaitReason { waits.append(reason) }
                else { unexpected.append(error) }
                lock.unlock()
            }
        }
        XCTAssertTrue(unexpected.isEmpty, "\(unexpected)")
        XCTAssertEqual(leases.count, 3)
        XCTAssertEqual(waits, Array(repeating: .memory(requiredBytes: 4, availableBytes: 0), count: 9))
        leases.removeAll()
        let retry = try store.reserve(request("again"), candidates: [candidate("retry", memory: 12)]) { host }
        XCTAssertEqual(retry.reservation.guest.memoryBytes, 12)
    }

    func testInflightMacAndExternalMacOccupyBothSlots() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 4)
        let oneExternal = HostCapacity(externalMacGuests: 1, availableBytes: 32)
        let first = try store.reserve(request("one"), candidates: [candidate("first", os: .macOS)]) { oneExternal }
        try withExtendedLifetime(first) {
            XCTAssertThrowsError(try store.reserve(request("two", mac: true), candidates: [candidate("second", os: .macOS)]) { oneExternal }) {
                XCTAssertEqual($0 as? GuestWaitReason, .macSlotsFull)
            }
        }
    }

    func testOnlyConfirmedRunningMacIsDeductedFromProcessSurvey() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 1)
        let available = HostCapacity(externalMacGuests: 0, availableBytes: 64)
        let mac = candidate("mac", os: .macOS)
        var lease: GuestLease? = try store.reserve(request("one"), candidates: [mac]) { available }
        func countRunning(_ expected: Int) throws {
            let transient = try store.reserve(request("linux"), candidates: [candidate("linux")]) { count in
                XCTAssertEqual(count, expected)
                return available
            }
            XCTAssertEqual(transient.reservation.request.sessionID, "linux")
        }
        try countRunning(0)
        try XCTUnwrap(lease).markRunning()
        try countRunning(1)
        lease = nil
        try countRunning(0)
    }

    func testPeerExitReclaimsKernelLockedReservation() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 4)
        let host = HostCapacity(externalMacGuests: 0, availableBytes: 12)
        let live = try store.reserve(request("live"), candidates: [candidate("live", os: .macOS)]) { host }
        defer { withExtendedLifetime(live) {} }
        let liveMarker = root.appendingPathComponent(live.reservation.leaseID.uuidString + ".running")
        try Data().write(to: liveMarker, options: .atomic)
        let guests = [candidate("mac", os: .macOS)]
        var lease: GuestLease? = try store.reserve(request("first"), candidates: guests) { host }
        let leaseID = try XCTUnwrap(lease?.reservation.leaseID)
        let file = root.appendingPathComponent(leaseID.uuidString + ".lease")
        let marker = root.appendingPathComponent(leaseID.uuidString + ".running")
        // Let a separate process hold this exact reservation, then exit without cleanup.
        let child = Process()
        child.executableURL = URL(fileURLWithPath: "/usr/bin/perl")
        child.arguments = ["-e", """
            use Fcntl qw(:flock);
            open(my $f, "+<", $ARGV[0]) or die $!;
            flock($f, LOCK_EX) or die $!;
            syswrite(STDOUT, "R", 1);
            sysread(STDIN, my $buffer, 1);
            """, file.path]
        let ready = Pipe()
        let exitSignal = Pipe()
        child.standardOutput = ready
        child.standardInput = exitSignal
        try child.run()
        defer {
            try? exitSignal.fileHandleForWriting.close()
            child.waitUntilExit()
        }
        lease = nil
        guard ready.fileHandleForReading.readData(ofLength: 1) == Data("R".utf8) else {
            return XCTFail("Peer exited before taking the lease lock")
        }
        try Data().write(to: marker, options: .atomic)
        XCTAssertThrowsError(try store.reserve(request("next"), candidates: guests) { host }) {
            XCTAssertEqual($0 as? GuestWaitReason, .guestBusy)
        }
        XCTAssertTrue(FileManager.default.fileExists(atPath: marker.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: liveMarker.path))
        guard kill(child.processIdentifier, SIGKILL) == 0 else { return XCTFail("Cannot stop lease holder") }
        child.waitUntilExit()
        XCTAssertEqual(child.terminationReason, .uncaughtSignal)
        XCTAssertEqual(child.terminationStatus, SIGKILL)
        XCTAssertTrue(FileManager.default.fileExists(atPath: marker.path))
        let retry = try store.reserve(request("first"), candidates: [candidate("linux")]) { host }
        XCTAssertNotEqual(retry.reservation.leaseID, leaseID)
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: liveMarker.path))
        XCTAssertThrowsError(try store.reserve(request("live"), candidates: guests) { host }) {
            XCTAssertEqual($0 as? GuestWaitReason, .sessionBusy)
        }
    }

    @MainActor
    func testMixedCatalogCannotUseAnotherGuestsLeaseOrChangeItsRAM() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 4)
        let guest = LinuxGuest(bundle: root.appendingPathComponent("one"), cpuCount: 2,
                               memoryBytes: 4, capabilities: browser)
        let lease = try store.reserve(request("browser"), candidates: [guest.candidate]) { host }
        let other = LinuxGuest(bundle: root.appendingPathComponent("two"), cpuCount: 2,
                               memoryBytes: 4, capabilities: browser)
        let larger = LinuxGuest(bundle: guest.bundle, cpuCount: 2, memoryBytes: 8, capabilities: browser)
        let missingTool = LinuxGuest(bundle: guest.bundle, cpuCount: 2, memoryBytes: 4, capabilities: [])
        for invalid in [other, larger, missingTool] {
            XCTAssertThrowsError(try invalid.machine(for: lease)) { error in
                XCTAssertEqual((error as? CocoaError)?.code, .validationMissingMandatoryProperty)
            }
        }
    }

    @MainActor
    func testMissingEFIBundleReleasesReservationAndLiveMemoryProbeWorks() throws {
        let store = try GuestLeaseStore(directory: root, headroomBytes: 1)
        let guest = LinuxGuest(bundle: root.appendingPathComponent("missing"), cpuCount: 2,
                               memoryBytes: 1, capabilities: browser)
        XCTAssertThrowsError(try guest.prepare(request("session"), using: store)) { error in
            XCTAssertEqual((error as NSError).code, NSFileReadNoSuchFileError)
        }
        let retry = try store.reserve(request("session"), candidates: [guest.candidate]) {
            try HostCapacity.read(externalMacGuests: nil)
        }
        XCTAssertEqual(retry.reservation.guest.os, .linux)
    }
}
