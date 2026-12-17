import Foundation
import GuestCapacity

enum ControlOwner: String, Codable { case agent, human }

extension GuestInput.Operation {
    var changesGuest: Bool {
        switch self {
        case .hello, .screenshot, .frame: return false
        case .click, .key, .type: return true
        }
    }
}

// The gateway captures this once when the user authorizes a turn. Compare it
// on the supervisor queue, after all earlier transfers have completed.
struct ToolBinding: Codable, Equatable {
    let supervisorID: UUID
    let bootID: UUID
    let leaseID: UUID
    let generation: UUID

    func permits(_ request: SessionCommand, owner: ControlOwner, uncertain: Bool) -> Bool {
        owner == .agent && !uncertain && request.binding == self
    }
}

struct SessionCommand: Codable {
    let session: String
    let action: String
    let generation: UUID?
    let input: GuestInput?
    var binding: ToolBinding?
}

extension GuestSession {
    func readiness(for operation: GuestOperation) throws -> GuestDiskReadiness {
        try store.preflight(operation.plan(root: root))
    }
}

final class GuestSession {
    let id: String
    let managed: Bool
    private let root: URL
    private let memory: UInt64
    var request: GuestRequest { GuestRequest(sessionID: id, requiresMac: true, requiredCapabilities: []) }
    private let store: GuestLeaseStore
    private(set) var lease: GuestLease?
    var control = GuestControl()
    var owner: ControlOwner { control.owner }
    var generation: UUID { control.generation }

    init(root: URL, host: MachineHost) throws {
        managed = host.session != nil
        id = host.session ?? root.path
        self.root = root
        memory = host.resources.memory
        store = try GuestLeaseStore(directory: host.ledger, headroomBytes: host.headroom)
    }

    func reserve(installing media: ValidatedRestore? = nil) throws {
        if let media, !media.unchanged { throw HelperError("Restore image changed before admission") }
        let request = GuestRequest(sessionID: id, requiresMac: true, requiredCapabilities: [])
        let operation: GuestOperation = media == nil ? .boot : .install
        let candidate = GuestCandidate(guestID: root.path, os: .macOS, capabilities: [],
                                       memoryBytes: memory, disk: try operation.plan(root: root))
        lease = try store.reserve(request, candidates: [candidate]) { running in
            // Apple launches an XPC process per VZ VM. As in Sheprd, count
            // all such processes conservatively when the guest OS is unknown.
            let ps = Process()
            ps.executableURL = URL(fileURLWithPath: "/bin/ps")
            ps.arguments = ["-axo", "comm="]
            let pipe = Pipe()
            ps.standardOutput = pipe
            try ps.run()
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            ps.waitUntilExit()
            guard ps.terminationStatus == 0, !data.isEmpty else { throw GuestWaitReason.macCapacityUnknown }
            let count = String(decoding: data, as: UTF8.self).split(separator: "\n").filter {
                $0.split(separator: "/").last == "com.apple.Virtualization.VirtualMachine"
            }.count
            return try HostCapacity.read(externalMacGuests: max(0, count - running))
        }
        control = GuestControl()
    }

    func release() {
        lease = nil
        control = GuestControl()
    }

    func transfer(to next: ControlOwner, expected: UUID?) throws {
        guard lease != nil else { throw HelperError("Stale guest control generation") }
        try control.transfer(to: next, expected: expected)
    }
}

// Main-queue state of a live lease. Setup is private even to the remote
// human controller. Closing the window never hands control back to an agent.
struct GuestControl {
    private(set) var owner = ControlOwner.agent
    private(set) var generation = UUID()
    private(set) var setupOpen = false
    private(set) var inputUncertain = false

    // A failed exchange after connecting may already have changed the guest.
    // Only a new lease may clear this state.
    mutating func recordExchangeFailure(operation: GuestInput.Operation, sent: Bool) {
        if sent && operation.changesGuest { inputUncertain = true }
    }

    private func requireAcknowledgedInput() throws {
        guard !inputUncertain else {
            throw HelperError("Previous input was not acknowledged. Stop and restart the guest.")
        }
    }

    mutating func openConsole(_ purpose: ConsolePurpose, media: Bool, expected: UUID?) throws {
        if purpose == .setup && !media {
            throw HelperError("Boot a virtual Mac with guest agent media first")
        }
        try requireAcknowledgedInput()
        guard !setupOpen, owner == .human, expected == generation else {
            throw HelperError("Take control before opening the private console")
        }
        setupOpen = true
        generation = UUID()
    }

    mutating func closeConsole() {
        guard setupOpen else { return }
        setupOpen = false
        generation = UUID()
    }

    func requirePreview(_ request: SessionCommand) throws {
        guard request.generation == generation, request.input == nil, request.binding == nil else {
            throw HelperError("Stale or invalid preview request")
        }
        try requireRemoteAccess(action: request.action, operation: .frame)
    }

    func requireRemoteAccess(action: String, operation: GuestInput.Operation) throws {
        if operation == .frame || action == "preview" {
            guard operation == .frame && action == "preview" && !setupOpen else {
                throw HelperError("Invalid preview")
            }
            return
        }
        if action != "observe" { try requireAcknowledgedInput() }
        guard !setupOpen || (action == "observe" && operation == .hello) else {
            throw HelperError("Local guest console is private")
        }
    }

    mutating func transfer(to next: ControlOwner, expected: UUID?) throws {
        try requireAcknowledgedInput()
        guard !setupOpen else { throw HelperError("Close the private console before transferring control") }
        guard expected == generation else { throw HelperError("Stale guest control generation") }
        if owner != next {
            owner = next
            generation = UUID()
        }
    }
}
