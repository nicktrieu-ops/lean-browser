use lean_browser_core::{
    AdBlockStats, Bookmark, BrowserCore, DetectedMedia, DownloadJob, DownloadManager,
    DownloadQuality, DownloadStatus, HistoryEntry, VpnStatus,
};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::webview::WebviewBuilder;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, State, Url, WebviewUrl};

const BROWSER_VIEW_LABEL: &str = "browser-view";

struct AppState(Mutex<BrowserCore>);

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn default_download_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Downloads"))
        .or_else(|| std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn build_cosmetic_inject_js(css: &str) -> String {
    let escaped = serde_json::to_string(css).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(function() {{
  const css = {escaped};
  function apply() {{
    if (!css) return;
    let el = document.getElementById('__leanbrowser_shield_css');
    if (!el && document.head) {{
      el = document.createElement('style');
      el.id = '__leanbrowser_shield_css';
      el.textContent = css;
      document.head.appendChild(el);
    }}
  }}
  apply();
  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', apply, {{ once: true }});
  }}
}})();"#
    )
}

#[tauri::command]
async fn navigate_native_webview(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    let parsed = Url::parse(&url).map_err(|e| format!("Invalid URL '{url}': {e}"))?;
    let safe_w = width.max(100.0);
    let safe_h = height.max(100.0);
    let pos = LogicalPosition::new(x, y);
    let size = LogicalSize::new(safe_w, safe_h);

    let (enabled, cosmetic_css) = {
        let core = state.0.lock().unwrap();
        (core.adblock.enabled, core.adblock.cosmetic_css())
    };
    let inject_js = if enabled {
        build_cosmetic_inject_js(&cosmetic_css)
    } else {
        String::new()
    };

    if let Some(webview) = app.get_webview(BROWSER_VIEW_LABEL) {
        let _ = webview.set_position(pos);
        let _ = webview.set_size(size);
        let _ = webview.show();
        webview.navigate(parsed).map_err(|e| e.to_string())?;
        if !inject_js.is_empty() {
            let _ = webview.eval(&inject_js);
        }
        return Ok(());
    }

    let window = app
        .get_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;

    let mut builder = WebviewBuilder::new(BROWSER_VIEW_LABEL, WebviewUrl::External(parsed));
    if !inject_js.is_empty() {
        builder = builder.initialization_script(&inject_js);
    }

    window
        .add_child(builder, pos, size)
        .map_err(|e| format!("Failed to create native browser webview: {e}"))?;
    Ok(())
}

#[tauri::command]
fn sync_native_webview_bounds(
    app: AppHandle,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    visible: bool,
) {
    if let Some(webview) = app.get_webview(BROWSER_VIEW_LABEL) {
        if visible {
            let _ = webview.set_position(LogicalPosition::new(x, y));
            let _ = webview.set_size(LogicalSize::new(width.max(100.0), height.max(100.0)));
            let _ = webview.show();
        } else {
            let _ = webview.hide();
        }
    }
}

#[tauri::command]
fn hide_native_webview(app: AppHandle) {
    if let Some(webview) = app.get_webview(BROWSER_VIEW_LABEL) {
        let _ = webview.hide();
    }
}

#[tauri::command]
fn native_back(app: AppHandle) {
    if let Some(webview) = app.get_webview(BROWSER_VIEW_LABEL) {
        let _ = webview.eval("window.history.back()");
    }
}

#[tauri::command]
fn native_forward(app: AppHandle) {
    if let Some(webview) = app.get_webview(BROWSER_VIEW_LABEL) {
        let _ = webview.eval("window.history.forward()");
    }
}

#[tauri::command]
fn native_reload(app: AppHandle) {
    if let Some(webview) = app.get_webview(BROWSER_VIEW_LABEL) {
        let _ = webview.eval("window.location.reload()");
    }
}

#[tauri::command]
fn resolve_url(state: State<AppState>, input: String) -> String {
    let core = state.0.lock().unwrap();
    core.store.resolve_input(&input)
}

#[tauri::command]
fn check_adblock(state: State<AppState>, url: String, page_url: Option<String>) -> bool {
    let mut core = state.0.lock().unwrap();
    core.adblock.should_block(&url, page_url.as_deref())
}

#[tauri::command]
fn toggle_adblock(state: State<AppState>, enabled: bool) -> AdBlockStats {
    let mut core = state.0.lock().unwrap();
    core.adblock.set_enabled(enabled);
    core.store.settings.adblock_enabled = enabled;
    core.adblock.stats()
}

#[tauri::command]
fn toggle_cookie_blocker(state: State<AppState>, enabled: bool) -> AdBlockStats {
    let mut core = state.0.lock().unwrap();
    core.adblock.set_block_cookies(enabled);
    core.adblock.stats()
}

#[tauri::command]
fn get_adblock_stats(state: State<AppState>) -> AdBlockStats {
    let core = state.0.lock().unwrap();
    core.adblock.stats()
}

#[tauri::command]
fn get_cosmetic_css(state: State<AppState>) -> String {
    let core = state.0.lock().unwrap();
    core.adblock.cosmetic_css()
}

#[tauri::command]
fn detect_media(url: String) -> Option<DetectedMedia> {
    DownloadManager::detect_media(&url)
}

#[tauri::command]
fn start_video_download(
    state: State<AppState>,
    url: String,
    quality: DownloadQuality,
) -> Result<DownloadJob, String> {
    let output_dir = default_download_dir();
    let (job, args) = {
        let mut core = state.0.lock().unwrap();
        let job = core.downloader.enqueue(url, output_dir, quality);
        let args = DownloadManager::build_ytdlp_args(&job);
        (job, args)
    };

    let job_id = job.id;
    let status = match Command::new("yt-dlp").args(&args).spawn() {
        Ok(_child) => DownloadStatus::Downloading,
        Err(err) => DownloadStatus::Failed(format!(
            "yt-dlp not found or failed to start: {err}. Install yt-dlp + ffmpeg for fast downloads."
        )),
    };

    let mut core = state.0.lock().unwrap();
    core.downloader.update_status(
        job_id,
        status.clone(),
        if matches!(status, DownloadStatus::Downloading) {
            5.0
        } else {
            0.0
        },
    );
    Ok(core
        .downloader
        .jobs()
        .iter()
        .find(|j| j.id == job_id)
        .cloned()
        .unwrap_or(job))
}

#[tauri::command]
fn list_downloads(state: State<AppState>) -> Vec<DownloadJob> {
    let core = state.0.lock().unwrap();
    core.downloader.jobs().to_vec()
}

#[tauri::command]
fn import_vpn_profile(
    state: State<AppState>,
    name: String,
    config: String,
) -> Result<VpnStatus, String> {
    let mut core = state.0.lock().unwrap();
    core.vpn.import_config(name, &config)?;
    Ok(core.vpn.status())
}

#[tauri::command]
fn connect_vpn(state: State<AppState>, name: String) -> Result<VpnStatus, String> {
    let mut core = state.0.lock().unwrap();
    core.vpn.connect(&name)
}

#[tauri::command]
fn disconnect_vpn(state: State<AppState>) -> VpnStatus {
    let mut core = state.0.lock().unwrap();
    core.vpn.disconnect()
}

#[tauri::command]
fn get_vpn_status(state: State<AppState>) -> VpnStatus {
    let core = state.0.lock().unwrap();
    core.vpn.status()
}

#[tauri::command]
fn add_bookmark(state: State<AppState>, title: String, url: String) -> Vec<Bookmark> {
    let mut core = state.0.lock().unwrap();
    core.store.add_bookmark(title, url);
    core.store.bookmarks.clone()
}

#[tauri::command]
fn list_bookmarks(state: State<AppState>) -> Vec<Bookmark> {
    let core = state.0.lock().unwrap();
    core.store.bookmarks.clone()
}

#[tauri::command]
fn record_history(state: State<AppState>, title: String, url: String) {
    let mut core = state.0.lock().unwrap();
    core.store.record_history(title, url, now_unix());
}

#[tauri::command]
fn list_history(state: State<AppState>) -> Vec<HistoryEntry> {
    let core = state.0.lock().unwrap();
    core.store.history.clone()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState(Mutex::new(BrowserCore::new())))
        .invoke_handler(tauri::generate_handler![
            navigate_native_webview,
            sync_native_webview_bounds,
            hide_native_webview,
            native_back,
            native_forward,
            native_reload,
            resolve_url,
            check_adblock,
            toggle_adblock,
            toggle_cookie_blocker,
            get_adblock_stats,
            get_cosmetic_css,
            detect_media,
            start_video_download,
            list_downloads,
            import_vpn_profile,
            connect_vpn,
            disconnect_vpn,
            get_vpn_status,
            add_bookmark,
            list_bookmarks,
            record_history,
            list_history,
        ])
        .run(tauri::generate_context!())
        .expect("error while running LeanBrowser");
}
