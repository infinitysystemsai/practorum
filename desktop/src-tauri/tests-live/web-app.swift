// A built app whose window is a web page: the page's script says that it ran, and the app writes it in the folder it was started in.
import AppKit
import WebKit

final class Said: NSObject, WKScriptMessageHandler {
    func userContentController(_: WKUserContentController, didReceive m: WKScriptMessage) {
        try? "\(m.body)".write(toFile: "web-said", atomically: false, encoding: .utf8)
    }
}

NSApplication.shared.setActivationPolicy(.regular)
let settings = WKWebViewConfiguration()
let said = Said()
settings.userContentController.add(said, name: "said")
let page = WKWebView(frame: NSRect(x: 0, y: 0, width: 400, height: 300), configuration: settings)
let w = NSWindow(contentRect: NSRect(x: 500, y: 300, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
w.title = "Built with a web page"
w.contentView = page
w.orderFrontRegardless()
page.loadHTMLString("<button>Count</button><script>webkit.messageHandlers.said.postMessage('the page ran')</script>", baseURL: nil)
NSApplication.shared.run()
