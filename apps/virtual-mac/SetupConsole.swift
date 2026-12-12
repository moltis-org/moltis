import AppKit
import Virtualization

// The VZ view uses the guest's virtual keyboard and pointing device during
// Setup Assistant, before a guest user or agent exists. It never activates
// another app, synchronizes a pasteboard, or installs a host event tap.
final class SetupConsole: NSObject, NSWindowDelegate {
    private var window: NSWindow?
    private let onClose: () -> Void

    init(onClose: @escaping () -> Void) {
        self.onClose = onClose
    }

    func show(machine: VZVirtualMachine) {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 680),
                              styleMask: [.titled, .closable, .resizable],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Virtual Mac setup • You have control"
        window.delegate = self
        let view = VZVirtualMachineView()
        view.capturesSystemKeys = false
        view.virtualMachine = machine
        let guide = NSTextField(wrappingLabelWithString: """
        Complete setup inside this Mac. In Finder, open Moltis Guest Agent and run its installer.
        Allow Accessibility and Screen Recording in the guest. Closing this window keeps Moltis paused.
        """)
        let stack = NSStackView(views: [guide, view])
        stack.orientation = .vertical
        stack.alignment = .width
        stack.edgeInsets = NSEdgeInsets(top: 12, left: 12, bottom: 12, right: 12)
        window.contentView = stack
        window.contentMinSize = NSSize(width: 560, height: 420)
        window.center()
        self.window = window
        window.orderFront(nil)
        if !app.isRunning { CFRunLoopStop(CFRunLoopGetMain()) }
    }

    func close() {
        window?.close()
    }

    func windowWillClose(_ notification: Notification) {
        window = nil
        onClose()
    }
}
