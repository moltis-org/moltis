import Foundation
@testable import GuestCapacity
import XCTest

final class GuestWaitReasonTests: XCTestCase {
    private let request = GuestRequest(sessionID: "private-session", requiresMac: false, requiredCapabilities: [])

    private func assertPublicGuidance(_ reason: GuestWaitReason, _ expected: String) {
        XCTAssertEqual(reason.message(for: request), expected)
        XCTAssertEqual(reason.errorDescription, expected)
        XCTAssertEqual(reason.localizedDescription, expected)
        XCTAssertEqual(String(describing: reason), expected)
        XCTAssertEqual(String(reflecting: reason), expected)
    }

    func testDiskWaitDoesNotRevealOtherReservationsOrFreeSpace() throws {
        let plan = GuestDiskPlan(destination: FileManager.default.temporaryDirectory, guestBytes: 8192,
                                 restoreBytes: 4096, stagingBytes: 2048)
        for reserved: UInt64 in [0, 1024, 16384] {
            let volume = DiskVolume(id: 1, free: 4096 + reserved / 2)
            let status = try plan.assess(target: volume, scratch: volume,
                                         occupied: [DiskCharge(volume: 1, bytes: reserved)]).readiness
            XCTAssertFalse(status.ready)
            XCTAssertEqual(status.reservedBytes, reserved)
            assertPublicGuidance(.disk(status),
                                 "Waiting for disk space. Retry later or ask an administrator to free space.")
        }
    }

    func testMemoryWaitDoesNotRevealGuestSizeOrHostCapacity() {
        for (required, available): (UInt64, UInt64) in [(4096, 1024), (.max, 0)] {
            let reason = GuestWaitReason.memory(requiredBytes: required, availableBytes: available)
            assertPublicGuidance(reason, "Waiting for memory. Retry later or select a smaller guest.")
            let diagnostic = reason.adminMessage(for: request)
            XCTAssertTrue(diagnostic.contains("needs \(required) bytes"))
            XCTAssertTrue(diagnostic.contains("\(available) bytes are available"))
        }
    }
}
