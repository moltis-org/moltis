import AppKit
import Darwin
import Foundation
import Virtualization

func enterPrivateDirectory(_ path: String) throws {
    guard path.hasPrefix("/") else { throw HelperError("Absolute guest directory required") }
    let fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
    guard fd >= 0 else { throw HelperError("Cannot open guest directory") }
    defer { close(fd) }
    var info = stat()
    guard fstat(fd, &info) == 0, info.st_uid == geteuid(), info.st_mode & 0o077 == 0 else {
        throw HelperError("Guest directory must be private to the current user (mode 0700)")
    }
    guard fchdir(fd) == 0 else { throw HelperError("Cannot enter guest directory") }
}

/// One dedicated, signed helper process per machine. Start on the main
/// thread before spawning other work. Socket paths are relative to a checked
/// private directory, including when its absolute path exceeds sun_path.
public struct MachineHost {
    public enum Network { case none, nat }

    let directory: String
    let session: String?
    let ledger: URL
    let headroom: UInt64
    let resources: Resources
    let restore: URL?
    let media: () throws -> VZUSBMassStorageDeviceConfiguration?
    let setupGuide: String

    public init(directory: String, session: String?, ledger: URL, headroom: UInt64,
                cpus: Int, memory: UInt64, disk: UInt64, network: Network, restore: URL?,
                media: @escaping () throws -> VZUSBMassStorageDeviceConfiguration?,
                setupGuide: String) throws {
        guard directory.hasPrefix("/"), headroom > 0, cpus > 0, memory > 0,
              disk > 0, disk <= UInt64(Int64.max), session?.isEmpty != true else {
            throw HelperError("Invalid host configuration")
        }
        self.directory = directory
        self.session = session
        self.ledger = ledger
        self.headroom = headroom
        self.resources = Resources(cpus: cpus, memory: memory, disk: disk, network: network)
        self.restore = restore
        self.media = media
        self.setupGuide = setupGuide
    }

    public func preflight(reply: @escaping (Data) -> Void) throws {
        if FileManager.default.fileExists(atPath: directory) { try enterPrivateDirectory(directory) }
        let supervisor = try Supervisor(root: URL(fileURLWithPath: directory), host: self, id: nil)
        let query = SessionCommand(session: supervisor.session.id, action: "status", generation: nil, input: nil)
        supervisor.dispatch(String(decoding: try JSONEncoder().encode(query), as: UTF8.self), reply: reply)
    }

    public func serve() throws {
        try enterPrivateDirectory(directory)
        let server = try ControlSocket()
        let root = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
        let supervisor = try Supervisor(root: root, host: self, id: UUID())
        server.listenForCommands(supervisor.dispatch)
        // Defer AppKit until the user explicitly opens the console.
        CFRunLoopRun()
        NSApplication.shared.run()
    }

    public static func request(directory: String, command: String) throws -> Data {
        guard command.utf8.count <= 65536 else { throw HelperError("Request too large") }
        try enterPrivateDirectory(directory)
        return try callSupervisor(command)
    }

    public static func setup(directory: String, session: String) throws -> Data {
        struct Current: Decodable { let generation: UUID? }
        let query = SessionCommand(session: session, action: "status", generation: nil, input: nil)
        let status = try request(directory: directory, command: String(decoding: JSONEncoder().encode(query), as: UTF8.self))
        let current = try JSONDecoder().decode(Current.self, from: status)
        let setup = SessionCommand(session: session, action: "setup", generation: current.generation, input: nil)
        return try callSupervisor(String(decoding: JSONEncoder().encode(setup), as: UTF8.self))
    }
}
