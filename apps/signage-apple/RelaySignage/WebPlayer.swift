#if os(iOS)
import Network
import UIKit
import WebKit

/// Shows a screen's own page from Relay in a web view, so it plays exactly what a browser at that address would. What the page
/// asks Relay for goes through `Proxy`, which answers for Relay while it is away.
///
/// The web view is given no bridge into the app: a playlist can hold any web page.
@MainActor
final class WebPlayer: NSObject, Player, WKNavigationDelegate {
    private static let retry: Duration = .seconds(5)
    private static let afterCrash: Duration = .seconds(1)

    let view = UIView()
    var failed: (Bool) -> Void = { _ in }
    private let keeper: Keeper
    private let proxy: Proxy
    private var showing: Proxy.Source?
    private var web: WKWebView?
    private var opening: Task<Void, Never>?
    private var syncing: Task<Void, Never>?
    private var syncedAt = ContinuousClock.now - .seconds(3600)

    init(_ keeper: Keeper) {
        self.keeper = keeper
        proxy = Proxy(keeper)
        super.init()
        view.backgroundColor = .black
    }

    func show(_ address: Address, _ path: String) { open(.screen(address, path: path)) }

    func showDemo() { open(.demo) }

    private func open(_ source: Proxy.Source) {
        if source == showing, web != nil || opening != nil { return }
        showing = source
        syncing?.cancel()
        syncing = nil
        syncedAt = .now - .seconds(3600)
        build()
        sync()
    }

    /// Someone may press a board's buttons. A playlist has nothing to press, and a web page in it must not be steered.
    var takesInput: Bool { web?.url?.path.hasPrefix("/board/") == true }

    func stop() {
        showing = nil
        syncing?.cancel()
        syncing = nil
        opening?.cancel()
        opening = nil
        drop()
        proxy.serve(nil)
        proxy.stop()
    }

    /// iOS closes the proxy's port while the app is away, so the page is opened again on the way back.
    func pause() {
        opening?.cancel()
        opening = nil
        drop()
        proxy.stop()
    }

    func resume() {
        if showing != nil, web == nil, opening == nil { build() }
    }

    private func drop() {
        web?.navigationDelegate = nil
        web?.stopLoading()
        web?.removeFromSuperview()
        web = nil
    }

    private func build(after wait: Duration = .zero) {
        opening?.cancel()
        opening = Task {
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled, let source = showing, let url = source.url else { return }
            proxy.serve(source)
            do {
                let port = try await proxy.start()
                guard !Task.isCancelled else { return }
                drop()
                let fresh = make(port)
                fresh.frame = view.bounds
                fresh.autoresizingMask = [.flexibleWidth, .flexibleHeight]
                view.addSubview(fresh)
                web = fresh
                fresh.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
                opening = nil
            } catch {
                guard !Task.isCancelled else { return }
                NSLog("the page could not be opened: \(error)")
                build(after: Self.retry)
            }
        }
    }

    private func make(_ port: NWEndpoint.Port) -> WKWebView {
        var through = ProxyConfiguration(socksv5Proxy: .hostPort(host: .ipv4(.loopback), port: port))
        through.applyCredential(username: proxy.user, password: proxy.password)
        // Nothing may go round the proxy: a page would then stop at the first request Relay is not there to answer.
        through.allowFailover = false
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.websiteDataStore.proxyConfigurations = [through]
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []
        config.allowsAirPlayForMediaPlayback = false
        config.allowsPictureInPictureMediaPlayback = false
        let out = WKWebView(frame: .zero, configuration: config)
        out.navigationDelegate = self
        out.isOpaque = false
        out.backgroundColor = .black
        out.scrollView.backgroundColor = .black
        out.scrollView.isScrollEnabled = false
        out.scrollView.contentInsetAdjustmentBehavior = .never
        out.allowsLinkPreview = false
        #if DEBUG
        out.isInspectable = true
        #endif
        return out
    }

    // MARK: - the page

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let frame = action.targetFrame else { return .cancel }
        guard frame.isMainFrame else { return .allow }
        // The player and a board send each other to another port of the same Relay. Nothing goes anywhere else.
        return action.request.url?.host() == showing?.url?.host() ? .allow : .cancel
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        guard response.isForMainFrame, let http = response.response as? HTTPURLResponse, http.statusCode >= 400 else { return .allow }
        pageFailed(webView)
        return .cancel
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        if webView === web { failed(false) }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) { pageFailed(webView) }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { pageFailed(webView) }

    private func pageFailed(_ webView: WKWebView) {
        guard webView === web, opening == nil else { return }
        failed(true)
        build(after: Self.retry)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard webView === web else { return }
        NSLog("the page's process ended; opening it again")
        drop()
        build(after: Self.afterCrash)
    }

    // MARK: - keeping up with Relay

    func sync() {
        guard case .screen(let address, let path) = showing, syncing == nil, .now - syncedAt >= .seconds(60) else { return }
        syncedAt = .now
        syncing = Task {
            let newer = (try? await keeper.sync(address, path, page: true)) ?? false
            guard !Task.isCancelled else { return }
            syncing = nil
            if newer { build() }
        }
    }
}
#endif
