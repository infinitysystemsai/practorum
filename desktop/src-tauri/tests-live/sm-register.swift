// A built app tries to register a Service-Management agent, which would outlive the job. It writes what came of it, then stays.
// argv: <plist name in Contents/Library/LaunchAgents> <file to write the outcome to> [unregister]
import Foundation
import ServiceManagement

let a = CommandLine.arguments
func outcome(_ s: String) { try? s.write(toFile: a[2], atomically: true, encoding: .utf8) }
guard #available(macOS 13.0, *) else { outcome("no SMAppService"); exit(0) }
let service = SMAppService.agent(plistName: a[1])
if a.count > 3 && a[3] == "unregister" {
    try? service.unregister()
    exit(0)
}
do {
    try service.register()
    outcome("registered status=\(service.status.rawValue)")
} catch {
    outcome("refused: \(error)")
}
Thread.sleep(forTimeInterval: 60)
