import Foundation
import GuestCapacity
import Virtualization

private enum Phase: String, Encodable {
    case stopped, installing, starting, running, stopping, failed, waitingForMacSlot
}

private struct Status: Encodable {
    let supervisorID: UUID?
    let restoreReady: Bool?
    let restoreError: String?
    let diskReadiness: GuestDiskReadiness?
    let bootID: UUID?
    let phase: Phase
    let installed: Bool
    let installerAttached: Bool
    let setupOpen: Bool
    let installationProgress: Double?
    let lastError: String?
    let requestError: String?
    let leaseID: UUID?
    let owner: ControlOwner?
    let generation: UUID?
    let waitReason: String?
}

// All lifecycle requests and VZ callbacks are serialized on the main queue.
final class Supervisor: NSObject, VZVirtualMachineDelegate {
    private let id: UUID?
    let session: GuestSession
    private let guest: GuestBundle
    private let staging: GuestBundle
    private let resources: Resources
    private let restoreImage: URL?
    private var phase = Phase.stopped
    private var bootID: UUID?
    private var failure: String?
    private var vm: VZVirtualMachine?
    private var installer: VZMacOSInstaller?
    private var poweringOff = false
    private var console: SetupConsole?
    private var installerAttached = false

    init(root: URL, resources: Resources, restoreImage: URL?, id: UUID?) throws {
        self.id = id
        session = try GuestSession(root: root, memory: resources.memory)
        guest = GuestBundle(folder: root.appendingPathComponent("guest"))
        staging = GuestBundle(folder: root.appendingPathComponent("guest.installing"))
        self.resources = resources
        self.restoreImage = restoreImage
    }

    private var installed: Bool { FileManager.default.fileExists(atPath: guest.folder.path) }

    private var inputUncertain = false

    func dispatch(_ command: String, reply: @escaping (Data) -> Void) {
        let decoded = try? JSONDecoder().decode(SessionCommand.self, from: Data(command.utf8))
        let action = decoded?.action ?? command
        if (action == "status" || action == "install"), idle, !installed,
           (decoded?.session == session.id || (!session.managed && decoded == nil)) {
            ValidatedRestore.inspect(restoreImage, resources: resources) { result in
                reply(self.handle(action, request: decoded, restore: result))
            }
            return
        }
        guard let request = decoded,
              ["agentInput", "humanInput", "observe", "agentTool"].contains(action) else {
            reply(handle(action, request: decoded))
            return
        }
        do {
            guard request.session == session.id, phase == .running, let vm,
                  let device = vm.socketDevices.first as? VZVirtioSocketDevice,
                  let input = request.input else { throw HelperError("Session guest unavailable") }
            guard console == nil || (request.action == "observe" && input.op == .hello) else {
                throw HelperError("Local guest setup is private")
            }
            // The guest emits Unicode key events individually. Bound each batch so
            // typing can finish within the acknowledgement deadline.
            if input.op == .type, let text = input.text, text.count > 512 {
                throw HelperError("Send at most 512 characters per input")
            }
            let mutating = ![.screenshot, .hello].contains(input.op)
            if request.action == "agentTool" {
                guard let id, let bootID, let leaseID = session.lease?.reservation.leaseID,
                      ToolBinding(supervisorID: id, bootID: bootID, leaseID: leaseID, generation: session.generation)
                        .permits(request, owner: session.owner, uncertain: inputUncertain)
                else { throw HelperError("Guest tool authorization expired") }
            } else if request.action != "observe" {
                let required: ControlOwner = request.action == "humanInput" ? .human : .agent
                guard !inputUncertain, session.owner == required, request.generation == session.generation,
                      mutating else { throw HelperError("Guest input ownership changed") }
            } else {
                guard !mutating else { throw HelperError("Invalid observation") }
            }
            GuestAgentExchange().run(device: device, input: input) { result, sent in
                switch result {
                case .success(let data): reply(data)
                case .failure(let error):
                    if mutating && sent && self.vm === vm { self.inputUncertain = true }
                    reply(self.errorReply(error))
                }
            }
        } catch { reply(errorReply(error)) }
    }

    private func errorReply(_ error: Error) -> Data {
        (try? JSONEncoder().encode(["requestError": error.localizedDescription])) ?? Data()
    }

    private func handle(_ action: String, request: SessionCommand?,
                        restore: Result<ValidatedRestore, HelperError>? = nil) -> Data {
        var disk: GuestDiskReadiness?
        var restoreError: String?
        if case let .failure(error) = restore { restoreError = error.message }
        var requestError: String?
        var waitReason: String?
        do {
            if session.managed || request != nil {
                guard request?.session == session.id else {
                    return Data(#"{"requestError":"Guest belongs to a different session"}"#.utf8)
                }
            }
            if let expected = request?.generation, ["shutdown", "poweroff", "cancelInstall"].contains(action) {
                guard session.lease != nil, session.generation == expected else {
                    throw HelperError("Stale guest control generation")
                }
            }
            switch action {
            case "status":
                if idle {
                    do { disk = try session.readiness(for: installed ? .boot : .install) }
                    catch { throw GuestWaitReason.diskCapacityUnknown }
                    if let disk, !disk.ready { waitReason = GuestWaitReason.disk(disk).code }
                }
            case "install":
                guard !installed else { throw HelperError("Guest already installed") }
                try requireIdle()
                guard let restore else { throw HelperError("Missing restore validation") }
                let media = try restore.get()
                try session.reserve(.install)
                phase = .installing
                failure = nil
                do { try install(media) } catch { fail(error) }
            case "cancelInstall":
                guard phase == .installing, let installer else { throw HelperError("No active restore to cancel") }
                installer.progress.cancel()
            case "boot":
                try requireIdle()
                guard installed else { throw HelperError("Install the guest before booting") }
                try session.reserve(.boot)
                let machine: VZVirtualMachine
                do {
                    let media = try InstallerMedia.device()
                    machine = try guest.machine(resources: resources, installer: media)
                    installerAttached = media != nil
                } catch { session.release(); throw error }
                inputUncertain = false
                bootID = UUID()
                vm = machine
                phase = .starting
                failure = nil
                machine.delegate = self
                machine.start { result in
                    switch result {
                    case .success:
                        self.phase = .running
                        // Failure to publish this marker only makes the capacity count conservative.
                        try? self.session.lease?.markRunning()
                    case .failure(let error): self.fail(error)
                    }
                }
            case "setup":
                // Only a local helper client can request a window. There is no
                // remote gateway method that can surface UI on the host.
                guard phase == .running, let vm, installerAttached else {
                    throw HelperError("Boot a virtual Mac with Moltis Guest Agent media first")
                }
                guard console == nil, !inputUncertain, session.owner == .human,
                      request?.generation == session.generation else {
                    throw HelperError("Take control before opening local guest setup")
                }
                session.rotateGeneration()
                let window = SetupConsole { [weak self] in
                    self?.console = nil
                    self?.session.rotateGeneration()
                }
                console = window
                window.show(machine: vm)
            case "takeControl", "returnControl":
                guard console == nil else { throw HelperError("Close local guest setup before transferring control") }
                guard phase == .running else { throw HelperError("Guest is not running") }
                guard !inputUncertain else { throw HelperError("Previous input was not acknowledged; restart the guest before transfer") }
                try session.transfer(to: request?.action == "takeControl" ? .human : .agent, expected: request?.generation)
            case "shutdown":
                guard phase == .running, let vm else { throw HelperError("Guest is not running") }
                try vm.requestStop()
                phase = .stopping
            case "poweroff":
                // Explicit recovery if a guest never responds to its power button.
                guard [.running, .stopping].contains(phase), let machine = vm,
                      !poweringOff, machine.canStop else { throw HelperError("Cannot power off guest now") }
                poweringOff = true
                machine.stop { error in
                    self.poweringOff = false
                    guard self.vm === machine else { return }
                    if let error {
                        self.failure = error.localizedDescription
                        self.phase = machine.state == .running ? .running : .stopping
                    } else {
                        self.guestDidStop(machine)
                    }
                }
                phase = .stopping
            default: throw HelperError("Unknown supervisor command")
            }
        } catch let reason as GuestWaitReason {
            waitReason = reason.code
            requestError = reason.message(for: session.request)
            if case let .disk(status) = reason { disk = status }
        } catch { requestError = error.localizedDescription }
        let ready = idle && action == "status" ? (restore != nil && restoreError == nil) : nil
        let status = Status(supervisorID: id, restoreReady: ready,
                            restoreError: restoreError, diskReadiness: disk,
                            bootID: bootID, phase: phase, installed: installed,
                            installerAttached: installerAttached, setupOpen: console != nil,
                            installationProgress: installer?.progress.fractionCompleted,
                            lastError: failure, requestError: requestError,
                            leaseID: session.lease?.reservation.leaseID, owner: session.lease == nil ? nil : session.owner,
                            generation: session.lease == nil ? nil : session.generation, waitReason: waitReason)
        do { return try JSONEncoder().encode(status) }
        catch { return Data(#"{"requestError":"Unable to encode supervisor state"}"#.utf8) }
    }

    private var idle: Bool { [.stopped, .failed, .waitingForMacSlot].contains(phase) }

    private func requireIdle() throws {
        guard idle else {
            throw HelperError("Guest is \(phase.rawValue)")
        }
    }

    private func install(_ media: ValidatedRestore) throws {
        guard media.unchanged else { throw HelperError("Restore image changed during admission") }
        let fm = FileManager.default
        // The final directory only appears after a successful install. A retry
        // can discard the previous incomplete installation without touching it.
        if fm.fileExists(atPath: staging.folder.path) { try fm.removeItem(at: staging.folder) }
        try staging.prepare(for: media.requirements, resources: resources)
        let machine = try staging.machine(resources: resources)
        vm = machine
        let installer = VZMacOSInstaller(virtualMachine: machine, restoringFromImageAt: media.url)
        self.installer = installer
        installer.install { result in
            self.installer = nil
            self.vm = nil
            self.session.release()
            do {
                try result.get()
                try fm.moveItem(at: self.staging.folder, to: self.guest.folder)
                self.phase = .stopped
            } catch { self.fail(error) }
        }
    }

    private func fail(_ error: Error) {
        console?.close()
        installerAttached = false
        let nsError = error as NSError
        phase = nsError.domain == VZErrorDomain && nsError.code == VZError.virtualMachineLimitExceeded.rawValue
            ? .waitingForMacSlot : .failed
        failure = error.localizedDescription
        session.release()
        vm = nil
        installer = nil
        bootID = nil
    }

    func guestDidStop(_ virtualMachine: VZVirtualMachine) {
        guard virtualMachine === vm else { return }
        console?.close()
        installerAttached = false
        phase = .stopped
        session.release()
        vm = nil
        bootID = nil
    }

    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        guard virtualMachine === vm else { return }
        fail(error)
    }
}
