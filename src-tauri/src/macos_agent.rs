//! How the pages see the browser on a Mac.

use objc2_foundation::{ns_string, NSBundle, NSString};

/// Web views leave out the "Safari" part, and some sites then take the app for an outdated browser.
/// The engine is the one of the Safari on this Mac, so this gives the version of that.
pub fn user_agent() -> Option<String> {
    let safari = NSBundle::bundleWithPath(ns_string!("/Applications/Safari.app"))?;
    let version = safari
        .objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))?
        .downcast::<NSString>()
        .ok()?;
    Some(format!(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
         (KHTML, like Gecko) Version/{version} Safari/605.1.15"
    ))
}
