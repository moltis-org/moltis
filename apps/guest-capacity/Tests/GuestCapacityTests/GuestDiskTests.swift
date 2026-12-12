import Darwin
import Foundation
@testable import GuestCapacity
import XCTest

final class GuestDiskTests: XCTestCase {
    private let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    private var ledger: URL { root.appendingPathComponent("ledger") }

    override func setUpWithError() throws {
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: root)
    }

    private func store() throws -> GuestLeaseStore {
        try GuestLeaseStore(directory: ledger, headroomBytes: 1)
    }

    private func request(_ id: String) -> GuestRequest {
        GuestRequest(sessionID: id, requiresMac: false, requiredCapabilities: [])
    }

    private func candidate(_ id: String, _ disk: GuestDiskPlan?, os: GuestOS = .linux) -> GuestCandidate {
        GuestCandidate(guestID: id, os: os, capabilities: [], memoryBytes: 1, disk: disk)
    }

    private func reserve(_ id: String, _ guests: [GuestCandidate]) throws -> GuestLease {
        try store().reserve(request(id), candidates: guests) { try HostCapacity.read(externalMacGuests: 0) }
    }

    func testObservedFreeSpaceAndIncrementalRestoreOnSameVolume() throws {
        let store = try store()
        let plan = GuestDiskPlan(destination: root, guestBytes: 4096, stagingBytes: 8192, stagingDirectory: ledger)
        let status = try store.preflight(plan)
        var fs = statvfs()
        XCTAssertEqual(statvfs(root.path, &fs), 0)
        let observed = UInt64(fs.f_bavail) * UInt64(fs.f_frsize)
        print("Disk free from preflight \(status.freeBytes), statvfs \(observed)")
        // Unrelated processes can write between the two system calls.
        XCTAssertEqual(Double(status.freeBytes), Double(observed), accuracy: Double(observed) * 0.01)
        XCTAssertEqual(status.availableBytes, status.freeBytes)
        XCTAssertEqual(status.reservedBytes, 0)
        XCTAssertEqual(status.requiredBytes, 12288)
        XCTAssertEqual(status.restoreBytes, 0)
        XCTAssertTrue(status.ready)
        let json = try JSONEncoder().encode(status)
        XCTAssertFalse(String(decoding: json, as: UTF8.self).contains(root.lastPathComponent))
        XCTAssertEqual(try JSONDecoder().decode(GuestDiskReadiness.self, from: json), status)
        let lease = try reserve("mac", [candidate("mac", plan, os: .macOS)])
        try withExtendedLifetime(lease) {
            XCTAssertEqual(try store.preflight(plan).reservedBytes, 12288)
            XCTAssertEqual(lease.reservation.diskCharges?.count, 1)
        }
    }

    func testRestoreRefusalExplainsPhysicalWritesAndAllowsSmallerGuest() throws {
        let plan = GuestDiskPlan(destination: root, guestBytes: 4096, restoreBytes: 2048, stagingBytes: .max - 6144)
        let mac = candidate("mac", plan, os: .macOS)
        let before = try store().preflight(plan)
        XCTAssertFalse(before.ready)
        XCTAssertEqual(before.requiredBytes, .max)
        XCTAssertThrowsError(try reserve("first", [mac])) { error in
            guard case let GuestWaitReason.disk(status) = error else { return XCTFail("\(error)") }
            XCTAssertEqual(status.requiredBytes, .max)
            let reason = GuestWaitReason.disk(status)
            XCTAssertEqual(reason.code, "disk")
            let message = reason.adminMessage(for: request("first"))
            for part in ["thin guest disk growth", "restore media", "temporary staging", "Free"] {
                XCTAssertTrue(message.contains(part))
            }
        }
        let small = candidate("linux", GuestDiskPlan(destination: root, guestBytes: 1))
        let lease = try reserve("first", [mac, small])
        XCTAssertEqual(lease.reservation.guest.guestID, "linux")
    }

    func testOvercommittedReservationCountsTowardCleanupAndLimitingVolume() throws {
        let plan = GuestDiskPlan(destination: root, guestBytes: 5, stagingBytes: 7)
        let occupied = [DiskCharge(volume: 1, bytes: 12)]
        let scratch = DiskVolume(id: 2, free: 1)
        let status = try plan.assess(target: DiskVolume(id: 1, free: 8), scratch: scratch,
                                     occupied: occupied).readiness
        // The target needs nine more bytes (12 + 5 - 8), staging only six.
        XCTAssertEqual(status.guestBytes, 5)
        XCTAssertEqual(status.availableBytes, 0)
        let cleanup = ByteCountFormatter.string(fromByteCount: 9, countStyle: .file)
        let diagnostic = GuestWaitReason.disk(status).adminMessage(for: request("restore"))
        XCTAssertTrue(diagnostic.hasPrefix("Free \(cleanup) more"))
        let reserved = ByteCountFormatter.string(fromByteCount: 12, countStyle: .file)
        XCTAssertTrue(diagnostic.contains("available after \(reserved) reserved"))
        let retry = try plan.assess(target: DiskVolume(id: 1, free: 17), scratch: DiskVolume(id: 2, free: 7),
                                    occupied: occupied)
        XCTAssertTrue(retry.readiness.ready)
    }

    func testUnrepresentableShortfallCannotWrapToZero() throws {
        let target = DiskVolume(id: 1, free: 1)
        let plan = GuestDiskPlan(destination: root, guestBytes: .max)
        let status = try plan.assess(target: target, scratch: target,
                                     occupied: [DiskCharge(volume: 1, bytes: 2)]).readiness
        XCTAssertFalse(status.ready)
        XCTAssertEqual(status.shortfallBytes, .max)
    }

    func testMixedCatalogReportsSmallestKnownDiskWaitWithoutRelaxingMacRequirement() throws {
        let absent = GuestDiskPlan(destination: root.appendingPathComponent("absent"), guestBytes: 1)
        let unknown = candidate("absent", absent, os: .macOS)
        let restore = candidate("mac", GuestDiskPlan(destination: root, guestBytes: 1, restoreBytes: .max - 1),
                                os: .macOS)
        let linux = candidate("linux", GuestDiskPlan(destination: root, guestBytes: .max / 2))
        let store = try store()
        let macOnly = GuestRequest(sessionID: "macOnly", requiresMac: true, requiredCapabilities: [])
        for catalog in [[unknown, restore, linux], [restore, linux], [linux, restore]] {
            for (job, expected) in [(request("either"), UInt64.max / 2), (macOnly, UInt64.max)] {
                XCTAssertThrowsError(try store.reserve(job, candidates: catalog) {
                    try HostCapacity.read(externalMacGuests: 0)
                }) { error in
                    guard case let GuestWaitReason.disk(status) = error else { return XCTFail("\(error)") }
                    XCTAssertEqual(status.requiredBytes, expected)
                }
            }
        }
    }

    func testSeparateStagingVolumeAndExactThreshold() throws {
        let plan = GuestDiskPlan(destination: root, guestBytes: 8, restoreBytes: 2, stagingBytes: 4)
        let target = DiskVolume(id: 1, free: 10)
        let scratch = DiskVolume(id: 2, free: 5)
        let result = try plan.assess(target: target, scratch: scratch, occupied: [DiskCharge(volume: 2, bytes: 2)])
        XCTAssertEqual(result.charges.map(\.bytes), [10, 4])
        XCTAssertEqual(result.readiness.requiredBytes, 4)
        XCTAssertEqual(result.readiness.stagingBytes, 4)
        XCTAssertEqual(result.readiness.guestBytes, 0)
        XCTAssertEqual(result.readiness.availableBytes, 3)
        XCTAssertFalse(result.readiness.ready)
        let retry = try plan.assess(target: target, scratch: scratch, occupied: [DiskCharge(volume: 3, bytes: .max)])
        XCTAssertTrue(retry.readiness.ready)
        XCTAssertEqual(retry.readiness.requiredBytes, 10)
        XCTAssertEqual(retry.readiness.availableBytes, 10)
    }

    func testUnavailableVolumeAndOverflowFailClosed() throws {
        let missing = root.appendingPathComponent("absent")
        for plan in [GuestDiskPlan(destination: missing, guestBytes: 1),
                     GuestDiskPlan(destination: root, guestBytes: 1, stagingBytes: 1, stagingDirectory: missing),
                     GuestDiskPlan(destination: root, guestBytes: .max, restoreBytes: 1)] {
            XCTAssertThrowsError(try store().preflight(plan)) {
                XCTAssertEqual($0 as? GuestWaitReason, .diskCapacityUnknown)
            }
            XCTAssertThrowsError(try reserve("first", [candidate("mac", plan)])) {
                XCTAssertEqual(($0 as? GuestWaitReason)?.code, "diskCapacityUnknown")
            }
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: missing.path))
    }

    func testConcurrentReservationsRecheckAfterPreflightAndRelease() throws {
        let store = try store()
        let free = try store.preflight(GuestDiskPlan(destination: root, guestBytes: 1)).freeBytes
        // Reserve most of the observed space without physically allocating it.
        let budget = free - free / 4
        let plan = GuestDiskPlan(destination: root, guestBytes: budget)
        XCTAssertTrue(try store.preflight(plan).ready)
        let lock = NSLock()
        var held: [GuestLease] = []
        var blocked: [GuestDiskReadiness] = []
        var failures: [Error] = []
        DispatchQueue.concurrentPerform(iterations: 8) { index in
            let id = String(index)
            do {
                let lease = try reserve(id, [candidate(id, plan, os: index.isMultiple(of: 2) ? .linux : .macOS)])
                lock.lock()
                held.append(lease)
                lock.unlock()
            } catch {
                lock.lock()
                if case let GuestWaitReason.disk(status) = error { blocked.append(status) }
                else { failures.append(error) }
                lock.unlock()
            }
        }
        XCTAssertTrue(failures.isEmpty, "\(failures)")
        XCTAssertEqual(held.count, 1)
        XCTAssertEqual(blocked.count, 7)
        XCTAssertTrue(blocked.allSatisfy { !$0.ready && $0.reservedBytes == budget && $0.availableBytes < budget })
        XCTAssertFalse(try store.preflight(plan).ready)
        held.removeAll()
        XCTAssertEqual(try store.preflight(plan).reservedBytes, 0)
        XCTAssertNoThrow(try reserve("again", [candidate("again", plan)]))
    }

    func testLinuxGrowthUsesPhysicalBudgetAndLegacyLeaseRemainsReadable() throws {
        for file in ["Disk.img", "NVRAM", "MachineIdentifier"] {
            try Data(file.utf8).write(to: root.appendingPathComponent(file))
        }
        let old = try reserve("legacy", [candidate("legacy", nil)])
        defer { withExtendedLifetime(old) {} }
        let guest = LinuxSessionGuest(bundle: root, cpuCount: 2, memoryBytes: 1, diskGrowthBytes: .max)
        XCTAssertThrowsError(try guest.reserve(request("linux"), using: store())) { error in
            guard case let GuestWaitReason.disk(status) = error else { return XCTFail("\(error)") }
            XCTAssertEqual(status.guestBytes, .max)
            XCTAssertEqual(status.reservedBytes, 0)
            XCTAssertEqual(status.stagingBytes, 0)
        }
    }
}
