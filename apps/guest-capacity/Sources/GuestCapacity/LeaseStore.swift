import Darwin
import Foundation

private func systemFailure(_ operation: String, code: Int32 = errno) -> NSError {
    NSError(domain: NSPOSIXErrorDomain, code: Int(code),
            userInfo: [NSLocalizedDescriptionKey: "\(operation): \(String(cString: strerror(code)))"])
}

private final class LockedFile {
    let fd: Int32

    init(_ url: URL, create: Bool, exclusive: Bool = false) throws {
        let flags = O_RDWR | O_NOFOLLOW | O_CLOEXEC | (create ? O_CREAT : 0) | (exclusive ? O_EXCL : 0)
        fd = open(url.path, flags, 0o600)
        guard fd >= 0 else { throw systemFailure("open lease file") }
    }

    func lock(wait: Bool) throws -> Bool {
        while flock(fd, wait ? LOCK_EX : LOCK_EX | LOCK_NB) < 0 {
            let code = errno
            if code == EINTR { continue }
            if !wait && code == EWOULDBLOCK { return false }
            throw systemFailure("lock lease file", code: code)
        }
        return true
    }

    deinit { close(fd) }
}

/// The helper owns this handle from before install/start until the VM stops.
/// Dropping it, including on process exit, returns both memory and the guest slot.
public final class GuestLease {
    public let reservation: GuestReservation
    private let lock: LockedFile

    fileprivate init(_ reservation: GuestReservation, lock: LockedFile) {
        self.reservation = reservation
        self.lock = lock
    }
}

public struct GuestLeaseStore {
    private let directory: URL
    private let headroom: UInt64

    /// All guest helpers for the host user must use the same private directory.
    public init(directory: URL, headroomBytes: UInt64) throws {
        guard headroomBytes > 0 else { throw CocoaError(.validationMissingMandatoryProperty) }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                               attributes: [.posixPermissions: 0o700])
        var st = stat()
        guard lstat(directory.path, &st) == 0 else { throw systemFailure("inspect lease directory") }
        guard st.st_mode & S_IFMT == S_IFDIR, st.st_uid == geteuid(), st.st_mode & 0o077 == 0 else {
            throw CocoaError(.fileReadNoPermission)
        }
        self.directory = directory
        headroom = headroomBytes
    }

    /// Advisory only. Binding admission samples again under the same ledger lock.
    public func preflight(_ plan: GuestDiskPlan) throws -> GuestDiskReadiness {
        try withReservations { active in try plan.assess(active: active).readiness }
    }

    /// Samples host capacity inside the admission lock. A failed sample or unreadable
    /// live lease aborts admission. Busy lease files become reclaimable on helper exit.
    public func reserve(_ request: GuestRequest, candidates: [GuestCandidate],
                        sample: () throws -> HostCapacity) throws -> GuestLease {
        guard !request.sessionID.isEmpty,
              candidates.allSatisfy({ !$0.guestID.isEmpty && $0.memoryBytes > 0 }) else {
            throw CocoaError(.validationMissingMandatoryProperty)
        }
        return try withReservations { active in
            let reservation = try Admission.select(request, candidates: candidates, active: active,
                                                   host: sample(), headroom: headroom)
            let url = directory.appendingPathComponent(reservation.leaseID.uuidString + ".lease")
            let file = try LockedFile(url, create: true, exclusive: true)
            _ = try file.lock(wait: true)
            let handle = FileHandle(fileDescriptor: file.fd, closeOnDealloc: false)
            try handle.write(contentsOf: JSONEncoder().encode(reservation))
            return GuestLease(reservation, lock: file)
        }
    }

    private func withReservations<T>(_ body: ([GuestReservation]) throws -> T) throws -> T {
        let gate = try LockedFile(directory.appendingPathComponent("admission.lock"), create: true)
        _ = try gate.lock(wait: true)
        return try withExtendedLifetime(gate) {
            var active: [GuestReservation] = []
            for url in try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
                where url.pathExtension == "lease" {
                let file = try LockedFile(url, create: false)
                if try file.lock(wait: false) {
                    // A Mac helper killed before teardown can leave its running marker behind.
                    let marker = url.deletingPathExtension().appendingPathExtension("running")
                    _ = unlink(marker.path)
                    try FileManager.default.removeItem(at: url)
                } else {
                    active.append(try JSONDecoder().decode(GuestReservation.self, from: Data(contentsOf: url)))
                }
            }
            return try body(active)
        }
    }
}
