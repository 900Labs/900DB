// From the repository root on macOS, run npm run build && xcrun swift tests/webkit/zoom.swift
import AppKit
import WebKit

private func fail(_ reason: String) -> Never {
    print("FAIL WKWebView zoom: \(reason)")
    exit(EXIT_FAILURE)
}

@MainActor
private final class ZoomHost: NSObject, NSApplicationDelegate, WKURLSchemeHandler, WKNavigationDelegate {
    private let start = URL(string: "fixture://renderer/")!
    private var window: NSPanel!
    private var passed = true

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard let script = try? String(contentsOfFile: "tests/webkit/zoom.js", encoding: .utf8) else {
            fail("run from the repository root")
        }
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.setURLSchemeHandler(self, forURLScheme: "fixture")
        config.userContentController.addUserScript(WKUserScript(
            source: script, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        let frame = NSRect(x: 0, y: 0, width: 1024, height: 700)
        let web = WKWebView(frame: frame, configuration: config)
        web.navigationDelegate = self
        window = NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel],
                         backing: .buffered, defer: false)
        window.ignoresMouseEvents = true
        window.hidesOnDeactivate = false
        window.contentView = web
        window.orderBack(nil)
        web.load(URLRequest(url: start))
        DispatchQueue.main.asyncAfter(deadline: .now() + 45) { fail("timed out") }
    }

    // Serve only the built document and its hashed renderer assets. No HTTP server or IPC bridge.
    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        guard let url = task.request.url, url.host == start.host,
              url == start || url.path.range(of: #"^/assets/index-[a-zA-Z0-9_-]+\.(js|css)$"#,
                                              options: .regularExpression) != nil else {
            fail("unexpected resource")
        }
        let file = url == start ? "dist/index.html" : "dist" + url.path
        let mime = url == start ? "text/html" : (url.pathExtension == "js" ? "text/javascript" : "text/css")
        let headers = [
            "Content-Type": mime + "; charset=utf-8",
            "Content-Security-Policy": "default-src 'none'; script-src fixture:; style-src fixture: 'unsafe-inline'",
        ]
        guard let bytes = FileManager.default.contents(atPath: file),
              let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: headers)
        else { fail("missing renderer asset, run npm run build") }
        task.didReceive(response)
        task.didReceive(bytes)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {}

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        decisionHandler(action.targetFrame?.isMainFrame == true && action.request.url == start ? .allow : .cancel)
    }

    func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) {
        check(web, index: 0)
    }

    private func check(_ web: WKWebView, index: Int) {
        let steps = [1, 2, 4, 1]
        guard index < steps.count else { exit(passed ? EXIT_SUCCESS : EXIT_FAILURE) }
        let scale = steps[index]
        web.pageZoom = CGFloat(scale)
        web.callAsyncJavaScript(
            "return await window.checkZoom(scale)", arguments: ["scale": scale], in: nil, in: .page
        ) { [self] response in
            if NSApp.isActive || window.isKeyWindow { fail("unexpected window activation") }
            guard case .success(let value) = response, let result = value as? [String: Bool]
            else { fail("fixture failed to run") }
            let checks = [
                "viewport", "activity", "tabs", "pane", "overflow", "query", "browse",
                "queryRetained", "browseRetained", "queryHome", "browseHome",
            ]
            let failed = checks.filter { result[$0] != true }
            let size = "\(1024 / scale)×\(700 / scale)"
            if failed.isEmpty {
                print("PASS \(scale)× \(size)")
            } else {
                print("FAIL \(scale)× \(size) \(failed.joined(separator: ", "))")
                passed = false
            }
            check(web, index: index + 1)
        }
    }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    // A command-line host can already be prohibited from activating.
    if app.activationPolicy() != .prohibited {
        guard app.setActivationPolicy(.prohibited) else { fail("unable to prevent activation") }
    }
    guard app.activationPolicy() == .prohibited, !app.isActive else { fail("unexpected activation policy") }
    let host = ZoomHost()
    app.delegate = host
    withExtendedLifetime(host) { app.run() }
}
