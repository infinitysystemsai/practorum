// What a program outside the sandbox sees of a window: "look" lists windows and running apps as JSON; "look press <pid>" reads
// the app's controls, presses "Count" and reads what the app says after it.
import AppKit
import ApplicationServices

func attribute(_ e: AXUIElement, _ name: String) -> Any? {
    var v: CFTypeRef?
    return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil
}

func walk(_ e: AXUIElement, _ left: inout Int, _ f: (AXUIElement, String, String) -> Void) {
    if left == 0 { return }
    left -= 1
    let words = ["AXTitle", "AXDescription", "AXValue"].compactMap { attribute(e, $0) as? String }.filter { !$0.isEmpty }
    f(e, attribute(e, "AXRole") as? String ?? "", words.joined(separator: " / "))
    for c in attribute(e, "AXChildren") as? [AXUIElement] ?? [] { walk(c, &left, f) }
}

var out: [String: Any] = ["trusted": AXIsProcessTrusted(), "pictures": CGPreflightScreenCaptureAccess()]
let a = CommandLine.arguments
if a.count > 2 {
    let app = AXUIElementCreateApplication(pid_t(a[2])!)
    AXUIElementSetMessagingTimeout(app, 2)
    AXUIElementSetAttributeValue(app, "AXManualAccessibility" as CFString, kCFBooleanTrue)   // Electron makes its tree after this
    var v: CFTypeRef?
    out["windows_error"] = AXUIElementCopyAttributeValue(app, "AXWindows" as CFString, &v).rawValue
    var count: AXUIElement?, seen: [String] = []
    for _ in 0..<15 {
        var left = 400
        seen = []
        walk(app, &left) { e, role, words in
            seen.append("\(role) \(words.prefix(60))")
            if role == "AXButton" && words.contains("Count") { count = e }
        }
        if count != nil { break }
        usleep(300_000)
    }
    out["controls"] = seen.count
    if let count {
        out["press"] = AXUIElementPerformAction(count, "AXPress" as CFString).rawValue
        usleep(2_000_000)
        var left = 400, after: [String] = []
        walk(app, &left) { _, _, words in if words.contains("Pressed") { after.append(words) } }
        out["after"] = after
    } else {
        out["seen"] = Array(seen.prefix(12))
    }
} else {
    let all = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []
    out["windows"] = all.map { w -> [String: Any] in
        let b = w["kCGWindowBounds"] as? [String: Any] ?? [:]
        return ["id": w["kCGWindowNumber"] ?? 0, "pid": w["kCGWindowOwnerPID"] ?? 0, "owner": w["kCGWindowOwnerName"] ?? "",
                "title": w["kCGWindowName"] ?? "", "layer": w["kCGWindowLayer"] ?? 0, "shown": w["kCGWindowIsOnscreen"] ?? false,
                "w": b["Width"] ?? 0, "h": b["Height"] ?? 0]
    }
    out["apps"] = NSWorkspace.shared.runningApplications.map { r -> [String: Any] in
        ["pid": r.processIdentifier, "id": r.bundleIdentifier ?? "", "name": r.localizedName ?? "", "kind": r.activationPolicy.rawValue]
    }
}
print(String(data: try! JSONSerialization.data(withJSONObject: out), encoding: .utf8)!)
