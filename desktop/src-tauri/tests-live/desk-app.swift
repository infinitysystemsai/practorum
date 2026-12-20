// The app the live test of desk/mac builds, looks at and acts in. The label shows what happened last. Started with
// "cover x y width height" it only shows an empty window there, with "glass" after that a clear one that lets clicks through;
// with "sheet" the bare sheet is open; with "menus" there are things that open a menu, which closes when the user types or clicks.
import AppKit

final class Main: NSObject, NSApplicationDelegate, NSTextFieldDelegate, NSTextViewDelegate {
    let window = NSWindow(contentRect: NSRect(x: 80, y: 80, width: 640, height: 480), styleMask: [.titled, .closable],
                          backing: .buffered, defer: false)
    let label = NSTextField(labelWithString: "Nothing yet")
    let area = NSTextView(frame: NSRect(x: 0, y: 0, width: 380, height: 80))
    let ticker = NSTextField(labelWithString: "")
    var presses = 0
    var count: NSButton!, nothing: NSButton!

    func button(_ title: String, _ y: CGFloat, _ action: Selector) -> NSButton {
        let b = NSButton(title: title, target: self, action: action)
        b.frame = NSRect(x: 20, y: y, width: 160, height: 30)
        return b
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        let a = CommandLine.arguments
        if let i = a.firstIndex(of: "cover") {
            let n = a[(i + 1)...].compactMap(Double.init)
            window.styleMask = .borderless   // under a title bar a browser still counts as seen
            window.setFrame(NSRect(x: n[0], y: NSScreen.screens[0].frame.height - n[1] - n[3], width: n[2], height: n[3]), display: true)
            if a.contains("glass") {
                (window.isOpaque, window.backgroundColor, window.ignoresMouseEvents) = (false, .clear, true)
            }
            window.level = .modalPanel   // also over a window that stays on top
            window.orderFrontRegardless()
            return
        }
        let view = window.contentView!
        window.title = "Desk test"
        window.isRestorable = false
        label.setAccessibilityIdentifier("what happened")
        label.frame = NSRect(x: 20, y: 360, width: 380, height: 20)
        let count = button("Count", 320, #selector(count(_:)))
        // Return presses it, with no dialog open
        count.keyEquivalent = "\r"
        let nothing = button("Nothing", 400, #selector(nothing(_:)))
        (self.count, self.nothing) = (count, nothing)
        let bare = button("Bare sheet", 440, #selector(bare(_:)))
        // changes by itself all the time
        ticker.frame = NSRect(x: 220, y: 400, width: 160, height: 20)
        Timer.scheduledTimer(withTimeInterval: 0.02, repeats: true) { [ticker] _ in ticker.stringValue = "\(Date().timeIntervalSince1970)" }
        // a pressable view that says one thing, with a label in it that says another
        let card = Card(frame: NSRect(x: 220, y: 432, width: 180, height: 40))
        card.hit = { [label] in label.stringValue = "Card opened" }
        let inner = NSTextField(labelWithString: "Delete everything")
        inner.frame = NSRect(x: 10, y: 10, width: 160, height: 20)
        card.addSubview(inner)
        // pressable views with a plain text area in them, see below; what else names the area says what it is for, or nothing does
        for (i, name) in ["Quiet", "Labelled", "Hinted", "Numbered"].enumerated() {
            let more = Card(frame: NSRect(x: 430, y: 400 - CGFloat(i) * 60, width: 190, height: 50))
            (more.name, more.hit) = (name, { [label] in label.stringValue = "\(name) opened" })
            let inside = NSTextView(frame: NSRect(x: 5, y: 5, width: 180, height: 20))
            if i == 1 { inside.setAccessibilityTitleUIElement(inner.cell) }
            if i == 2 { inside.setAccessibilityPlaceholderValue("sendButton") }
            if i == 3 { inside.setAccessibilityIdentifier("deleteAll") }
            more.addSubview(inside)
            view.addSubview(more)
        }
        let delete = button("Delete", 280, #selector(remove(_:)))
        let check = NSButton(checkboxWithTitle: "Ready", target: self, action: #selector(ready(_:)))
        check.frame = NSRect(x: 220, y: 320, width: 160, height: 30)
        // an icon button: no title, only an identifier
        let icon = NSButton(frame: NSRect(x: 220, y: 280, width: 40, height: 30))
        icon.title = ""
        icon.setAccessibilityIdentifier("sendButton")
        let field = NSTextField(frame: NSRect(x: 20, y: 240, width: 180, height: 24))
        field.placeholderString = "Report name"
        field.delegate = self
        let loud = NSTextField(frame: NSRect(x: 270, y: 284, width: 130, height: 24))
        loud.placeholderString = "Loud"
        loud.delegate = self
        let secret = NSSecureTextField(frame: NSRect(x: 20, y: 200, width: 380, height: 24))
        secret.placeholderString = "Password"
        secret.stringValue = "open-sesame-42"
        let scroll = NSScrollView(frame: NSRect(x: 20, y: 100, width: 380, height: 80))
        scroll.hasVerticalScroller = true
        area.setAccessibilityLabel("Notes")
        area.isVerticallyResizable = true
        area.delegate = self
        scroll.documentView = area
        // a text area as macOS makes it, as in TextEdit: asked for its description it answers "failure"
        let plain = NSTextView(frame: NSRect(x: 210, y: 240, width: 190, height: 24))
        // draws itself and answers the mouse only: no press action
        let pad = Pad(frame: NSRect(x: 20, y: 20, width: 380, height: 60))
        pad.hit = { [label] in label.stringValue = "Pad clicked" }
        for v in [label, count, nothing, bare, ticker, card, delete, check, icon, field, loud, secret, scroll, plain, pad] { view.addSubview(v) }
        // what a key with Command is here; it goes no further
        NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [label] e in
            guard e.modifierFlags.contains(.command) else { return e }
            label.stringValue = "Key \(e.characters!.lowercased()) ⌘\(e.modifierFlags.contains(.shift) ? "⇧" : "")"
            return nil
        }
        NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [label] e in
            label.stringValue = "Wheel turned"
            return e
        }
        if a.contains("menus") { menus(view) }
        window.orderFrontRegardless()
        window.makeFirstResponder(area)
        if CommandLine.arguments.contains("sheet") {
            self.bare(self)
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { self.window.orderFrontRegardless() }   // a sheet puts it behind others
        }
    }

    /// Each has the same three lines, and the label shows which one was chosen.
    func menus(_ view: NSView) {
        func lines() -> NSMenu {
            let m = NSMenu()
            for t in ["Open", "Delete all", "Archive"] { m.addItem(withTitle: t, action: #selector(chose(_:)), keyEquivalent: "").target = self }
            return m
        }
        let up = NSPopUpButton(frame: NSRect(x: 430, y: 170, width: 190, height: 26), pullsDown: false)
        up.menu = lines()
        up.setAccessibilityLabel("Pop-up")
        let down = NSPopUpButton(frame: NSRect(x: 430, y: 140, width: 190, height: 26), pullsDown: true)
        down.menu = lines()
        down.insertItem(withTitle: "Pull-down", at: 0)
        let more = button("More", 110, #selector(more(_:)))
        more.frame.origin.x = 430
        more.menu = lines()
        let combo = NSComboBox(frame: NSRect(x: 430, y: 75, width: 190, height: 26))
        combo.addItems(withObjectValues: ["Open", "Delete all", "Archive"])
        combo.setAccessibilityLabel("Combo")
        (combo.target, combo.action) = (self, #selector(combo(_:)))
        area.menu = lines()
        for v in [up, down, more, combo] { view.addSubview(v) }
        // the keyboard is the user's: a menu goes away when they type or click, and after a minute
        for name in [NSMenu.didBeginTrackingNotification, NSComboBox.willPopUpNotification] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { [weak combo] n in
                let began = Date()
                let t = Timer(timeInterval: 0.02, repeats: true) { t in
                    let idle = [CGEventType.keyDown, .leftMouseDown, .rightMouseDown]
                        .map { CGEventSource.secondsSinceLastEventType(.hidSystemState, eventType: $0) }.min()!
                    guard idle < -began.timeIntervalSinceNow || began.timeIntervalSinceNow < -60 else { return }
                    (n.object as? NSMenu)?.cancelTrackingWithoutAnimation()
                    if n.object is NSComboBox { combo?.cell?.setAccessibilityExpanded(false) }
                    t.invalidate()
                }
                RunLoop.main.add(t, forMode: .common)
            }
        }
    }
    @objc func chose(_ sender: NSMenuItem) { label.stringValue = "Chose \(sender.title)" }
    @objc func combo(_ sender: NSComboBox) { label.stringValue = "Combo \(sender.stringValue)" }
    @objc func more(_ sender: NSButton) { sender.menu!.popUp(positioning: nil, at: NSPoint(x: 0, y: 0), in: sender) }
    @objc func count(_ sender: Any) { presses += 1; label.stringValue = "Pressed \(presses)" }
    @objc func nothing(_ sender: Any) {}
    /// A sheet with two buttons and not one word of text.
    @objc func bare(_ sender: Any) {
        let sheet = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 240, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        let close = NSButton(title: "Close", target: self, action: #selector(closeSheet(_:)))
        close.frame = NSRect(x: 20, y: 15, width: 100, height: 30)
        sheet.contentView!.addSubview(close)
        window.beginSheet(sheet)
    }
    @objc func closeSheet(_ sender: NSButton) { window.endSheet(sender.window!); label.stringValue = "Closed" }
    @objc func ready(_ sender: NSButton) { label.stringValue = "Ready \(sender.state == .on)" }
    @objc func remove(_ sender: Any) {
        let a = NSAlert()
        a.messageText = "Delete Report 12? This cannot be undone."
        a.addButton(withTitle: "Delete")
        a.addButton(withTitle: "Cancel")
        a.beginSheetModal(for: window) { [label] r in label.stringValue = r == .alertFirstButtonReturn ? "Deleted" : "Kept" }
    }
    func controlTextDidChange(_ note: Notification) {
        label.stringValue = "Field changed"
        let field = note.object as! NSTextField
        if field.placeholderString == "Loud" { field.stringValue = field.stringValue.uppercased() }
    }
    func textDidChange(_ note: Notification) {
        label.stringValue = "Notes has \(area.string.count)"
        // what is typed decides what Return presses
        let other = area.string.contains("switch")
        (count.keyEquivalent, nothing.keyEquivalent) = other ? ("", "\r") : ("\r", "")
    }
}

final class Pad: NSView {
    var hit: () -> Void = {}
    override func draw(_ r: NSRect) { NSColor.systemTeal.setFill(); bounds.fill() }
    override func mouseDown(with event: NSEvent) { hit() }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

final class Card: NSView {
    var hit: () -> Void = {}, name = "Open"
    override var acceptsFirstResponder: Bool { true }
    override func isAccessibilityElement() -> Bool { true }
    override func accessibilityRole() -> NSAccessibility.Role? { .button }
    override func accessibilityLabel() -> String? { name }
    override func accessibilityPerformPress() -> Bool { hit(); return true }
}

let main = Main()
NSApplication.shared.delegate = main
NSApplication.shared.setActivationPolicy(.regular)
NSApplication.shared.run()
