# LeanBrowser

A fast, lean, zero-bloat internet browser MVP built on a **shared Rust core** + **Tauri v2 desktop shell** (~10–25 MB binary without heavy Chromium bloat).

## What’s included

- **`core/` (`lean-browser-core`)** — Pure, portable Rust core ready to be reused on Desktop (Tauri) and future Mobile apps (iOS/Android via UniFFI):
  - `adblock.rs`: Fast EasyList / ABP / hosts-file domain & URL-token ad/tracker blocker with allowlists, stats, and cosmetic CSS rules.
  - `downloader.rs`: Media URL sniffer (`.mp4`, `.m3u8`, `.mpd`, YouTube, Vimeo, TikTok, etc.) + download queue + fast multi-fragment `yt-dlp` command builder (`--concurrent-fragments 8`).
  - `vpn.rs`: WireGuard `.conf` parser, validator, profile manager, and tunnel state machine (BYO config: Mullvad, Proton, Cloudflare WARP, or self-hosted).
  - `store.rs`: Lightweight JSON-backed bookmarks, capped history (500 entries), settings, and omni-bar URL/search resolver.
- **`src-tauri/`** — Thin Tauri v2 desktop shell exposing IPC commands for the UI.
- **`ui/`** — Zero-framework HTML/CSS/JS chrome (~15 KB) with tabs, omni-bar, Shield popover, Video Downloader drawer, WireGuard VPN panel, and keyboard shortcuts (`Ctrl/Cmd+T`, `L`, `W`).

## Quick start

### 1. Test the Rust core anywhere
```bash
cargo test
```

### 2. Run / build the desktop app (macOS, Windows, or Linux with WebKitGTK)
Prerequisites:
- Rust + Cargo
- Tauri CLI: `cargo install tauri-cli --version "^2"`
- Optional (for fast video downloads): `yt-dlp` and `ffmpeg` on `PATH`
- Linux only: `sudo apt-get install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`

Run in dev mode:
```bash
cd src-tauri && cargo tauri dev
```

Build release binary:
```bash
cd src-tauri && cargo tauri build
```

## Roadmap
- **Mobile (iOS & Android):** Wrap `lean-browser-core` with UniFFI into thin SwiftUI (`WKWebView` + `NetworkExtension`) and Kotlin (`WebView`/GeckoView + `VpnService`) shells.
- **Native network interception:** Hook `adblock.rs` directly into platform WebView request interceptors (`WKContentRuleList` on iOS/macOS, `shouldInterceptRequest` on Android).
- **Live WireGuard tunnel daemon:** Connect `vpn.rs` profiles to `wg-quick` / `boringtun`.
