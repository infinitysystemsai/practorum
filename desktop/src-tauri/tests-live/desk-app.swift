// The app the live test of desk/mac builds, looks at and acts in. The label shows what happened last.
import AppKit

final class Main: NSObject, NSApplicationDelegate, NSTextFieldDelegate, NSTextViewDelegate {
    let window = NSWindow(contentRect: NSRect(x: 80, y: 80, width: 420, height: 400), styleMask: [.titled, .closable],
                          backing: .buffered, defer: false)
    let label = NSTextField(labelWithString: "Nothing yet")
    let area = NSTextView(frame: NSRect(x: 0, y: 0, width: 380, height: 80))
    var presses = 0

    func button(_ title: String, _ y: CGFloat, _ action: Selector) -> NSButton {
        let b = NSButton(title: title, target: self, action: action)
        b.frame = NSRect(x: 20, y: y, width: 160, height: 30)
        return b
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        let view = window.contentView!
        window.title = "Desk test"
        window.isRestorable = false
        label.frame = NSRect(x: 20, y: 360, width: 380, height: 20)
        let count = button("Count", 320, #selector(count(_:)))
        let delete = button("Delete", 280, #selector(remove(_:)))
        let check = NSButton(checkboxWithTitle: "Ready", target: self, action: #selector(ready(_:)))
        check.frame = NSRect(x: 220, y: 320, width: 160, height: 30)
        // an icon button: no title, only an identifier
        let icon = NSButton(frame: NSRect(x: 220, y: 280, width: 40, height: 30))
        icon.title = ""
        icon.setAccessibilityIdentifier("sendButton")
        let field = NSTextField(frame: NSRect(x: 20, y: 240, width: 380, height: 24))
        field.placeholderString = "Report name"
        field.delegate = self
        let secret = NSSecureTextField(frame: NSRect(x: 20, y: 200, width: 380, height: 24))
        secret.placeholderString = "Password"
        secret.stringValue = "open-sesame-42"
        let scroll = NSScrollView(frame: NSRect(x: 20, y: 100, width: 380, height: 80))
        scroll.hasVerticalScroller = true
        area.setAccessibilityLabel("Notes")
        area.isVerticallyResizable = true
        area.delegate = self
        scroll.documentView = area
        // draws itself and answers the mouse only: no press action
        let pad = Pad(frame: NSRect(x: 20, y: 20, width: 380, height: 60))
        pad.hit = { [label] in label.stringValue = "Pad clicked" }
        for v in [label, count, delete, check, icon, field, secret, scroll, pad] { view.addSubview(v) }
        window.orderFrontRegardless()
        window.makeFirstResponder(area)
        // nothing stays behind if the test itself is killed
        DispatchQueue.main.asyncAfter(deadline: .now() + 120) { exit(0) }
    }

    @objc func count(_ sender: Any) { presses += 1; label.stringValue = "Pressed \(presses)" }
    @objc func ready(_ sender: NSButton) { label.stringValue = "Ready \(sender.state == .on)" }
    @objc func remove(_ sender: Any) {
        let a = NSAlert()
        a.messageText = "Delete Report 12? This cannot be undone."
        a.addButton(withTitle: "Delete")
        a.addButton(withTitle: "Cancel")
        a.beginSheetModal(for: window) { [label] r in label.stringValue = r == .alertFirstButtonReturn ? "Deleted" : "Kept" }
    }
    func controlTextDidChange(_ note: Notification) { label.stringValue = "Field changed" }
    func textDidChange(_ note: Notification) { label.stringValue = "Notes has \(area.string.count)" }
}

final class Pad: NSView {
    var hit: () -> Void = {}
    override func draw(_ r: NSRect) { NSColor.systemTeal.setFill(); bounds.fill() }
    override func mouseDown(with event: NSEvent) { hit() }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

let main = Main()
NSApplication.shared.delegate = main
NSApplication.shared.setActivationPolicy(.regular)
NSApplication.shared.run()
