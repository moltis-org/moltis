import Foundation
import Virtualization

@main
enum Tests {
    static func main() throws {
        guard let usb = try InstallerMedia.device(),
              let disk = usb.attachment as? VZDiskImageStorageDeviceAttachment, disk.isReadOnly else {
            fatalError("Missing read-only installer device")
        }
        var sockets: [Int32] = [-1, -1]
        precondition(socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets) == 0)
        defer { for fd in sockets { close(fd) } }
        func decode(_ body: String) throws -> GuestInput {
            try Transport.reply(sockets[0], data: Data(body.utf8))
            return try Transport.request(sockets[1])
        }
        func gesture(_ body: String) throws -> Gesture {
            try Gesture(decode(body), width: 1920, height: 1200, scale: 2)
        }
        let preview = try decode(#"{"op":"frame","width":960,"quality":70}"#)
        precondition(preview.op == .frame && preview.width == 960 && preview.quality == 70)
        let portrait = try Display.previewSize(width: 1080, height: 2400, edge: Int.max)
        let landscape = try Display.previewSize(width: 1920, height: 1200, edge: 960)
        precondition(portrait == (432, 960) && landscape == (960, 600))
        let hello = try decode(#"{"op":"hello"}"#)
        precondition(hello.op == .hello)
        guard case .click(let p) = try gesture(#"{"op":"click","x":112,"y":422}"#),
              p == CGPoint(x: 56, y: 211) else { fatalError("Incorrect display scaling") }
        guard case .key(let k, let flags) = try gesture(#"{"op":"key","key":"l","modifiers":["cmd"]}"#),
              k == 37, flags == .maskCommand else { fatalError("Wrong browser shortcut") }
        guard case .type(let text) = try gesture(#"{"op":"type","text":"guest 🐾"}"#),
              text == "guest 🐾" else { fatalError("Unicode changed") }
        for invalid in [
            #"{"op":"frame"}"#, #"{"op":"exec"}"#, #"{"op":"key","key":"z","modifiers":["invalid"]}"#,
            #"{"op":"click","x":1920,"y":0}"#, #"{"op":"click","x":0,"y":-1}"#,
            #"{"op":"screenshot"}"#, #"{"op":"type","text":""}"#,
            #"{"op":"type","text":"\#(String(repeating: "a", count: 513))"}"#
        ] {
            do {
                _ = try gesture(invalid)
                fatalError("Accepted invalid input")
            } catch AgentError.invalid {} catch is DecodingError {}
        }
        var size = UInt32(65537).bigEndian
        precondition(write(sockets[0], &size, 4) == 4)
        do {
            _ = try Transport.request(sockets[1])
            fatalError("Accepted oversized frame")
        } catch AgentError.invalid {}
        print("Guest media, signature, LaunchAgent, socket framing and gesture tests passed")
    }
}
