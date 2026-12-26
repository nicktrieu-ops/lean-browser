//! The partners that pay LeanBrowser when somebody buys from them, and the search engine.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A link that earns LeanBrowser a share. The address carries the partner's code for LeanBrowser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Partner {
    pub name: String,
    pub url: String,
    /// What the partner offers. Tiles do not show it.
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Partners {
    /// The paid VPN offered next to the free servers.
    pub vpn: Option<Partner>,
    /// Extra tiles on the start page.
    pub tiles: Vec<Partner>,
}

const MAX_NAME: usize = 18;
const MAX_TEXT: usize = 120;
/// One row of the start page.
const MAX_TILES: usize = 6;

fn partner(value: &Value) -> Option<Partner> {
    let partner: Partner = serde_json::from_value(value.clone()).ok()?;
    let name = partner.name.trim().chars().count();
    let fits = (1..=MAX_NAME).contains(&name) && partner.text.chars().count() <= MAX_TEXT;
    (fits && partner.url.starts_with("https://")).then_some(partner)
}

/// Reads the partner list. Entries that could not be shown properly are left out.
pub fn parse_partners(json: &str) -> Result<Partners, String> {
    let list: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let tiles = list["tiles"].as_array().into_iter().flatten();
    Ok(Partners {
        vpn: partner(&list["vpn"]),
        tiles: tiles.filter_map(partner).take(MAX_TILES).collect(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SearchEngine {
    pub name: &'static str,
    /// What was searched for goes at the end.
    pub url: &'static str,
}

const GOOGLE: SearchEngine = SearchEngine {
    name: "Google",
    url: "https://www.google.com/search?q=",
};
/// The search engine that pays LeanBrowser. `None` until there is a deal, and then Google is used. To
/// turn a deal on, put the engine here, with the address that has LeanBrowser's code in it.
const SEARCH_DEAL: Option<SearchEngine> = None;

pub const SEARCH_ENGINE: SearchEngine = match SEARCH_DEAL {
    Some(engine) => engine,
    None => GOOGLE,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_partners_that_can_be_shown() {
        let partners = parse_partners(
            r#"{"vpn":{"name":"Fast VPN","url":"https://example.com/?ref=1","text":"Quick servers"},
                "tiles":[{"name":"Hotels","url":"https://example.com"},
                         {"name":"Not encrypted","url":"http://example.com"},
                         {"name":" ","url":"https://example.com"},
                         {"name":"A name that is far too long","url":"https://example.com"},
                         {"name":"No address"}]}"#,
        )
        .unwrap();
        assert_eq!(partners.vpn.unwrap().text, "Quick servers");
        assert_eq!(partners.tiles.len(), 1);
        assert_eq!(partners.tiles[0].name, "Hotels");
        assert_eq!(parse_partners("{}").unwrap(), Partners::default());
        assert!(parse_partners("<html>").is_err());
    }

    #[test]
    fn the_built_in_partners_are_all_valid() {
        let json = include_str!("../../ui/partners.json");
        let list: Value = serde_json::from_str(json).unwrap();
        let partners = parse_partners(json).unwrap();
        assert_eq!(partners.vpn.is_some(), !list["vpn"].is_null());
        assert_eq!(partners.tiles.len(), list["tiles"].as_array().unwrap().len());
    }

    #[test]
    fn searches_can_be_added_to_the_address() {
        assert!(SEARCH_ENGINE.url.starts_with("https://") && SEARCH_ENGINE.url.ends_with('='));
    }
}
