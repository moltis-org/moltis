import Foundation
import Virtualization

/// Boots an installed Linux EFI bundle (Disk.img, MachineIdentifier and NVRAM).
/// The canonical bundle path identifies the guest across supervisor processes.
public struct LinuxGuest {
    public let bundle: URL
    public let candidate: GuestCandidate
    public let cpuCount: Int

    public init(bundle: URL, cpuCount: Int, memoryBytes: UInt64, capabilities: Set<String>,
                diskGrowthBytes: UInt64? = nil) {
        self.bundle = bundle.standardizedFileURL.resolvingSymlinksInPath()
        self.cpuCount = cpuCount
        let destination = self.bundle
        candidate = GuestCandidate(guestID: destination.path, os: .linux,
                                   capabilities: capabilities, memoryBytes: memoryBytes,
                                   disk: diskGrowthBytes.map { GuestDiskPlan(destination: destination, guestBytes: $0) })
    }

    /// Keep the lease in the supervisor while VZ is starting, running or stopping.
    /// Configuration failures unwind the lease before reaching the caller.
    @MainActor
    public func prepare(_ request: GuestRequest, using store: GuestLeaseStore) throws -> (GuestLease, VZVirtualMachine) {
        let lease = try store.reserve(request, candidates: [candidate]) {
            try HostCapacity.read(externalMacGuests: nil)
        }
        return (lease, try machine(for: lease))
    }

    /// Use this entry point after reserving from a mixed Mac/Linux catalog.
    @MainActor
    public func machine(for lease: GuestLease) throws -> VZVirtualMachine {
        let configuration = try configuration(for: lease)
        try configuration.validate()
        return VZVirtualMachine(configuration: configuration)
    }

    @MainActor
    func configuration(for lease: GuestLease?) throws -> VZVirtualMachineConfiguration {
        // Offline inspection can attach the disk read-only before a boot window is available.
        if let lease {
            let selected = lease.reservation.guest
            guard selected.os == .linux, selected.guestID == candidate.guestID,
                  selected.memoryBytes == candidate.memoryBytes,
                  selected.disk == candidate.disk,
                  lease.reservation.request.requiredCapabilities.isSubset(of: candidate.capabilities) else {
                throw CocoaError(.validationMissingMandatoryProperty)
            }
        }
        let configuration = VZVirtualMachineConfiguration()
        configuration.cpuCount = cpuCount
        configuration.memorySize = candidate.memoryBytes
        let identifier = try Data(contentsOf: artifact("MachineIdentifier"))
        guard let machineID = VZGenericMachineIdentifier(dataRepresentation: identifier) else {
            throw CocoaError(.fileReadCorruptFile)
        }
        let platform = VZGenericPlatformConfiguration()
        platform.machineIdentifier = machineID
        configuration.platform = platform
        let boot = VZEFIBootLoader()
        boot.variableStore = VZEFIVariableStore(url: try artifact("NVRAM"))
        configuration.bootLoader = boot
        let disk = try VZDiskImageStorageDeviceAttachment(url: artifact("Disk.img"), readOnly: lease == nil)
        configuration.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        let network = VZVirtioNetworkDeviceConfiguration()
        network.attachment = VZNATNetworkDeviceAttachment()
        configuration.networkDevices = [network]
        let graphics = VZVirtioGraphicsDeviceConfiguration()
        graphics.scanouts = [VZVirtioGraphicsScanoutConfiguration(widthInPixels: 1440, heightInPixels: 900)]
        configuration.graphicsDevices = [graphics]
        configuration.keyboards = [VZUSBKeyboardConfiguration()]
        configuration.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        configuration.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
        configuration.socketDevices = [VZVirtioSocketDeviceConfiguration()]
        return configuration
    }

    private func artifact(_ name: String) throws -> URL {
        let url = bundle.appendingPathComponent(name)
        let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
        guard attributes[.type] as? FileAttributeType == .typeRegular else {
            throw CocoaError(.fileReadInvalidFileName)
        }
        return url
    }
}
