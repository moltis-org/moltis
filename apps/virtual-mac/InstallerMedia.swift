import Foundation
import Virtualization

enum InstallerMedia {
    static func device() throws -> VZUSBMassStorageDeviceConfiguration? {
        guard let executable = Bundle.main.executableURL else { return nil }
        let url = executable.deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Resources/MoltisGuestAgent.img")
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        let disk = try VZDiskImageStorageDeviceAttachment(url: url, readOnly: true)
        return VZUSBMassStorageDeviceConfiguration(attachment: disk)
    }
}
