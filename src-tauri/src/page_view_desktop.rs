//! The web page area on Windows, macOS and Linux: a second webview inside the main window.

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

    window
        .add_child(builder, bounds.position, bounds.size)
        .map_err(|e| format!("Failed to create native browser webview: {e}"))?;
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

pub async fn back(app: &AppHandle) -> Result<(), String> {
    eval(app, "window.history.back()")
}

pub async fn forward(app: &AppHandle) -> Result<(), String> {
    eval(app, "window.history.forward()")
}

pub async fn reload(app: &AppHandle) -> Result<(), String> {
    eval(app, "window.location.reload()")
}

fn eval(app: &AppHandle, js: &str) -> Result<(), String> {
    view(app).map_or(Ok(()), |w| w.eval(js).map_err(|e| e.to_string()))
}
