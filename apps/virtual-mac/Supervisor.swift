import Foundation
import GuestCapacity
import Virtualization

private enum Phase: String, Encodable {
    case stopped, installing, starting, running, stopping, failed, waitingForMacSlot
}

private struct Status: Encodable {
    let supervisorID: UUID?
    let bootID: UUID?
    let restoreReady: Bool?
    let restoreError: String?
    let phase: Phase
    let installed: Bool
    let installerAttached: Bool
    let privateConsole = true
    let watchFrames = true
    let setupOpen: Bool
    let inputUncertain: Bool
    let installationProgress: Double?
    let lastError: String?
    let requestError: String?
    let leaseID: UUID?
    let owner: ControlOwner?
    let diskReadiness: GuestDiskReadiness?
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

    private let host: MachineHost

    init(root: URL, host: MachineHost, id: UUID?) throws {
        self.host = host
        self.id = id
        session = try GuestSession(root: root, host: host)
        guest = GuestBundle(folder: root.appendingPathComponent("guest"))
        staging = GuestBundle(folder: root.appendingPathComponent("guest.installing"))
        self.resources = host.resources
        self.restoreImage = host.restore
    }

    private var installed: Bool { FileManager.default.fileExists(atPath: guest.folder.path) }

    func dispatch(_ command: String, reply: @escaping (Data) -> Void) {
        let decoded = try? JSONDecoder().decode(SessionCommand.self, from: Data(command.utf8))
        guard decoded?.session == session.id || (!session.managed && decoded == nil) else {
            reply(Data(#"{"requestError":"Guest belongs to a different session"}"#.utf8))
            return
        }
        let action = decoded?.action ?? command
        if (action == "status" || action == "install"), idle, !installed {
            ValidatedRestore.inspect(restoreImage, resources: resources) { result in
                reply(self.handle(action, request: decoded, restore: result))
            }
            return
        }
        guard let request = decoded,
              ["agentInput", "humanInput", "observe", "preview", "agentTool"].contains(action) else {
            reply(handle(action, request: decoded))
            return
        }
        do {
            guard phase == .running, let vm,
                  let device = vm.socketDevices.first as? VZVirtioSocketDevice,
                  let input = action == "preview" ? GuestInput.preview : request.input else { throw HelperError("Session guest unavailable") }
            if action == "preview" {
                try session.control.requirePreview(request)
            } else {
                try session.control.requireRemoteAccess(action: request.action, operation: input.op)
            }
            // The guest emits Unicode key events individually. Bound each batch so
            // typing can finish within the acknowledgement deadline.
            if input.op == .type, let text = input.text, text.count > 512 {
                throw HelperError("Send at most 512 characters per input")
            }
            if request.action == "agentTool" {
                guard let id, let bootID, let leaseID = session.lease?.reservation.leaseID,
                      ToolBinding(supervisorID: id, bootID: bootID, leaseID: leaseID, generation: session.generation)
                        .permits(request, owner: session.owner, uncertain: session.control.inputUncertain)
                else { throw HelperError("Guest tool authorization expired") }
            } else if request.action != "observe" && request.action != "preview" {
                let required: ControlOwner = request.action == "humanInput" ? .human : .agent
                guard session.owner == required, request.generation == session.generation,
                      input.op.changesGuest else { throw HelperError("Guest input ownership changed") }
            } else {
                guard !input.op.changesGuest else { throw HelperError("Invalid observation") }
            }
            GuestAgentExchange().run(device: device, input: input) { result, sent in
                switch result {
                case .success(let data): reply(data)
                case .failure(let error):
                    if self.vm === vm {
                        self.session.control.recordExchangeFailure(operation: input.op, sent: sent)
                    }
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
        var restoreError: String?
        if case let .failure(error) = restore { restoreError = error.message }
        var requestError: String?
        var diskWait: GuestWaitReason?
        var disk: GuestDiskReadiness?
        if action == "status", idle {
            do {
                disk = try session.readiness(for: installed ? .boot : .install)
                if let disk, !disk.ready { diskWait = .disk(disk) }
            } catch {
                diskWait = .diskCapacityUnknown
                requestError = GuestWaitReason.diskCapacityUnknown.adminMessage(for: session.request)
            }
        }
        var waitReason: String?
        do {
            if let expected = request?.generation, ["shutdown", "poweroff", "cancelInstall"].contains(action) {
                guard session.lease != nil, session.generation == expected else {
                    throw HelperError("Stale guest control generation")
                }
            }
            switch action {
            case "status": break
            case "install":
                guard !installed else { throw HelperError("Guest already installed") }
                try requireIdle()
                guard let restore else { throw HelperError("Missing restore validation") }
                let media = try restore.get()
                try session.reserve(installing: media)
                phase = .installing
                failure = nil
                do { try install(media) } catch { fail(error) }
            case "cancelInstall":
                guard phase == .installing, let installer else { throw HelperError("No active restore to cancel") }
                installer.progress.cancel()
            case "boot":
                try requireIdle()
                guard installed else { throw HelperError("Install the guest before booting") }
                try session.reserve()
                let machine: VZVirtualMachine
                do {
                    let media = try host.media()
                    machine = try guest.machine(resources: resources, installer: media)
                    installerAttached = media != nil
                } catch { session.release(); throw error }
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
            case "setup", "console":
                // Only a local helper client can request a window. There is no
                // remote gateway method that can surface UI on the host.
                guard phase == .running, let vm else { throw HelperError("Guest is not running") }
                let purpose: ConsolePurpose = action == "setup" ? .setup : .control
                try session.control.openConsole(purpose, media: installerAttached, expected: request?.generation)
                let window = SetupConsole { [weak self] in
                    self?.console = nil
                    self?.session.control.closeConsole()
                }
                console = window
                window.show(machine: vm, purpose: purpose, setupGuide: host.setupGuide)
            case "takeControl", "returnControl":
                guard phase == .running else { throw HelperError("Guest is not running") }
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
            // Only the private helper client and the admin-gated gateway
            // receive this diagnostic. Guest tools never forward it.
            requestError = reason.adminMessage(for: session.request)
            if case let .disk(status) = reason { disk = status }
        } catch { requestError = error.localizedDescription }
        let ready = idle && action == "status" ? (restore != nil && restoreError == nil) : nil
        let status = Status(supervisorID: id, bootID: bootID, restoreReady: ready, restoreError: restoreError,
                            phase: phase, installed: installed,
                            installerAttached: installerAttached, setupOpen: session.control.setupOpen,
                            inputUncertain: session.control.inputUncertain,
                            installationProgress: installer?.progress.fractionCompleted,
                            lastError: failure, requestError: requestError,
                            leaseID: session.lease?.reservation.leaseID, owner: session.lease == nil ? nil : session.owner,
                            diskReadiness: disk, generation: session.lease == nil ? nil : session.generation, waitReason: waitReason ?? diskWait?.code)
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
