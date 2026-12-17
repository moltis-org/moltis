import GuestCapacity
import XCTest
import Virtualization
@testable import MachineHost

final class PrerequisiteTests: XCTestCase {
    func testOfflineHostOmitsNetworkDevices() throws {
        let id = Data("synthetic".utf8)
        XCTAssertTrue(try GuestBundle.devices(for: .none, identity: id).isEmpty)
        let devices = try GuestBundle.devices(for: .nat, identity: id)
        XCTAssertEqual(devices.count, 1)
        XCTAssertTrue(devices.first?.attachment is VZNATNetworkDeviceAttachment)
    }

    func testBootRechecksAReservationMadeAfterPreflight() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: root) }
        let store = try GuestLeaseStore(directory: root.appendingPathComponent("ledger"), headroomBytes: 1)
        let profile = try GuestOperation.boot.plan(root: root)
        let initial = try store.preflight(profile)
        XCTAssertEqual(initial.requiredBytes, 4 << 30)
        XCTAssertEqual(initial.ready, initial.availableBytes >= initial.requiredBytes)

        // Exercise the same locked admission path on constrained CI volumes.
        // Only the synthetic race scales. The production boot cost stays fixed.
        let unit = initial.availableBytes / 4
        XCTAssertGreaterThan(unit, 0)
        let racing = GuestDiskPlan(destination: root, guestBytes: 2 * unit)
        let before = try store.preflight(racing)
        XCTAssertTrue(before.ready)

        // The reservation takes no physical space. Hold the actual lease lock
        // in a disposable ledger while a second client attempts admission.
        let charge = GuestDiskPlan(destination: root, guestBytes: 3 * unit)
        let other = GuestCandidate(guestID: "other", os: .linux, capabilities: [], memoryBytes: 1, disk: charge)
        let request = GuestRequest(sessionID: "other", requiresMac: false, requiredCapabilities: [])
        let lease = try store.reserve(request, candidates: [other]) { try HostCapacity.read(externalMacGuests: 0) }
        try withExtendedLifetime(lease) {
            let status = try store.preflight(racing)
            XCTAssertFalse(status.ready)
            XCTAssertEqual(status.reservedBytes, charge.guestBytes)
            let candidate = GuestCandidate(guestID: "mac", os: .macOS, capabilities: [], memoryBytes: 1, disk: racing)
            let mac = GuestRequest(sessionID: "mac", requiresMac: true, requiredCapabilities: [])
            XCTAssertThrowsError(try store.reserve(mac, candidates: [candidate]) { running in
                XCTAssertEqual(running, 0)
                return try HostCapacity.read(externalMacGuests: 0)
            }) { error in
                guard case let GuestWaitReason.disk(refused) = error else { return XCTFail("\(error)") }
                XCTAssertEqual(refused.requiredBytes, before.requiredBytes)
                XCTAssertFalse(refused.ready)
            }
        }
    }

    func testNewGuestChargesStagingAndExistingMediaIsFree() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let plan = try GuestOperation.install.plan(root: root)
        XCTAssertEqual(plan.guestBytes, 32 << 30)
        XCTAssertEqual(plan.stagingBytes, 10 << 30)
        XCTAssertEqual(plan.restoreBytes, 0)
        XCTAssertEqual(plan.stagingDirectory, FileManager.default.temporaryDirectory)
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.path))
    }
}
