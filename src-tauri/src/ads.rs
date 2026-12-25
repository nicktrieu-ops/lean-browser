//! The small ad strip at the bottom of the window.
//!
//! The ads are lines of text from a public list, so nothing about the user is sent to fetch or show
//! them.

use crate::vpn::Vpn;
use lean_browser_core::ads::{parse_ads, Ad};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// `ui/ads.json` on the main branch, published by the "Deploy UI to GitHub Pages" workflow. A test
/// build can use another address.
const ADS_URL: &str = match option_env!("LEANBROWSER_ADS_URL") {
    Some(url) => url,
    None => "https://nicktrieu-ops.github.io/lean-browser/ads.json",
};
/// Shown when the list cannot be fetched.
const BUILT_IN_ADS: &str = include_str!("../../ui/ads.json");

const TIMEOUT: Duration = Duration::from_secs(15);

fn fetch_ads(app: &AppHandle) -> Result<Vec<Ad>, String> {
    let mut config = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT));
    // Goes through the VPN while that is on, like the pages do.
    if let Some(port) = app.state::<Vpn>().route()? {
        let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}"));
        config = config.proxy(Some(proxy.map_err(|e| e.to_string())?));
    }
    let agent: ureq::Agent = config.build().into();
    let mut response = agent.get(ADS_URL).call().map_err(|e| e.to_string())?;
    let json = response.body_mut().read_to_string();
    parse_ads(&json.map_err(|e| e.to_string())?)
}

#[tauri::command(async)]
pub fn get_ads(app: AppHandle) -> Vec<Ad> {
    fetch_ads(&app)
        .or_else(|_| parse_ads(BUILT_IN_ADS))
        .unwrap_or_default()
}
