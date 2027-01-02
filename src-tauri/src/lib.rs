use lean_browser_core::{
    AdBlockStats, Article, Bookmark, BrowserCore, BrowserStore, DetectedMedia, DownloadJob, DownloadManager,
    HistoryEntry, READER_SCAN,
};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, RunEvent, State, Url};
use tauri_plugin_opener::OpenerExt;

#[cfg_attr(desktop, path = "page_view_desktop.rs")]
#[cfg_attr(mobile, path = "page_view_mobile.rs")]
mod page_view;
use page_view::Bounds;
mod ads;
mod bookmarks;
mod crash;
#[cfg(desktop)]
mod default_browser;
#[cfg(desktop)]
mod passwords;
mod shield;
use shield::Shield;
#[cfg_attr(desktop, path = "downloads_desktop.rs")]
#[cfg_attr(mobile, path = "downloads_mobile.rs")]
mod downloads;
use downloads::Downloads;
#[cfg(target_os = "macos")]
mod macos_agent;
#[cfg(target_os = "macos")]
mod macos_proxy;
#[cfg(desktop)]
mod shortcuts;
mod update;
mod vpn;
use vpn::Vpn;

struct AppState(Mutex<BrowserCore>);

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Hides what is left of the ads, or shows it again when `css` is empty.
fn build_cosmetic_inject_js(css: &str) -> String {
    let escaped = serde_json::to_string(css).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(function() {{
  const css = {escaped};
  function apply() {{
    let el = document.getElementById('__leanbrowser_shield_css');
    if (!css) {{
      el?.remove();
      return;
    }}
    if (!el) {{
      if (!document.head) return;
      el = document.createElement('style');
      el.id = '__leanbrowser_shield_css';
      document.head.appendChild(el);
    }}
    el.textContent = css;
  }}
  apply();
  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', apply, {{ once: true }});
  }}
}})();"#
    )
}

/// Connects to another site once the pointer rests on a link to it, or a finger is on it, so that
/// the page can be asked for right away. It asks the site for nothing yet. Only for WebKit: Chromium
/// keeps the connections of one site's page from the next.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
const PRECONNECT: &str = include_str!("preconnect.js");

#[derive(serde::Deserialize)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl From<Area> for Bounds {
    fn from(area: Area) -> Self {
        Bounds::new(area.x, area.y, area.width, area.height)
    }
}

/// Shows a tab's page. `load` opens `url` in it also when it has a page already, and then this
/// returns the address of that page.
#[tauri::command]
async fn show_tab(
    app: AppHandle,
    tab: u32,
    url: String,
    load: bool,
    private: bool,
    area: Area,
) -> Result<Option<String>, String> {
    let url = Url::parse(&url).map_err(|e| format!("Invalid URL '{url}': {e}"))?;
    app.state::<Vpn>().route()?;
    let inject_js = {
        let css = shield::cosmetic_css(&app);
        let hide = if css.is_empty() { css } else { build_cosmetic_inject_js(&css) };
        // On computers this runs at each page load, with the setting of that moment.
        #[cfg(mobile)]
        let hide = hide + &shield::youtube_switch(&app);
        hide
    };
    let before = page_view::url(&app).await;
    page_view::show(&app, tab, url, load, private, &inject_js, area.into()).await?;
    Ok(before.filter(|_| load))
}

#[tauri::command]
async fn close_tab(app: AppHandle, tab: u32) -> Result<(), String> {
    page_view::close(&app, tab).await
}

#[tauri::command]
async fn native_url(app: AppHandle) -> Option<String> {
    page_view::url(&app).await
}

#[tauri::command]
async fn sync_native_webview_bounds(
    app: AppHandle,
    area: Area,
    visible: bool,
) -> Result<(), String> {
    page_view::set_bounds(&app, area.into(), visible).await
}

#[tauri::command]
async fn hide_native_webview(app: AppHandle) -> Result<(), String> {
    page_view::hide(&app).await
}

#[tauri::command]
async fn native_back(app: AppHandle) -> Result<(), String> {
    page_view::back(&app).await
}

#[tauri::command]
async fn native_forward(app: AppHandle) -> Result<(), String> {
    page_view::forward(&app).await
}

#[tauri::command]
async fn native_reload(app: AppHandle) -> Result<(), String> {
    page_view::reload(&app).await
}

/// Ends the sound of the page that Home leaves behind.
#[tauri::command]
async fn native_pause(app: AppHandle) {
    let pause = "document.querySelectorAll('video, audio').forEach((m) => m.pause())";
    page_view::ask(&app, pause).await;
}

#[cfg(desktop)]
#[tauri::command]
async fn native_stop(app: AppHandle) -> Result<(), String> {
    page_view::stop(&app).await
}

#[cfg(desktop)]
#[tauri::command]
async fn native_zoom(app: AppHandle, scale: f64) -> Result<(), String> {
    page_view::zoom(&app, scale).await
}

#[cfg(desktop)]
#[tauri::command]
async fn native_print(app: AppHandle) -> Result<(), String> {
    page_view::print(&app).await
}

/// Returns whether the page has the text.
#[cfg(desktop)]
#[tauri::command]
async fn native_find(app: AppHandle, text: String, backwards: bool, again: bool) -> bool {
    page_view::find(&app, &text, backwards, again).await
}

#[cfg(desktop)]
#[tauri::command]
async fn focus_interface(app: AppHandle) -> Result<(), String> {
    page_view::focus_interface(&app).await
}

/// The article in the open page, for Reader Mode. `None` if the page does not answer.
#[tauri::command]
async fn read_page(app: AppHandle) -> Option<Article> {
    serde_json::from_str(&page_view::ask(&app, READER_SCAN).await?).ok()
}

/// Opens a page in the system browser.
#[tauri::command]
async fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    let url = Url::parse(&url).map_err(|e| format!("Invalid URL '{url}': {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("Cannot open {} links externally", url.scheme()));
    }
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
struct Startup {
    url: Option<String>,
    private: bool,
}

/// The page to open at launch, from `lean-browser [--private] <url>` or the `LEANBROWSER_URL` variable.
#[tauri::command]
fn startup() -> Startup {
    Startup {
        url: std::env::args()
            .skip(1)
            .chain(std::env::var("LEANBROWSER_URL"))
            .find(|arg| arg.starts_with("http://") || arg.starts_with("https://")),
        private: std::env::args().any(|arg| arg == "--private"),
    }
}

#[tauri::command]
fn resolve_url(state: State<AppState>, input: String) -> String {
    let core = state.0.lock().unwrap();
    core.store.resolve_input(&input)
}

#[tauri::command]
fn toggle_adblock(app: AppHandle, state: State<AppState>, enabled: bool) {
    shield::change(&app, |blocker| blocker.enabled = enabled);
    let mut core = state.0.lock().unwrap();
    core.store.settings.adblock_enabled = enabled;
    save_store(&app, &core);
}

#[tauri::command]
fn toggle_cookie_blocker(app: AppHandle, state: State<AppState>, enabled: bool) {
    shield::change(&app, |blocker| blocker.block_cookies = enabled);
    let mut core = state.0.lock().unwrap();
    core.store.settings.block_cookies = enabled;
    save_store(&app, &core);
}

#[tauri::command]
async fn get_adblock_stats(app: AppHandle) -> AdBlockStats {
    shield::stats(&app).await
}

#[tauri::command]
fn detect_media(url: String) -> Option<DetectedMedia> {
    DownloadManager::detect_media(&url)
}

#[tauri::command]
fn list_downloads(state: State<AppState>) -> Vec<DownloadJob> {
    let core = state.0.lock().unwrap();
    core.downloader.jobs().to_vec()
}

fn store_file(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_default().join("browser.json")
}

/// Keeps the bookmarks, history and settings for the next launch.
fn save_store(app: &AppHandle, core: &BrowserCore) {
    let saved = serde_json::to_vec(&core.store)
        .map_err(std::io::Error::from)
        .and_then(|json| vpn::write_private(&store_file(app), &json));
    if let Err(error) = saved {
        eprintln!("Could not save the bookmarks and history: {error}");
    }
}

#[tauri::command]
fn add_bookmark(app: AppHandle, state: State<AppState>, title: String, url: String) -> Vec<Bookmark> {
    let mut core = state.0.lock().unwrap();
    core.store.add_bookmark(title, url);
    save_store(&app, &core);
    core.store.bookmarks.clone()
}

#[tauri::command]
fn remove_bookmark(app: AppHandle, state: State<AppState>, url: String) -> Vec<Bookmark> {
    let mut core = state.0.lock().unwrap();
    core.store.remove_bookmark(&url);
    save_store(&app, &core);
    core.store.bookmarks.clone()
}

#[tauri::command]
fn list_bookmarks(state: State<AppState>) -> Vec<Bookmark> {
    let core = state.0.lock().unwrap();
    core.store.bookmarks.clone()
}

#[tauri::command]
fn record_history(app: AppHandle, state: State<AppState>, title: String, url: String) {
    let mut core = state.0.lock().unwrap();
    core.store.record_history(title, url, now_unix());
    save_store(&app, &core);
}

#[tauri::command]
fn list_history(state: State<AppState>) -> Vec<HistoryEntry> {
    let core = state.0.lock().unwrap();
    core.store.history.clone()
}

#[tauri::command]
fn clear_history(app: AppHandle, state: State<AppState>) {
    let mut core = state.0.lock().unwrap();
    core.store.history.clear();
    save_store(&app, &core);
}

/// Deletes the history, and the cookies, saved data and cached files of all sites.
#[tauri::command]
async fn clear_browsing_data(app: AppHandle) -> Result<(), String> {
    page_view::clear_data(&app).await?;
    clear_history(app.clone(), app.state());
    Ok(())
}

/// Forgets what the private pages kept. On computers that goes with the last private tab.
#[cfg(mobile)]
#[tauri::command]
async fn end_private(app: AppHandle) -> Result<(), String> {
    page_view::end_private(&app).await
}

/// Bookmarks and past pages for what is typed in the address bar.
#[tauri::command]
fn suggest(state: State<AppState>, input: String) -> Vec<Bookmark> {
    state.0.lock().unwrap().store.suggest(&input, 6)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // By default the opener catches clicks on links for a new tab, in every page, and then may not
    // open them.
    let opener = tauri_plugin_opener::Builder::new().open_js_links_on_click(false).build();
    let builder = tauri::Builder::default();
    // First, because a second start only hands its link to the app that is open. A Mac does that itself.
    #[cfg(any(windows, target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
        default_browser::open(app, args.into_iter().skip(1));
    }));
    #[cfg(desktop)]
    let builder = builder.manage(default_browser::Links::default());
    let builder = builder.plugin(opener);
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_dialog::init());
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_browser_view::init());
    #[cfg(target_os = "macos")]
    let builder = builder.on_web_content_process_terminate(page_view::reload_crashed);
    builder
        .manage(AppState(Mutex::new(BrowserCore::new())))
        .manage(Shield::default())
        .manage(Vpn::default())
        .manage(Downloads::default())
        .setup(|app| {
            crash::watch(app.handle());
            let store = BrowserStore::load_from_path(&store_file(app.handle()));
            let (blocking, cookies) = (store.settings.adblock_enabled, store.settings.block_cookies);
            app.state::<AppState>().0.lock().unwrap().store = store;
            shield::change(app.handle(), |blocker| {
                blocker.enabled = blocking;
                blocker.block_cookies = cookies;
            });
            #[cfg(desktop)]
            {
                page_view::finish_clearing(app.handle());
                shortcuts::install(app.handle())?;
                update::install_plugin(app.handle())?;
            }
            vpn::restore(app.handle());
            shield::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            show_tab,
            close_tab,
            sync_native_webview_bounds,
            hide_native_webview,
            native_url,
            native_back,
            native_forward,
            native_reload,
            native_pause,
            #[cfg(desktop)]
            native_stop,
            #[cfg(desktop)]
            native_zoom,
            #[cfg(desktop)]
            native_print,
            #[cfg(desktop)]
            native_find,
            #[cfg(desktop)]
            focus_interface,
            open_external,
            read_page,
            update::check_update,
            #[cfg(desktop)]
            update::install_update,
            #[cfg(desktop)]
            default_browser::take_links,
            #[cfg(desktop)]
            default_browser::make_default_browser,
            #[cfg(desktop)]
            passwords::page_logins,
            #[cfg(desktop)]
            passwords::save_login,
            #[cfg(desktop)]
            passwords::fill_login,
            #[cfg(desktop)]
            passwords::list_logins,
            #[cfg(desktop)]
            passwords::remove_login,
            crash::take_crash,
            startup,
            ads::get_ads,
            ads::get_partners,
            ads::get_search_engine,
            #[cfg(mobile)]
            ads::load_banner,
            #[cfg(mobile)]
            ads::place_banner,
            #[cfg(mobile)]
            ads::show_ad_privacy,
            resolve_url,
            toggle_adblock,
            toggle_cookie_blocker,
            get_adblock_stats,
            detect_media,
            list_downloads,
            downloads::download_video,
            downloads::cancel_download,
            downloads::show_download,
            downloads::get_download_folder,
            downloads::choose_download_folder,
            vpn::import_vpn_profile,
            vpn::remove_vpn_profile,
            vpn::set_vpn_login,
            vpn::connect_vpn,
            vpn::disconnect_vpn,
            vpn::get_vpn_status,
            add_bookmark,
            remove_bookmark,
            bookmarks::import_bookmarks,
            #[cfg(desktop)]
            bookmarks::import_from_browsers,
            #[cfg(desktop)]
            bookmarks::export_bookmarks,
            list_bookmarks,
            record_history,
            list_history,
            clear_history,
            clear_browsing_data,
            #[cfg(mobile)]
            end_private,
            suggest,
        ])
        .build(tauri::generate_context!())
        .expect("error while running LeanBrowser")
        .run(|app, event| {
            match event {
                RunEvent::Resumed => vpn::wake(app),
                #[cfg(target_os = "macos")]
                RunEvent::Opened { urls } => default_browser::open(app, urls.into_iter().map(String::from)),
                RunEvent::Exit => downloads::stop_all(app),
                // The app ends once no window is left.
                #[cfg(desktop)]
                RunEvent::WindowEvent { label, event: tauri::WindowEvent::Destroyed, .. }
                    if label == "main" =>
                {
                    page_view::close_popups(app)
                }
                _ => {}
            }
        });
}
