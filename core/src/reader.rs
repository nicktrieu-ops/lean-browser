//! Reader Mode: finds the article in a page.

use serde::{Deserialize, Serialize};

/// What `READER_SCAN` found.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Article {
    pub url: String,
    pub title: String,
    /// The author and the site, as far as the page tells.
    pub from: String,
    pub parts: Vec<Part>,
}

/// A piece of plain text. There are no pictures, because the interface would load them past the VPN.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// `p`, `h2`, `h3`, `li`, `blockquote` or `pre`.
    pub kind: String,
    pub text: String,
}

/// Runs in the page and returns an `Article`. The article is the element whose own paragraphs have
/// the most text, where text in links hardly counts.
pub const READER_SCAN: &str = r#"(() => {
  const SKIP = "nav, aside, footer, form, dialog, figure, [hidden], [aria-hidden=true], [role=navigation], [role=complementary]";
  const words = (el) => (el.innerText || "").trim();
  const scores = new Map();
  for (const p of document.querySelectorAll("p, pre, blockquote")) {
    if (p.closest(SKIP)) continue;
    const linked = [...p.querySelectorAll("a")].reduce((n, a) => n + words(a).length, 0);
    const score = words(p).length - linked * 1.5;
    if (score < 40) continue;
    let share = 1;
    for (let el = p.parentElement; el && share > 0.1; el = el.parentElement, share /= 2) {
      scores.set(el, (scores.get(el) || 0) + score * share);
    }
  }
  const body = [...scores].sort((a, b) => b[1] - a[1])[0]?.[0];
  const meta = (name) => document.querySelector(`meta[property="${name}"], meta[name="${name}"]`)?.content?.trim() || "";
  const KINDS = { H1: "h2", H2: "h2", H3: "h3", H4: "h3", H5: "h3", H6: "h3", LI: "li", BLOCKQUOTE: "blockquote", PRE: "pre" };
  const parts = [];
  for (const el of body?.querySelectorAll("p, h1, h2, h3, h4, h5, h6, li, blockquote, pre") || []) {
    if (el.closest(SKIP) || el.parentElement.closest("li, blockquote, pre")) continue;
    const text = words(el);
    const links = [...el.querySelectorAll("a")].reduce((n, a) => n + words(a).length, 0);
    // Lists of links are menus.
    if (!text || (el.tagName === "LI" && links > text.length * 0.8)) continue;
    parts.push({ kind: KINDS[el.tagName] || "p", text });
  }
  const title = meta("og:title") || document.title;
  if (parts[0]?.text === title) parts.shift();
  return {
    url: location.href,
    title,
    from: [meta("author"), meta("og:site_name") || location.hostname].filter(Boolean).join(" · "),
    parts: parts.slice(0, 3000),
  };
})()"#;
