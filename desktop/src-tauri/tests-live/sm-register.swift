// A built app tries to leave an item that outlives the job: a Service-Management agent (SMAppService), or a login item of the
// older call (SMLoginItemSetEnabled). It writes what came of it, then stays. Without arguments it is that login item: it waits.
// argv: agent|login <plist name in Contents/Library/LaunchAgents, or the id of an app in Contents/Library/LoginItems> <outcome file> [unregister]
import Foundation
import ServiceManagement

let a = CommandLine.arguments
if a.count < 4 { Thread.sleep(forTimeInterval: 60); exit(0) }
func outcome(_ s: String) { try? s.write(toFile: a[3], atomically: true, encoding: .utf8) }
let off = a.count > 4 && a[4] == "unregister"
if a[1] == "login" {
    let ok = SMLoginItemSetEnabled(a[2] as CFString, !off)
    if off { exit(0) }
    outcome(ok ? "registered" : "refused")
} else {
    guard #available(macOS 13.0, *) else { outcome("no SMAppService"); exit(0) }
    let service = SMAppService.agent(plistName: a[2])
    if off { try? service.unregister(); exit(0) }
    do {
        try service.register()
        outcome("registered status=\(service.status.rawValue)")
    } catch {
        outcome("refused: \(error)")
    }
}
Thread.sleep(forTimeInterval: 60)
