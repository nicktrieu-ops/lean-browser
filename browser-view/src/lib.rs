//! Shows web pages in a native view on top of the LeanBrowser UI on phones and tablets.
//!
//! Tauri only supports several webviews in one window on desktop, so on Android this places an
//! `android.webkit.WebView`, and on iOS a `WKWebView`, over the page area of the UI.
//! On desktop the crate is empty.
#![cfg(mobile)]

use serde::{Deserialize, Serialize};
use tauri::{
    plugin::{Builder, PluginHandle, TauriPlugin},
    Manager, Runtime,
};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_browser_view);

/// Position of the page area in CSS pixels, relative to the UI webview.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NavigateArgs<'a> {
    url: &'a str,
    /// Keeps cookies and files apart from the usual ones, until `end_private`.
    incognito: bool,
    /// JavaScript to run in every page, empty for none.
    script: &'a str,
    /// The same, before anything of the page runs, also in the frames of a page.
    start_script: &'a str,
    #[serde(flatten)]
    bounds: Bounds,
}

#[derive(Serialize)]
struct SetBoundsArgs {
    visible: bool,
    #[serde(flatten)]
    bounds: Bounds,
}

#[cfg(target_os = "ios")]
#[derive(Serialize)]
struct FilterArgs<'a> {
    name: &'a str,
    file: Option<&'a std::path::Path>,
}

#[cfg(target_os = "ios")]
#[derive(Serialize)]
struct UseFiltersArgs<'a> {
    names: &'a [&'a str],
}

#[derive(Serialize)]
struct AskArgs<'a> {
    script: &'a str,
}

#[derive(Serialize)]
struct SaveVideoArgs<'a> {
    video: &'a std::path::Path,
    audio: Option<&'a std::path::Path>,
    name: &'a str,
}

#[derive(Serialize, Deserialize)]
struct Place {
    place: String,
}

#[derive(Deserialize)]
struct Json {
    json: String,
}

#[derive(Deserialize)]
struct PageUrl {
    url: Option<String>,
}

#[derive(Serialize)]
struct SetProxyArgs {
    /// Port of a SOCKS5 proxy on this device, 0 for none.
    port: u16,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoadBannerArgs<'a> {
    app_id: &'a str,
    unit_id: &'a str,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BannerStatus {
    pub loaded: bool,
    /// Whether the user must be able to change their ad privacy choices.
    pub privacy_options: bool,
}

pub struct BrowserView<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> BrowserView<R> {
    pub async fn navigate(
        &self,
        url: &str,
        incognito: bool,
        script: &str,
        start_script: &str,
        bounds: Bounds,
    ) -> Result<(), String> {
        self.run(
            "navigate",
            NavigateArgs {
                url,
                incognito,
                script,
                start_script,
                bounds,
            },
        )
        .await
    }

    pub async fn end_private(&self) -> Result<(), String> {
        self.run("endPrivate", ()).await
    }

    pub async fn clear_data(&self) -> Result<(), String> {
        self.run("clearData", ()).await
    }

    pub async fn set_bounds(&self, bounds: Bounds, visible: bool) -> Result<(), String> {
        self.run("setBounds", SetBoundsArgs { visible, bounds })
            .await
    }

    /// Closes the page, and loads the next one through a SOCKS5 proxy on this device, or directly.
    pub async fn set_proxy(&self, port: Option<u16>) -> Result<(), String> {
        let port = port.unwrap_or(0);
        self.run("setProxy", SetProxyArgs { port }).await
    }

    /// Loads rules for blocking that WebKit has compiled before.
    #[cfg(target_os = "ios")]
    pub async fn load_filter(&self, name: &str) -> Result<(), String> {
        self.run("prepareFilter", FilterArgs { name, file: None }).await
    }

    /// Lets WebKit compile the rules for blocking in a file.
    #[cfg(target_os = "ios")]
    pub async fn compile_filter(&self, name: &str, file: &std::path::Path) -> Result<(), String> {
        self.run("prepareFilter", FilterArgs { name, file: Some(file) }).await
    }

    /// Chooses which of the rules apply to pages.
    #[cfg(target_os = "ios")]
    pub async fn use_filters(&self, names: &[&str]) -> Result<(), String> {
        self.run("useFilters", UseFiltersArgs { names }).await
    }

    /// The JSON of what a script returns in the page.
    pub async fn ask(&self, script: &str) -> Option<String> {
        self.0
            .run_mobile_plugin_async::<Json>("ask", AskArgs { script })
            .await
            .ok()
            .map(|answer| answer.json)
    }

    /// Puts a video where the user finds it: in the gallery on Android, in the Files app on iOS.
    /// `audio` is its sound, if that is apart. Returns the place for `open_video`.
    pub async fn save_video(
        &self,
        video: &std::path::Path,
        audio: Option<&std::path::Path>,
        name: &str,
    ) -> Result<String, String> {
        self.0
            .run_mobile_plugin_async::<Place>("saveVideo", SaveVideoArgs { video, audio, name })
            .await
            .map(|saved| saved.place)
            .map_err(|e| e.to_string())
    }

    pub async fn open_video(&self, place: String) -> Result<(), String> {
        self.run("openVideo", Place { place }).await
    }

    pub async fn hide(&self) -> Result<(), String> {
        self.run("hide", ()).await
    }

    pub async fn url(&self) -> Option<String> {
        self.0
            .run_mobile_plugin_async::<PageUrl>("url", ())
            .await
            .ok()?
            .url
    }

    pub async fn back(&self) -> Result<(), String> {
        self.run("back", ()).await
    }

    pub async fn forward(&self) -> Result<(), String> {
        self.run("forward", ()).await
    }

    pub async fn reload(&self) -> Result<(), String> {
        self.run("reload", ()).await
    }

    /// Loads an AdMob banner, which stays hidden until it is placed. Turning the proxy on removes it.
    pub async fn load_banner(&self, app_id: &str, unit_id: &str) -> Result<BannerStatus, String> {
        self.0
            .run_mobile_plugin_async("loadBanner", LoadBannerArgs { app_id, unit_id })
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn place_banner(&self, bounds: Bounds, visible: bool) -> Result<(), String> {
        self.run("placeBanner", SetBoundsArgs { visible, bounds })
            .await
    }

    pub async fn show_ad_privacy(&self) -> Result<(), String> {
        self.run("showAdPrivacy", ()).await
    }

    async fn run(&self, command: &str, args: impl Serialize) -> Result<(), String> {
        self.0
            .run_mobile_plugin_async::<Option<()>>(command, args)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub trait BrowserViewExt<R: Runtime> {
    fn browser_view(&self) -> &BrowserView<R>;
}

impl<R: Runtime, T: Manager<R>> BrowserViewExt<R> for T {
    fn browser_view(&self) -> &BrowserView<R> {
        self.state::<BrowserView<R>>().inner()
    }
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("browser-view")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            let handle =
                api.register_android_plugin("dev.leanbrowser.browserview", "BrowserViewPlugin")?;
            #[cfg(target_os = "ios")]
            let handle = api.register_ios_plugin(init_plugin_browser_view)?;
            app.manage(BrowserView(handle));
            Ok(())
        })
        .build()
}
