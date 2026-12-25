# LeanBrowser

A fast, lean, zero-bloat internet browser MVP built on a **shared Rust core** + **Tauri v2 shell** (~10–25 MB binary without heavy Chromium bloat).

## What’s included

- **`core/` (`lean-browser-core`)** — Pure, portable Rust core ready to be reused on every platform:
  - `adblock.rs`: Fast EasyList / ABP / hosts-file domain & URL-token ad/tracker blocker with allowlists, stats, and cosmetic CSS rules.
  - `downloader.rs`: Media URL sniffer (`.mp4`, `.m3u8`, `.mpd`, YouTube, Vimeo, TikTok, etc.) + download queue + fast multi-fragment `yt-dlp` command builder (`--concurrent-fragments 8`).
  - `vpn.rs`: WireGuard `.conf` parser, validator and profile manager.
  - `store.rs`: Lightweight JSON-backed bookmarks, capped history (500 entries), settings, and omni-bar URL/search resolver.
- **`tunnel/`** — WireGuard tunnel that runs inside the app, without admin rights (`boringtun` + `smoltcp`). See [VPN](#vpn).
- **`src-tauri/`** — Thin Tauri v2 shell for desktop and mobile, exposing IPC commands for the UI.
- **`browser-view/`** — The native web page view for Android (`WebView`, Kotlin) and iOS (`WKWebView`, Swift), where Tauri has no child webviews.
- **`ui/`** — Zero-framework HTML/CSS/JS chrome (~15 KB) with tabs, omni-bar, Shield popover, Video Downloader drawer, WireGuard VPN panel, and keyboard shortcuts (`Ctrl/Cmd+T`, `L`, `W`).

## Platforms

| Platform | Installer | Checked in CI |
| --- | --- | --- |
| Windows x64, ARM | `.exe`, `.msi` | Opens a web page, also through the VPN |
| macOS Intel | `.dmg` | Opens a web page, also through the VPN |
| macOS Apple Silicon | `.dmg` | Builds, signature verified |
| Linux x64, ARM | `.AppImage`, `.deb`, `.rpm` | Opens a web page, also through the VPN |
| Android 7+ | `.apk` | Opens a web page in the emulator, also through the VPN |
| iOS, iPadOS 14+ | unsigned `.ipa` | Opens a web page in the simulator, also through the VPN |

- **iPhone and iPad:** Apple only lets signed apps run on a device, which needs an Apple Developer account.
- **Android updates:** add the repository secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` so every
  release is signed with the same key. Without them a new version only installs after removing the old one.
- **Video downloads** use `yt-dlp`, so they only work on desktop.

## VPN
Bring a WireGuard `.conf` from a VPN provider or your own server, add it in the VPN panel and press Connect.

- It covers the pages and video downloads in LeanBrowser, not other apps. "Open in system browser" goes outside it.
- Name lookups go through the tunnel too, to the `DNS` server in the config, or 1.1.1.1 if there is none.
- While the VPN is on and the server cannot be reached, pages do not load. They only load directly again once you turn
  the VPN off. If it was on when the app closed, it is on at the next launch.
- WebRTC (video calls in a page) is switched off while the VPN is on, because it goes around proxies.
- It needs macOS 14 or iOS 17, or later. On Android it needs an up-to-date Android System WebView.
- On Windows and Linux, pages opened with the VPN on keep their own cookies, so you sign in to sites separately.
- Profiles, including their private keys, are kept in `vpn.json` in the app's data folder, readable only by your user
  account on macOS and Linux.
- Configs with more than one `[Peer]` are not supported.

## Ads
One line of text at the bottom of the window, outside the page. It has no pictures, movement or tracking, and it changes
every 10 minutes. On phones a small Google AdMob banner can take its place.

To change the ads, edit `ui/ads.json` on `main`. The Pages workflow publishes it, and apps pick it up at their next
launch, without a new release. Each entry needs a `text` of up to 90 characters and an `https://` `url`.

AdMob is built in but off until the app has its own ad IDs, because Google holds back ads from apps that are not in an app
store. To turn it on, put the IDs from [apps.admob.com](https://apps.admob.com) into `src-tauri/src/ads.rs`,
`browser-view/android/src/main/AndroidManifest.xml` and `src-tauri/Info.ios.plist`. Google's ads track people and do not go
through the VPN, so the app asks for consent where Google requires it, and shows only the text ads while the VPN is on. To
try it with Google's test ads, add `--features test-ads` to the phone commands below, as the pull request builds do.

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
cd src-tauri
cargo tauri android init && cargo tauri android dev
cargo tauri ios init && cargo tauri ios dev          # on a Mac with Xcode 26.2 or later
```

### Test a build
```bash
node tests/smoke.mjs src-tauri/target/release/lean-browser "{url}"
```

The tunnel is tested against a separate WireGuard server, `tests/wgserver`, which needs Go:
```bash
go build -C tests/wgserver -o /tmp/wgserver
WGSERVER=/tmp/wgserver cargo test -p lean-browser-tunnel
```

## Roadmap
- **Native network interception:** Hook `adblock.rs` directly into platform WebView request interceptors (`WKContentRuleList` on iOS/macOS, `shouldInterceptRequest` on Android).
