//! Looks for a newer version of the app, and installs it when the person says so.

use crate::vpn;
use lean_browser_core::update::{newer_version, NewVersion};
use serde::Serialize;
use std::time::Duration;
use tauri::AppHandle;
#[cfg(desktop)]
use tauri::Manager;

const LATEST: &str = "https://api.github.com/repos/nicktrieu-ops/lean-browser/releases/latest";

#[derive(Serialize)]
pub struct Update {
    #[serde(flatten)]
    new: NewVersion,
    /// Whether the app can install it by itself. Otherwise the person gets the page with the installers.
    installs: bool,
}

#[tauri::command(async)]
pub fn check_update(app: AppHandle) -> Result<Option<Update>, String> {
    let agent = vpn::agent(&app, Duration::from_secs(20))?;
    let mut answer = agent.get(LATEST).header("User-Agent", "LeanBrowser").call().map_err(|e| e.to_string())?;
    let json = answer.body_mut().read_to_string().map_err(|e| e.to_string())?;
    let new = newer_version(&json, &app.package_info().version.to_string());
    Ok(new.map(|new| Update { new, installs: can_install(&app) }))
}

/// Releases that were signed for it (docs/signing.md) bring the key to check the next one with.
#[cfg(desktop)]
fn has_key(app: &AppHandle) -> bool {
    app.config().plugins.0.contains_key("updater")
}

/// Not while the VPN is on, because the updater would go around it.
#[cfg(desktop)]
fn can_install(app: &AppHandle) -> bool {
    has_key(app) && matches!(app.state::<vpn::Vpn>().route(), Ok(None))
}

/// The app stores do it on phones.
#[cfg(mobile)]
fn can_install(_: &AppHandle) -> bool {
    false
}

#[cfg(desktop)]
pub fn install_plugin(app: &AppHandle) -> tauri::Result<()> {
    // The plugin does not start without its settings.
    if has_key(app) {
        app.plugin(tauri_plugin_updater::Builder::new().build())?;
    }
    Ok(())
}

/// Gets the new version, checks its signature, installs it and starts it.
#[cfg(desktop)]
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;

    if !can_install(&app) {
        return Err("Turn the VPN off to update.".into());
    }
    let updater = app.updater().map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    let update = update.ok_or("There is no newer version for this computer.")?;
    update.download_and_install(|_, _| (), || ()).await.map_err(|e| e.to_string())?;
    app.restart()
}
