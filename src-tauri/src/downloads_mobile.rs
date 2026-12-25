//! Android and iOS do not let apps run other programs such as yt-dlp, so there are no downloads.

use lean_browser_core::{DownloadJob, DownloadQuality};
use std::path::PathBuf;
use tauri::AppHandle;

#[derive(Default)]
pub struct Downloads;

const COMPUTERS_ONLY: &str = "Video downloads only work on Mac, Windows and Linux.";

#[tauri::command]
pub async fn download_video(
    _url: Option<String>,
    _quality: DownloadQuality,
) -> Result<Option<DownloadJob>, String> {
    Err(COMPUTERS_ONLY.into())
}

#[tauri::command]
pub fn cancel_download(_id: u64) {}

pub fn stop_all(_app: &AppHandle) {}

#[tauri::command]
pub fn show_download(_id: u64) -> Result<(), String> {
    Err(COMPUTERS_ONLY.into())
}

#[tauri::command]
pub fn get_download_folder() -> Option<PathBuf> {
    None
}

#[tauri::command]
pub async fn choose_download_folder() -> Result<Option<PathBuf>, String> {
    Err(COMPUTERS_ONLY.into())
}
