//! Keeps ads and trackers out of the pages.
//!
//! The rules are EasyList and EasyPrivacy, downloaded at the first launch and once a week. On
//! macOS, iOS and Linux WebKit gets them in advance and does the blocking by itself. Windows and
//! Android ask about each request.

use lean_browser_core::adblock::{is_filter_list, Rules};
use lean_browser_core::{AdBlockStats, AdBlocker};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager};

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
#[path = "ios.rs"]
mod webkit;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod webkit;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod webkit;
#[cfg(windows)]
mod windows;

const LISTS: [(&str, &str); 2] = [
    ("easylist", "https://raw.githubusercontent.com/easylist/easylist/gh-pages/easylist.txt"),
    ("easyprivacy", "https://raw.githubusercontent.com/easylist/easylist/gh-pages/easyprivacy.txt"),
];
const UPDATE_EVERY: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const CHECK_AGAIN: Duration = Duration::from_secs(60 * 60);
/// While there are no lists yet, for example because the first launch was offline.
const TRY_AGAIN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Shield {
    blocker: Mutex<AdBlocker>,
    /// The sets of rules that WebKit is ready to use.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    ready: Mutex<Vec<&'static str>>,
}

/// Counts what it blocks.
pub fn should_block(app: &AppHandle, url: &str, page_url: &str, kind: &str) -> bool {
    app.state::<Shield>().blocker.lock().unwrap().should_block(url, page_url, kind)
}

/// CSS that hides what is left of the ads, or nothing while the blocking is off.
pub fn cosmetic_css(app: &AppHandle) -> String {
    let shield = app.state::<Shield>();
    let blocker = shield.blocker.lock().unwrap();
    if blocker.enabled { blocker.cosmetic_css() } else { String::new() }
}

pub async fn stats(app: &AppHandle) -> AdBlockStats {
    // WebKit does not say what it blocks, so this goes by what failed to load in the page.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    {
        let (page, failed) = crate::page_view::failed(app).await;
        for (kind, url) in failed {
            should_block(app, &url, &page, &kind);
        }
    }
    app.state::<Shield>().blocker.lock().unwrap().stats()
}

/// Keeps ads out of YouTube's videos. Has to run before anything of the page does.
pub const YOUTUBE: &str = include_str!("youtube.js");

/// Turns `YOUTUBE` on or off in the page that is open. It reads this before the page starts, when
/// nothing else can tell it, so a page that was opened the other way loads once more.
pub fn youtube_switch(app: &AppHandle) -> String {
    let ads = if app.state::<Shield>().blocker.lock().unwrap().enabled { "off" } else { "on" };
    format!(
        r#"(() => {{
  if (!/(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname)) return;
  try {{
    if ((localStorage.getItem("__leanBrowserAds") || "off") === "{ads}") return;
    localStorage.setItem("__leanBrowserAds", "{ads}");
    if (localStorage.getItem("__leanBrowserAds") === "{ads}") location.reload();
  }} catch {{}}
}})();"#
    )
}

/// Applies to the open pages once they load again.
pub fn change(app: &AppHandle, change: impl FnOnce(&mut AdBlocker)) {
    change(&mut app.state::<Shield>().blocker.lock().unwrap());
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    webkit::apply(app, active(app));
}

/// Runs in every page that WebKit shows.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub const NOTE_FAILED: &str = r#"(() => {
  const failed = [];
  const kinds = { SCRIPT: "script", IMG: "image", IFRAME: "sub_frame", LINK: "stylesheet", VIDEO: "media", AUDIO: "media" };
  Object.defineProperty(window, "__leanBrowserFailed", { value: () => failed.splice(0) });
  addEventListener("error", ({ target }) => {
    const url = target?.src || target?.href;
    if (kinds[target?.tagName] && url && failed.length < 500) failed.push([kinds[target.tagName], String(url)]);
  }, true);
})();"#;
/// Returns the page's address, and the kind and address of what failed.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub const TAKE_FAILED: &str = "[location.href, window.__leanBrowserFailed?.() ?? []]";

pub fn start(app: &AppHandle) {
    #[cfg(target_os = "android")]
    android::start(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        {
            use lean_browser_core::adblock::{BUILT_IN_RULES, COOKIE_RULES};
            for (name, rules) in [(BUILT_IN, BUILT_IN_RULES), (COOKIES, COOKIE_RULES)] {
                report(compile(&app, name, rules.into()).await);
            }
            webkit::apply(&app, active(&app));
        }
        let mut have = use_saved_lists(&app).await;
        loop {
            if !have || is_old(&app) {
                match update(&app).await {
                    Ok(()) => have = true,
                    Err(error) => report(Err(error)),
                }
            }
            tokio::time::sleep(if have { CHECK_AGAIN } else { TRY_AGAIN }).await;
        }
    });
}

fn report(result: Result<(), String>) {
    if let Err(error) = result {
        eprintln!("Could not update the ad blocker: {error}");
    }
}

fn file(app: &AppHandle, list: &str) -> PathBuf {
    let folder = app.path().app_data_dir().unwrap_or_default();
    folder.join("filters").join(format!("{list}.txt"))
}

fn is_old(app: &AppHandle) -> bool {
    LISTS.iter().any(|(name, _)| {
        let age = std::fs::metadata(file(app, name))
            .and_then(|m| m.modified())
            .map(|time| time.elapsed().unwrap_or_default());
        !age.is_ok_and(|age| age < UPDATE_EVERY)
    })
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

/// Returns whether there are lists from an earlier launch.
async fn use_saved_lists(app: &AppHandle) -> bool {
    let files = LISTS.map(|(name, _)| file(app, name));
    let read = move || files.iter().map(std::fs::read_to_string).collect::<Result<Vec<_>, _>>();
    let Ok(Ok(lists)) = blocking(read).await else {
        return false;
    };
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    for ((name, _), list) in LISTS.iter().zip(&lists) {
        // WebKit has kept what it made of the list.
        if !webkit::load(app, name).await {
            if let Err(error) = compile(app, name, list.clone()).await {
                report(Err(error));
                return false;
            }
        }
        set_ready(app, name);
    }
    use_lists(app, lists).await.is_ok()
}

async fn update(app: &AppHandle) -> Result<(), String> {
    let agent = crate::vpn::agent(app, Duration::from_secs(120))?;
    let download = move || {
        LISTS
            .iter()
            .map(|(name, url)| {
                let text = agent.get(*url).call()?.body_mut().read_to_string()?;
                Ok((*name, text))
            })
            .collect::<Result<Vec<_>, ureq::Error>>()
    };
    let lists = blocking(download).await?.map_err(|e| e.to_string())?;
    if let Some((name, _)) = lists.iter().find(|(_, text)| !is_filter_list(text)) {
        return Err(format!("the download of {name} is not a filter list"));
    }
    // The files come last: without them, all of this happens again.
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    for (name, text) in &lists {
        compile(app, name, text.clone()).await?;
    }
    for (name, text) in &lists {
        crate::vpn::write_private(&file(app, name), text.as_bytes()).map_err(|e| e.to_string())?;
    }
    use_lists(app, lists.into_iter().map(|(_, text)| text).collect()).await
}

async fn use_lists(app: &AppHandle, lists: Vec<String>) -> Result<(), String> {
    let rules = blocking(move || Rules::new(lists.iter().map(String::as_str))).await?;
    app.state::<Shield>().blocker.lock().unwrap().set_rules(rules);
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    webkit::apply(app, active(app));
    Ok(())
}

/// Must be called for each new page view.
#[cfg(desktop)]
pub fn protect(app: &AppHandle, page: &tauri::Webview) -> tauri::Result<()> {
    #[cfg(windows)]
    return windows::protect(app, page);
    #[cfg(not(windows))]
    webkit::protect(page, active(app))
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
const BUILT_IN: &str = "built-in";
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
const COOKIES: &str = "cookies";

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
async fn compile(app: &AppHandle, name: &'static str, rules: String) -> Result<(), String> {
    let convert = move || lean_browser_core::adblock::content_blocker_json(&rules);
    webkit::compile(app, name, blocking(convert).await??).await?;
    set_ready(app, name);
    Ok(())
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn set_ready(app: &AppHandle, name: &'static str) {
    let shield = app.state::<Shield>();
    let mut ready = shield.ready.lock().unwrap();
    if !ready.contains(&name) {
        ready.push(name);
    }
}

/// The sets of rules that the pages should have now.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn active(app: &AppHandle) -> Vec<&'static str> {
    let shield = app.state::<Shield>();
    let (enabled, cookies) = {
        let blocker = shield.blocker.lock().unwrap();
        (blocker.enabled, blocker.block_cookies)
    };
    let ready = shield.ready.lock().unwrap();
    let full = LISTS.iter().all(|(name, _)| ready.contains(name));
    let wanted = |name: &&&'static str| match **name {
        COOKIES => cookies,
        // The lists know better, for example which of these a page needs to work.
        BUILT_IN => !full,
        _ => full,
    };
    ready.iter().filter(|_| enabled).filter(wanted).copied().collect()
}
