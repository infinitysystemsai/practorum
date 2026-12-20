// A built app that starts others in five ways, to see what still leads back to it and what ends with it.
import AppKit

let here = Bundle.main.bundleURL.deletingLastPathComponent().path
let w = NSWindow(contentRect: NSRect(x: 300, y: 300, width: 300, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
NSApplication.shared.setActivationPolicy(.regular)
w.title = "Kids"
w.orderFrontRegardless()
func start(_ argv: [String], _ flags: Int32 = 0) {
    var attr: posix_spawnattr_t?, pid: pid_t = 0
    posix_spawnattr_init(&attr)
    posix_spawnattr_setflags(&attr, Int16(flags))
    var args: [UnsafeMutablePointer<CChar>?] = argv.map { strdup($0) } + [nil]
    posix_spawn(&pid, argv[0], nil, &attr, &args, environ)
}
start([here + "/k-child"])
start([here + "/k-session"], 0x0400)   // POSIX_SPAWN_SETSID
start(["/bin/sh", "-c", "/bin/sh -c '\"$0\" & sleep 1' \"$0\"", here + "/k-orphan"])
start([CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "/usr/bin/python3", "-I", here + "/disclaim.py", here + "/k-own"])
start(["/usr/bin/open", "-n", "-g", here + "/Desk Test.app"])
NSApplication.shared.run()
