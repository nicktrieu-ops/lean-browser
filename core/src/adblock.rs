//! Decides which requests of a page are ads or trackers, by rules in the format of EasyList.

use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use serde::{Deserialize, Serialize};

/// Protects from the first moment, until the full lists are there.
pub const BUILT_IN_RULES: &str = "\
||doubleclick.net^$third-party\n\
||googlesyndication.com^$third-party\n\
||googleadservices.com^$third-party\n\
||googletagmanager.com^$third-party\n\
||google-analytics.com^$third-party\n\
||adservice.google.com^$third-party\n\
||pagead2.googlesyndication.com^$third-party\n\
||connect.facebook.net^$third-party\n\
||an.facebook.com^$third-party\n\
||ads.twitter.com^$third-party\n\
||analytics.twitter.com^$third-party\n\
||ads.tiktok.com^$third-party\n\
||analytics.tiktok.com^$third-party\n\
||taboola.com^$third-party\n\
||outbrain.com^$third-party\n\
||criteo.com^$third-party\n\
||pubmatic.com^$third-party\n\
||rubiconproject.com^$third-party\n\
||openx.net^$third-party\n\
||adnxs.com^$third-party\n\
||amazon-adsystem.com^$third-party\n\
||scorecardresearch.com^$third-party\n\
||quantserve.com^$third-party\n\
||hotjar.com^$third-party\n\
||mixpanel.com^$third-party\n\
||segment.io^$third-party\n\
||amplitude.com^$third-party\n\
||clarity.ms^$third-party\n\
||popads.net^$third-party\n\
||propellerads.com^$third-party\n\
||exoclick.com^$third-party\n\
||zedo.com^$third-party\n\
||adroll.com^$third-party\n\
||moatads.com^$third-party\n\
";

/// The services that show "Accept all cookies" popups.
pub const COOKIE_RULES: &str = "\
||cookielaw.org^$third-party\n\
||onetrust.com^$third-party\n\
||cookiebot.com^$third-party\n\
||didomi.io^$third-party\n\
||trustarc.com^$third-party\n\
||consensu.org^$third-party\n\
||cookieyes.com^$third-party\n\
||osano.com^$third-party\n\
||usercentrics.eu^$third-party\n\
||privacy-mgmt.com^$third-party\n\
||sp-prod.net^$third-party\n\
||termly.io^$third-party\n\
||iubenda.com^$third-party\n\
||cookie-script.com^$third-party\n\
||cookieinformation.com^$third-party\n\
||complianz.io^$third-party\n\
";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdBlockStats {
    pub enabled: bool,
    pub block_cookies: bool,
    pub total_blocked: u64,
    pub rule_count: usize,
}

/// Rules that are ready for use. Making them from the full lists takes a moment.
pub struct Rules {
    engine: Engine,
    count: usize,
}

impl Rules {
    pub fn new<'a>(lists: impl IntoIterator<Item = &'a str>) -> Self {
        let mut set = FilterSet::new(false);
        let mut count = 0;
        for list in lists {
            count += count_rules(list);
            set.add_filter_list(list.to_string(), ParseOptions::default());
        }
        Self { engine: Engine::new_with_filter_set(set), count }
    }
}

fn count_rules(list: &str) -> usize {
    let is_rule = |line: &&str| !line.trim().is_empty() && !line.starts_with(['!', '[']);
    list.lines().filter(is_rule).count()
}

/// Whether a download is a filter list, and not an error page or half of one.
pub fn is_filter_list(text: &str) -> bool {
    text.starts_with("[Adblock") && text.ends_with('\n') && count_rules(text) > 1000
}

/// The rules in the format of WebKit, which then does the blocking by itself. Rules that WebKit has
/// no equivalent for are left out.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
pub fn content_blocker_json(list: &str) -> Result<String, String> {
    let mut set = FilterSet::new(true);
    let list: String = list.lines().map(|line| mark_host_end(line) + "\n").collect();
    set.add_filter_list(list, ParseOptions::default());
    let (mut rules, _) = set
        .into_content_blocking()
        .map_err(|_| "the rules could not be converted")?;
    for rule in &mut rules {
        // Elsewhere in a rule, "^" stands for any character that separates parts of an address, and
        // the conversion takes it for itself.
        let filter = &mut rule.trigger.url_filter;
        if filter.contains(HOST_END) || filter.contains("\\^") {
            *filter = filter.replace(HOST_END, "[:/]").replace("\\^", "[^a-z0-9_.%-]");
        }
    }
    serde_json::to_string(&rules).map_err(|e| e.to_string())
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
const HOST_END: &str = "/xxhostendsherexx";

/// Marks the end of the host in a rule like `||t.co^`. The conversion drops the "^" there, and the
/// rule would go for `t.com` too.
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn mark_host_end(line: &str) -> String {
    let start = if line.starts_with("@@||") { 4 } else { 2 };
    if line[..line.len().min(start)].ends_with("||") {
        let in_host = |c: char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_');
        if let Some(end) = line[start..].find(|c| !in_host(c)).map(|at| start + at) {
            if line[end..].starts_with('^') {
                return format!("{}{HOST_END}{}", &line[..end], &line[end + 1..]);
            }
        }
    }
    line.to_string()
}

/// What a request is for, going by its `Accept` header and address, for systems that do not say.
pub fn guess_kind(accept: &str, url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let file = path.rsplit('/').next().unwrap_or_default();
    let ending = file.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase());
    match ending.as_deref() {
        _ if accept.contains("text/html") => "sub_frame",
        _ if accept.starts_with("text/css") => "stylesheet",
        _ if accept.starts_with("image/") => "image",
        Some("js" | "mjs") => "script",
        Some("css") => "stylesheet",
        Some("woff" | "woff2" | "ttf" | "otf") => "font",
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "ico") => "image",
        Some("mp4" | "webm" | "m4a" | "mp3" | "m3u8" | "ts" | "m4s") => "media",
        // Scripts often have no ending, and ask for anything, as do requests by scripts.
        _ if accept.is_empty() || accept == "*/*" => "script",
        _ => "xmlhttprequest",
    }
}

pub struct AdBlocker {
    pub enabled: bool,
    pub block_cookies: bool,
    ads: Rules,
    cookies: Rules,
    total_blocked: u64,
}

impl Default for AdBlocker {
    fn default() -> Self {
        Self {
            enabled: true,
            block_cookies: true,
            ads: Rules::new([BUILT_IN_RULES]),
            cookies: Rules::new([COOKIE_RULES]),
            total_blocked: 0,
        }
    }
}

impl AdBlocker {
    pub fn set_rules(&mut self, rules: Rules) {
        self.ads = rules;
    }

    /// Whether to block a request of the page at `page_url`, which is counted then. `kind` is the
    /// name that browser extensions use, such as `script` or `image`.
    pub fn should_block(&mut self, url: &str, page_url: &str, kind: &str) -> bool {
        if !self.enabled || !url.starts_with("http") {
            return false;
        }
        // A page without a site, such as about:blank, counts as another site than the ad's.
        let request = Request::new(url, page_url, kind, "get").or_else(|_| Request::new(url, "", kind, "get"));
        let Ok(request) = request else {
            return false;
        };
        let blocks = |rules: &Rules| rules.engine.check_network_request(&request).should_block();
        let blocked = blocks(&self.ads) || (self.block_cookies && blocks(&self.cookies));
        self.total_blocked += u64::from(blocked);
        blocked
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
        let cookie_rules = if self.block_cookies { self.cookies.count } else { 0 };
        AdBlockStats {
            enabled: self.enabled,
            block_cookies: self.block_cookies,
            total_blocked: self.total_blocked,
            rule_count: self.ads.count + cookie_rules,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://news.example/story";

    #[test]
    fn blocks_known_ad_domains_and_subdomains() {
        let mut blocker = AdBlocker::default();
        assert!(blocker.should_block("https://stats.g.doubleclick.net/r/collect", PAGE, "image"));
        assert!(blocker.should_block("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js", PAGE, "script"));
        assert!(!blocker.should_block("https://news.example/analytics.js", PAGE, "script"));
        // A visit to the site itself is not an ad.
        assert!(!blocker.should_block("https://www.taboola.com/a.js", "https://www.taboola.com/", "script"));
        assert_eq!(blocker.stats().total_blocked, 2);
    }

    #[test]
    fn blocks_ads_in_a_page_without_an_address() {
        let mut blocker = AdBlocker::default();
        for page in ["about:blank", ""] {
            assert!(blocker.should_block("https://www.googletagmanager.com/gtag/js", page, "script"), "{page}");
            assert!(!blocker.should_block("https://news.example/story.js", page, "script"), "{page}");
        }
    }

    #[test]
    fn follows_the_rules_of_a_list() {
        let mut blocker = AdBlocker::default();
        blocker.set_rules(Rules::new([
            "[Adblock Plus 2.0]\n! comment\n||ads.example^$script\n/banner/*/ad.\n",
            "@@||ads.example/player.js$domain=news.example\n##.ad\n",
        ]));
        assert_eq!(blocker.stats().rule_count, 4 + 16);
        assert!(blocker.should_block("https://x.ads.example/a.js", PAGE, "script"));
        assert!(!blocker.should_block("https://x.ads.example/a.png", PAGE, "image"));
        assert!(!blocker.should_block("https://ads.example/player.js", PAGE, "script"));
        assert!(blocker.should_block("https://cdn.example/banner/7/ad.png", PAGE, "image"));
    }

    #[test]
    fn toggles_stop_blocking() {
        let mut blocker = AdBlocker::default();
        let popup = "https://cdn.cookielaw.org/scripttemplates/otSDKStub.js";
        assert!(blocker.should_block(popup, PAGE, "script"));
        assert!(blocker.cosmetic_css().contains("onetrust-consent-sdk"));
        blocker.block_cookies = false;
        assert!(!blocker.should_block(popup, PAGE, "script"));
        assert!(!blocker.cosmetic_css().contains("onetrust-consent-sdk"));
        assert!(blocker.should_block("https://doubleclick.net/ad.js", PAGE, "script"));
        blocker.enabled = false;
        assert!(!blocker.should_block("https://doubleclick.net/ad.js", PAGE, "script"));
    }

    #[test]
    fn tells_lists_from_other_downloads() {
        let list = format!("[Adblock Plus 2.0]\n{}", "||ads.example^\n".repeat(1001));
        assert!(is_filter_list(&list));
        assert!(!is_filter_list(&list[..list.len() - 3]));
        assert!(!is_filter_list("<html>404</html>\n"));
    }

    #[test]
    fn guesses_what_a_request_is_for() {
        for (accept, url, kind) in [
            ("text/html,application/xhtml+xml", "https://a.example/frame.js", "sub_frame"),
            ("image/avif,image/webp,*/*", "https://a.example/pixel?x=1.js", "image"),
            ("text/css,*/*;q=0.1", "https://a.example/x", "stylesheet"),
            ("*/*", "https://a.example/lib/ads.js?v=2", "script"),
            ("*/*", "https://a.example/font.woff2", "font"),
            ("application/json", "https://a.example/bid", "xmlhttprequest"),
        ] {
            assert_eq!(guess_kind(accept, url), kind, "{url}");
        }
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    #[test]
    fn writes_rules_for_webkit() {
        let list = "||t.co^$third-party\n@@||a.example^*/ok.js\n||b.example/x^y\n##.ad\né\n";
        let rules = serde_json::from_str::<serde_json::Value>(&content_blocker_json(list).unwrap());
        let rules = rules.unwrap();
        let filter = |at: usize| rules[at]["trigger"]["url-filter"].as_str().unwrap();
        assert!(filter(0).ends_with(r"t\.co[:/]"), "{}", filter(0));
        assert!(filter(1).ends_with(r"b\.example/x[^a-z0-9_.%-]y"), "{}", filter(1));
        assert_eq!(rules[2]["action"]["selector"], ".ad");
        assert!(filter(3).ends_with(r"a\.example[:/].*/ok\.js"), "{}", filter(3));
        // The page itself always opens.
        let last = rules.as_array().unwrap().last().unwrap();
        assert_eq!(last["action"]["type"], "ignore-previous-rules");
        assert_eq!(last["trigger"]["resource-type"][0], "document");
    }
}
