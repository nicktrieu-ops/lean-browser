//! The download button: saves the video in the current tab, to a folder that it asks for once.

use crate::{page_view, vpn, vpn::Vpn, AppState};
use lean_browser_core::downloader::{attempts_for_page, Attempt};
use lean_browser_core::{DownloadJob, DownloadQuality, DownloadStatus};
use lean_browser_downloads::{Running, Tools, Update};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, Url};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// Long enough for the download tools on a slow connection.
const TOOLS_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
pub struct Downloads {
    running: Mutex<HashMap<u64, Running>>,
    /// Held while getting the download tools, so that two downloads don't both do it.
    tools: Mutex<()>,
}

/// What is kept between launches, in `downloads.json` in the app's data folder.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    folder: Option<PathBuf>,
}

/// Saves the video at `url`, or without one the video in the current tab. `None` means that the
/// person closed the folder window.
#[tauri::command]
pub async fn download_video(
    app: AppHandle,
    url: Option<String>,
    quality: DownloadQuality,
) -> Result<Option<DownloadJob>, String> {
    let (url, title, attempts) = match url {
        Some(url) => {
            let url = Url::parse(url.trim())
                .ok()
                .filter(|url| matches!(url.scheme(), "http" | "https"))
                .ok_or("Paste the full address of the video, starting with https://")?;
            (url.to_string(), String::new(), vec![Attempt::link(url)])
        }
        None => {
            let page = page_view::video(&app).await.ok_or("Open a page with a video first.")?;
            let attempts = attempts_for_page(&page)?;
            (page.url, page.title, attempts)
        }
    };
    app.state::<Vpn>().route()?;

    let Some(folder) = (match saved_folder(&app) {
        Some(folder) => Some(folder),
        None => choose_folder(&app).await?,
    }) else {
        return Ok(None);
    };

    let state = app.state::<AppState>();
    let queued = state.0.lock().unwrap().downloader.enqueue(url, title, folder, quality);
    let job = match queued {
        Ok(job) => job,
        Err(already) => return Ok(Some(already)),
    };
    let running = Running::default();
    app.state::<Downloads>().running.lock().unwrap().insert(job.id, running.clone());

    let started = job.clone();
    std::thread::spawn(move || {
        let result = save(&app, &running, &job, &attempts);
        app.state::<Downloads>().running.lock().unwrap().remove(&job.id);
        change(&app, job.id, |job| match result {
            Ok(file) => {
                job.status = DownloadStatus::Completed;
                job.progress_percent = 100.0;
                job.file = Some(file);
            }
            Err(_) if running.is_stopped() => job.status = DownloadStatus::Cancelled,
            Err(error) => job.status = DownloadStatus::Failed(error),
        });
    });
    Ok(Some(started))
}

fn save(app: &AppHandle, running: &Running, job: &DownloadJob, attempts: &[Attempt]) -> Result<PathBuf, String> {
    let percent = |percent| change(app, job.id, |job| job.progress_percent = percent);
    let tools = {
        let downloads = app.state::<Downloads>();
        let _one = downloads.tools.lock().unwrap_or_else(|e| e.into_inner());
        let folder = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
        let agent = vpn::agent(app, TOOLS_TIMEOUT)?;
        Tools::get(&folder.join("download-tools"), &agent, &percent)?
    };
    percent(0.0);
    let proxy = || {
        // Not SOCKS: yt-dlp hands some videos to ffmpeg, which would ignore it and go around it.
        let port = app.state::<Vpn>().route()?;
        Ok(port.map(|port| format!("http://127.0.0.1:{port}")))
    };
    running.save(&tools, job, attempts, &proxy, &mut |update| {
        if running.is_stopped() {
            return;
        }
        change(app, job.id, |job| {
            job.status = DownloadStatus::Downloading;
            match update {
                Update::Percent(percent) => job.progress_percent = percent,
                Update::Title(title) => job.title = title,
            }
        })
    })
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
    let running = app.state::<Downloads>().running.lock().unwrap().get(&id).cloned();
    if let Some(running) = running {
        running.stop();
        // Getting the download tools goes on for a while, which is no reason to keep the person waiting.
        change(&app, id, |job| {
            if job.status.is_active() {
                job.status = DownloadStatus::Cancelled;
            }
        });
    }
}

/// Stops all downloads, because the app closes.
pub fn stop_all(app: &AppHandle) {
    for running in app.state::<Downloads>().running.lock().unwrap().values() {
        running.stop();
    }
}

/// Shows a saved video in Finder or the like.
#[tauri::command]
pub fn show_download(app: AppHandle, id: u64) -> Result<(), String> {
    let file = {
        let state = app.state::<AppState>();
        let mut core = state.0.lock().unwrap();
        core.downloader.job_mut(id).and_then(|job| job.file.clone())
    };
    let file = file.filter(|file| file.exists()).ok_or("The video is no longer there.")?;
    app.opener().reveal_item_in_dir(file).map_err(|e| e.to_string())
}

/// The folder for videos, once it has been chosen.
#[tauri::command]
pub fn get_download_folder(app: AppHandle) -> Option<PathBuf> {
    saved_folder(&app)
}

#[tauri::command]
pub async fn choose_download_folder(app: AppHandle) -> Result<Option<PathBuf>, String> {
    choose_folder(&app).await
}

/// Asks for the folder and remembers it.
async fn choose_folder(app: &AppHandle) -> Result<Option<PathBuf>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().file().set_title("Where should LeanBrowser save videos?");
    if let Some(window) = app.get_window("main") {
        dialog = dialog.set_parent(&window);
    }
    if let Some(folder) = saved_folder(app).or_else(|| app.path().download_dir().ok()) {
        dialog = dialog.set_directory(folder);
    }
    dialog.pick_folder(move |folder| {
        let _ = tx.send(folder);
    });
    let Some(folder) = rx.await.map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let folder = folder.into_path().map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(&Saved { folder: Some(folder.clone()) }).map_err(|e| e.to_string())?;
    let file = file(app);
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("")))
        .and_then(|_| std::fs::write(&file, json))
        .map_err(|e| format!("Could not remember the folder: {e}"))?;
    Ok(Some(folder))
}

/// `None` if there is none yet, or if it is gone, such as on a disk that is not connected.
fn saved_folder(app: &AppHandle) -> Option<PathBuf> {
    let json = std::fs::read(file(app)).ok()?;
    let saved: Saved = serde_json::from_slice(&json).ok()?;
    saved.folder.filter(|folder| folder.is_dir())
}

fn file(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_default().join("downloads.json")
}
