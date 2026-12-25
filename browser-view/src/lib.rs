//! Shows web pages in a native view on top of the LeanBrowser UI on phones and tablets.
//!
//! Tauri only supports several webviews in one window on desktop, so on Android this places an
//! `android.webkit.WebView`, and on iOS a `WKWebView`, over the page area of the UI.
//! On desktop the crate is empty.
#![cfg(mobile)]

use serde::Serialize;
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
struct NavigateArgs<'a> {
    url: &'a str,
    /// JavaScript to run in every page, empty for none.
    script: &'a str,
    #[serde(flatten)]
    bounds: Bounds,
}

#[derive(Serialize)]
struct SetBoundsArgs {
    visible: bool,
    #[serde(flatten)]
    bounds: Bounds,
}

#[derive(Serialize)]
struct SetProxyArgs {
    /// Port of a SOCKS5 proxy on this device, 0 for none.
    port: u16,
}

pub struct BrowserView<R: Runtime>(PluginHandle<R>);

impl<R: Runtime> BrowserView<R> {
    pub async fn navigate(&self, url: &str, script: &str, bounds: Bounds) -> Result<(), String> {
        self.run(
            "navigate",
            NavigateArgs {
                url,
                script,
                bounds,
            },
        )
        .await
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

    pub async fn hide(&self) -> Result<(), String> {
        self.run("hide", ()).await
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
