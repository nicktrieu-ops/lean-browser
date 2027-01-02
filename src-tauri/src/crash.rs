//! Keeps the last error of the app, so that the person can report it. Nothing is sent by itself: the
//! interface offers a filled-in report on GitHub, which the person can read, change and send.

use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

const LONGEST: usize = 1500;

fn file(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().app_local_data_dir().ok()?.join("crash.txt"))
}

pub fn watch(app: &AppHandle) {
    let Some(file) = file(app) else { return };
    let version = app.package_info().version.to_string();
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |error| {
        let _ = fs::create_dir_all(file.parent().unwrap_or(&file));
        let _ = fs::write(&file, report(&version, &error.to_string()));
        usual(error);
    }));
}

fn report(version: &str, error: &str) -> String {
    let error: String = without_addresses(error).chars().take(LONGEST).collect();
    format!("LeanBrowser {version}, {} {}\n{error}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Reports are public, and which sites someone visits is nobody's business.
fn without_addresses(text: &str) -> String {
    let words = text.split(' ').map(|word| if word.contains("://") { "(address)" } else { word });
    words.collect::<Vec<_>>().join(" ")
}

/// What went wrong the last time, only once.
#[tauri::command]
pub fn take_crash(app: AppHandle) -> Option<String> {
    let file = file(&app)?;
    let text = fs::read_to_string(&file).ok()?;
    let _ = fs::remove_file(file);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::report;

    #[test]
    fn has_no_addresses() {
        let text = report("1.2.3", "panicked at src/lib.rs:1:2:\nInvalid URL 'https://secret.example/a': no");
        assert!(text.starts_with("LeanBrowser 1.2.3, "));
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("src/lib.rs:1:2"));
    }
}
