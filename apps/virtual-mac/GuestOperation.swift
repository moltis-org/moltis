import Darwin
import Foundation
import GuestCapacity

enum GuestOperation {
    case install, boot

    func plan(root: URL) throws -> GuestDiskPlan {
        // Preflight precedes creation of the session directory. Probe the
        // nearest existing destination, then resolve it again at reservation.
        var destination = self == .boot ? root.appendingPathComponent("guest") : root
        var info = stat()
        while lstat(destination.path, &info) != 0 {
            guard errno == ENOENT, destination.path != "/" else { throw GuestWaitReason.diskCapacityUnknown }
            destination.deleteLastPathComponent()
        }
        guard info.st_mode & S_IFMT == S_IFDIR else { throw GuestWaitReason.diskCapacityUnknown }
        switch self {
        case .install:
            // Restore 26B131 used about 26 GiB of sparse growth and 7.3 GiB
            // of extraction. The staged local IPSW already occupies its blocks.
            return GuestDiskPlan(destination: destination, guestBytes: 32 << 30,
                                 stagingBytes: 10 << 30, stagingDirectory: FileManager.default.temporaryDirectory)
        case .boot:
            return GuestDiskPlan(destination: destination, guestBytes: 4 << 30)
        }
    }
}
