import Darwin
import Foundation
import MachineHost

let usage = """
Usage: moltis-virtual-mac setup ABSOLUTE_PRIVATE_DIR SESSION
       moltis-virtual-mac serve|preflight ABSOLUTE_PRIVATE_DIR CPUS RAM_MIB DISK_GIB [ABSOLUTE_IPSW]
       moltis-virtual-mac status|boot|install|cancelInstall|shutdown|poweroff|rpc ABSOLUTE_PRIVATE_DIR
"""

func run() throws {
    let args = CommandLine.arguments
    guard args.count >= 3 else { throw HelperError(usage) }
    umask(0o077)
    signal(SIGPIPE, SIG_IGN)
    let probe = args[1] == "preflight"
    guard args[2].hasPrefix("/") else { throw HelperError(usage) }

    if !probe && args[1] != "serve" {
        guard args.count == (args[1] == "setup" ? 4 : 3) else { throw HelperError(usage) }
        let data: Data
        if args[1] == "setup" {
            data = try MachineHost.setup(directory: args[2], session: args[3])
        } else {
            let command: String
            if args[1] == "rpc" {
                let input = FileHandle.standardInput.readData(ofLength: 65537)
                guard input.count <= 65536 else { throw HelperError("Request too large") }
                command = String(decoding: input, as: UTF8.self)
            } else {
                command = args[1]
            }
            data = try MachineHost.request(directory: args[2], command: command)
        }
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
    let env = ProcessInfo.processInfo.environment
    let defaultData = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".moltis")
    let data = env["MOLTIS_GUEST_DATA_DIR"].map { URL(fileURLWithPath: $0) } ?? defaultData
    guard let headroom = UInt64(env["MOLTIS_GUEST_HEADROOM_MIB"] ?? "2048"),
          headroom > 0, headroom <= UInt64.max >> 20 else { throw HelperError("Invalid host memory headroom") }
    let host = try MachineHost(directory: args[2], session: env["MOLTIS_GUEST_SESSION"],
        ledger: data.appendingPathComponent("guest-capacity"), headroom: headroom << 20,
        cpus: cpus, memory: ramMiB << 20, disk: diskGiB << 30, network: .nat,
        restore: imagePath.map { URL(fileURLWithPath: $0) }, media: InstallerMedia.device,
        setupGuide: """
        Complete setup inside this Mac. In Finder, open Moltis Guest Agent and run its installer.
        Allow Accessibility and Screen Recording in the guest. Closing this window keeps Moltis paused.
        """)
    if probe {
        try host.preflight { data in
            FileHandle.standardOutput.write(data + Data([10]))
            exit(EXIT_SUCCESS)
        }
        dispatchMain()
    }
    try host.serve()
}

do { try run() }
catch {
    FileHandle.standardError.write(Data("\(error.localizedDescription)\n".utf8))
    exit(EXIT_FAILURE)
}
