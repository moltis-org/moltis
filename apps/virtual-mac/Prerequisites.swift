import Darwin
import Foundation
import GuestCapacity
import Virtualization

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

// An advisory status never authorizes installation. Re-open and validate on
// every install, and reject replacement while Virtualization loads the image.
private struct FileIdentity: Equatable {
    let device: dev_t
    let inode: ino_t
    let size: off_t
    let seconds: Int
    let nanos: Int

    init?(_ url: URL) {
        guard url.isFileURL, url.pathExtension.lowercased() == "ipsw" else { return nil }
        let fd = open(url.path, O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var info = stat()
        var volume = statfs()
        guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_size > 0,
              fstatfs(fd, &volume) == 0, volume.f_flags & UInt32(MNT_LOCAL) != 0 else { return nil }
        device = info.st_dev
        inode = info.st_ino
        size = info.st_size
        seconds = info.st_ctimespec.tv_sec
        nanos = info.st_ctimespec.tv_nsec
    }
}

struct ValidatedRestore {
    let url: URL
    let requirements: VZMacOSConfigurationRequirements
    private let identity: FileIdentity

    var unchanged: Bool { FileIdentity(url) == identity }

    static func inspect(_ url: URL?, resources: Resources,
                        completion: @escaping (Result<ValidatedRestore, HelperError>) -> Void) {
        guard let url, let identity = FileIdentity(url) else {
            completion(.failure(HelperError("Stage a readable local macOS restore.ipsw file.")))
            return
        }
        // Both callbacks are serialized on the main queue. A late load after
        // the control socket deadline must never start an unattended install.
        var pending = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) {
            guard pending else { return }
            pending = false
            completion(.failure(HelperError("Local restore image validation timed out.")))
        }
        VZMacOSRestoreImage.load(from: url) { result in
            DispatchQueue.main.async {
                guard pending else { return }
                pending = false
                guard let image = try? result.get(), image.isSupported, VZVirtualMachine.isSupported,
                      resources.cpus <= VZVirtualMachineConfiguration.maximumAllowedCPUCount,
                      resources.memory <= VZVirtualMachineConfiguration.maximumAllowedMemorySize,
                      let requirements = image.mostFeaturefulSupportedConfiguration,
                      requirements.hardwareModel.isSupported,
                      resources.cpus >= requirements.minimumSupportedCPUCount,
                      resources.memory >= requirements.minimumSupportedMemorySize,
                      FileIdentity(url) == identity else {
                    completion(.failure(HelperError("Use a valid macOS IPSW compatible with this host and guest profile.")))
                    return
                }
                completion(.success(Self(url: url, requirements: requirements, identity: identity)))
            }
        }
    }
}
