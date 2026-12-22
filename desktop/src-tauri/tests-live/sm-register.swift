// A built app tries to leave an item that outlives the job: a Service-Management agent (SMAppService), or a login item of the
// older call (SMLoginItemSetEnabled), or itself as a login item (SMAppService.mainApp). It writes what came of it, then stays.
// Without arguments it is that login item: it waits.
// argv: agent|login|main <plist name in Contents/Library/LaunchAgents, the id of an app in Contents/Library/LoginItems, or - for main>
//       <outcome file> [unregister|status]
import Foundation
import ServiceManagement

let a = CommandLine.arguments
if a.count < 4 { Thread.sleep(forTimeInterval: 60); exit(0) }
func outcome(_ s: String) { try? s.write(toFile: a[3], atomically: true, encoding: .utf8) }
let off = a.count > 4 && a[4] == "unregister", status = a.count > 4 && a[4] == "status"
if a[1] == "login" {
    let ok = SMLoginItemSetEnabled(a[2] as CFString, !off)
    if off { exit(0) }
    outcome(ok ? "registered" : "refused")
} else {
    guard #available(macOS 13.0, *) else { outcome("no SMAppService"); exit(0) }
    let service = a[1] == "main" ? SMAppService.mainApp : SMAppService.agent(plistName: a[2])
    if status { outcome("\(service.status.rawValue)"); exit(0) }
    if off { try? service.unregister(); exit(0) }
    do {
        try service.register()
        outcome("registered status=\(service.status.rawValue)")
    } catch {
        outcome("refused: \(error)")
    }
}
Thread.sleep(forTimeInterval: 60)
