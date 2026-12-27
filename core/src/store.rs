use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;

const SEARCH_URL: &str = crate::partners::SEARCH_ENGINE.url;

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
#[serde(default)]
pub struct BrowserSettings {
    pub home_url: String,
    pub adblock_enabled: bool,
    pub block_cookies: bool,
    pub download_dir: String,
    pub theme: String,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            home_url: "about:blank".to_string(),
            adblock_enabled: true,
            block_cookies: true,
            download_dir: "Downloads".to_string(),
            theme: "dark".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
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

    /// Adds the web pages among these that are not bookmarks yet, and returns how many that were.
    pub fn import_bookmarks(&mut self, found: Vec<Bookmark>) -> usize {
        let before = self.bookmarks.len();
        let mut known: HashSet<String> = self.bookmarks.iter().map(|b| b.url.clone()).collect();
        for Bookmark { title, url } in found {
            let web = url.starts_with("http://") || url.starts_with("https://");
            if web && known.insert(url.clone()) {
                let title = if title.trim().is_empty() { url.clone() } else { title };
                self.bookmarks.push(Bookmark { title, url });
            }
        }
        self.bookmarks.len() - before
    }

    /// The bookmarks as a file that every browser can import.
    pub fn bookmarks_file(&self) -> String {
        let safe = |text: &str| {
            text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
        };
        let mut file = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
             <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
             <TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
        );
        for Bookmark { title, url } in &self.bookmarks {
            file += &format!("<DT><A HREF=\"{}\">{}</A>\n", safe(url), safe(title));
        }
        file + "</DL><p>\n"
    }

    pub fn remove_bookmark(&mut self, url: &str) {
        self.bookmarks.retain(|b| b.url != url);
    }

    pub fn record_history(&mut self, title: impl Into<String>, url: impl Into<String>, visited_at_unix: u64) {
        let url = url.into();
        if url.starts_with("about:") || url.is_empty() {
            return;
        }
        // The title often comes after the page.
        if let Some(latest) = self.history.first_mut().filter(|latest| latest.url == url) {
            latest.title = title.into();
            latest.visited_at_unix = visited_at_unix;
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

    /// The bookmarks and past pages that have every word of `input`, best first.
    pub fn suggest(&self, input: &str, limit: usize) -> Vec<Bookmark> {
        let input = input.trim().to_lowercase();
        let words: Vec<&str> = input.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let bookmarks = self.bookmarks.iter().map(|b| (&b.title, &b.url, 5));
        // From new to old, so the first title of an address is its latest.
        let visits = self.history.iter().map(|h| (&h.title, &h.url, 1));
        let mut found: Vec<(u32, Bookmark)> = Vec::new();
        for (title, url, points) in bookmarks.chain(visits) {
            if let Some((score, _)) = found.iter_mut().find(|(_, b)| b.url == *url) {
                *score += points;
                continue;
            }
            let address = bare_address(url).to_lowercase();
            let text = format!("{} {address}", title.to_lowercase());
            if !words.iter().all(|word| text.contains(word)) {
                continue;
            }
            // Whoever types the start of an address most likely wants that site.
            let start = if address.starts_with(bare_address(&input)) { 100 } else { 0 };
            found.push((start + points, Bookmark { title: title.clone(), url: url.clone() }));
        }
        found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        found.into_iter().take(limit).map(|(_, b)| b).collect()
    }

    /// Resolves user omni-bar input into either a direct URL or a search query URL.
    pub fn resolve_input(&self, input: &str) -> String {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return self.settings.home_url.clone();
        }
        for scheme in ["http://", "https://", "about:"] {
            // Pasted addresses may have it in capitals, and the rest of the app expects it in lower case.
            if let Some((start, rest)) = trimmed.split_at_checked(scheme.len()) {
                if start.eq_ignore_ascii_case(scheme) {
                    return format!("{scheme}{rest}");
                }
            }
        }
        match host_of(trimmed) {
            // Servers on this computer or the home network rarely have https.
            Some(host) if host == "localhost" || is_ipv4(host) => format!("http://{trimmed}"),
            Some(_) => format!("https://{trimmed}"),
            None => format!("{SEARCH_URL}{}", encode_query(trimmed)),
        }
    }
}

fn bare_address(url: &str) -> &str {
    let url = url.split_once("://").map_or(url, |(_, rest)| rest);
    url.strip_prefix("www.").unwrap_or(url)
}

/// Endings that make a word a file, such as "node.js", and that no website has.
const FILE_ENDINGS: &[&str] = &[
    "cpp", "css", "csv", "doc", "docx", "exe", "gif", "html", "java", "jpeg", "jpg", "js", "json",
    "mp3", "mp4", "pdf", "png", "ts", "txt", "xls", "xlsx", "xml", "yaml",
];

/// The host in an address without `https://`. `None` for text to search for.
fn host_of(text: &str) -> Option<&str> {
    if text.contains(char::is_whitespace) {
        return None;
    }
    let authority = text.split(['/', '?', '#']).next()?;
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if port.is_some_and(|port| port.parse::<u16>().is_err()) || host.contains('@') {
        return None;
    }
    if host == "localhost" || is_ipv4(host) {
        return Some(host);
    }
    let (name, ending) = host.trim_end_matches('.').rsplit_once('.')?;
    let is_ending = ending.starts_with("xn--")
        || (ending.chars().count() >= 2 && ending.chars().all(char::is_alphabetic));
    let is_file = authority == text && FILE_ENDINGS.contains(&ending.to_lowercase().as_str());
    (!name.is_empty() && is_ending && !is_file).then_some(host)
}

fn is_ipv4(host: &str) -> bool {
    host.parse::<std::net::Ipv4Addr>().is_ok()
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

/// Reads the `Bookmarks` file of Chrome, Edge, Brave and other browsers that are made from Chrome.
pub fn parse_chrome_bookmarks(json: &str) -> Vec<Bookmark> {
    fn collect(node: &serde_json::Value, found: &mut Vec<Bookmark>) {
        let text = |name| node.get(name).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        if text("type") == "url" {
            found.push(Bookmark { title: text("name"), url: text("url") });
        }
        for child in node.get("children").and_then(|v| v.as_array()).into_iter().flatten() {
            collect(child, found);
        }
    }
    let file: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let mut found = Vec::new();
    for name in ["bookmark_bar", "other", "synced"] {
        if let Some(root) = file.get("roots").and_then(|roots| roots.get(name)) {
            collect(root, &mut found);
        }
    }
    found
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
    fn tells_addresses_from_searches() {
        let store = BrowserStore::default();
        for (input, address) in [
            ("github.com/rust-lang?tab=x", "https://github.com/rust-lang?tab=x"),
            ("example.com:8443", "https://example.com:8443"),
            ("localhost:3000/a", "http://localhost:3000/a"),
            ("192.168.1.1", "http://192.168.1.1"),
            ("HTTPS://Example.com/A", "https://Example.com/A"),
        ] {
            assert_eq!(store.resolve_input(input), address);
        }
        for input in ["node.js", "3.14", "nick@example.com", "what is example.com", "a:b.com", "."] {
            assert!(store.resolve_input(input).starts_with(SEARCH_URL), "{input}");
        }
    }

    #[test]
    fn suggests_past_pages_and_bookmarks() {
        let mut store = BrowserStore::default();
        store.record_history("Loading", "https://news.example/a", 1);
        store.record_history("Rust news", "https://news.example/a", 2);
        store.record_history("Rust", "https://www.rust-lang.org/", 3);
        store.add_bookmark("Learn Rust", "https://doc.example/book");
        assert_eq!(store.history.len(), 2);
        let urls = |input: &str| -> Vec<String> {
            store.suggest(input, 6).into_iter().map(|b| b.url).collect()
        };
        assert_eq!(
            urls("rust"),
            ["https://www.rust-lang.org/", "https://doc.example/book", "https://news.example/a"]
        );
        assert_eq!(urls("news rust"), ["https://news.example/a"]);
        assert!(urls(" ").is_empty());
        assert!(urls("python").is_empty());
    }

    #[test]
    fn keeps_bookmarks_and_history_in_a_file() {
        let folder = std::env::temp_dir().join(format!("lean-store-{}", std::process::id()));
        let file = folder.join("browser.json");
        let mut store = BrowserStore::default();
        store.add_bookmark("Rust", "https://rust-lang.org");
        store.record_history("Rust", "https://rust-lang.org", 1);
        store.save_to_path(&file).unwrap();
        let loaded = BrowserStore::load_from_path(&file);
        fs::remove_dir_all(folder).unwrap();
        assert_eq!(loaded.bookmarks.len(), 1);
        assert_eq!(loaded.history.len(), 1);
        assert!(loaded.settings.adblock_enabled);
        // A file from before there was a setting for cookie popups.
        let old: BrowserStore = serde_json::from_str(r#"{"settings":{"adblock_enabled":false}}"#).unwrap();
        assert!(old.settings.block_cookies && !old.settings.adblock_enabled);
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

    #[test]
    fn brings_bookmarks_from_other_browsers_and_back() {
        let chrome = r#"{"roots": {"bookmark_bar": {"type": "folder", "children": [
            {"type": "url", "name": "A <b> & \"c\"", "url": "https://a.example/?x=1&y=2"},
            {"type": "folder", "name": "More", "children": [{"type": "url", "name": "", "url": "http://b.example/"}]}
        ]}, "other": {"children": [{"type": "url", "name": "Script", "url": "javascript:alert(1)"}]}}}"#;
        let found = parse_chrome_bookmarks(chrome);
        assert_eq!(found.len(), 3);
        let mut store = BrowserStore { bookmarks: vec![], ..Default::default() };
        store.add_bookmark("Mine", "http://b.example/");
        assert_eq!(store.import_bookmarks(found.clone()), 1);
        assert_eq!(store.import_bookmarks(found), 0);
        assert_eq!(store.bookmarks[0].title, "Mine");
        let file = store.bookmarks_file();
        let line = r#"<DT><A HREF="https://a.example/?x=1&amp;y=2">A &lt;b&gt; &amp; &quot;c&quot;</A>"#;
        assert!(file.contains(line), "{file}");
        assert!(parse_chrome_bookmarks("nonsense").is_empty());
    }
}
