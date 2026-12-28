import AdBanner
import Network
import Tauri
import UIKit
import WebKit

struct NavigateArgs: Decodable {
  let url: String
  let incognito: Bool
  let script: String
  /// Runs before anything of the page does.
  let startScript: String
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

struct FilterArgs: Decodable {
  let name: String
  /// The rules to compile, or nil to look for ones that are compiled already.
  let file: String?
}

struct UseFiltersArgs: Decodable {
  let names: [String]
}

struct AskArgs: Decodable {
  let script: String
}

struct SaveVideoArgs: Decodable {
  let video: String
  let audio: String?
  let name: String
}

struct OpenVideoArgs: Decodable {
  let place: String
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
  private var proxyPort: UInt16 = 0
  /// The cookies and files of the private tabs, only in memory, while there are any.
  private var privateStore: WKWebsiteDataStore?
  private var pageIsPrivate = false
  private var lastCrash = Date.distantPast
  private let banner = AdBanner()
  /// The ad blocker's rules that WebKit has compiled, and which of them are in use.
  private var filters: [String: WKContentRuleList] = [:]
  private var usedFilters: [String] = []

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
      if self.page != nil && self.pageIsPrivate != args.incognito { self.closePage() }
      self.pageIsPrivate = args.incognito
      let view = self.page ?? self.createPage(over: ui)
      self.page = view
      self.setScript(args.script, atStart: args.startScript, in: view)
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
      self.closePage()
      self.usesProxy = port != 0
      self.proxyPort = port
      // Google's ads do not go through the proxy, and would see the real address.
      if self.usesProxy { self.banner.remove() }
      self.useProxy(in: WKWebsiteDataStore.default())
      if let store = self.privateStore { self.useProxy(in: store) }
      invoke.resolve()
    }
  }

  @available(iOS 17.0, *)
  private func useProxy(in store: WKWebsiteDataStore) {
    var configurations: [ProxyConfiguration] = []
    if let port = NWEndpoint.Port(rawValue: proxyPort), usesProxy {
      configurations = [ProxyConfiguration(socksv5Proxy: .hostPort(host: "127.0.0.1", port: port))]
    }
    store.proxyConfigurations = configurations
  }

  private func closePage() {
    page?.stopLoading()
    page?.removeFromSuperview()
    page = nil
    script = nil
  }

  /// Closes the private page and forgets what the private pages kept.
  @objc public func endPrivate(_ invoke: Invoke) {
    DispatchQueue.main.async {
      if self.pageIsPrivate { self.closePage() }
      self.privateStore = nil
      invoke.resolve()
    }
  }

  /// Deletes what sites have kept, except for the private pages.
  @objc public func clearData(_ invoke: Invoke) {
    DispatchQueue.main.async {
      WKWebsiteDataStore.default().removeData(
        ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast
      ) { invoke.resolve() }
    }
  }

  @objc public func prepareFilter(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(FilterArgs.self)
    let rules = try args.file.map { try String(contentsOfFile: $0, encoding: .utf8) }
    DispatchQueue.main.async {
      guard let store = WKContentRuleListStore.default() else {
        invoke.reject("There is no store for content rules")
        return
      }
      let done = { (list: WKContentRuleList?, error: Error?) in
        guard let list = list else {
          invoke.reject("\(args.name): \(error?.localizedDescription ?? "no rules")")
          return
        }
        self.filters[args.name] = list
        invoke.resolve()
      }
      if let rules = rules {
        store.compileContentRuleList(
          forIdentifier: args.name, encodedContentRuleList: rules, completionHandler: done)
      } else {
        store.lookUpContentRuleList(forIdentifier: args.name, completionHandler: done)
      }
    }
  }

  @objc public func useFilters(_ invoke: Invoke) throws {
    let names = try invoke.parseArgs(UseFiltersArgs.self).names
    DispatchQueue.main.async {
      self.usedFilters = names
      if let view = self.page { self.applyFilters(to: view) }
      invoke.resolve()
    }
  }

  private func applyFilters(to view: WKWebView) {
    let controller = view.configuration.userContentController
    controller.removeAllContentRuleLists()
    for name in usedFilters {
      if let list = filters[name] { controller.add(list) }
    }
  }

  /// Runs a script in the page and returns its answer as JSON.
  @objc public func ask(_ invoke: Invoke) throws {
    let script = try invoke.parseArgs(AskArgs.self).script
    DispatchQueue.main.async {
      guard let view = self.page else {
        invoke.resolve(["json": ""])
        return
      }
      view.evaluateJavaScript("JSON.stringify(\(script))") { result, _ in
        invoke.resolve(["json": result as? String ?? ""])
      }
    }
  }

  /// Puts a video in the app's folder in the Files app.
  @objc public func saveVideo(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(SaveVideoArgs.self)
    VideoSaver.save(video: args.video, audio: args.audio, name: args.name) { result in
      switch result {
      case .success(let file): invoke.resolve(["place": file.lastPathComponent])
      case .failure(let error): invoke.reject("The video could not be saved: \(error.localizedDescription)")
      }
    }
  }

  @objc public func openVideo(_ invoke: Invoke) throws {
    let args = try invoke.parseArgs(OpenVideoArgs.self)
    DispatchQueue.main.async {
      guard let folder = try? VideoSaver.folder(),
        var link = URLComponents(
          url: folder.appendingPathComponent(args.place), resolvingAgainstBaseURL: false)
      else {
        invoke.reject("The file is gone")
        return
      }
      link.scheme = "shareddocuments"  // The Files app.
      if let url = link.url { UIApplication.shared.open(url) }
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
    if pageIsPrivate {
      let store = privateStore ?? .nonPersistent()
      if privateStore == nil, #available(iOS 17.0, *) { useProxy(in: store) }
      privateStore = store
      config.websiteDataStore = store
    }
    let view = WKWebView(frame: .zero, configuration: config)
    view.navigationDelegate = self
    view.uiDelegate = self
    view.allowsBackForwardNavigationGestures = true
    // The page area is already clear of the notch and the home indicator.
    view.scrollView.contentInsetAdjustmentBehavior = .never
    (ui.superview ?? ui).addSubview(view)
    applyFilters(to: view)
    return view
  }

  /// Bounds arrive in CSS pixels, which are points on iOS, relative to the UI webview.
  private func place(_ view: UIView, _ rect: CGRect) {
    guard let ui = ui, let host = view.superview else { return }
    view.frame = host === ui ? rect : ui.convert(rect, to: host)
  }

  private func setScript(_ source: String, atStart start: String, in view: WKWebView) {
    guard source != script else { return }
    script = source
    let controller = view.configuration.userContentController
    controller.removeAllUserScripts()
    if usesProxy {
      controller.addUserScript(
        WKUserScript(source: blockWebRTC, injectionTime: .atDocumentStart, forMainFrameOnly: false))
    }
    controller.addUserScript(
      WKUserScript(source: start, injectionTime: .atDocumentStart, forMainFrameOnly: false))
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

  /// iOS ends a page's process when it crashes or needs too much memory, which leaves a white page.
  func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
    // Once a page has done this twice in a short time, only the user loads it again.
    let now = Date()
    let again = now.timeIntervalSince(lastCrash) < 30
    lastCrash = now
    if !again { webView.reload() }
  }

  /// Files that WebKit can't show, or that the site wants saved, go to the app's folder in the Files app.
  func webView(
    _ webView: WKWebView, decidePolicyFor response: WKNavigationResponse,
    decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void
  ) {
    let header = (response.response as? HTTPURLResponse)?
      .value(forHTTPHeaderField: "Content-Disposition")
    let isFile = header?.lowercased().hasPrefix("attachment") == true
    if #available(iOS 14.5, *), isFile || !response.canShowMIMEType {
      decisionHandler(.download)
    } else {
      decisionHandler(.allow)
    }
  }

  @available(iOS 14.5, *)
  func webView(
    _ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload
  ) {
    download.delegate = self
  }

  /// Asks first, because a page can start this by itself.
  @available(iOS 14.5, *)
  func download(
    _ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String,
    completionHandler: @escaping (URL?) -> Void
  ) {
    let site = response.url?.host ?? "this page"
    let question = UIAlertController(
      title: "Save \(suggestedFilename) from \(site)?", message: nil, preferredStyle: .alert)
    question.addAction(UIAlertAction(title: "Don't", style: .cancel) { _ in completionHandler(nil) })
    question.addAction(
      UIAlertAction(title: "Save", style: .default) { _ in
        let name = suggestedFilename as NSString
        completionHandler(try? VideoSaver.freePlace(name.deletingPathExtension, name.pathExtension))
      })
    guard let controller = manager.viewController, controller.presentedViewController == nil else {
      completionHandler(nil)
      return
    }
    controller.present(question, animated: true)
  }

  @available(iOS 14.5, *)
  func downloadDidFinish(_ download: WKDownload) {
    say("Saved in the Files app, under LeanBrowser")
  }

  @available(iOS 14.5, *)
  func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
    // Pressing "Don't" also ends here.
    if (error as NSError).code != NSURLErrorCancelled {
      say("The file could not be saved: \(error.localizedDescription)")
    }
  }

  private func say(_ text: String) {
    guard let controller = manager.viewController, controller.presentedViewController == nil else { return }
    let alert = UIAlertController(title: text, message: nil, preferredStyle: .alert)
    alert.addAction(UIAlertAction(title: "OK", style: .default))
    controller.present(alert, animated: true)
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

@available(iOS 14.5, *)
extension BrowserViewPlugin: WKDownloadDelegate {}

@_cdecl("init_plugin_browser_view")
func initPlugin() -> Plugin {
  return BrowserViewPlugin()
}
