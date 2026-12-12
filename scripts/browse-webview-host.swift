// Standalone benchmark host. Build with xcrun swiftc -O; the runner supplies
// the loopback renderer URL and drives the page through the local test server.
import AppKit
import WebKit

private func send(_ message: [String: Any]) {
    let data = try! JSONSerialization.data(withJSONObject: message, options: [.sortedKeys])
    FileHandle.standardOutput.write(data + Data([10]))
}

// These scalar WebKit SPI getters are optional at runtime. Query the actual
// view and data store so launchd-managed XPC helpers can be identified without
// counting unrelated WebKit processes or changing any WebKit settings.
private func liveProcessID(_ object: NSObject, _ name: String) -> pid_t? {
    let selector = NSSelectorFromString(name)
    guard object.responds(to: selector), let implementation = object.method(for: selector) else {
        return nil
    }
    typealias Getter = @convention(c) (AnyObject, Selector) -> pid_t
    let getPID = unsafeBitCast(implementation, to: Getter.self)
    let pid = getPID(object, selector)
    return pid > 0 ? pid : nil
}

@MainActor
private final class BenchmarkHost: NSObject, NSApplicationDelegate, NSWindowDelegate, WKNavigationDelegate {
    let url: URL
    let dataStore = WKWebsiteDataStore.nonPersistent()
    var window: NSPanel!
    var webView: WKWebView!
    var loaded = false

    init(url: URL) {
        self.url = url
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let frame = NSRect(x: 0, y: 0, width: 1024, height: 700)
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = dataStore
        webView = WKWebView(frame: frame, configuration: configuration)
        webView.navigationDelegate = self

        window = NSPanel(
            contentRect: frame,
            styleMask: [.titled, .closable, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        window.delegate = self
        window.title = "900DB Browse WebKit benchmark"
        window.hidesOnDeactivate = false
        window.contentView = webView
        window.center()
        window.orderFrontRegardless()
        webView.load(URLRequest(url: url))

        DispatchQueue.global(qos: .utility).async { [weak self] in
            while let command = readLine(), command != "quit" {
                DispatchQueue.main.async {
                    switch command {
                    case "pids": self?.reportProcesses(event: "pids")
                    default: self?.fail("Unknown WebKit host command")
                    }
                }
            }
            DispatchQueue.main.async {
                NSApp.terminate(nil)
            }
        }
    }

    func windowWillClose(_ notification: Notification) {
        NSApp.terminate(nil)
    }

    private func permits(_ navigationURL: URL?) -> Bool {
        navigationURL?.scheme == url.scheme
            && navigationURL?.host == url.host
            && navigationURL?.port == url.port
            && navigationURL?.user == nil
            && navigationURL?.password == nil
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        // Exclude popups and nested frames. The server CSP restricts subresources.
        decisionHandler(action.targetFrame?.isMainFrame == true && permits(action.request.url) ? .allow : .cancel)
    }

    func webView(
        _ webView: WKWebView,
        decidePolicyFor response: WKNavigationResponse,
        decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
    ) {
        guard permits(response.response.url),
              let http = response.response as? HTTPURLResponse,
              (200..<300).contains(http.statusCode),
              response.canShowMIMEType else {
            decisionHandler(.cancel)
            fail("WebKit refused the benchmark navigation response")
        }
        decisionHandler(.allow)
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard !loaded else { return }
        loaded = true
        reportProcesses(event: "ready")
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        fail("WebKit navigation failed (code \((error as NSError).code))")
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        fail("WebKit provisional navigation failed (code \((error as NSError).code))")
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        fail("Benchmark WebContent process terminated")
    }

    private func reportProcesses(event: String) {
        let webContent = liveProcessID(webView, "_webProcessIdentifier")
        let network = liveProcessID(dataStore, "_networkProcessIdentifier")
        let gpu = liveProcessID(webView, "_gpuProcessIdentifier")
        let webKitBuild = Bundle(for: WKWebView.self).object(forInfoDictionaryKey: "CFBundleVersion")
        send([
            "event": event,
            "host_pid": getpid(),
            "web_content_pid": webContent.map { $0 as Any } ?? NSNull(),
            "network_pid": network.map { $0 as Any } ?? NSNull(),
            "gpu_pid": gpu.map { $0 as Any } ?? NSNull(),
            "webkit_build": webKitBuild ?? NSNull(),
        ])
    }

    private func fail(_ message: String) -> Never {
        send(["event": "error", "message": message])
        exit(EXIT_FAILURE)
    }
}

guard CommandLine.arguments.count == 2,
      let url = URL(string: CommandLine.arguments[1]),
      url.scheme == "http",
      url.host == "127.0.0.1",
      url.user == nil,
      url.password == nil,
      let port = url.port,
      (1...65535).contains(port) else {
    send(["event": "error", "message": "Usage: browse-webview-host http://127.0.0.1:<port>/<path>"])
    exit(EXIT_FAILURE)
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let host = BenchmarkHost(url: url)
    app.delegate = host
    withExtendedLifetime(host) {
        app.run()
    }
}
