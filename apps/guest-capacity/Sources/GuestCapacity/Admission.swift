import Foundation

public enum GuestOS: String, Codable {
    case linux, macOS
}

/// An installed guest and the capabilities verified for its image.
/// List candidates in preference order. A Mac requirement is independent of its tools.
public struct GuestCandidate: Codable {
    public let guestID: String
    public let os: GuestOS
    public let capabilities: Set<String>
    public let memoryBytes: UInt64
    public let disk: GuestDiskPlan?

    public init(guestID: String, os: GuestOS, capabilities: Set<String>, memoryBytes: UInt64,
                disk: GuestDiskPlan? = nil) {
        self.guestID = guestID
        self.os = os
        self.capabilities = capabilities
        self.memoryBytes = memoryBytes
        self.disk = disk
    }
}

public struct GuestRequest: Codable {
    public let sessionID: String
    public let requiresMac: Bool
    public let requiredCapabilities: Set<String>

    public init(sessionID: String, requiresMac: Bool, requiredCapabilities: Set<String>) {
        self.sessionID = sessionID
        self.requiresMac = requiresMac
        self.requiredCapabilities = requiredCapabilities
    }
}

public struct HostCapacity {
    /// External Mac guests only. An unknown count closes Mac admission.
    public let externalMacGuests: Int?
    public let availableBytes: UInt64

    public init(externalMacGuests: Int?, availableBytes: UInt64) {
        self.externalMacGuests = externalMacGuests
        self.availableBytes = availableBytes
    }
}

public enum GuestWaitReason: Equatable, Error {
    case sessionBusy
    case noCompatibleGuest
    case guestBusy
    case macSlotsFull
    case macCapacityUnknown
    case memory(requiredBytes: UInt64, availableBytes: UInt64)
    case disk(GuestDiskReadiness)
    case diskCapacityUnknown
}

public struct GuestReservation: Codable {
    public let leaseID: UUID
    public let request: GuestRequest
    public let guest: GuestCandidate
    let diskCharges: [DiskCharge]?
}

enum Admission {
    static func select(_ request: GuestRequest, candidates: [GuestCandidate],
                       active: [GuestReservation], host: HostCapacity,
                       headroom: UInt64) throws -> GuestReservation {
        guard !active.contains(where: { $0.request.sessionID == request.sessionID }) else {
            throw GuestWaitReason.sessionBusy
        }

        // Charge the full configured allocation even for newly booted guests. The host
        // estimate can already reflect some resident pages, but guests may grow later.
        var remaining = host.availableBytes - min(host.availableBytes, headroom)
        for reservation in active {
            remaining -= min(remaining, reservation.guest.memoryBytes)
        }

        let macCount = active.filter { $0.guest.os == .macOS }.count
        var firstReason: GuestWaitReason?
        var diskWait: GuestWaitReason?
        var smallestMemoryRequest: UInt64?
        for guest in candidates where (!request.requiresMac || guest.os == .macOS)
            && request.requiredCapabilities.isSubset(of: guest.capabilities) {
            let reason: GuestWaitReason
            if active.contains(where: { $0.guest.guestID == guest.guestID }) {
                reason = .guestBusy
            } else if guest.os == .macOS, host.externalMacGuests == nil {
                reason = .macCapacityUnknown
            } else if guest.os == .macOS, let external = host.externalMacGuests,
                      external < 0 || external >= 2 - min(2, macCount) {
                reason = .macSlotsFull
            } else if guest.memoryBytes > remaining {
                reason = .memory(requiredBytes: guest.memoryBytes, availableBytes: remaining)
            } else {
                do {
                    let assessment = try guest.disk?.assess(active: active)
                    if let status = assessment?.readiness, !status.ready {
                        // Prefer a measurable wait and the least cleanup among eligible guests.
                        if case let .disk(previous) = diskWait, previous.shortfallBytes <= status.shortfallBytes {
                            continue
                        }
                        diskWait = .disk(status)
                        continue
                    }
                    return GuestReservation(leaseID: UUID(), request: request, guest: guest,
                                            diskCharges: assessment?.charges)
                } catch GuestWaitReason.diskCapacityUnknown {
                    if diskWait == nil { diskWait = .diskCapacityUnknown }
                    continue
                }
            }
            // RAM is actionable when a compatible, idle guest could otherwise start.
            if case let .memory(required, _) = reason {
                smallestMemoryRequest = min(smallestMemoryRequest ?? required, required)
            } else if firstReason == nil {
                firstReason = reason
            }
        }
        if let diskWait { throw diskWait }
        if let smallestMemoryRequest {
            throw GuestWaitReason.memory(requiredBytes: smallestMemoryRequest, availableBytes: remaining)
        }
        throw firstReason ?? GuestWaitReason.noCompatibleGuest
    }
}
