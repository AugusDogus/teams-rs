import AppKit
import WebKit

// Use a fresh WebKit store so deleting the application's cookie jar signs out
// completely. Only Microsoft login cookies are persisted, with owner access.
final class Login: NSObject, NSWindowDelegate, WKHTTPCookieStoreObserver, WKNavigationDelegate, WKUIDelegate {
    private let cookieURL: URL
    private let webView: WKWebView
    private let window: NSWindow
    private let cookieStore: WKHTTPCookieStore
    private var cookieTimer: Timer?
    private var verification = LoginVerification()

    init(cookieURL: URL) {
        self.cookieURL = cookieURL
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        cookieStore = config.websiteDataStore.httpCookieStore
        // WKWebView omits Safari's Version token by default, which Teams
        // rejects before reaching sign-in. Identify the installed WebKit host.
        if let safariURL = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.Safari"),
           let version = Bundle(url: safariURL)?.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
            config.applicationNameForUserAgent = "Version/\(version) Safari/605.1.15"
        }
        webView = WKWebView(frame: .zero, configuration: config)
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 520, height: 720),
                          styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        super.init()
        receiveVerificationResults()
        window.title = "Sign in to Microsoft Teams"
        window.delegate = self
        window.contentView = webView
        webView.navigationDelegate = self
        webView.uiDelegate = self
        cookieStore.add(self)
        // Some WebKit versions do not notify observers for network-set
        // HttpOnly cookies. Poll the retained store as the Linux login does.
        cookieTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            guard let self = self else { return }
            self.cookiesDidChange(in: self.cookieStore)
        }
        window.center()
        window.makeKeyAndOrderFront(nil)
        if let url = URL(string: "https://teams.cloud.microsoft/") {
            webView.load(URLRequest(url: url))
        }
    }

    func cookiesDidChange(in cookieStore: WKHTTPCookieStore) {
        cookieStore.getAllCookies { [weak self] cookies in
            guard let self = self else { return }
            let loginCookies = cookies.filter {
                let domain = $0.domain.trimmingCharacters(in: CharacterSet(charactersIn: "."))
                return domain == "login.microsoftonline.com" || domain == "microsoftonline.com"
            }
            let hasAuth = loginCookies.contains(where: { $0.name == "ESTSAUTHPERSISTENT" || $0.name == "ESTSAUTH" })
            guard self.verification.begin(url: self.webView.url, hasAuth: hasAuth) else { return }
            let lines = loginCookies.map { cookie in
                let domain = (cookie.isHTTPOnly ? "#HttpOnly_" : "") + cookie.domain
                return [domain, cookie.domain.hasPrefix(".") ? "TRUE" : "FALSE", cookie.path,
                        cookie.isSecure ? "TRUE" : "FALSE",
                        String(Int(cookie.expiresDate?.timeIntervalSince1970 ?? 0)),
                        cookie.name, cookie.value].joined(separator: "\t")
            }
            do {
                let directory = self.cookieURL.deletingLastPathComponent()
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true,
                                                        attributes: [.posixPermissions: 0o700])
                let data = Data(("# Netscape HTTP Cookie File\n" + lines.joined(separator: "\n") + "\n").utf8)
                // A private temporary file keeps credentials private before the rename too.
                let temporary = directory.appendingPathComponent(UUID().uuidString)
                defer { try? FileManager.default.removeItem(at: temporary) }
                guard FileManager.default.createFile(atPath: temporary.path, contents: nil,
                                                      attributes: [.posixPermissions: 0o600]) else {
                    fail("Could not create the login cookie file. Check access to Application Support and try again.")
                }
                try data.write(to: temporary)
                guard rename(temporary.path, self.cookieURL.path) == 0 else {
                    fail("Could not save login cookies. Check access to Application Support and try again.")
                }
            } catch {
                fail("Could not save login cookies. Check access to Application Support and try again.")
            }
            // V = verify the saved cookies. Rust replies S (session ready)
            // or R (retry); credentials never travel over the control pipes.
            do {
                try FileHandle.standardOutput.write(contentsOf: Data("V".utf8))
            } catch {
                fail("The app disconnected before sign-in completed. Reopen the app to try again.")
            }
        }
    }

    private func receiveVerificationResults() {
        DispatchQueue.global(qos: .utility).async { [weak self] in
            var byte: UInt8 = 0
            while true {
                let count = read(STDIN_FILENO, &byte, 1)
                if count < 0 && errno == EINTR { continue }
                guard count == 1 else { exit(1) } // Parent exited or closed its pipe.
                switch byte {
                case 83: // S: session successfully minted, close before the main window opens.
                    DispatchQueue.main.async { exit(0) }
                    return
                case 82: // R: keep the browser open for another attempt.
                    DispatchQueue.main.async { [weak self] in self?.verification.retry() }
                default:
                    fail("Invalid login response from the app. Rebuild and reopen the app.")
                }
            }
        }
    }

    func windowWillClose(_ notification: Notification) {
        fail("Login window closed before sign-in completed.")
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if navigationAction.targetFrame == nil { webView.load(navigationAction.request) }
        return nil
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation?, withError error: Error) {
        if (error as NSError).code == NSURLErrorCancelled { return }
        let alert = NSAlert()
        alert.messageText = "The sign-in page could not load"
        alert.informativeText = "Check your internet connection, then close and reopen the app to try again."
        alert.runModal()
    }
}
