//! The web page area on Windows, macOS and Linux: a second webview inside the main window.

use crate::vpn::Vpn;
use lean_browser_core::downloader::PAGE_SCAN;
use lean_browser_core::PageVideo;
use std::sync::Mutex;
use std::time::Duration;
use tauri::webview::WebviewBuilder;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Rect, Url, Webview, WebviewUrl};

const BROWSER_VIEW_LABEL: &str = "browser-view";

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

fn view(app: &AppHandle) -> Option<Webview> {
    app.get_webview(BROWSER_VIEW_LABEL)
}

fn place(webview: &Webview, bounds: Bounds) -> tauri::Result<()> {
    webview.set_bounds(Rect {
        position: bounds.position.into(),
        size: bounds.size.into(),
    })
}

pub async fn navigate(
    app: &AppHandle,
    url: Url,
    inject_js: &str,
    bounds: Bounds,
) -> Result<(), String> {
    if let Some(webview) = view(app) {
        let _ = place(&webview, bounds);
        let _ = webview.show();
        webview.navigate(url).map_err(|e| e.to_string())?;
        if !inject_js.is_empty() {
            let _ = webview.eval(inject_js);
        }
        return Ok(());
    }

    let window = app
        .get_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;

    let mut builder = WebviewBuilder::new(BROWSER_VIEW_LABEL, WebviewUrl::External(url));
    if !inject_js.is_empty() {
        builder = builder.initialization_script(inject_js);
    }

    if let Some(port) = app.state::<Vpn>().route()? {
        builder = through_proxy(app, builder, port)?;
    }

    window
        .add_child(builder, bounds.position, bounds.size)
        .map_err(|e| format!("Failed to create native browser webview: {e}"))?;
    Ok(())
}

/// WebRTC finds its own way to other computers, past any proxy, and shows them the real address.
const BLOCK_WEBRTC: &str = r#"for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "WebTransport"]) {
  if (name in window) Object.defineProperty(window, name, { value: undefined });
}"#;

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
            .data_directory(data.join("vpn-pages"))
            .proxy_url(proxy)
    };
    // On macOS `set_proxy` has already done it.
    #[cfg(target_os = "macos")]
    let _ = (app, port);

    // This replaces the arguments that Tauri sets, so they are repeated here.
    #[cfg(windows)]
    let builder = builder.additional_browser_args(&format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --autoplay-policy=no-user-gesture-required \
         --proxy-server=socks5://127.0.0.1:{port} \
         --force-webrtc-ip-handling-policy=disable_non_proxied_udp"
    ));
    Ok(builder)
}

/// Makes the next page load through the VPN's proxy, or directly for `None`. The page that is open
/// closes, because it still has connections of the other kind.
pub async fn set_proxy(app: &AppHandle, _port: Option<u16>) -> Result<(), String> {
    if let Some(webview) = view(app) {
        webview.close().map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(crate::macos_proxy::set(_port));
        })
        .map_err(|e| e.to_string())?;
        rx.await.map_err(|e| e.to_string())??;
    }
    Ok(())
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

/// The page that is open and the video in it. Without an answer from the page, only its address.
pub async fn video(app: &AppHandle) -> Option<PageVideo> {
    let webview = view(app)?;
    let url = webview.url().ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Mutex::new(Some(tx));
    let asked = webview.eval_with_callback(PAGE_SCAN, move |json| {
        if let Some(tx) = tx.lock().unwrap().take() {
            let _ = tx.send(json);
        }
    });
    let answer = match asked {
        Ok(()) => tokio::time::timeout(Duration::from_secs(3), rx).await.ok().and_then(Result::ok),
        Err(_) => None,
    };
    let page = answer.and_then(|json| serde_json::from_str::<PageVideo>(&json).ok());
    // Another address means that the page before this one was still showing.
    Some(page.filter(|page| page.url == url.as_str()).unwrap_or(PageVideo {
        url: url.into(),
        ..Default::default()
    }))
}

fn eval(app: &AppHandle, js: &str) -> Result<(), String> {
    view(app).map_or(Ok(()), |w| w.eval(js).map_err(|e| e.to_string()))
}
