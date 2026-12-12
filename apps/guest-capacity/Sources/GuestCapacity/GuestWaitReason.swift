import Foundation

extension GuestWaitReason: LocalizedError {
    /// Stable values for the supervisor's waitReason field.
    public var code: String {
        switch self {
        case .sessionBusy: return "sessionBusy"
        case .noCompatibleGuest: return "noCompatibleGuest"
        case .guestBusy: return "guestBusy"
        case .macSlotsFull: return "macSlotsFull"
        case .macCapacityUnknown: return "macCapacityUnknown"
        case .memory: return "memory"
        }
    }

    /// Explain a Linux admission refusal without exposing host paths or other sessions.
    public func message(for request: GuestRequest) -> String {
        guard self == .noCompatibleGuest else { return localizedDescription }
        if request.requiresMac || request.requiredCapabilities.contains("macOS") {
            return "This task requires macOS. Wait for a Mac guest slot."
        }
        if !request.requiredCapabilities.isDisjoint(with: ["browser", "input"]) {
            return "Select a guest with verified browser and guest-agent control, or wait for a Mac."
        }
        return "Prepare a Linux EFI bundle and run its inventory probe to verify the requested tools."
    }

    public var errorDescription: String? {
        switch self {
        case .sessionBusy: return "Reconnect to this session's guest or stop it before starting another."
        case .noCompatibleGuest: return "Waiting for a guest with the required operating system and tools."
        case .guestBusy: return "Wait for this guest to stop or select another compatible guest."
        case .macSlotsFull: return "Waiting for a macOS guest slot on this host."
        case .macCapacityUnknown: return "Waiting for the host's macOS guest count."
        case let .memory(requiredBytes, availableBytes):
            return "Waiting for host memory. The guest needs \(requiredBytes) bytes and \(availableBytes) bytes are available after reservations and headroom."
        }
    }
}
