//! The small ad strip at the bottom of the window, and the one-time purchase that removes it.
//!
//! The ads are lines of text from a public list, so nothing about the user is sent to fetch or show
//! them. Buying gives a license key from Polar. The key is checked once, when it is entered; after
//! that the ads stay off without asking again.

use crate::vpn::{write_private, Vpn};
use lean_browser_core::ads::{check_license, parse_ads, Ad};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// A setting that a test build can replace through an environment variable.
macro_rules! setting {
    ($name:literal, $default:literal) => {
        match option_env!($name) {
            Some(value) => value,
            None => $default,
        }
    };
}

/// `ui/ads.json` on the main branch, published by the "Deploy UI to GitHub Pages" workflow.
const ADS_URL: &str = setting!(
    "LEANBROWSER_ADS_URL",
    "https://nicktrieu-ops.github.io/lean-browser/ads.json"
);
/// Shown when the list cannot be fetched.
const BUILT_IN_ADS: &str = include_str!("../../ui/ads.json");

// The product on polar.sh. None of these are secret. "Remove ads" stays hidden until all are set.
const CHECKOUT_URL: &str = setting!("LEANBROWSER_CHECKOUT_URL", "");
const POLAR_ORGANIZATION: &str = setting!("LEANBROWSER_POLAR_ORGANIZATION", "");
const POLAR_BENEFIT: &str = setting!("LEANBROWSER_POLAR_BENEFIT", "");
const POLAR_API: &str = setting!("LEANBROWSER_POLAR_API", "https://api.polar.sh");

const TIMEOUT: Duration = Duration::from_secs(15);

/// What is kept in `license.json` in the app's data folder.
#[derive(Serialize, Deserialize)]
struct License {
    key: String,
}

#[derive(Serialize)]
pub struct AdStatus {
    /// Empty once the ads are removed.
    ads: Vec<Ad>,
    /// Where to buy, if it is on sale.
    checkout_url: Option<&'static str>,
    /// The key that removed the ads. Shown so that it can be used on another device.
    license_key: Option<String>,
}

fn on_sale() -> bool {
    ![CHECKOUT_URL, POLAR_ORGANIZATION, POLAR_BENEFIT].contains(&"")
}

fn file(app: &AppHandle) -> Result<PathBuf, String> {
    let folder = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(folder.join("license.json"))
}

fn license(app: &AppHandle) -> Option<License> {
    serde_json::from_slice(&std::fs::read(file(app).ok()?).ok()?).ok()
}

/// Goes through the VPN while that is on, like the pages do.
fn http(app: &AppHandle) -> Result<ureq::Agent, String> {
    let mut config = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false);
    if let Some(port) = app.state::<Vpn>().route()? {
        let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}"));
        config = config.proxy(Some(proxy.map_err(|e| e.to_string())?));
    }
    Ok(config.build().into())
}

fn fetch_ads(app: &AppHandle) -> Result<Vec<Ad>, String> {
    let mut response = http(app)?.get(ADS_URL).call().map_err(|e| e.to_string())?;
    if response.status() != 200 {
        return Err(format!("The ad list answered {}", response.status()));
    }
    let json = response.body_mut().read_to_string();
    parse_ads(&json.map_err(|e| e.to_string())?)
}

#[tauri::command(async)]
pub fn get_ads(app: AppHandle) -> AdStatus {
    let license_key = license(&app).map(|l| l.key);
    let ads = if license_key.is_some() {
        Vec::new()
    } else {
        fetch_ads(&app)
            .or_else(|_| parse_ads(BUILT_IN_ADS))
            .unwrap_or_default()
    };
    AdStatus {
        ads,
        checkout_url: on_sale().then_some(CHECKOUT_URL),
        license_key,
    }
}

/// Checks a license key and, if it is good, removes the ads for good.
#[tauri::command(async)]
pub fn remove_ads(app: AppHandle, key: String) -> Result<AdStatus, String> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err("Paste the key from your receipt email first.".into());
    }
    if !on_sale() {
        return Err("Removing ads is not on sale yet.".into());
    }
    let unreachable = |e: ureq::Error| format!("The key could not be checked: {e}. Try again later.");
    let mut response = http(&app)?
        .post(format!(
            "{POLAR_API}/v1/customer-portal/license-keys/validate"
        ))
        .send_json(serde_json::json!({
            "key": key,
            "organization_id": POLAR_ORGANIZATION,
            "benefit_id": POLAR_BENEFIT,
        }))
        .map_err(unreachable)?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().map_err(unreachable)?;
    check_license(status, &body, POLAR_BENEFIT)?;

    let json = serde_json::to_vec(&License { key }).map_err(|e| e.to_string())?;
    write_private(&file(&app)?, &json).map_err(|e| format!("Could not save the key: {e}"))?;
    Ok(get_ads(app))
}
