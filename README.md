# LeanBrowser

A fast, lean, zero-bloat internet browser MVP built on a **shared Rust core** + **Tauri v2 shell** (~10–25 MB binary without heavy Chromium bloat).

## What’s included

- **`core/` (`lean-browser-core`)** — Pure, portable Rust core ready to be reused on every platform:
  - `adblock.rs`: Fast EasyList / ABP / hosts-file domain & URL-token ad/tracker blocker with allowlists, stats, and cosmetic CSS rules.
  - `downloader.rs`: Media URL sniffer (`.mp4`, `.m3u8`, `.mpd`, YouTube, Vimeo, TikTok, etc.) + download queue + fast multi-fragment `yt-dlp` command builder (`--concurrent-fragments 8`).
  - `vpn.rs`: WireGuard `.conf` parser, validator, profile manager, and tunnel state machine (BYO config: Mullvad, Proton, Cloudflare WARP, or self-hosted).
  - `store.rs`: Lightweight JSON-backed bookmarks, capped history (500 entries), settings, and omni-bar URL/search resolver.
- **`src-tauri/`** — Thin Tauri v2 shell for desktop and mobile, exposing IPC commands for the UI.
- **`browser-view/`** — The native web page view for Android (`WebView`, Kotlin) and iOS (`WKWebView`, Swift), where Tauri has no child webviews.
- **`ui/`** — Zero-framework HTML/CSS/JS chrome (~15 KB) with tabs, omni-bar, Shield popover, Video Downloader drawer, WireGuard VPN panel, and keyboard shortcuts (`Ctrl/Cmd+T`, `L`, `W`).

## Platforms

| Platform | Installer | Checked in CI |
| --- | --- | --- |
| Windows x64, ARM | `.exe`, `.msi` | Opens a web page |
| macOS Intel | `.dmg` | Opens a web page |
| macOS Apple Silicon | `.dmg` | Builds, signature verified |
| Linux x64, ARM | `.AppImage`, `.deb`, `.rpm` | Opens a web page |
| Android 7+ | `.apk` | Opens a web page in the emulator |
| iOS, iPadOS 14+ | unsigned `.ipa` | Opens a web page in the simulator |

- **iPhone and iPad:** Apple only lets signed apps run on a device, which needs an Apple Developer account.
- **Android updates:** add the repository secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` so every
  release is signed with the same key. Without them a new version only installs after removing the old one.
- **Video downloads** use `yt-dlp`, so they only work on desktop.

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

### 3. Run on a phone
Follow the [Tauri mobile prerequisites](https://v2.tauri.app/start/prerequisites/#configure-for-mobile-targets), then:
```bash
cargo tauri android init && cargo tauri android dev
cargo tauri ios init && cargo tauri ios dev          # on a Mac
```

### Test a build
```bash
node tests/smoke.mjs src-tauri/target/release/lean-browser "{url}"
```

## Roadmap
- **Native network interception:** Hook `adblock.rs` directly into platform WebView request interceptors (`WKContentRuleList` on iOS/macOS, `shouldInterceptRequest` on Android).
- **Live WireGuard tunnel daemon:** Connect `vpn.rs` profiles to `wg-quick` / `boringtun`.
