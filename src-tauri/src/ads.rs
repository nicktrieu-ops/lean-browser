//! The partners in the app, and the small ad strip at the bottom of the window, which is off.
//!
//! The partners are links from a public list, so nothing about the user is sent to fetch or show
//! them.
//!
//! The ads are lines of text from a public list, so nothing about the user is sent to fetch or show
//! them. On phones a Google AdMob banner takes their place when there is one. Google does track, and
//! its ads do not go through the VPN, so they are only shown while that is off.

use crate::vpn::Vpn;
use lean_browser_core::ads::{parse_ads, Ad};
use lean_browser_core::partners::{parse_partners, Partners, SearchEngine, SEARCH_ENGINE};
use std::time::Duration;
use tauri::{AppHandle, Manager};

/// Whether the ad strip shows. The builds that try Google's test ads turn it on.
const AD_STRIP: bool = cfg!(feature = "test-ads");

/// The lists in `ui` on the main branch, published by the "Deploy UI to GitHub Pages" workflow. A
/// test build can use another address.
const LISTS_URL: &str = match option_env!("LEANBROWSER_LISTS_URL") {
    Some(url) => url,
    None => "https://nicktrieu-ops.github.io/lean-browser",
};
/// Used when the lists cannot be fetched.
const BUILT_IN_ADS: &str = include_str!("../../ui/ads.json");
const BUILT_IN_PARTNERS: &str = include_str!("../../ui/partners.json");

const TIMEOUT: Duration = Duration::from_secs(15);

fn fetch(app: &AppHandle, list: &str) -> Result<String, String> {
    let mut config = ureq::Agent::config_builder().timeout_global(Some(TIMEOUT));
    // Goes through the VPN while that is on, like the pages do.
    if let Some(port) = app.state::<Vpn>().route()? {
        let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}"));
        config = config.proxy(Some(proxy.map_err(|e| e.to_string())?));
    }
    let agent: ureq::Agent = config.build().into();
    let url = format!("{LISTS_URL}/{list}");
    let mut response = agent.get(&url).call().map_err(|e| e.to_string())?;
    response.body_mut().read_to_string().map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn get_ads(app: AppHandle) -> Vec<Ad> {
    if !AD_STRIP {
        return Vec::new();
    }
    fetch(&app, "ads.json")
        .and_then(|json| parse_ads(&json))
        .or_else(|_| parse_ads(BUILT_IN_ADS))
        .unwrap_or_default()
}

#[tauri::command(async)]
pub fn get_partners(app: AppHandle) -> Partners {
    fetch(&app, "partners.json")
        .and_then(|json| parse_partners(&json))
        .or_else(|_| parse_partners(BUILT_IN_PARTNERS))
        .unwrap_or_default()
}

#[tauri::command]
pub fn get_search_engine() -> SearchEngine {
    SEARCH_ENGINE
}

#[cfg(mobile)]
mod admob {
    use crate::vpn::Vpn;
    use tauri::{AppHandle, Manager};
    use tauri_plugin_browser_view::{BannerStatus, Bounds, BrowserViewExt};

    /// The app and the banner on apps.admob.com, for each system. Empty until the app is in the
    /// stores, because Google holds back ads from apps that are not. The app ID also goes into
    /// `browser-view/android/src/main/AndroidManifest.xml` and `src-tauri/Info.ios.plist`.
    #[cfg(target_os = "android")]
    const IDS: (&str, &str) = ("", "");
    #[cfg(target_os = "ios")]
    const IDS: (&str, &str) = ("", "");

    /// Ads from Google for testing, which earn nothing.
    #[cfg(target_os = "android")]
    const TEST_IDS: (&str, &str) = (
        "ca-app-pub-3940256099942544~3347511713",
        "ca-app-pub-3940256099942544/9214589741",
    );
    #[cfg(target_os = "ios")]
    const TEST_IDS: (&str, &str) = (
        "ca-app-pub-3940256099942544~1458002511",
        "ca-app-pub-3940256099942544/2435281174",
    );

    /// Loads a banner. It is not loaded if there is no ad, or while the VPN is on.
    #[tauri::command]
    pub async fn load_banner(app: AppHandle) -> Result<BannerStatus, String> {
        let (app_id, unit_id) = if cfg!(feature = "test-ads") {
            TEST_IDS
        } else {
            IDS
        };
        if !super::AD_STRIP || unit_id.is_empty() {
            return Err("This version has no Google ads".into());
        }
        if !matches!(app.state::<Vpn>().route(), Ok(None)) {
            return Ok(BannerStatus::default());
        }
        app.browser_view().load_banner(app_id, unit_id).await
    }

    #[tauri::command]
    pub async fn place_banner(
        app: AppHandle,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        visible: bool,
    ) -> Result<(), String> {
        let bounds = Bounds {
            x,
            y,
            width,
            height,
        };
        app.browser_view().place_banner(bounds, visible).await
    }

    #[tauri::command]
    pub async fn show_ad_privacy(app: AppHandle) -> Result<(), String> {
        app.browser_view().show_ad_privacy().await
    }
}
#[cfg(mobile)]
pub use admob::*;
