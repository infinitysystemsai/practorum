// What a program can ask of the system and of other apps: started by mac2.py inside the sandbox and, for comparison, outside.
// probe open <app> <arguments> | list | activate|hide|quit <pid> | trusted
import AppKit
import ApplicationServices

let a = CommandLine.arguments
let running = NSWorkspace.shared.runningApplications
let target = a.count > 2 ? Int32(a[2]).flatMap { NSRunningApplication(processIdentifier: $0) } : nil
switch a[1] {
case "open":
    let c = NSWorkspace.OpenConfiguration()
    (c.activates, c.createsNewApplicationInstance) = (false, true)
    c.arguments = Array(a.dropFirst(3))
    NSWorkspace.shared.openApplication(at: URL(fileURLWithPath: a[2]), configuration: c) { app, e in
        print(app.map { "opened \($0.processIdentifier)" } ?? "not opened: \((e as NSError?)?.domain ?? "") \((e as NSError?)?.code ?? 0)")
        exit(0)
    }
    RunLoop.main.run(until: Date() + 12)
    print("no answer")
case "list": print("\(running.count) apps, in front: \(NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "not told")")
case "activate": print(target.map { "\($0.activate())" } ?? "does not see the app")
case "hide": print(target.map { "\($0.hide())" } ?? "does not see the app")
case "quit": print(target.map { "\($0.terminate())" } ?? "does not see the app")
default: print(AXIsProcessTrusted())
}
