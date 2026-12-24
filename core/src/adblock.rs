use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Built-in default ad/tracker domains for instant protection with zero network fetch.
const DEFAULT_BLOCK_DOMAINS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "googletagmanager.com",
    "google-analytics.com",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "connect.facebook.net",
    "an.facebook.com",
    "ads.twitter.com",
    "analytics.twitter.com",
    "ads.tiktok.com",
    "analytics.tiktok.com",
    "taboola.com",
    "outbrain.com",
    "criteo.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "adnxs.com",
    "amazon-adsystem.com",
    "scorecardresearch.com",
    "quantserve.com",
    "hotjar.com",
    "mixpanel.com",
    "segment.io",
    "amplitude.com",
    "clarity.ms",
    "popads.net",
    "propellerads.com",
    "exoclick.com",
    "zedo.com",
    "adroll.com",
    "moatads.com",
];

/// Fast URL path substrings commonly used by ad/tracker scripts.
const DEFAULT_PATH_TOKENS: &[&str] = &[
    "/pagead/",
    "/ads/js/",
    "/adserver",
    "/doubleclick",
    "/gtag/js",
    "/analytics.js",
    "/fbevents.js",
    "/pixel.gif",
    "/prebid.js",
];

/// Common cookie consent (CMP) domains blocked to eliminate "Accept all cookies" popups.
const DEFAULT_COOKIE_CMP_DOMAINS: &[&str] = &[
    "cookielaw.org",
    "onetrust.com",
    "cookiebot.com",
    "didomi.io",
    "trustarc.com",
    "consensu.org",
    "cookieyes.com",
    "osano.com",
    "usercentrics.eu",
    "privacy-mgmt.com",
    "sp-prod.net",
    "termly.io",
    "iubenda.com",
    "cookie-script.com",
    "cookieinformation.com",
    "complianz.io",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdBlockStats {
    pub enabled: bool,
    pub block_cookies: bool,
    pub total_blocked: u64,
    pub rule_count: usize,
    pub allowlist_count: usize,
    pub blocked_by_domain: HashMap<String, u64>,
}

#[derive(Debug, Clone)]
pub struct AdBlocker {
    pub enabled: bool,
    pub block_cookies: bool,
    blocked_domains: HashSet<String>,
    cookie_cmp_domains: HashSet<String>,
    allowlist_domains: HashSet<String>,
    path_tokens: Vec<String>,
    total_blocked: u64,
    blocked_by_domain: HashMap<String, u64>,
}

impl Default for AdBlocker {
    fn default() -> Self {
        Self::new()
    }
}

impl AdBlocker {
    pub fn new() -> Self {
        let blocked_domains = DEFAULT_BLOCK_DOMAINS
            .iter()
            .map(|d| (*d).to_string())
            .collect();
        let cookie_cmp_domains = DEFAULT_COOKIE_CMP_DOMAINS
            .iter()
            .map(|d| (*d).to_string())
            .collect();
        let path_tokens = DEFAULT_PATH_TOKENS
            .iter()
            .map(|t| (*t).to_string())
            .collect();

        Self {
            enabled: true,
            block_cookies: true,
            blocked_domains,
            cookie_cmp_domains,
            allowlist_domains: HashSet::new(),
            path_tokens,
            total_blocked: 0,
            blocked_by_domain: HashMap::new(),
        }
    }

    /// Loads additional rules from EasyList / ABP / hosts-file formatted text.
    /// Supports:
    /// - `||example.com^` (ABP domain block)
    /// - `@@||example.com^` (ABP domain allowlist)
    /// - `0.0.0.0 example.com` or `127.0.0.1 example.com` (hosts file)
    /// - plain domain lines like `ads.example.com`
    pub fn load_filter_list(&mut self, content: &str) -> usize {
        let mut added = 0;
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('!') || line.starts_with('#') || line.starts_with('[') {
                continue;
            }

            if let Some(rest) = line.strip_prefix("@@||") {
                if let Some(domain) = clean_domain(rest) {
                    if self.allowlist_domains.insert(domain) {
                        added += 1;
                    }
                }
                continue;
            }

            if let Some(rest) = line.strip_prefix("||") {
                if let Some(domain) = clean_domain(rest) {
                    if self.blocked_domains.insert(domain) {
                        added += 1;
                    }
                }
                continue;
            }

            // Hosts file format: "0.0.0.0 ad.example.com"
            if line.starts_with("0.0.0.0 ") || line.starts_with("127.0.0.1 ") {
                if let Some(host) = line.split_whitespace().nth(1) {
                    if let Some(domain) = clean_domain(host) {
                        if domain != "localhost" && self.blocked_domains.insert(domain) {
                            added += 1;
                        }
                    }
                }
                continue;
            }

            // Simple bare domain
            if !line.contains('/') && !line.contains('*') && !line.contains(' ') && line.contains('.') {
                if let Some(domain) = clean_domain(line) {
                    if self.blocked_domains.insert(domain) {
                        added += 1;
                    }
                }
            }
        }
        added
    }

    pub fn allow_site(&mut self, domain: &str) {
        if let Some(clean) = clean_domain(domain) {
            self.allowlist_domains.insert(clean);
        }
    }

    pub fn remove_allow_site(&mut self, domain: &str) {
        if let Some(clean) = clean_domain(domain) {
            self.allowlist_domains.remove(&clean);
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn set_block_cookies(&mut self, enabled: bool) {
        self.block_cookies = enabled;
    }

    /// Checks whether `request_url` initiated from `page_url` should be blocked.
    /// Increments internal stats when a request is blocked.
    pub fn should_block(&mut self, request_url: &str, page_url: Option<&str>) -> bool {
        if !self.enabled {
            return false;
        }

        if let Some(page) = page_url {
            if let Some(page_host) = extract_host(page) {
                if matches_domain_set(&page_host, &self.allowlist_domains) {
                    return false;
                }
            }
        }

        let Some(host) = extract_host(request_url) else {
            return false;
        };

        if matches_domain_set(&host, &self.allowlist_domains) {
            return false;
        }

        let lower_url = request_url.to_ascii_lowercase();
        let domain_blocked = matches_domain_set(&host, &self.blocked_domains);
        let cookie_blocked =
            !domain_blocked && self.block_cookies && matches_domain_set(&host, &self.cookie_cmp_domains);
        let token_blocked =
            !domain_blocked && !cookie_blocked && self.path_tokens.iter().any(|t| lower_url.contains(t));

        if domain_blocked || cookie_blocked || token_blocked {
            self.total_blocked += 1;
            *self.blocked_by_domain.entry(host).or_insert(0) += 1;
            return true;
        }

        false
    }

    /// Returns a compact CSS snippet to inject into native WebViews to hide common ad
    /// containers and cookie consent overlays (and unlock scroll) without breaking page logic.
    pub fn cosmetic_css(&self) -> String {
        let mut css = String::from(
            "ins.adsbygoogle, [id^='google_ads_'], .ad-banner, .ad-slot, .adsbygoogle, [data-ad-slot], [aria-label='Advertisement'] { display: none !important; }",
        );
        if self.block_cookies {
            css.push_str(
                " #onetrust-consent-sdk, #onetrust-banner-sdk, #CybotCookiebotDialog, .CybotCookiebotDialogActive, #qc-cmp2-container, .didomi-popup-backdrop, .didomi-popup-container, .cc-window, .cookie-banner, .cookie-consent, [id*='cookie-banner'], [class*='cookie-banner'], [id*='cookie-consent'], [class*='cookie-consent'], [aria-label*='cookie' i][role='dialog'] { display: none !important; } html, body { overflow: auto !important; }",
            );
        }
        css
    }

    pub fn stats(&self) -> AdBlockStats {
        let cookie_rules = if self.block_cookies {
            self.cookie_cmp_domains.len()
        } else {
            0
        };
        AdBlockStats {
            enabled: self.enabled,
            block_cookies: self.block_cookies,
            total_blocked: self.total_blocked,
            rule_count: self.blocked_domains.len() + cookie_rules + self.path_tokens.len(),
            allowlist_count: self.allowlist_domains.len(),
            blocked_by_domain: self.blocked_by_domain.clone(),
        }
    }
}

fn clean_domain(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split(['^', '/', '$', '?', '#'])
        .next()?
        .trim_end_matches('.')
        .to_ascii_lowercase();

    if trimmed.is_empty() || !trimmed.contains('.') {
        return None;
    }
    Some(trimmed)
}

pub fn extract_host(url: &str) -> Option<String> {
    let without_scheme = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))
        .unwrap_or(url.trim());

    let host_port = without_scheme.split(['/', '?', '#']).next()?;
    let host = host_port.split(':').next()?.to_ascii_lowercase();
    let host = host.trim_end_matches('.');
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

fn matches_domain_set(host: &str, set: &HashSet<String>) -> bool {
    let mut current = host;
    loop {
        if set.contains(current) {
            return true;
        }
        match current.find('.') {
            Some(idx) => current = &current[idx + 1..],
            None => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_known_ad_domains_and_subdomains() {
        let mut blocker = AdBlocker::new();
        assert!(blocker.should_block("https://stats.g.doubleclick.net/r/collect", None));
        assert!(blocker.should_block("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", None));
        assert!(!blocker.should_block("https://example.com/index.html", None));
        assert_eq!(blocker.stats().total_blocked, 2);
    }

    #[test]
    fn respects_allowlist_and_easylist_rules() {
        let mut blocker = AdBlocker::new();
        let added = blocker.load_filter_list(
            "! comment\n||track.badsite.example^\n0.0.0.0 pop.badsite.example\n@@||trusted.example^\n",
        );
        assert_eq!(added, 3);
        assert!(blocker.should_block("https://sub.track.badsite.example/px", None));
        assert!(blocker.should_block("https://pop.badsite.example/a.js", None));
        assert!(!blocker.should_block("https://doubleclick.net/ad", Some("https://trusted.example/page")));
    }

    #[test]
    fn toggle_disables_blocking() {
        let mut blocker = AdBlocker::new();
        blocker.set_enabled(false);
        assert!(!blocker.should_block("https://doubleclick.net/ad.js", None));
    }

    #[test]
    fn blocks_cookie_consent_cmps_when_enabled() {
        let mut blocker = AdBlocker::new();
        assert!(blocker.should_block("https://cdn.cookielaw.org/scripttemplates/otSDKStub.js", None));
        assert!(blocker.should_block("https://consent.cookiebot.com/uc.js", None));
        assert!(blocker.cosmetic_css().contains("onetrust-consent-sdk"));

        blocker.set_block_cookies(false);
        assert!(!blocker.should_block("https://cdn.cookielaw.org/scripttemplates/otSDKStub.js", None));
        assert!(!blocker.cosmetic_css().contains("onetrust-consent-sdk"));
    }
}
