import Foundation

extension GuestWaitReason: LocalizedError, CustomStringConvertible {
    /// Stable values for the supervisor's waitReason field.
    public var code: String {
        switch self {
        case .sessionBusy: return "sessionBusy"
        case .noCompatibleGuest: return "noCompatibleGuest"
        case .guestBusy: return "guestBusy"
        case .macSlotsFull: return "macSlotsFull"
        case .macCapacityUnknown: return "macCapacityUnknown"
        case .memory: return "memory"
        case .disk: return "disk"
        case .diskCapacityUnknown: return "diskCapacityUnknown"
        }
    }

    /// Safe for callers without permission to inspect host capacity.
    public func message(for request: GuestRequest) -> String {
        guard self == .noCompatibleGuest else { return description }
        if request.requiresMac || request.requiredCapabilities.contains("macOS") {
            return "This task requires macOS. Wait for a Mac guest slot."
        }
        if !request.requiredCapabilities.isDisjoint(with: ["browser", "input"]) {
            return "Select a guest with verified browser and guest-agent control, or wait for a Mac."
        }
        return "Prepare a Linux EFI bundle and run its inventory probe to verify the requested tools."
    }

    public var errorDescription: String? { description }

    // Keep interpolation and localized errors independent of the associated byte counts.
    public var description: String {
        switch self {
        case .sessionBusy: return "Reconnect to this session's guest or stop it before starting another."
        case .noCompatibleGuest: return "Waiting for a guest with the required operating system and tools."
        case .guestBusy: return "Wait for this guest to stop or select another compatible guest."
        case .macSlotsFull: return "Waiting for a macOS guest slot on this host."
        case .macCapacityUnknown: return "Waiting for the host's macOS guest count."
        case .diskCapacityUnknown:
            return "Cannot verify host disk space. Check the guest and staging volumes and retry."
        case .disk:
            return "Waiting for disk space. Retry later or ask an administrator to free space."
        case .memory:
            return "Waiting for memory. Retry later or select a smaller guest."
        }
    }

    /// Includes host capacity and other guests' aggregate reservations.
    /// The caller must verify administrator access before returning this diagnostic.
    public func adminMessage(for request: GuestRequest) -> String {
        switch self {
        case let .disk(status):
            var parts: [String] = []
            if status.guestBytes > 0 { parts.append("\(diskSize(status.guestBytes)) for thin guest disk growth") }
            if status.restoreBytes > 0 { parts.append("\(diskSize(status.restoreBytes)) for restore media") }
            if status.stagingBytes > 0 { parts.append("\(diskSize(status.stagingBytes)) for temporary staging") }
            let action = status.reservedBytes == 0 ? "." : " or wait for disk reservations to end."
            return "Free \(diskSize(status.shortfallBytes)) more on the host\(action) " +
                "Need \(diskSize(status.requiredBytes)) (\(parts.joined(separator: ", "))). " +
                "\(diskSize(status.availableBytes)) available after \(diskSize(status.reservedBytes)) reserved."
        case let .memory(requiredBytes, availableBytes):
            return "Waiting for host memory. The guest needs \(requiredBytes) bytes and \(availableBytes) bytes are available after reservations and headroom."
        default:
            return message(for: request)
        }
    }
}

private func diskSize(_ bytes: UInt64) -> String {
    guard let amount = Int64(exactly: bytes) else { return "\(bytes) bytes" }
    return ByteCountFormatter.string(fromByteCount: amount, countStyle: .file)
}
