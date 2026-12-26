//! On iOS the page view belongs to the plugin, and so do the rules that WebKit has compiled.

use tauri::{AppHandle, Manager};
use tauri_plugin_browser_view::BrowserViewExt;

pub async fn load(app: &AppHandle, name: &'static str) -> bool {
    app.browser_view().load_filter(name).await.is_ok()
}

pub async fn compile(app: &AppHandle, name: &'static str, json: String) -> Result<(), String> {
    // Several megabytes, so they go through a file.
    let folder = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let file = folder.join(format!("{name}.json"));
    std::fs::write(&file, json).map_err(|e| e.to_string())?;
    let result = app.browser_view().compile_filter(name, &file).await;
    let _ = std::fs::remove_file(file);
    result
}

pub fn apply(app: &AppHandle, names: Vec<&'static str>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(error) = app.browser_view().use_filters(&names).await {
            eprintln!("Could not use the ad blocker's rules: {error}");
        }
    });
}
