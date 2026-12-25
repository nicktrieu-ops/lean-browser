//! The ad strip: which ads it may show, and whether a license key switches it off for good.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One line of text that opens a web page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ad {
    pub text: String,
    pub url: String,
}

const MAX_TEXT: usize = 90;

/// Reads the ad list. Entries that could not be shown properly are left out, so one mistake in the
/// list does not cost the others.
pub fn parse_ads(json: &str) -> Result<Vec<Ad>, String> {
    let entries: Vec<Value> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Ad>(entry).ok())
        .filter(|ad| {
            let length = ad.text.trim().chars().count();
            (1..=MAX_TEXT).contains(&length) && ad.url.starts_with("https://")
        })
        .collect())
}

/// Reads Polar's answer to a license key check. `Ok` means that the key was bought to remove ads.
pub fn check_license(status: u16, body: &str, benefit_id: &str) -> Result<(), String> {
    match status {
        200 => {
            let license: Value = serde_json::from_str(body).unwrap_or_default();
            if license["status"] == "granted" && license["benefit_id"] == benefit_id {
                Ok(())
            } else {
                Err("That key is for something else.".into())
            }
        }
        404 | 422 => Err("That key is not valid. Copy it again from your receipt email.".into()),
        _ => Err(format!("The key could not be checked right now (error {status}). Try again later.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_ads_that_can_be_shown() {
        let long = "x".repeat(MAX_TEXT + 1);
        let json = format!(
            r#"[{{"text":"Good","url":"https://example.com"}},
                {{"text":"Not encrypted","url":"http://example.com"}},
                {{"text":"Script","url":"javascript:alert(1)"}},
                {{"text":" ","url":"https://example.com"}},
                {{"text":"{long}","url":"https://example.com"}},
                {{"text":"No address"}}]"#
        );
        let ads = parse_ads(&json).unwrap();
        assert_eq!(ads.len(), 1);
        assert_eq!(ads[0].text, "Good");
        assert!(parse_ads("<html>").is_err());
    }

    #[test]
    fn the_built_in_ads_are_all_valid() {
        let json = include_str!("../../ui/ads.json");
        let entries: Vec<Value> = serde_json::from_str(json).unwrap();
        assert!(!entries.is_empty());
        assert_eq!(parse_ads(json).unwrap().len(), entries.len());
    }

    #[test]
    fn accepts_only_a_granted_key_for_this_product() {
        let body = r#"{"status":"granted","benefit_id":"ads"}"#;
        assert!(check_license(200, body, "ads").is_ok());
        assert!(check_license(200, body, "other").is_err());
        assert!(check_license(200, r#"{"status":"revoked","benefit_id":"ads"}"#, "ads").is_err());
        assert!(check_license(200, "<html>", "ads").is_err());
        assert!(check_license(404, "{}", "ads").is_err());
        assert!(check_license(500, "", "ads").is_err());
    }
}
