use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

const SEARCH_URL: &str = "https://www.google.com/search?q=";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    pub visited_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserSettings {
    pub home_url: String,
    pub adblock_enabled: bool,
    pub download_dir: String,
    pub theme: String,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            home_url: "about:blank".to_string(),
            adblock_enabled: true,
            download_dir: "Downloads".to_string(),
            theme: "dark".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BrowserStore {
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    pub settings: BrowserSettings,
}

impl BrowserStore {
    pub fn load_from_path(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(data) => serde_json::from_str(&data).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save_to_path(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }

    pub fn add_bookmark(&mut self, title: impl Into<String>, url: impl Into<String>) {
        let url = url.into();
        if !self.bookmarks.iter().any(|b| b.url == url) {
            self.bookmarks.push(Bookmark {
                title: title.into(),
                url,
            });
        }
    }

    pub fn remove_bookmark(&mut self, url: &str) {
        self.bookmarks.retain(|b| b.url != url);
    }

    pub fn record_history(&mut self, title: impl Into<String>, url: impl Into<String>, visited_at_unix: u64) {
        let url = url.into();
        if url.starts_with("about:") || url.is_empty() {
            return;
        }
        self.history.insert(
            0,
            HistoryEntry {
                title: title.into(),
                url,
                visited_at_unix,
            },
        );
        // Keep history lean: cap at 500 recent entries.
        self.history.truncate(500);
    }

    /// Resolves user omni-bar input into either a direct URL or a search query URL.
    pub fn resolve_input(&self, input: &str) -> String {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return self.settings.home_url.clone();
        }
        if trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || trimmed.starts_with("about:")
        {
            return trimmed.to_string();
        }
        let looks_like_domain = !trimmed.contains(' ') && trimmed.contains('.');
        if looks_like_domain {
            format!("https://{trimmed}")
        } else {
            format!("{SEARCH_URL}{}", encode_query(trimmed))
        }
    }
}

/// Encodes a search so that signs such as `&`, `#` and `+` stay part of it.
fn encode_query(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                encoded.push(byte as char)
            }
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_urls_and_queries() {
        let store = BrowserStore::default();
        assert_eq!(store.resolve_input("https://rust-lang.org"), "https://rust-lang.org");
        assert_eq!(store.resolve_input("example.com"), "https://example.com");
        assert_eq!(
            store.resolve_input("fast lean browser"),
            "https://www.google.com/search?q=fast+lean+browser"
        );
        assert_eq!(
            store.resolve_input("c++ & c# 100% café"),
            "https://www.google.com/search?q=c%2B%2B+%26+c%23+100%25+caf%C3%A9"
        );
    }

    #[test]
    fn manages_bookmarks_and_caps_history() {
        let mut store = BrowserStore::default();
        store.add_bookmark("Rust", "https://rust-lang.org");
        store.add_bookmark("Rust dup", "https://rust-lang.org");
        assert_eq!(store.bookmarks.len(), 1);
        store.remove_bookmark("https://rust-lang.org");
        assert!(store.bookmarks.is_empty());

        for i in 0..520 {
            store.record_history("Page", format!("https://example.com/{i}"), i);
        }
        assert_eq!(store.history.len(), 500);
    }
}
