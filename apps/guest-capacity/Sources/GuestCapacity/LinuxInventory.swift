import Foundation

/// Extract one complete tool report from the shared Ubuntu serial console.
enum LinuxInventory {
    /// A browser image must exercise an installed binary. Agent control is checked separately.
    static func renderedBrowser(in records: [Substring]) -> String? {
        for name in ["chromium", "chromium-browser", "google-chrome", "firefox"] {
            let proof = name == "firefox" ? "MOLTIS_SCREENSHOT" : "MOLTIS_DOM"
            if records.contains(where: { $0.hasPrefix("MOLTIS_TOOL \(name) /") }),
               !records.contains("MOLTIS_MISSING \(name)"),
               records.contains("\(proof) \(name)") {
                return name
            }
        }
        return nil
    }

    static func records(in data: Data) -> [Substring]? {
        let lines = String(decoding: data, as: UTF8.self).split(whereSeparator: \.isNewline)
        // getty can leave "ubuntu login: " on the line where cloud-init starts writing.
        let header = "MOLTIS_BEGIN aarch64"
        guard let start = lines.firstIndex(where: { $0.hasSuffix(header) }),
              let end = lines[start...].firstIndex(of: "MOLTIS_END") else { return nil }
        let records = lines[(start + 1)..<end].filter { $0.hasPrefix("MOLTIS_") }
        guard records.contains(where: { $0.hasPrefix("MOLTIS_TOOL ") || $0.hasPrefix("MOLTIS_MISSING ") }),
              !records.contains(where: { $0.hasPrefix("MOLTIS_BEGIN ") }),
              records.allSatisfy({ $0.utf8.allSatisfy { (32...126).contains($0) } }) else { return nil }
        return [Substring(header)] + records + ["MOLTIS_END"]
    }
}
