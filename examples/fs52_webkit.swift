import AppKit
import WebKit

// Offline HTML only, no browser session, no window, no navigation to external sites.
final class Fixture: NSObject, WKNavigationDelegate {
    let web = WKWebView(frame: .zero)
    var done = false
    var result: String?
    let js: String
    init(_ js: String) { self.js = js }
    func start() {
        web.navigationDelegate = self
        web.loadHTMLString("<main><section><button>fixture</button></section><aside></aside></main>", baseURL: nil)
    }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        let setup = js.replacingOccurrences(of: "export function", with: "function") + """
        ;window.deltas=[];window.stopObservation=observeDom(document.querySelector('main'),1,x=>window.deltas.push(x));
        if(window.stopObservation.resolve(4)!==document.querySelector('button'))throw new Error("identity");
        document.querySelector('button').setAttribute('role','switch');
        """
        webView.evaluateJavaScript(setup) { _, error in
            if error != nil { self.done = true; return }
            DispatchQueue.main.asyncAfter(deadline: .now()+0.15) {
                webView.evaluateJavaScript("JSON.stringify(window.deltas)") { value, _ in
                    self.result = value as? String
                    self.done = true
                }
            }
        }
    }
}
guard CommandLine.arguments.count == 2 else {exit(2)}
let app = NSApplication.shared
app.setActivationPolicy(.prohibited)
let fixture = Fixture(try String(contentsOfFile: CommandLine.arguments[1],encoding:.utf8))
fixture.start()
let until = Date().addingTimeInterval(12)
while !fixture.done && Date() < until {
    RunLoop.current.run(until: Date().addingTimeInterval(0.05))
}
guard let result=fixture.result else {exit(3)}
print(result)
