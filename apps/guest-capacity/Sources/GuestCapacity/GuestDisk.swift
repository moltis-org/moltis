import Darwin
import Foundation

/// Incremental physical writes, excluding existing files and the logical size of sparse disks.
/// Use existing host directories on the volumes that will receive the writes.
public struct GuestDiskPlan: Codable, Equatable {
    public let destination: URL
    public let guestBytes: UInt64
    public let restoreBytes: UInt64
    public let stagingBytes: UInt64
    public let stagingDirectory: URL?

    public init(destination: URL, guestBytes: UInt64, restoreBytes: UInt64 = 0,
                stagingBytes: UInt64 = 0, stagingDirectory: URL? = nil) {
        self.destination = destination
        self.guestBytes = guestBytes
        self.restoreBytes = restoreBytes
        self.stagingBytes = stagingBytes
        self.stagingDirectory = stagingDirectory
    }

    func assess(active: [GuestReservation]) throws -> (readiness: GuestDiskReadiness, charges: [DiskCharge]) {
        let target = try DiskVolume.read(destination)
        let scratch: DiskVolume
        if stagingBytes > 0, let stagingDirectory {
            scratch = try DiskVolume.read(stagingDirectory)
        } else {
            scratch = target
        }
        return try assess(target: target, scratch: scratch, occupied: active.flatMap { $0.diskCharges ?? [] })
    }

    func assess(target: DiskVolume, scratch: DiskVolume,
                occupied: [DiskCharge]) throws -> (readiness: GuestDiskReadiness, charges: [DiskCharge]) {
        let sameVolume = target.id == scratch.id
        let destination = sameVolume && scratch.free < target.free ? scratch : target
        let primary = try GuestDiskReadiness(volume: destination, occupied: occupied, guestBytes: guestBytes,
                                             restoreBytes: restoreBytes, stagingBytes: sameVolume ? stagingBytes : 0)
        var charges = [DiskCharge(volume: target.id, bytes: primary.requiredBytes)]
        if sameVolume { return (primary, charges) }

        let temporary = try GuestDiskReadiness(volume: scratch, occupied: occupied, guestBytes: 0,
                                               restoreBytes: 0, stagingBytes: stagingBytes)
        charges.append(DiskCharge(volume: scratch.id, bytes: temporary.requiredBytes))
        // Return the greater shortfall, or the volume with less slack if both fit.
        return (temporary.isTighter(than: primary) ? temporary : primary, charges)
    }
}

/// Status for the limiting filesystem only. Never send host paths or other sessions to a client.
public struct GuestDiskReadiness: Codable, Equatable {
    public let guestBytes: UInt64
    public let restoreBytes: UInt64
    public let stagingBytes: UInt64
    public let requiredBytes: UInt64
    public let freeBytes: UInt64
    public let reservedBytes: UInt64
    public let availableBytes: UInt64
    public let ready: Bool

    fileprivate init(volume: DiskVolume, occupied: [DiskCharge], guestBytes: UInt64,
                     restoreBytes: UInt64, stagingBytes: UInt64) throws {
        self.guestBytes = guestBytes
        self.restoreBytes = restoreBytes
        self.stagingBytes = stagingBytes
        requiredBytes = try guestBytes.addingDiskBytes(restoreBytes).addingDiskBytes(stagingBytes)
        freeBytes = volume.free
        reservedBytes = try occupied.filter { $0.volume == volume.id }.reduce(UInt64(0)) {
            try $0.addingDiskBytes($1.bytes)
        }
        availableBytes = freeBytes - min(freeBytes, reservedBytes)
        ready = requiredBytes <= availableBytes
    }

    // Available space bottoms out at zero, but a drop in free space can leave
    // existing reservations underfunded. Cleanup must cover that gap too.
    var shortfallBytes: UInt64 {
        guard requiredBytes > availableBytes else { return 0 }
        let uncovered = reservedBytes - min(reservedBytes, freeBytes)
        let (bytes, overflow) = (requiredBytes - availableBytes).addingReportingOverflow(uncovered)
        return overflow ? .max : bytes
    }

    fileprivate func isTighter(than other: Self) -> Bool {
        if ready != other.ready { return !ready }
        if ready { return availableBytes - requiredBytes < other.availableBytes - other.requiredBytes }
        return shortfallBytes > other.shortfallBytes
    }
}

/// Persist the mounted filesystem identity at admission. Renaming a staging directory
/// or replacing a mount must not transfer the live charge to another filesystem.
struct DiskCharge: Codable {
    let volume: UInt64
    let bytes: UInt64
}

struct DiskVolume {
    let id: UInt64
    let free: UInt64

    static func read(_ directory: URL) throws -> Self {
        guard directory.isFileURL else { throw GuestWaitReason.diskCapacityUnknown }
        let fd = open(directory.path, O_RDONLY | O_DIRECTORY | O_CLOEXEC)
        guard fd >= 0 else { throw GuestWaitReason.diskCapacityUnknown }
        defer { close(fd) }
        var info = statfs()
        guard fstatfs(fd, &info) == 0, info.f_bsize > 0, info.f_flags & UInt32(MNT_RDONLY) == 0 else {
            throw GuestWaitReason.diskCapacityUnknown
        }
        // f_bavail excludes blocks reserved for privileged writers.
        let (free, overflow) = info.f_bavail.multipliedReportingOverflow(by: UInt64(info.f_bsize))
        guard !overflow else { throw GuestWaitReason.diskCapacityUnknown }
        let (device, type) = info.f_fsid.val
        let id = UInt64(UInt32(bitPattern: device)) << 32 | UInt64(UInt32(bitPattern: type))
        return Self(id: id, free: free)
    }
}

private extension UInt64 {
    func addingDiskBytes(_ other: UInt64) throws -> UInt64 {
        let (bytes, overflow) = addingReportingOverflow(other)
        guard !overflow else { throw GuestWaitReason.diskCapacityUnknown }
        return bytes
    }
}
