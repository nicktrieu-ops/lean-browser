//! The download button on phones. They do not let apps run other programs such as yt-dlp, so this
//! only saves the videos that a site gives as a file or as a plain stream.

use crate::{page_view, vpn, AppState};
use lean_browser_core::downloader::file_name;
use lean_browser_core::{DownloadJob, DownloadQuality, DownloadStatus, PageVideo};
use lean_browser_downloads::Direct;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager, Url};
use tauri_plugin_browser_view::BrowserViewExt;

const TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// Where the videos go, in words.
#[cfg(target_os = "android")]
const PLACE: &str = "Movies/LeanBrowser, in your gallery";
#[cfg(target_os = "ios")]
const PLACE: &str = "Files app, On My iPhone, LeanBrowser";

/// For each download that is going on, what stops it.
#[derive(Default)]
pub struct Downloads(Mutex<HashMap<u64, Arc<AtomicBool>>>);

/// Saves the video at `url`, or without one the video in the current tab.
#[tauri::command]
pub async fn download_video(
    app: AppHandle,
    url: Option<String>,
    quality: DownloadQuality,
) -> Result<Option<DownloadJob>, String> {
    let page = match url {
        Some(url) => {
            let url = Url::parse(url.trim())
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"))
                .ok_or("Paste the full address of the video, starting with https://")?;
            PageVideo { url: url.to_string(), media: vec![url.into()], ..Default::default() }
        }
        None => page_view::video(&app).await.ok_or("Open a page with a video first.")?,
    };
    let agent = vpn::agent(&app, TIMEOUT)?;

    let state = app.state::<AppState>();
    let queued = state.0.lock().unwrap().downloader.enqueue(&page.url, &page.title, PathBuf::new(), quality);
    let job = match queued {
        Ok(job) => job,
        Err(already) => return Ok(Some(already)),
    };
    let stop = Arc::new(AtomicBool::new(false));
    app.state::<Downloads>().0.lock().unwrap().insert(job.id, stop.clone());

    let started = job.clone();
    std::thread::spawn(move || {
        // Only for this download, and gone afterwards.
        let folder = app.path().app_cache_dir().unwrap_or_default().join(format!("video-{}", job.id));
        let result = save(&app, agent, &page, &job, &stop, &folder);
        let _ = std::fs::remove_dir_all(&folder);
        app.state::<Downloads>().0.lock().unwrap().remove(&job.id);
        change(&app, job.id, |job| match result {
            Ok(place) => {
                job.status = DownloadStatus::Completed;
                job.progress_percent = 100.0;
                job.file = Some(place.into());
            }
            Err(_) if stop.load(Ordering::SeqCst) => job.status = DownloadStatus::Cancelled,
            Err(error) => job.status = DownloadStatus::Failed(error),
        });
    });
    Ok(Some(started))
}

fn save(
    app: &AppHandle,
    agent: lean_browser_downloads::Agent,
    page: &PageVideo,
    job: &DownloadJob,
    stop: &AtomicBool,
    folder: &Path,
) -> Result<String, String> {
    // Something may be left there from when the app ended in the middle of a download.
    let _ = std::fs::remove_dir_all(folder);
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let direct = Direct {
        agent,
        page,
        quality: job.quality.clone(),
        takes_ts: cfg!(target_os = "android"),
        stop,
    };
    let saved = direct.save(folder, &|percent| {
        change(app, job.id, |job| {
            job.status = DownloadStatus::Downloading;
            // Putting it in its place is still to come.
            job.progress_percent = percent.min(99.0);
        })
    })?;
    if stop.load(Ordering::SeqCst) {
        return Err("Cancelled".into());
    }
    let name = file_name(&page.title);
    tauri::async_runtime::block_on(app.browser_view().save_video(&saved.video, saved.audio.as_deref(), &name))
}

fn change(app: &AppHandle, id: u64, change: impl FnOnce(&mut DownloadJob)) {
    let state = app.state::<AppState>();
    let mut core = state.0.lock().unwrap();
    if let Some(job) = core.downloader.job_mut(id) {
        change(job);
    }
}

#[tauri::command]
pub fn cancel_download(app: AppHandle, id: u64) {
    if let Some(stop) = app.state::<Downloads>().0.lock().unwrap().get(&id) {
        stop.store(true, Ordering::SeqCst);
    }
}

/// Stops all downloads, because the app closes.
pub fn stop_all(app: &AppHandle) {
    for stop in app.state::<Downloads>().0.lock().unwrap().values() {
        stop.store(true, Ordering::SeqCst);
    }
}

/// Opens a saved video, or on iOS the Files app at it.
#[tauri::command]
pub async fn show_download(app: AppHandle, id: u64) -> Result<(), String> {
    let place = {
        let state = app.state::<AppState>();
        let core = state.0.lock().unwrap();
        core.downloader.jobs().iter().find(|job| job.id == id).and_then(|job| job.file.clone())
    };
    let place = place.ok_or("The file is gone")?;
    app.browser_view().open_video(place.to_string_lossy().into_owned()).await
}

#[tauri::command]
pub fn get_download_folder() -> &'static str {
    PLACE
}

#[tauri::command]
pub async fn choose_download_folder() -> Result<Option<PathBuf>, String> {
    Err(format!("Videos always go to: {PLACE}"))
}
