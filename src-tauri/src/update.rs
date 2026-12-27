//! Looks for a newer version of the app. It only says so: installing it is up to the person.

use crate::vpn;
use lean_browser_core::update::{newer_version, NewVersion};
use std::time::Duration;
use tauri::AppHandle;

const LATEST: &str = "https://api.github.com/repos/nicktrieu-ops/lean-browser/releases/latest";

#[tauri::command(async)]
pub fn check_update(app: AppHandle) -> Result<Option<NewVersion>, String> {
    let agent = vpn::agent(&app, Duration::from_secs(20))?;
    let mut answer = agent.get(LATEST).header("User-Agent", "LeanBrowser").call().map_err(|e| e.to_string())?;
    let json = answer.body_mut().read_to_string().map_err(|e| e.to_string())?;
    Ok(newer_version(&json, &app.package_info().version.to_string()))
}
