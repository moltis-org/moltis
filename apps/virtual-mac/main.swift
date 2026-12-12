import AppKit
import Darwin
import Foundation
import Virtualization

let usage = """
Usage: moltis-virtual-mac setup ABSOLUTE_PRIVATE_DIR SESSION
       moltis-virtual-mac serve|preflight ABSOLUTE_PRIVATE_DIR CPUS RAM_MIB DISK_GIB [ABSOLUTE_IPSW]
       moltis-virtual-mac status|boot|install|cancelInstall|shutdown|poweroff|rpc ABSOLUTE_PRIVATE_DIR
"""

func enterPrivateDirectory(_ path: String) throws {
    guard path.hasPrefix("/") else { throw HelperError(usage) }
    let fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW)
    guard fd >= 0 else { throw HelperError("Cannot open guest directory") }
    defer { close(fd) }
    var info = stat()
    guard fstat(fd, &info) == 0, info.st_uid == geteuid(), info.st_mode & 0o077 == 0 else {
        throw HelperError("Guest directory must be private to the current user (mode 0700)")
    }
    guard fchdir(fd) == 0 else { throw HelperError("Cannot enter guest directory") }
}

func run() throws {
    let args = CommandLine.arguments
    guard args.count >= 3 else { throw HelperError(usage) }
    umask(0o077)
    signal(SIGPIPE, SIG_IGN)
    let probe = args[1] == "preflight"
    guard args[2].hasPrefix("/") else { throw HelperError(usage) }
    if !probe || FileManager.default.fileExists(atPath: args[2]) { try enterPrivateDirectory(args[2]) }
    if !probe && args[1] != "serve" {
        guard args.count == (args[1] == "setup" ? 4 : 3) else { throw HelperError(usage) }
        let command: String
        if args[1] == "setup" {
            struct Current: Decodable { let generation: UUID? }
            let query = SessionCommand(session: args[3], action: "status", generation: nil, input: nil)
            let status = try callSupervisor(String(decoding: JSONEncoder().encode(query), as: UTF8.self))
            let current = try JSONDecoder().decode(Current.self, from: status)
            let request = SessionCommand(session: args[3], action: "setup", generation: current.generation, input: nil)
            command = String(decoding: try JSONEncoder().encode(request), as: UTF8.self)
        } else if args[1] == "rpc" {
            let input = FileHandle.standardInput.readDataToEndOfFile()
            guard input.count <= 65536 else { throw HelperError("Request too large") }
            command = String(decoding: input, as: UTF8.self)
        } else {
            command = args[1]
        }
        let data = try callSupervisor(command)
        FileHandle.standardOutput.write(data + Data([10]))
        struct Response: Decodable { let requestError: String? }
        if try JSONDecoder().decode(Response.self, from: data).requestError != nil { exit(EXIT_FAILURE) }
        return
    }
    guard (6...7).contains(args.count), let cpus = Int(args[3]),
          let ramMiB = UInt64(args[4]), let diskGiB = UInt64(args[5]),
          cpus > 0, ramMiB > 0, ramMiB <= UInt64.max >> 20,
          diskGiB > 0, diskGiB <= UInt64(Int64.max) >> 30 else { throw HelperError(usage) }
    let imagePath = args.count == 7 ? args[6] : nil
    guard imagePath?.hasPrefix("/") != false else { throw HelperError(usage) }
    let root = URL(fileURLWithPath: probe ? args[2] : FileManager.default.currentDirectoryPath)
    let supervisor = try Supervisor(root: root,
                                    resources: Resources(cpus: cpus, memory: ramMiB << 20, disk: diskGiB << 30),
                                    restoreImage: imagePath.map { URL(fileURLWithPath: $0) },
                                    id: probe ? nil : UUID())
    if probe {
        let query = SessionCommand(session: supervisor.session.id, action: "status", generation: nil, input: nil)
        supervisor.dispatch(String(decoding: try JSONEncoder().encode(query), as: UTF8.self)) { data in
            FileHandle.standardOutput.write(data + Data([10]))
            exit(EXIT_SUCCESS)
        }
        dispatchMain()
    }
    let server = try ControlSocket()
    server.listenForCommands(supervisor.dispatch)
    // The background service needs no AppKit event handling until the
    // explicit local setup command requests its first guest view.
    CFRunLoopRun()
    NSApplication.shared.run()
}

do { try run() }
catch {
    FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
    exit(EXIT_FAILURE)
}
