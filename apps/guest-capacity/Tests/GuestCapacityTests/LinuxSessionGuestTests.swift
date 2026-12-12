import Foundation
@testable import GuestCapacity
import XCTest

final class LinuxSessionGuestTests: XCTestCase {
    private let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    private var guest: LinuxSessionGuest {
        LinuxSessionGuest(bundle: root, cpuCount: 2, memoryBytes: 1)
    }

    override func setUpWithError() throws {
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        for file in ["Disk.img", "MachineIdentifier", "NVRAM"] {
            try Data(file.utf8).write(to: root.appendingPathComponent(file))
        }
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: root)
    }

    private func store(headroom: UInt64 = 1) throws -> GuestLeaseStore {
        try GuestLeaseStore(directory: root.appendingPathComponent("leases"), headroomBytes: headroom)
    }

    private func request(_ needs: Set<String>, mac: Bool = false, session: String = "one") -> GuestRequest {
        GuestRequest(sessionID: session, requiresMac: mac, requiredCapabilities: needs)
    }

    func testRefusesBrowserControlAndMacEvenWithRenderEvidence() throws {
        try LinuxToolEvidence.record([
            "MOLTIS_TOOL chromium /usr/bin/chromium", "MOLTIS_DOM chromium",
            "MOLTIS_TOOL browser /usr/bin/chromium", "MOLTIS_TOOL input /usr/bin/input"
        ], in: root)
        let ledger = try store()
        for task in [request(["browser"]), request(["input"]), request(["macOS"]), request([], mac: true)] {
            XCTAssertThrowsError(try guest.reserve(task, using: ledger)) { error in
                let reason = error as? GuestWaitReason
                XCTAssertEqual(reason?.code, "noCompatibleGuest")
                XCTAssertTrue(reason?.message(for: task).contains("Mac") == true)
                XCTAssertEqual(reason?.adminMessage(for: task), reason?.message(for: task))
            }
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("leases/admission.lock").path))
    }

    @MainActor
    func testToolEvidenceRecheckedAtHandoffAndAfterDiskReplacement() throws {
        let ledger = try store()
        let task = request(["git"])
        XCTAssertThrowsError(try guest.reserve(task, using: ledger))
        try LinuxToolEvidence.record(["MOLTIS_TOOL git /usr/bin/git", "MOLTIS_MISSING node"], in: root)
        let lease = try guest.reserve(task, using: ledger)
        XCTAssertEqual(lease.reservation.guest.capabilities, ["git"])
        XCTAssertEqual(lease.reservation.request.sessionID, "one")
        XCTAssertThrowsError(try guest.reserve(request(["git"], session: "two"), using: ledger)) {
            XCTAssertEqual($0 as? GuestWaitReason, .guestBusy)
        }
        try Data("replacement".utf8).write(to: root.appendingPathComponent("Disk.img"), options: .atomic)
        XCTAssertThrowsError(try guest.machine(for: lease)) {
            XCTAssertEqual($0 as? GuestWaitReason, .noCompatibleGuest)
        }
        XCTAssertThrowsError(try guest.reserve(task, using: ledger)) {
            XCTAssertEqual($0 as? GuestWaitReason, .noCompatibleGuest)
        }
    }

    func testMissingToolAndCorruptReceiptFailClosed() throws {
        try LinuxToolEvidence.record(["MOLTIS_TOOL git /usr/bin/git", "MOLTIS_MISSING git"], in: root)
        XCTAssertEqual(LinuxToolEvidence.available(in: root), [])
        try Data("broken".utf8).write(to: root.appendingPathComponent("tool-inventory.json"))
        XCTAssertEqual(LinuxToolEvidence.available(in: root), [])
        try FileManager.default.removeItem(at: root.appendingPathComponent("NVRAM"))
        XCTAssertNil(LinuxToolEvidence.available(in: root))
    }

    func testQueuePreservesActualMemoryAndSessionReasons() throws {
        let task = request([])
        XCTAssertThrowsError(try guest.reserve(task, using: store(headroom: .max))) {
            let reason = $0 as? GuestWaitReason
            XCTAssertEqual(reason, .memory(requiredBytes: 1, availableBytes: 0))
            XCTAssertEqual(reason?.code, "memory")
            XCTAssertTrue(reason?.message(for: task).contains("Retry") == true)
            XCTAssertTrue(reason?.adminMessage(for: task).contains("headroom") == true)
        }
        let ledger = try store()
        var lease: GuestLease? = try guest.reserve(task, using: ledger)
        XCTAssertEqual(lease?.reservation.request.sessionID, task.sessionID)
        XCTAssertThrowsError(try guest.reserve(task, using: ledger)) {
            XCTAssertEqual(($0 as? GuestWaitReason)?.code, "sessionBusy")
        }
        lease = nil
        XCTAssertNoThrow(try guest.reserve(task, using: ledger))
    }
}
