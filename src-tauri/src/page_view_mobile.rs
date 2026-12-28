//! The web page area on Android and iOS, where Tauri has no child webviews. All tabs share one page
//! view, so a tab loads its page again when it comes back.

use lean_browser_core::{downloader::PAGE_SCAN, PageVideo};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Url};
use tauri_plugin_browser_view::{Bounds as NativeBounds, BrowserViewExt};

pub struct Bounds(NativeBounds);

impl Bounds {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self(NativeBounds {
            x,
            y,
            width: width.max(100.0),
            height: height.max(100.0),
        })
    }
}

/// The tab whose page is open. 0 is none.
static CURRENT: AtomicU32 = AtomicU32::new(0);

/// Shows a tab. `load` opens `url` also when the tab's page is open already.
pub async fn show(
    app: &AppHandle,
    tab: u32,
    url: Url,
    load: bool,
    private: bool,
    inject_js: &str,
    bounds: Bounds,
) -> Result<(), String> {
    // The page can be gone although the tab is the same: Android closes it with the app's window when,
    // for example, the font size changes.
    if CURRENT.swap(tab, Ordering::SeqCst) == tab && !load && self::url(app).await.is_some() {
        return set_bounds(app, bounds, true).await;
    }
    #[cfg(target_os = "ios")]
    let start_js = [crate::shield::NOTE_FAILED, crate::shield::YOUTUBE, crate::PRECONNECT].join("\n");
    #[cfg(target_os = "android")]
    let start_js = crate::shield::YOUTUBE;
    app.browser_view()
        .navigate(url.as_str(), private, inject_js, &start_js, bounds.0)
        .await
}

/// Forgets what the private pages kept, and closes the one that is open.
pub async fn end_private(app: &AppHandle) -> Result<(), String> {
    CURRENT.store(0, Ordering::SeqCst);
    app.browser_view().end_private().await
}

/// Deletes the cookies, saved data and cached files of all sites.
pub async fn clear_data(app: &AppHandle) -> Result<(), String> {
    app.browser_view().clear_data().await
}

/// Makes the next page load through the VPN's proxy, or directly for `None`. The page that is open
/// closes, because it still has connections of the other kind.
pub async fn set_proxy(app: &AppHandle, port: Option<u16>) -> Result<(), String> {
    CURRENT.store(0, Ordering::SeqCst);
    app.browser_view().set_proxy(port).await
}

pub async fn set_bounds(app: &AppHandle, bounds: Bounds, visible: bool) -> Result<(), String> {
    app.browser_view().set_bounds(bounds.0, visible).await
}

pub async fn hide(app: &AppHandle) -> Result<(), String> {
    app.browser_view().hide().await
}

/// The address of the open page, which changes as the user follows links.
pub async fn url(app: &AppHandle) -> Option<String> {
    app.browser_view().url().await
}

/// The page that is open, and what failed to load in it since the last time.
#[cfg(target_os = "ios")]
pub async fn failed(app: &AppHandle) -> (String, Vec<(String, String)>) {
    let json = ask(app, crate::shield::TAKE_FAILED).await;
    serde_json::from_str(&json.unwrap_or_default()).unwrap_or_default()
}

/// The JSON of what `js` returns in the page, if that answers soon.
pub async fn ask(app: &AppHandle, js: &str) -> Option<String> {
    let answer = app.browser_view().ask(js);
    tokio::time::timeout(Duration::from_secs(3), answer).await.ok()?
}

/// The page that is open and the video in it.
pub async fn video(app: &AppHandle) -> Option<PageVideo> {
    serde_json::from_str(&ask(app, PAGE_SCAN).await?).ok()
}

pub async fn back(app: &AppHandle) -> Result<(), String> {
    app.browser_view().back().await
}

pub async fn forward(app: &AppHandle) -> Result<(), String> {
    app.browser_view().forward().await
}

pub async fn reload(app: &AppHandle) -> Result<(), String> {
    app.browser_view().reload().await
}

/// The other tabs share the page view, so it stays.
pub async fn close(_: &AppHandle, tab: u32) -> Result<(), String> {
    let _ = CURRENT.compare_exchange(tab, 0, Ordering::SeqCst, Ordering::SeqCst);
    Ok(())
}
