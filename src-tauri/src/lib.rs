use lean_browser_core::{
    AdBlockStats, Bookmark, BrowserCore, DetectedMedia, DownloadJob, DownloadManager,
    DownloadQuality, DownloadStatus, HistoryEntry,
};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, RunEvent, State, Url};
use tauri_plugin_opener::OpenerExt;

#[cfg_attr(desktop, path = "page_view_desktop.rs")]
#[cfg_attr(mobile, path = "page_view_mobile.rs")]
mod page_view;
use page_view::Bounds;
mod ads;
#[cfg(target_os = "macos")]
mod macos_proxy;
mod vpn;
use vpn::Vpn;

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

/// Returns the address of the page that was open before.
#[tauri::command]
async fn navigate_native_webview(
    app: AppHandle,
    state: State<'_, AppState>,
    url: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<Option<String>, String> {
    let url = Url::parse(&url).map_err(|e| format!("Invalid URL '{url}': {e}"))?;
    app.state::<Vpn>().route()?;
    let (enabled, cosmetic_css) = {
        let core = state.0.lock().unwrap();
        (core.adblock.enabled, core.adblock.cosmetic_css())
    };
    let inject_js = if enabled {
        build_cosmetic_inject_js(&cosmetic_css)
    } else {
        String::new()
    };
    let before = page_view::url(&app).await;
    page_view::navigate(&app, url, &inject_js, Bounds::new(x, y, width, height)).await?;
    Ok(before)
}

#[tauri::command]
async fn native_url(app: AppHandle) -> Option<String> {
    page_view::url(&app).await
}

#[tauri::command]
async fn sync_native_webview_bounds(
    app: AppHandle,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    visible: bool,
) -> Result<(), String> {
    page_view::set_bounds(&app, Bounds::new(x, y, width, height), visible).await
}

#[tauri::command]
async fn hide_native_webview(app: AppHandle) -> Result<(), String> {
    page_view::hide(&app).await
}

#[tauri::command]
async fn native_back(app: AppHandle) -> Result<(), String> {
    page_view::back(&app).await
}

#[tauri::command]
async fn native_forward(app: AppHandle) -> Result<(), String> {
    page_view::forward(&app).await
}

#[tauri::command]
async fn native_reload(app: AppHandle) -> Result<(), String> {
    page_view::reload(&app).await
}

/// Opens a page in the system browser.
#[tauri::command]
async fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    let url = Url::parse(&url).map_err(|e| format!("Invalid URL '{url}': {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("Cannot open {} links externally", url.scheme()));
    }
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// The page to open at launch, from `lean-browser <url>` or the `LEANBROWSER_URL` variable.
#[tauri::command]
fn startup_url() -> Option<String> {
    std::env::args()
        .skip(1)
        .chain(std::env::var("LEANBROWSER_URL"))
        .find(|arg| arg.starts_with("http://") || arg.starts_with("https://"))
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

#[cfg(desktop)]
fn spawn_ytdlp(args: &[String]) -> DownloadStatus {
    match std::process::Command::new("yt-dlp").args(args).spawn() {
        Ok(_child) => DownloadStatus::Downloading,
        Err(err) => DownloadStatus::Failed(format!(
            "yt-dlp not found or failed to start: {err}. Install yt-dlp + ffmpeg for fast downloads."
        )),
    }
}

/// Android and iOS do not let apps run command line tools such as yt-dlp.
#[cfg(mobile)]
fn spawn_ytdlp(_args: &[String]) -> DownloadStatus {
    DownloadStatus::Failed(
        "Video downloads use yt-dlp, which only runs on Windows, macOS and Linux.".to_string(),
    )
}

#[tauri::command]
fn start_video_download(
    state: State<AppState>,
    vpn: State<Vpn>,
    url: String,
    quality: DownloadQuality,
) -> Result<DownloadJob, String> {
    let proxy = vpn.route()?;
    let output_dir = default_download_dir();
    let (job, mut args) = {
        let mut core = state.0.lock().unwrap();
        let job = core.downloader.enqueue(url, output_dir, quality);
        let args = DownloadManager::build_ytdlp_args(&job);
        (job, args)
    };

    if let Some(port) = proxy {
        // Not SOCKS: yt-dlp hands some videos to ffmpeg, which would ignore it and go around it.
        args.splice(0..0, ["--proxy".into(), format!("http://127.0.0.1:{port}")]);
    }

    let job_id = job.id;
    let status = spawn_ytdlp(&args);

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
    let builder = tauri::Builder::default().plugin(tauri_plugin_opener::init());
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_browser_view::init());
    builder
        .manage(AppState(Mutex::new(BrowserCore::new())))
        .manage(Vpn::default())
        .setup(|app| {
            vpn::restore(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            navigate_native_webview,
            sync_native_webview_bounds,
            hide_native_webview,
            native_url,
            native_back,
            native_forward,
            native_reload,
            open_external,
            startup_url,
            ads::get_ads,
            #[cfg(mobile)]
            ads::load_banner,
            #[cfg(mobile)]
            ads::place_banner,
            #[cfg(mobile)]
            ads::show_ad_privacy,
            resolve_url,
            check_adblock,
            toggle_adblock,
            toggle_cookie_blocker,
            get_adblock_stats,
            get_cosmetic_css,
            detect_media,
            start_video_download,
            list_downloads,
            vpn::import_vpn_profile,
            vpn::remove_vpn_profile,
            vpn::set_vpn_login,
            vpn::connect_vpn,
            vpn::disconnect_vpn,
            vpn::get_vpn_status,
            add_bookmark,
            list_bookmarks,
            record_history,
            list_history,
        ])
        .build(tauri::generate_context!())
        .expect("error while running LeanBrowser")
        .run(|app, event| {
            if let RunEvent::Resumed = event {
                vpn::wake(app);
            }
        });
}
