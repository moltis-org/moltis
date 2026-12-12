import Foundation
import Virtualization

private enum Phase: String, Encodable {
    case stopped, installing, starting, running, stopping, failed, waitingForMacSlot
}

private struct Status: Encodable {
    let supervisorID: UUID
    let bootID: UUID?
    let phase: Phase
    let installed: Bool
    let installationProgress: Double?
    let lastError: String?
    let requestError: String?
}

// All lifecycle requests and VZ callbacks are serialized on the main queue.
final class Supervisor: NSObject, VZVirtualMachineDelegate {
    private let id = UUID()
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

    init(root: URL, resources: Resources, restoreImage: URL?) {
        guest = GuestBundle(folder: root.appendingPathComponent("guest"))
        staging = GuestBundle(folder: root.appendingPathComponent("guest.installing"))
        self.resources = resources
        self.restoreImage = restoreImage
    }

    private var installed: Bool { FileManager.default.fileExists(atPath: guest.folder.path) }

    func handle(_ command: String) -> Data {
        var requestError: String?
        do {
            switch command {
            case "status": break
            case "install":
                guard !installed else { throw HelperError("Guest already installed") }
                guard let restoreImage else { throw HelperError("Supply a local IPSW when starting the helper") }
                try requireIdle()
                phase = .installing
                failure = nil
                VZMacOSRestoreImage.load(from: restoreImage) { result in
                    DispatchQueue.main.async {
                        do { try self.install(try result.get(), from: restoreImage) }
                        catch { self.fail(error) }
                    }
                }
            case "boot":
                try requireIdle()
                guard installed else { throw HelperError("Install the guest before booting") }
                let machine = try guest.machine(resources: resources)
                bootID = UUID()
                vm = machine
                phase = .starting
                failure = nil
                machine.delegate = self
                machine.start { result in
                    switch result {
                    case .success: self.phase = .running
                    case .failure(let error): self.fail(error)
                    }
                }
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
        } catch { requestError = error.localizedDescription }
        let status = Status(supervisorID: id, bootID: bootID, phase: phase, installed: installed,
                            installationProgress: installer?.progress.fractionCompleted,
                            lastError: failure, requestError: requestError)
        do { return try JSONEncoder().encode(status) }
        catch { return Data(#"{"requestError":"Unable to encode supervisor state"}"#.utf8) }
    }

    private func requireIdle() throws {
        guard [.stopped, .failed, .waitingForMacSlot].contains(phase) else {
            throw HelperError("Guest is \(phase.rawValue)")
        }
    }

    private func install(_ image: VZMacOSRestoreImage, from url: URL) throws {
        guard let requirements = image.mostFeaturefulSupportedConfiguration else {
            throw HelperError("Restore image is incompatible with this host")
        }
        let fm = FileManager.default
        // The final directory only appears after a successful install. A retry
        // can discard the previous incomplete installation without touching it.
        if fm.fileExists(atPath: staging.folder.path) { try fm.removeItem(at: staging.folder) }
        try staging.prepare(for: requirements, resources: resources)
        let machine = try staging.machine(resources: resources)
        vm = machine
        let installer = VZMacOSInstaller(virtualMachine: machine, restoringFromImageAt: url)
        self.installer = installer
        installer.install { result in
            self.installer = nil
            self.vm = nil
            do {
                try result.get()
                try fm.moveItem(at: self.staging.folder, to: self.guest.folder)
                self.phase = .stopped
            } catch { self.fail(error) }
        }
    }

    private func fail(_ error: Error) {
        let nsError = error as NSError
        phase = nsError.domain == VZErrorDomain && nsError.code == VZError.virtualMachineLimitExceeded.rawValue
            ? .waitingForMacSlot : .failed
        failure = error.localizedDescription
        vm = nil
        installer = nil
        bootID = nil
    }

    func guestDidStop(_ virtualMachine: VZVirtualMachine) {
        guard virtualMachine === vm else { return }
        phase = .stopped
        vm = nil
        bootID = nil
    }

    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        guard virtualMachine === vm else { return }
        fail(error)
    }
}
