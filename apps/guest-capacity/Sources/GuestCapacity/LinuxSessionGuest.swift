import Foundation
import Virtualization

/// The supervisor chooses a private bundle and supplies its authenticated session's request.
public struct LinuxSessionGuest {
    private let bundle: URL
    private let cpuCount: Int
    private let memoryBytes: UInt64
    private let diskGrowthBytes: UInt64?

    public init(bundle: URL, cpuCount: Int, memoryBytes: UInt64, diskGrowthBytes: UInt64? = nil) {
        self.bundle = bundle.standardizedFileURL.resolvingSymlinksInPath()
        self.cpuCount = cpuCount
        self.memoryBytes = memoryBytes
        self.diskGrowthBytes = diskGrowthBytes
    }

    /// Retain the returned lease through startup and shutdown, including client disconnects.
    public func reserve(_ request: GuestRequest, using store: GuestLeaseStore) throws -> GuestLease {
        let guest = try eligibleGuest(for: request)
        return try store.reserve(request, candidates: [guest.candidate]) {
            try HostCapacity.read(externalMacGuests: nil)
        }
    }

    /// Recheck evidence after admission in case the image changed before startup.
    @MainActor
    public func machine(for lease: GuestLease) throws -> VZVirtualMachine {
        let guest = try eligibleGuest(for: lease.reservation.request)
        return try guest.machine(for: lease)
    }

    private func eligibleGuest(for request: GuestRequest) throws -> LinuxGuest {
        guard !request.requiresMac,
              let tools = LinuxToolEvidence.available(in: bundle),
              request.requiredCapabilities.isSubset(of: tools) else {
            throw GuestWaitReason.noCompatibleGuest
        }
        return LinuxGuest(bundle: bundle, cpuCount: cpuCount, memoryBytes: memoryBytes,
                          capabilities: tools, diskGrowthBytes: diskGrowthBytes)
    }
}
