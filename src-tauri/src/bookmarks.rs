//! Brings bookmarks from other browsers, and gives them back as a file.

use crate::{save_store, AppState};
use lean_browser_core::Bookmark;
use tauri::{AppHandle, State};

/// Adds the bookmarks that the interface found in a file. Returns how many are new.
#[tauri::command]
pub fn import_bookmarks(app: AppHandle, state: State<AppState>, found: Vec<Bookmark>) -> usize {
    let mut core = state.0.lock().unwrap();
    let new = core.store.import_bookmarks(found);
    save_store(&app, &core);
    new
}

#[cfg(desktop)]
pub use desktop::*;

#[cfg(desktop)]
mod desktop {
    use super::*;
    use lean_browser_core::store::parse_chrome_bookmarks;
    use std::path::PathBuf;
    use tauri::Manager;

    /// Where browsers that are made from Chrome keep their profiles, below the folder for app data.
    #[cfg(target_os = "macos")]
    const BROWSERS: [&str; 5] = [
        "Google/Chrome",
        "Microsoft Edge",
        "BraveSoftware/Brave-Browser",
        "Vivaldi",
        "com.operasoftware.Opera",
    ];
    #[cfg(windows)]
    const BROWSERS: [&str; 4] = [
        "Google/Chrome/User Data",
        "Microsoft/Edge/User Data",
        "BraveSoftware/Brave-Browser/User Data",
        "Vivaldi/User Data",
    ];
    #[cfg(target_os = "linux")]
    const BROWSERS: [&str; 6] = [
        "google-chrome",
        "chromium",
        "microsoft-edge",
        "BraveSoftware/Brave-Browser",
        "vivaldi",
        "opera",
    ];

    /// Adds the bookmarks of the other browsers on this computer. Returns how many are new.
    #[tauri::command(async)]
    pub fn import_from_browsers(app: AppHandle, state: State<AppState>) -> Result<usize, String> {
        // Windows keeps them with the data that stays on this computer.
        let folder = if cfg!(windows) { app.path().local_data_dir() } else { app.path().config_dir() };
        let folder = folder.map_err(|e| e.to_string())?;
        let files = BROWSERS.iter().flat_map(|browser| {
            let browser = folder.join(browser);
            let profiles = std::fs::read_dir(&browser).into_iter().flatten().flatten().map(|entry| entry.path());
            // Opera has no profiles.
            profiles.chain([browser.clone()]).map(|profile| profile.join("Bookmarks")).collect::<Vec<PathBuf>>()
        });
        let texts: Vec<_> = files.filter_map(|file| std::fs::read_to_string(file).ok()).collect();
        if texts.is_empty() {
            return Err("No bookmarks of Chrome, Edge, Brave, Vivaldi or Opera were found. For Firefox and Safari, \
                 export them there and choose the file here."
                .into());
        }
        let found = texts.iter().flat_map(|text| parse_chrome_bookmarks(text)).collect();
        Ok(import_bookmarks(app, state, found))
    }

    /// Writes the bookmarks to the Downloads folder and returns the name of the file.
    #[tauri::command(async)]
    pub fn export_bookmarks(app: AppHandle, state: State<AppState>) -> Result<String, String> {
        const NAME: &str = "LeanBrowser bookmarks.html";
        let folder = app.path().download_dir().map_err(|e| e.to_string())?;
        let file = state.0.lock().unwrap().store.bookmarks_file();
        std::fs::write(folder.join(NAME), file).map_err(|e| format!("Could not save the bookmarks: {e}"))?;
        Ok(NAME.into())
    }
}
