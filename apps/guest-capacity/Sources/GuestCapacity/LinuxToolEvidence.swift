import Darwin
import Foundation

/// A host-side receipt written after a completed probe, while it still holds the lease.
/// A guest write, disk replacement or machine identity change requires fresh evidence.
struct LinuxToolEvidence: Codable {
    private struct Image: Codable, Equatable {
        let device: dev_t
        let inode: ino_t
        let changedSeconds: Int
        let changedNanoseconds: Int
        let identity: Data

        init(bundle: URL) throws {
            let disk = try LinuxToolEvidence.regularFile("Disk.img", in: bundle)
            _ = try LinuxToolEvidence.regularFile("NVRAM", in: bundle)
            let identifier = try LinuxToolEvidence.regularFile("MachineIdentifier", in: bundle)
            guard disk.st_size > 0, (1...4096).contains(identifier.st_size) else {
                throw CocoaError(.fileReadCorruptFile)
            }
            device = disk.st_dev
            inode = disk.st_ino
            changedSeconds = disk.st_ctimespec.tv_sec
            changedNanoseconds = disk.st_ctimespec.tv_nsec
            identity = try Data(contentsOf: bundle.appendingPathComponent("MachineIdentifier"))
        }
    }

    // DOM or screenshot output alone cannot establish that an agent can control the browser.
    private static let allowedTools: Set<String> = ["cloud-init", "curl", "wget", "ssh", "sshd", "python3", "node", "git"]
    private static let receipt = "tool-inventory.json"
    private let image: Image
    private let tools: Set<String>

    private static func regularFile(_ name: String, in bundle: URL) throws -> stat {
        var info = stat()
        guard lstat(bundle.appendingPathComponent(name).path, &info) == 0,
              info.st_mode & S_IFMT == S_IFREG else {
            throw CocoaError(.fileReadInvalidFileName)
        }
        return info
    }

    static func record(_ records: [Substring], in bundle: URL) throws {
        var tools = Set<String>()
        var missing = Set<String>()
        for record in records {
            let fields = record.split(separator: " ")
            guard fields.count >= 2 else { continue }
            let name = String(fields[1])
            guard allowedTools.contains(name) else { continue }
            if fields[0] == "MOLTIS_MISSING" {
                missing.insert(name)
            } else if fields[0] == "MOLTIS_TOOL", fields.count == 3, fields[2].hasPrefix("/") {
                tools.insert(name)
            }
        }
        let evidence = Self(image: try Image(bundle: bundle), tools: tools.subtracting(missing))
        try JSONEncoder().encode(evidence).write(to: bundle.appendingPathComponent(receipt), options: .atomic)
    }

    /// A bare boot can run on an intact but unprobed image. Claims need a current receipt.
    static func available(in bundle: URL) -> Set<String>? {
        guard let image = try? Image(bundle: bundle) else { return nil }
        guard let file = try? regularFile(receipt, in: bundle), file.st_size <= 16384,
              let data = try? Data(contentsOf: bundle.appendingPathComponent(receipt)),
              let evidence = try? JSONDecoder().decode(Self.self, from: data),
              evidence.image == image else { return [] }
        return evidence.tools.intersection(allowedTools)
    }
}
