import Foundation

extension GuestWaitReason: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .sessionBusy: return "This session already holds a guest reservation."
        case .noCompatibleGuest: return "Waiting for a guest with the required operating system and tools."
        case .guestBusy: return "Waiting for a compatible guest to become idle."
        case .macSlotsFull: return "Waiting for a macOS guest slot on this host."
        case .macCapacityUnknown: return "Waiting for the host's macOS guest count."
        case let .memory(requiredBytes, availableBytes):
            return "Waiting for host memory. The guest needs \(requiredBytes) bytes and \(availableBytes) bytes are available after reservations and headroom."
        }
    }
}
