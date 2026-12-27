//! Tells whether there is a newer version of the app.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewVersion {
    pub version: String,
    /// The page with the installers.
    pub url: String,
}

/// Reads GitHub's answer about the latest release. `None` if it is not newer than `current`.
pub fn newer_version(json: &str, current: &str) -> Option<NewVersion> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
        html_url: String,
    }
    let release: Release = serde_json::from_str(json).ok()?;
    let version = release.tag_name.trim_start_matches('v').to_string();
    let safe = release.html_url.starts_with("https://github.com/");
    (safe && numbers(&version)? > numbers(current)?).then_some(NewVersion { version, url: release.html_url })
}

fn numbers(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|part| part.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_newer_versions_only() {
        let page = "https://github.com/nicktrieu-ops/lean-browser/releases/tag/v0.2.10";
        let json = format!(r#"{{"tag_name": "v0.2.10", "html_url": "{page}"}}"#);
        let new = newer_version(&json, "0.2.9").unwrap();
        assert_eq!((new.version.as_str(), new.url.as_str()), ("0.2.10", page));
        assert_eq!(newer_version(&json, "0.2.10"), None);
        assert_eq!(newer_version(&json, "0.3.0"), None);
        assert_eq!(newer_version(&json.replace("github.com", "example.com"), "0.2.9"), None);
        assert_eq!(newer_version(&json.replace("v0.2.10\"", "nightly\""), "0.2.9"), None);
        assert_eq!(newer_version("{}", "0.2.9"), None);
    }
}
