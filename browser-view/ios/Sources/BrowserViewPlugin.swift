import AdBanner
import Network
import Tauri
import UIKit
import WebKit

struct NavigateArgs: Decodable {
  let url: String
  let script: String
  let x: Double
  let y: Double
  let width: Double
  let height: Double
}

struct SetBoundsArgs: Decodable {
  let visible: Bool
  let x: Double
  let y: Double
  let width: Double
  let height: Double
}

struct SetProxyArgs: Decodable {
  let port: UInt16
}

struct LoadBannerArgs: Decodable {
  let unitId: String
}

/// WebRTC finds its own way to other computers, past any proxy, and shows them the real address.
private let blockWebRTC = """
  for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "WebTransport"]) {
    if (name in window) Object.defineProperty(window, name, { value: undefined });
  }
  """

class BrowserViewPlugin: Plugin, WKNavigationDelegate, WKUIDelegate {
  private weak var ui: WKWebView?
  private var page: WKWebView?
  private var script: String?
  private var usesProxy = false
  private let banner = AdBanner()

  @objc public override func load(webview: WKWebView) {
    ui = webview
    // The UI pads itself with env(safe-area-inset-*) and never scrolls as a whole.
    webview.scrollView.contentInsetAdjustmentBehavior = .never
    webview.scrollView.bounces = false
  }

  @objc public func navigate(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(NavigateArgs.self)
    guard let url = URL(string: args.url) else {
      invoke.reject("Invalid URL '\(args.url)'")
      return
    }
    DispatchQueue.main.async {
      guard let ui = self.ui else {
        invoke.reject("The browser UI is not ready")
        return
      }
      let view = self.page ?? self.createPage(over: ui)
      self.page = view
      self.setScript(args.script, in: view)
      self.place(view, CGRect(x: args.x, y: args.y, width: args.width, height: args.height))
      view.isHidden = false
      view.load(URLRequest(url: url))
      invoke.resolve()
    }
  }

  @objc public func setBounds(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SetBoundsArgs.self)
    onPage(invoke) { view in
      if args.visible {
        self.place(view, CGRect(x: args.x, y: args.y, width: args.width, height: args.height))
      }
      view.isHidden = !args.visible
    }
  }

  /// The proxy applies to all web views of the app. The UI loads nothing from the network.
  @objc public func setProxy(_ invoke: Invoke) throws {
    let port = try invoke.parseArgs(SetProxyArgs.self).port
    DispatchQueue.main.async {
      guard #available(iOS 17.0, *) else {
        if port == 0 { invoke.resolve() } else { invoke.reject("The VPN needs iOS 17 or later.") }
        return
      }
      self.page?.stopLoading()
      self.page?.removeFromSuperview()
      self.page = nil
      self.script = nil
      self.usesProxy = port != 0
      // Google's ads do not go through the proxy, and would see the real address.
      if self.usesProxy { self.banner.remove() }
      var configurations: [ProxyConfiguration] = []
      if let port = NWEndpoint.Port(rawValue: port), self.usesProxy {
        configurations = [ProxyConfiguration(socksv5Proxy: .hostPort(host: "127.0.0.1", port: port))]
      }
      WKWebsiteDataStore.default().proxyConfigurations = configurations
      invoke.resolve()
    }
  }

  @objc public func loadBanner(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(LoadBannerArgs.self)
    DispatchQueue.main.async {
      guard !self.usesProxy, let ui = self.ui, let controller = self.manager.viewController else {
        invoke.resolve(["loaded": false, "privacyOptions": false])
        return
      }
      self.banner.loadUnit(args.unitId, from: controller) { loaded in
        if loaded, let view = self.banner.view {
          view.isHidden = true
          (ui.superview ?? ui).addSubview(view)
        }
        invoke.resolve(["loaded": loaded, "privacyOptions": self.banner.needsPrivacyOptions])
      }
    }
  }

  /// Centers the banner in the ad strip.
  @objc public func placeBanner(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SetBoundsArgs.self)
    DispatchQueue.main.async {
      if let view = self.banner.view {
        let size = CGSize(width: 320, height: 50)
        let origin = CGPoint(
          x: args.x + (args.width - size.width) / 2, y: args.y + (args.height - size.height) / 2)
        self.place(view, CGRect(origin: origin, size: size))
        if view.isHidden && args.visible { NSLog("LeanBrowser: AdMob ad shown in %@", "\(view.frame)") }
        view.isHidden = !args.visible
      }
      invoke.resolve()
    }
  }

  @objc public func showAdPrivacy(_ invoke: Invoke) {
    DispatchQueue.main.async {
      guard let controller = self.manager.viewController else {
        invoke.resolve()
        return
      }
      self.banner.showPrivacyOptions(from: controller) { invoke.resolve() }
    }
  }

  @objc public func hide(_ invoke: Invoke) {
    onPage(invoke) { $0.isHidden = true }
  }

  @objc public func url(_ invoke: Invoke) {
    DispatchQueue.main.async {
      invoke.resolve(["url": self.page?.url?.absoluteString ?? ""])
    }
  }

  @objc public func back(_ invoke: Invoke) {
    onPage(invoke) { $0.goBack() }
  }

  @objc public func forward(_ invoke: Invoke) {
    onPage(invoke) { $0.goForward() }
  }

  @objc public func reload(_ invoke: Invoke) {
    onPage(invoke) { $0.reload() }
  }

  private func onPage(_ invoke: Invoke, _ action: @escaping (WKWebView) -> Void) {
    DispatchQueue.main.async {
      if let view = self.page { action(view) }
      invoke.resolve()
    }
  }

  private func createPage(over ui: WKWebView) -> WKWebView {
    let config = WKWebViewConfiguration()
    config.allowsInlineMediaPlayback = true
    let view = WKWebView(frame: .zero, configuration: config)
    view.navigationDelegate = self
    view.uiDelegate = self
    view.allowsBackForwardNavigationGestures = true
    // The page area is already clear of the notch and the home indicator.
    view.scrollView.contentInsetAdjustmentBehavior = .never
    (ui.superview ?? ui).addSubview(view)
    return view
  }

  /// Bounds arrive in CSS pixels, which are points on iOS, relative to the UI webview.
  private func place(_ view: UIView, _ rect: CGRect) {
    guard let ui = ui, let host = view.superview else { return }
    view.frame = host === ui ? rect : ui.convert(rect, to: host)
  }

  private func setScript(_ source: String, in view: WKWebView) {
    guard source != script else { return }
    script = source
    let controller = view.configuration.userContentController
    controller.removeAllUserScripts()
    if usesProxy {
      controller.addUserScript(
        WKUserScript(source: blockWebRTC, injectionTime: .atDocumentStart, forMainFrameOnly: false))
    }
    if !source.isEmpty {
      controller.addUserScript(
        WKUserScript(source: source, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
    }
  }

  func webView(
    _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
    decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
  ) {
    guard let url = action.request.url else {
      decisionHandler(.cancel)
      return
    }
    switch url.scheme?.lowercased() {
    case "http", "https", "about", "data", "blob":
      decisionHandler(.allow)
    case "mailto", "tel", "sms":
      if action.navigationType == .linkActivated { UIApplication.shared.open(url) }
      decisionHandler(.cancel)
    default:
      decisionHandler(.cancel)
    }
  }

  /// Links that ask for a new window open in the same view.
  func webView(
    _ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
    for action: WKNavigationAction, windowFeatures: WKWindowFeatures
  ) -> WKWebView? {
    if action.targetFrame == nil { webView.load(action.request) }
    return nil
  }
}

@_cdecl("init_plugin_browser_view")
func initPlugin() -> Plugin {
  return BrowserViewPlugin()
}
