//! Opens links from other apps, and makes this the app that they go to.

use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

/// Links from other apps that the interface has not opened yet.
#[derive(Default)]
pub struct Links(Mutex<Vec<String>>);

/// Brings the app to the front and has the interface open the links in what another app sent.
pub fn open(app: &AppHandle, sent: impl IntoIterator<Item = String>) {
    app.state::<Links>().0.lock().unwrap().extend(sent.into_iter().filter(|link| is_web(link)));
    if let Some(window) = app.get_window("main") {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    let _ = app.emit_to("main", "links", ());
}

pub fn is_web(link: &str) -> bool {
    link.starts_with("http://") || link.starts_with("https://")
}

#[tauri::command]
pub fn take_links(links: State<Links>) -> Vec<String> {
    std::mem::take(&mut *links.0.lock().unwrap())
}

/// Asks the system to send links here. The answer says what is left to do for the person.
#[cfg(target_os = "macos")]
#[tauri::command]
pub async fn make_default_browser(app: AppHandle) -> Result<&'static str, String> {
    use objc2::sel;
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{ns_string, NSBundle, NSObjectProtocol};

    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let workspace = NSWorkspace::sharedWorkspace();
        let knows = workspace
            .respondsToSelector(sel!(setDefaultApplicationAtURL:toOpenURLsWithScheme:completionHandler:));
        if knows {
            let here = NSBundle::mainBundle().bundleURL();
            for scheme in [ns_string!("http"), ns_string!("https")] {
                workspace.setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(&here, scheme, None);
            }
        }
        let _ = tx.send(knows);
    })
    .map_err(|e| e.to_string())?;
    match rx.await {
        Ok(true) => Ok("Your Mac asks you to confirm. It only works for an app in the Applications folder."),
        _ => Err("Choose LeanBrowser in System Preferences > General > Default web browser.".into()),
    }
}

/// Windows lets only the person choose, on its own page, which lists the browsers in the registry.
#[cfg(windows)]
#[tauri::command(async)]
pub fn make_default_browser(app: AppHandle) -> Result<&'static str, String> {
    use tauri_plugin_opener::OpenerExt;

    register().map_err(|e| e.to_string())?;
    app.opener()
        .open_url("ms-settings:defaultapps?registeredAppUser=LeanBrowser", None::<&str>)
        .map_err(|e| e.to_string())?;
    Ok("Press \"Set default\" on the page that Windows opened.")
}

/// `windows/hooks.nsh` removes these when the app is uninstalled.
#[cfg(windows)]
fn register() -> Result<(), Box<dyn std::error::Error>> {
    use windows_registry::CURRENT_USER;

    let app = std::env::current_exe()?.to_string_lossy().into_owned();
    let command = format!("\"{app}\" \"%1\"");
    let icon = format!("{app},0");

    let links = CURRENT_USER.create(r"Software\Classes\LeanBrowserURL")?;
    links.set_string("", "LeanBrowser")?;
    links.set_string("URL Protocol", "")?;
    links.create("DefaultIcon")?.set_string("", &icon)?;
    links.create(r"shell\open\command")?.set_string("", &command)?;

    let browser = CURRENT_USER.create(r"Software\Clients\StartMenuInternet\LeanBrowser")?;
    browser.set_string("", "LeanBrowser")?;
    browser.create("DefaultIcon")?.set_string("", &icon)?;
    browser.create(r"shell\open\command")?.set_string("", format!("\"{app}\""))?;
    let can = browser.create("Capabilities")?;
    can.set_string("ApplicationName", "LeanBrowser")?;
    can.set_string("ApplicationDescription", "A fast, lean browser")?;
    can.set_string("ApplicationIcon", &icon)?;
    can.create("StartMenu")?.set_string("StartMenuInternet", "LeanBrowser")?;
    let addresses = can.create("URLAssociations")?;
    addresses.set_string("http", "LeanBrowserURL")?;
    addresses.set_string("https", "LeanBrowserURL")?;

    CURRENT_USER
        .create(r"Software\RegisteredApplications")?
        .set_string("LeanBrowser", r"Software\Clients\StartMenuInternet\LeanBrowser\Capabilities")?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[tauri::command(async)]
pub fn make_default_browser() -> Result<&'static str, String> {
    // Only the .deb and .rpm put the app where the desktop can find it.
    let done = std::process::Command::new("xdg-settings")
        .args(["set", "default-web-browser", "LeanBrowser.desktop"])
        .status()
        .is_ok_and(|status| status.success());
    if done {
        Ok("Links from other apps now open in LeanBrowser.")
    } else {
        Err("Your desktop did not accept it. It works only when LeanBrowser was installed from the .deb or .rpm file.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::is_web;

    #[test]
    fn takes_only_web_links() {
        assert!(is_web("https://example.com/") && is_web("http://example.com/"));
        for other in ["--private", "file:///etc/passwd", "javascript:alert(1)", "C:\\a.html", ""] {
            assert!(!is_web(other), "{other}");
        }
    }
}
