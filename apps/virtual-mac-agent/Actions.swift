import ApplicationServices
import Foundation
import ImageIO
import ScreenCaptureKit
import UniformTypeIdentifiers

struct Reply: Encodable {
    let ok: Bool
    var error: String?
    var version: Int?
    var width: Int?
    var height: Int?
    var scale: Double?
    var accessibility: Bool?
    var screen_recording: Bool?
    var png: Data?
}

struct Display {
    let id = CGMainDisplayID()
    let width: Int
    let height: Int
    let scale: Double

    init() throws {
        guard let mode = CGDisplayCopyDisplayMode(id), mode.width > 0 else { throw AgentError.failed }
        width = mode.pixelWidth
        height = mode.pixelHeight
        scale = Double(mode.pixelWidth) / Double(mode.width)
    }

    func screenshot() async throws -> Data {
        guard CGPreflightScreenCaptureAccess() else { throw AgentError.screen_recording }
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let screen = content.displays.first(where: { $0.displayID == id }) else { throw AgentError.failed }
        let filter = SCContentFilter(display: screen, excludingWindows: [])
        let config = SCStreamConfiguration()
        config.width = width
        config.height = height
        config.showsCursor = true
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil)
        else { throw AgentError.failed }
        CGImageDestinationAddImage(destination, image, nil)
        guard CGImageDestinationFinalize(destination) else { throw AgentError.failed }
        return data as Data
    }
}

enum Gesture {
    case click(CGPoint)
    case key(CGKeyCode, CGEventFlags)
    case type(String)

    // Physical ANSI positions for shortcuts. Arbitrary text uses Unicode events.
    private static let codes: [String: CGKeyCode] = [
        "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9,
        "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19,
        "3": 20, "4": 21, "6": 22, "5": 23, "9": 25, "7": 26, "8": 28, "0": 29,
        "o": 31, "u": 32, "i": 34, "p": 35, "return": 36, "l": 37, "j": 38, "k": 40,
        "n": 45, "m": 46, "tab": 48, "space": 49, "delete": 51, "escape": 53,
        "left": 123, "right": 124, "down": 125, "up": 126
    ]

    init(_ input: GuestInput, width: Int, height: Int, scale: Double) throws {
        switch input.op {
        case .click:
            guard let x = input.x, let y = input.y,
                  (0..<Double(width)).contains(x), (0..<Double(height)).contains(y),
                  scale > 0 else { throw AgentError.invalid }
            self = .click(CGPoint(x: x / scale, y: y / scale))
        case .key:
            guard let key = input.key, let code = Self.codes[key.lowercased()] else { throw AgentError.invalid }
            var flags = CGEventFlags()
            for modifier in input.modifiers ?? [] {
                switch modifier {
                case "cmd": flags.insert(.maskCommand)
                case "shift": flags.insert(.maskShift)
                case "option": flags.insert(.maskAlternate)
                case "control": flags.insert(.maskControl)
                default: throw AgentError.invalid
                }
            }
            self = .key(code, flags)
        case .type:
            guard let text = input.text, !text.isEmpty, text.count <= 512,
                  text.allSatisfy({ String($0).utf16.count <= 20 }) else { throw AgentError.invalid }
            self = .type(text)
        default: throw AgentError.invalid
        }
    }

    func post() throws {
        guard AXIsProcessTrusted() else { throw AgentError.accessibility }
        let source = CGEventSource(stateID: .hidSystemState)
        func press(_ code: CGKeyCode, _ flags: CGEventFlags, text: [UInt16] = []) throws {
            guard let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
                  let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false)
            else { throw AgentError.failed }
            for event in [down, up] {
                event.flags = flags
                if !text.isEmpty { event.keyboardSetUnicodeString(stringLength: text.count, unicodeString: text) }
                event.post(tap: .cghidEventTap)
            }
            usleep(8000)
        }
        switch self {
        case .click(let point):
            let events = try [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp].map { kind in
                guard let event = CGEvent(mouseEventSource: source, mouseType: kind,
                                          mouseCursorPosition: point, mouseButton: .left)
                else { throw AgentError.failed }
                event.setIntegerValueField(.mouseEventClickState, value: 1)
                return event
            }
            for event in events {
                event.post(tap: .cghidEventTap)
                usleep(8000)
            }
        case .key(let code, let flags): try press(code, flags)
        case .type(let text):
            for c in text { try press(0, [], text: Array(String(c).utf16)) }
        }
    }
}

func perform(_ input: GuestInput) async throws -> Data {
    let screen = try Display()
    var result = Reply(ok: true)
    switch input.op {
    case .hello:
        result.version = 1
        result.width = screen.width
        result.height = screen.height
        result.scale = screen.scale
        result.accessibility = AXIsProcessTrusted()
        result.screen_recording = CGPreflightScreenCaptureAccess()
    case .screenshot:
        result.width = screen.width
        result.height = screen.height
        result.png = try await screen.screenshot()
    default:
        try Gesture(input, width: screen.width, height: screen.height, scale: screen.scale).post()
    }
    return try JSONEncoder().encode(result)
}
