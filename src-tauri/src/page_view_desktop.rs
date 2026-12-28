//! The web page area on Windows, macOS and Linux: one more webview inside the main window per tab.

use crate::vpn::Vpn;
use crate::shield;
use lean_browser_core::downloader::PAGE_SCAN;
use lean_browser_core::PageVideo;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(not(windows))]
use std::time::Instant;
use tauri::webview::{DownloadEvent, NewWindowResponse, PageLoadEvent, PermissionResponse, WebviewBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Rect, Url, Webview, WebviewUrl,
};
#[cfg(not(target_os = "macos"))]
use tauri::{webview::NewWindowFeatures, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

const TAB_PREFIX: &str = "tab-";
const POPUP_PREFIX: &str = "popup-";
/// Cookies and caches of pages that loaded through the VPN, on Windows and Linux.
const VPN_PAGES: &str = "vpn-pages";

pub struct Bounds {
    position: LogicalPosition<f64>,
    size: LogicalSize<f64>,
}

impl Bounds {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            position: LogicalPosition::new(x, y),
            size: LogicalSize::new(width.max(100.0), height.max(100.0)),
        }
    }
}

/// The tab that is showing. 0 is none.
static CURRENT: AtomicU32 = AtomicU32::new(0);

/// The open tabs that keep nothing once the last of them closes.
static PRIVATE: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());

/// What happens in a tab, for the interface.
#[derive(Clone, Serialize)]
struct PageEvent {
    tab: u32,
    kind: &'static str,
    value: String,
}

fn tell(app: &AppHandle, tab: u32, kind: &'static str, value: impl Into<String>) {
    let value = value.into();
    let _ = app.emit_to("main", "page", PageEvent { tab, kind, value });
}

fn label(tab: u32) -> String {
    format!("{TAB_PREFIX}{tab}")
}

fn view(app: &AppHandle) -> Option<Webview> {
    app.get_webview(&label(CURRENT.load(Ordering::SeqCst)))
}

pub fn tabs(app: &AppHandle) -> impl Iterator<Item = Webview> {
    app.webviews()
        .into_iter()
        .filter(|(label, _)| label.starts_with(TAB_PREFIX))
        .map(|(_, webview)| webview)
}

fn place(webview: &Webview, bounds: Bounds) -> tauri::Result<()> {
    webview.set_bounds(Rect {
        position: bounds.position.into(),
        size: bounds.size.into(),
    })
}

/// Shows a tab, which keeps its page while other tabs are in front. `load` opens `url` also when
/// the tab has a page already.
pub async fn show(
    app: &AppHandle,
    tab: u32,
    url: Url,
    load: bool,
    private: bool,
    inject_js: &str,
    bounds: Bounds,
) -> Result<(), String> {
    CURRENT.store(tab, Ordering::SeqCst);
    let open = view(app);
    if let Some(webview) = &open {
        if load {
            webview.navigate(url.clone()).map_err(|e| e.to_string())?;
        }
        let _ = place(webview, bounds);
        let _ = webview.show();
        let _ = webview.set_focus();
    } else {
        create(app, tab, url, private, inject_js, bounds)?;
    }
    for other in tabs(app).filter(|other| other.label() != label(tab)) {
        let _ = other.hide();
    }
    Ok(())
}

fn create(
    app: &AppHandle,
    tab: u32,
    url: Url,
    private: bool,
    inject_js: &str,
    bounds: Bounds,
) -> Result<(), String> {
    let window = app
        .get_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;
    let route = app.state::<Vpn>().route()?;
    let through_vpn = route.is_some();

    let (links, titles) = (app.clone(), app.clone());
    let (pages, files) = (app.clone(), app.clone());
    let opener = app.clone();
    let address = Arc::new(Mutex::new(url.to_string()));
    let opened_by = address.clone();
    let mut builder = WebviewBuilder::new(label(tab), WebviewUrl::External(url))
        .initialization_script_for_all_frames(LINKS)
        .initialization_script_for_all_frames(shield::YOUTUBE)
        .on_navigation(move |url| {
            let other_app = matches!(url.scheme(), "mailto" | "tel");
            if other_app {
                let _ = opener.opener().open_url(url.as_str(), None::<&str>);
            }
            !other_app
        })
        .on_new_window(move |url, features| {
            let web = matches!(url.scheme(), "http" | "https");
            let page = opened_by.lock().unwrap().clone();
            if web && shield::should_block(&links, url.as_str(), &page, "popup") {
                return NewWindowResponse::Deny;
            }
            // Sign-in windows have a size, and need to reach the page that opened them. They would
            // not have BLOCK_WEBRTC, so with the VPN on they become tabs like the rest.
            // An empty one is filled in by the page that opened it.
            let empty = matches!(url.scheme(), "about" | "blob");
            if !through_vpn && (empty || (web && features.size().is_some())) {
                #[cfg(not(target_os = "macos"))]
                return open_popup(&links, tab, private, features).unwrap_or(NewWindowResponse::Deny);
                // Here the windows of a page close with it.
                #[cfg(target_os = "macos")]
                return NewWindowResponse::Allow;
            }
            if web {
                tell(&links, tab, "open", url);
            }
            NewWindowResponse::Deny
        })
        // Without this a Mac gives every site the camera and the microphone without asking.
        .on_permission_request(|_, _| PermissionResponse::Default)
        .on_document_title_changed(move |_, title| tell(&titles, tab, "title", title))
        .on_page_load(move |webview, page| {
            // The initialization script stays as it was when the tab opened, and the ad blocker may
            // have been turned on or off since.
            let css = shield::cosmetic_css(&pages);
            let _ = webview.eval(crate::build_cosmetic_inject_js(&css));
            let _ = webview.eval(shield::youtube_switch(&pages));
            let kind = match page.event() {
                PageLoadEvent::Started => {
                    *address.lock().unwrap() = page.url().to_string();
                    "started"
                }
                PageLoadEvent::Finished => "finished",
            };
            tell(&pages, tab, kind, page.url().as_str());
        })
        // The files go to the Downloads folder, under a name that is still free.
        .on_download(move |_, event| {
            match event {
                DownloadEvent::Requested { destination, .. } => {
                    let name = destination.file_name().unwrap_or_default();
                    tell(&files, tab, "file-started", name.to_string_lossy());
                }
                DownloadEvent::Finished { success: true, .. } => tell(&files, tab, "file-saved", ""),
                _ => tell(&files, tab, "file-failed", ""),
            }
            true
        });
    #[cfg(not(windows))]
    {
        builder = builder
            .initialization_script(shield::NOTE_FAILED)
            .initialization_script(crate::PRECONNECT);
    }
    if !inject_js.is_empty() {
        builder = builder.initialization_script(inject_js);
    }
    #[cfg(target_os = "macos")]
    if let Some(agent) = crate::macos_agent::user_agent() {
        builder = builder.user_agent(&agent);
    }
    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(BROWSER_ARGS);
    }
    if let Some(port) = route {
        builder = through_proxy(app, builder, port)?;
    }
    if private {
        builder = without_traces(app, builder, route)?;
    }

    let webview = window
        .add_child(builder, bounds.position, bounds.size)
        .map_err(|e| format!("Failed to create native browser webview: {e}"))?;
    if private {
        PRIVATE.lock().unwrap().insert(tab);
    }
    #[cfg(windows)]
    let _ = crate::shortcuts::listen(app, &webview);
    let _ = shield::protect(app, &webview);
    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::WebViewExt;
        let crashed = webview.clone();
        let _ = webview.with_webview(move |view| {
            view.inner().connect_web_process_terminated(move |_, _| reload_crashed(&crashed));
        });
    }
    let _ = webview.set_focus();
    Ok(())
}

/// Opens a window for a page that asks for one. The ones that the system makes by itself outlive
/// their tab and can't be found again, and would go on loading things around the VPN.
#[cfg(not(target_os = "macos"))]
fn open_popup(
    app: &AppHandle,
    tab: u32,
    private: bool,
    features: NewWindowFeatures,
) -> tauri::Result<NewWindowResponse<tauri::Wry>> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let label = format!("{POPUP_PREFIX}{}", NEXT.fetch_add(1, Ordering::SeqCst));
    let blank = Url::parse("about:blank").expect("a valid address");
    let links = app.clone();
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::External(blank))
        .window_features(features)
        .incognito(private)
        .title("LeanBrowser")
        .on_document_title_changed(|window, title| {
            let _ = window.set_title(&title);
        })
        .on_new_window(move |url, _| {
            if matches!(url.scheme(), "http" | "https") {
                tell(&links, tab, "open", url);
            }
            NewWindowResponse::Deny
        })
        .build()?;

    // `window.close()` in the page ends only the page, and would leave an empty window.
    let popup = window.clone();
    window.with_webview(move |view| {
        #[cfg(windows)]
        unsafe {
            use webview2_com::WindowCloseRequestedEventHandler;
            let handler = WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                let _ = popup.close();
                Ok(())
            }));
            let mut token = 0;
            let _ = view
                .controller()
                .CoreWebView2()
                .and_then(|page| page.add_WindowCloseRequested(&handler, &mut token));
        }
        #[cfg(not(windows))]
        {
            use webkit2gtk::glib::object::ObjectExt;
            view.inner().connect_local("destroy", false, move |_| {
                let _ = popup.close();
                None
            });
        }
    })?;
    Ok(NewWindowResponse::Create { window })
}

/// Closes the windows that pages opened.
pub fn close_popups(app: &AppHandle) {
    let windows = app.webview_windows().into_iter();
    for (_, window) in windows.filter(|(label, _)| label.starts_with(POPUP_PREFIX)) {
        let _ = window.close();
    }
}

/// WebKit leaves a page white when its process crashes or needs too much memory. Windows says so
/// itself, with a button to reload.
#[cfg(not(windows))]
pub fn reload_crashed(webview: &Webview) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let last = LAST.lock().unwrap().replace(Instant::now());
    // Once it happens twice in a short time, only the person loads the page again.
    if last.is_some_and(|last| last.elapsed() < Duration::from_secs(30)) {
        return;
    }
    // WebKitGTK ignores a reload here, and after this it no longer has the address.
    #[cfg(target_os = "linux")]
    if let Ok(url) = webview.url() {
        let webview = webview.clone();
        tauri::async_runtime::spawn(async move { webview.navigate(url) });
    }
    #[cfg(target_os = "macos")]
    let _ = webview.reload();
}

/// Ends a tab's page, with its sound.
pub async fn close(app: &AppHandle, tab: u32) -> Result<(), String> {
    let last_private = {
        let mut private = PRIVATE.lock().unwrap();
        private.remove(&tab) && private.is_empty()
    };
    // The windows of private pages share their cookies, and would keep them alive.
    if last_private {
        close_popups(app);
        #[cfg(target_os = "macos")]
        let _ = app.run_on_main_thread(crate::macos_proxy::end_private);
    }
    app.get_webview(&label(tab))
        .map_or(Ok(()), |w| w.close().map_err(|e| e.to_string()))
}

/// Lets the user type in the interface instead of the page.
pub async fn focus_interface(app: &AppHandle) -> Result<(), String> {
    app.get_webview("main")
        .map_or(Ok(()), |w| w.set_focus().map_err(|e| e.to_string()))
}

pub async fn zoom(app: &AppHandle, scale: f64) -> Result<(), String> {
    view(app).map_or(Ok(()), |w| w.set_zoom(scale).map_err(|e| e.to_string()))
}

pub async fn print(app: &AppHandle) -> Result<(), String> {
    view(app).map_or(Ok(()), |w| w.print().map_err(|e| e.to_string()))
}

/// Selects the next place that has `text`. `again` leaves the one that is selected now.
pub async fn find(app: &AppHandle, text: &str, backwards: bool, again: bool) -> bool {
    let Ok(text) = serde_json::to_string(text) else {
        return false;
    };
    let js = format!(
        "(() => {{
           const selected = getSelection();
           if (!{again} && selected.rangeCount) selected.collapseToStart();
           return window.find({text}, false, {backwards}, true);
         }})()"
    );
    ask(app, &js).await.as_deref() == Some("true")
}

/// Pages may only open windows after a click or key press, and a click with ⌘ or Ctrl, or with the
/// middle button, opens a link in a new tab.
const LINKS: &str = r#"(() => {
  const open = window.open;
  window.open = function (...args) {
    return navigator.userActivation?.isActive === false ? null : open.apply(this, args);
  };
  const follow = (e) => {
    const newTab = e.button === 1 || (e.button === 0 && (/Mac/.test(navigator.platform) ? e.metaKey : e.ctrlKey));
    if (!newTab || !e.isTrusted || e.defaultPrevented) return;
    const link = e.composedPath().find((el) => el.localName === "a" && /^https?:/.test(el.href));
    if (!link) return;
    e.preventDefault();
    open.call(window, link.href, "_blank", "noopener");
  };
  window.addEventListener("click", follow);
  window.addEventListener("auxclick", follow);
})();"#;

/// WebRTC finds its own way to other computers, past any proxy, and shows them the real address.
const BLOCK_WEBRTC: &str = r#"for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "WebTransport"]) {
  if (name in window) Object.defineProperty(window, name, { value: undefined });
}"#;

/// Tauri's own arguments without `msSmartScreenProtection` in the list of what to turn off, so that
/// Windows warns of dangerous pages and files. Views that share a folder need the same arguments, so
/// `tauri.conf.json` repeats these for the interface.
#[cfg(any(windows, test))]
const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI --autoplay-policy=no-user-gesture-required";

/// Hands something that belongs to the main thread to a builder, which carries it back there.
#[cfg(not(windows))]
struct OnMain<T>(T);
#[cfg(not(windows))]
unsafe impl<T> Send for OnMain<T> {}

/// Lets a page keep its cookies and files only in memory, together with the other private tabs.
fn without_traces(
    app: &AppHandle,
    builder: WebviewBuilder<tauri::Wry>,
    _route: Option<u16>,
) -> Result<WebviewBuilder<tauri::Wry>, String> {
    let builder = builder.incognito(true);
    let open: Vec<u32> = PRIVATE.lock().unwrap().iter().copied().collect();
    let first = open.into_iter().find_map(|tab| app.get_webview(&label(tab)));

    // By itself, each view would have cookies of its own here, so that signing in would only work
    // in one tab.
    #[cfg(target_os = "linux")]
    if let Some(first) = first {
        let (tx, rx) = std::sync::mpsc::channel();
        first
            .with_webview(move |view| {
                let _ = tx.send(OnMain(view.inner()));
            })
            .map_err(|e| e.to_string())?;
        let related = rx.recv().map_err(|e| e.to_string())?;
        return Ok(builder.with_related_view(related.0));
    }
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let made = crate::macos_proxy::private_configuration(_route, first.is_none());
            let _ = tx.send(made.map(OnMain));
        })
        .map_err(|e| e.to_string())?;
        let configuration = rx.recv().map_err(|e| e.to_string())??;
        return Ok(builder.with_webview_configuration(configuration.0));
    }
    // On Windows the private views of one folder share them already.
    #[cfg(windows)]
    let _ = first;
    #[cfg(not(target_os = "macos"))]
    Ok(builder)
}

/// Deletes the cookies, saved data and cached files of all sites. Private tabs keep theirs, which
/// go when they close.
pub async fn clear_data(app: &AppHandle) -> Result<(), String> {
    let through_vpn = app.state::<Vpn>().route().map_or(true, |route| route.is_some());
    let private = PRIVATE.lock().unwrap().clone();
    let page = tabs(app).find(|page| !private.iter().any(|tab| page.label() == label(*tab)));
    let mut views: Vec<Webview> = app.get_webview("main").into_iter().collect();
    // Except on macOS, pages have a folder of their own while the VPN is on.
    let vpn_pages = page.filter(|_| through_vpn);
    if let Some(note) = clear_later(app) {
        if vpn_pages.is_some() {
            let _ = std::fs::remove_file(note);
        } else if note.parent().is_some_and(|folder| folder.exists()) {
            std::fs::write(note, "").map_err(|e| e.to_string())?;
        }
    }
    views.extend(vpn_pages);
    for view in views {
        view.clear_all_browsing_data().map_err(|e| e.to_string())?;
    }
    // The views do not say when they are done.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    Ok(())
}

/// The folder for pages that load through the VPN can only be cleared by such a page. Without one,
/// this file marks it, and `finish_clearing` deletes the folder at the next launch.
fn clear_later(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_local_data_dir().ok()?.join(VPN_PAGES).join("clear-at-launch"))
}

pub fn finish_clearing(app: &AppHandle) {
    if let Some(note) = clear_later(app).filter(|note| note.exists()) {
        if let Some(Err(error)) = note.parent().map(std::fs::remove_dir_all) {
            eprintln!("Could not clear the data of sites opened through the VPN: {error}");
        }
    }
}

/// Points a new page view at the VPN's proxy.
fn through_proxy(
    app: &AppHandle,
    builder: WebviewBuilder<tauri::Wry>,
    port: u16,
) -> Result<WebviewBuilder<tauri::Wry>, String> {
    let builder = builder.initialization_script_for_all_frames(BLOCK_WEBRTC);

    // Here the proxy belongs to a folder of cookies and caches, so the VPN needs its own.
    #[cfg(not(target_os = "macos"))]
    let builder = {
        let data = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
        let proxy = Url::parse(&format!("socks5://127.0.0.1:{port}")).map_err(|e| e.to_string())?;
        builder
            .data_directory(data.join(VPN_PAGES))
            .proxy_url(proxy)
    };
    // On macOS `set_proxy` has already done it.
    #[cfg(target_os = "macos")]
    let _ = (app, port);

    // This replaces the arguments that Tauri sets, so they are repeated here.
    #[cfg(windows)]
    let builder = builder.additional_browser_args(&format!(
        "{BROWSER_ARGS} --proxy-server=socks5://127.0.0.1:{port} \
         --force-webrtc-ip-handling-policy=disable_non_proxied_udp"
    ));
    Ok(builder)
}

/// Makes the next page load through the VPN's proxy, or directly for `None`. The pages that are open
/// close, because they still have connections of the other kind.
pub async fn set_proxy(app: &AppHandle, _port: Option<u16>) -> Result<(), String> {
    // Before the pages close, because it fails on a macOS that is too old, and then they stay open.
    #[cfg(target_os = "macos")]
    if _port.is_some() {
        set_macos_proxy(app, _port).await?;
    }
    close_popups(app);
    for webview in tabs(app) {
        webview.close().map_err(|e| e.to_string())?;
    }
    PRIVATE.lock().unwrap().clear();
    // After they have closed, so that none of them goes around the VPN.
    #[cfg(target_os = "macos")]
    if _port.is_none() {
        set_macos_proxy(app, None).await?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
async fn set_macos_proxy(app: &AppHandle, port: Option<u16>) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(crate::macos_proxy::set(port));
    })
    .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())?
}

pub async fn set_bounds(app: &AppHandle, bounds: Bounds, visible: bool) -> Result<(), String> {
    let Some(webview) = view(app) else {
        return Ok(());
    };
    if visible {
        place(&webview, bounds)
            .and_then(|_| webview.show())
            .map_err(|e| e.to_string())
    } else {
        webview.hide().map_err(|e| e.to_string())
    }
}

pub async fn hide(app: &AppHandle) -> Result<(), String> {
    view(app).map_or(Ok(()), |w| w.hide().map_err(|e| e.to_string()))
}

/// The address of the open page, which changes as the user follows links.
pub async fn url(app: &AppHandle) -> Option<String> {
    view(app)?.url().ok().map(Into::into)
}

pub async fn back(app: &AppHandle) -> Result<(), String> {
    eval(app, "window.history.back()")
}

pub async fn forward(app: &AppHandle) -> Result<(), String> {
    eval(app, "window.history.forward()")
}

pub async fn reload(app: &AppHandle) -> Result<(), String> {
    eval(app, "window.location.reload()")
}

pub async fn stop(app: &AppHandle) -> Result<(), String> {
    eval(app, "window.stop()")
}

/// The page that is open and the video in it. Without an answer from the page, only its address.
pub async fn video(app: &AppHandle) -> Option<PageVideo> {
    let webview = view(app)?;
    let url = webview.url().ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    let answer = ask(app, PAGE_SCAN).await;
    let page = answer.and_then(|json| serde_json::from_str::<PageVideo>(&json).ok());
    // Another address means that the page before this one was still showing.
    Some(page.filter(|page| page.url == url.as_str()).unwrap_or(PageVideo {
        url: url.into(),
        ..Default::default()
    }))
}

/// The page that is open, and what failed to load in it since the last time.
#[cfg(not(windows))]
pub async fn failed(app: &AppHandle) -> (String, Vec<(String, String)>) {
    let json = ask(app, shield::TAKE_FAILED).await.unwrap_or_default();
    serde_json::from_str(&json).unwrap_or_default()
}

fn eval(app: &AppHandle, js: &str) -> Result<(), String> {
    view(app).map_or(Ok(()), |w| w.eval(js).map_err(|e| e.to_string()))
}

/// The JSON of what `js` returns in the page, if that answers soon.
pub async fn ask(app: &AppHandle, js: &str) -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Mutex::new(Some(tx));
    view(app)?
        .eval_with_callback(js, move |json| {
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(json);
            }
        })
        .ok()?;
    tokio::time::timeout(Duration::from_secs(3), rx).await.ok()?.ok()
}

#[cfg(test)]
mod tests {
    use super::BROWSER_ARGS;

    #[test]
    fn the_interface_has_the_same_arguments_as_the_pages() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["app"]["windows"][0]["additionalBrowserArgs"], BROWSER_ARGS);
        assert!(!BROWSER_ARGS.contains("SmartScreen"));
    }
}
