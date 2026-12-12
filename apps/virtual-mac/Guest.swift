import CryptoKit
import Foundation
import Virtualization

struct Resources {
    let cpus: Int
    let memory: UInt64
    let disk: UInt64
}

struct GuestBundle {
    let folder: URL

    private func file(_ name: String) -> URL { folder.appendingPathComponent(name) }

    func prepare(for requirements: VZMacOSConfigurationRequirements, resources: Resources) throws {
        guard resources.cpus >= requirements.minimumSupportedCPUCount,
              resources.memory >= requirements.minimumSupportedMemorySize else {
            throw HelperError("Restore image requires at least \(requirements.minimumSupportedCPUCount) CPUs and \(requirements.minimumSupportedMemorySize) bytes of RAM")
        }
        let fm = FileManager.default
        try fm.createDirectory(at: folder, withIntermediateDirectories: false)
        let model = requirements.hardwareModel
        try model.dataRepresentation.write(to: file("hardware.bin"))
        try VZMacMachineIdentifier().dataRepresentation.write(to: file("identity.bin"))
        _ = try VZMacAuxiliaryStorage(creatingStorageAt: file("auxiliary.bin"), hardwareModel: model, options: [])
        let disk = file("disk.img")
        guard fm.createFile(atPath: disk.path, contents: nil) else { throw HelperError("Cannot create guest disk") }
        let handle = try FileHandle(forWritingTo: disk)
        defer { try? handle.close() }
        try handle.truncate(atOffset: resources.disk)
    }

    func machine(resources: Resources, installer: VZUSBMassStorageDeviceConfiguration? = nil) throws -> VZVirtualMachine {
        let identity = try Data(contentsOf: file("identity.bin"))
        guard let identifier = VZMacMachineIdentifier(dataRepresentation: identity),
              let model = try VZMacHardwareModel(dataRepresentation: Data(contentsOf: file("hardware.bin"))),
              model.isSupported else { throw HelperError("Unsupported guest identity or hardware model") }
        let platform = VZMacPlatformConfiguration()
        platform.machineIdentifier = identifier
        platform.hardwareModel = model
        platform.auxiliaryStorage = VZMacAuxiliaryStorage(contentsOf: file("auxiliary.bin"))
        let config = VZVirtualMachineConfiguration()
        config.platform = platform
        config.bootLoader = VZMacOSBootLoader()
        config.cpuCount = resources.cpus
        config.memorySize = resources.memory
        let disk = try VZDiskImageStorageDeviceAttachment(url: file("disk.img"), readOnly: false)
        var storage: [VZStorageDeviceConfiguration] = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
        if let installer { storage.append(installer) }
        config.storageDevices = storage
        let graphics = VZMacGraphicsDeviceConfiguration()
        graphics.displays = [VZMacGraphicsDisplayConfiguration(widthInPixels: 1920, heightInPixels: 1200, pixelsPerInch: 144)]
        config.graphicsDevices = [graphics]
        config.keyboards = [VZUSBKeyboardConfiguration()]
        config.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]
        config.socketDevices = [VZVirtioSocketDeviceConfiguration()]
        let network = VZVirtioNetworkDeviceConfiguration()
        network.attachment = VZNATNetworkDeviceAttachment()
        var mac = Array(SHA256.hash(data: identity).prefix(6))
        mac[0] = (mac[0] | 2) & 0xfe
        guard let address = VZMACAddress(string: mac.map { String(format: "%02x", $0) }.joined(separator: ":")) else {
            throw HelperError("Invalid guest MAC address")
        }
        network.macAddress = address
        config.networkDevices = [network]
        try config.validate()
        return VZVirtualMachine(configuration: config)
    }
}
