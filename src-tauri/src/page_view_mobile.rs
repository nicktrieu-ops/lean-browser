//! The web page area on Android and iOS, where Tauri has no child webviews.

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

pub async fn navigate(
    app: &AppHandle,
    url: Url,
    inject_js: &str,
    bounds: Bounds,
) -> Result<(), String> {
    app.browser_view()
        .navigate(url.as_str(), inject_js, bounds.0)
        .await
}

/// Makes the next page load through the VPN's proxy, or directly for `None`. The page that is open
/// closes, because it still has connections of the other kind.
pub async fn set_proxy(app: &AppHandle, port: Option<u16>) -> Result<(), String> {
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

pub async fn back(app: &AppHandle) -> Result<(), String> {
    app.browser_view().back().await
}

pub async fn forward(app: &AppHandle) -> Result<(), String> {
    app.browser_view().forward().await
}

pub async fn reload(app: &AppHandle) -> Result<(), String> {
    app.browser_view().reload().await
}
