use lean_browser_core::{
    AdBlockStats, Bookmark, BrowserCore, DetectedMedia, DownloadJob, DownloadManager,
    DownloadQuality, DownloadStatus, HistoryEntry, VpnStatus,
};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::State;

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
    core.downloader.update_status(job_id, status.clone(), if matches!(status, DownloadStatus::Downloading) { 5.0 } else { 0.0 });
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
fn import_vpn_profile(state: State<AppState>, name: String, config: String) -> Result<VpnStatus, String> {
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
