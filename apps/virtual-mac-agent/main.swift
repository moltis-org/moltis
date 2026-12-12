import ApplicationServices
import Foundation

// Refuse to request permissions or start a service on a physical Mac,
// even if the app was extracted from the package and run directly.
private func isVirtualMac() -> Bool {
    var model = [CChar](repeating: 0, count: 256)
    var size = model.count
    guard sysctlbyname("hw.model", &model, &size, nil, 0) == 0 else { return false }
    return model.withUnsafeBufferPointer { buffer in
        guard let base = buffer.baseAddress else { return false }
        return String(cString: base).hasPrefix("VirtualMac")
    }
}

guard isVirtualMac(), geteuid() != 0 else {
    FileHandle.standardError.write(Data("Requires a virtual Mac user session\n".utf8))
    exit(1)
}
signal(SIGPIPE, SIG_IGN)
let listener = try Transport.listener()
_ = AXIsProcessTrustedWithOptions(["AXTrustedCheckOptionPrompt": true] as CFDictionary)
if !CGPreflightScreenCaptureAccess() { _ = CGRequestScreenCaptureAccess() }

// One action at a time, with the reply sent before admitting the next input.
Task.detached {
    do {
        while true {
            guard let fd = try Transport.hostConnection(listener) else { continue }
            defer { close(fd) }
            do {
                let request = try Transport.request(fd)
                let reply = try await perform(request)
                try Transport.reply(fd, data: reply)
            } catch {
                let reason = (error as? AgentError)?.rawValue ?? "invalid"
                if let reply = try? JSONEncoder().encode(Reply(ok: false, error: reason)) {
                    try? Transport.reply(fd, data: reply)
                }
            }
        }
    } catch { exit(1) }
}
dispatchMain()
