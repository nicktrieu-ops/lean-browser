# LeanBrowser

A fast, lean, zero-bloat internet browser MVP built on a **shared Rust core** + **Tauri v2 shell** (~10–25 MB binary without heavy Chromium bloat).

## What’s included

- **`core/` (`lean-browser-core`)** — Pure, portable Rust core ready to be reused on every platform:
  - `adblock.rs`: The rules of the ad blocker, on Brave's `adblock` engine. See [Ad blocker](#ad-blocker).
  - `downloader.rs`: Finds the video in a page + download queue + fast multi-fragment `yt-dlp` command builder (`--concurrent-fragments 8`).
  - `vpn.rs`, `openvpn.rs`: WireGuard `.conf` and OpenVPN `.ovpn` parsers, and the profile manager.
  - `servers.rs`: The list of free VPN servers in `servers/`, and its updates.
  - `store.rs`: Lightweight JSON-backed bookmarks, capped history (500 entries), settings, and omni-bar URL/search resolver.
- **`tunnel/`** — WireGuard and OpenVPN tunnel that runs inside the app, without admin rights (`boringtun`, an OpenVPN client on `rustls`, and `smoltcp`). See [VPN](#vpn).
- **`downloads/`** — Runs `yt-dlp` on computers, and gets it and what it needs. Saves videos by itself on phones. See [Video downloads](#video-downloads).
- **`src-tauri/`** — Thin Tauri v2 shell for desktop and mobile, exposing IPC commands for the UI.
- **`browser-view/`** — The native web page view for Android (`WebView`, Kotlin) and iOS (`WKWebView`, Swift), where Tauri has no child webviews.
- **`ui/`** — Zero-framework HTML/CSS/JS chrome with tabs, omni-bar, Shield popover, Video Downloader drawer, VPN panel, and Chrome's main keyboard shortcuts.

## Ad blocker

Ads and trackers are stopped before they load (`src-tauri/src/shield/`), by the rules of [EasyList and EasyPrivacy](https://easylist.to), about 140,000 of them. The app downloads both lists at the first launch and again every week. Until then it uses a few built-in rules.

- **macOS, iOS and Linux:** WebKit gets the rules in advance and does the blocking by itself, which costs pages no time. It also hides the empty places that ads leave.
- **Windows and Android:** The page view asks about each request (`WebResourceRequested`, `shouldInterceptRequest`).
- **The count** has every blocked request on Windows and Android. WebKit does not say what it blocks, so on the others it only has the scripts, images and frames that did not load, and the real number is higher.
- **YouTube** sends its video ads from the same place as its videos, so rules can't tell them apart. A script in its pages
  (`src-tauri/src/shield/youtube.js`) takes the ads out of what the player reads, and skips one that starts all the same.
  YouTube changes often, so this can stop working until the script is updated. `node tests/youtube.mjs` checks the script,
  but not against the real YouTube.
- Ads that other sites serve like their own content still show.

## Platforms

| Platform | Installer | Checked in CI |
| --- | --- | --- |
| Windows x64, ARM | `.exe`, `.msi` | Opens a web page, also through the VPN |
| macOS Intel | `.dmg` | Opens a web page, also through the VPN |
| macOS Apple Silicon | `.dmg` | Opens a web page, also through the VPN |
| Linux x64, ARM | `.AppImage`, `.deb`, `.rpm` | Opens a web page, also through the VPN |
| Android 7+ | `.apk` | Opens a web page in the emulator, also through the VPN |
| iOS, iPadOS 14+ | unsigned `.ipa` | Opens a web page in the simulator, also through the VPN |

- **Signing:** [docs/signing.md](docs/signing.md) says how to end the warnings of macOS and Windows about the app. Until
  then, on a Mac open the app once, and press Open Anyway in System Settings > Privacy & Security.
- **iPhone and iPad:** Apple only lets signed apps run on a device, which needs an Apple Developer account.
- **Android updates:** add the repository secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` so every
  release is signed with the same key. Without them a new version only installs after removing the old one.
- **Video downloads** use `yt-dlp` on computers. On phones they work on fewer sites, see [Video downloads](#video-downloads).

## Tabs, links and history
- On computers every tab has its own page view, so a page keeps running while you use another tab. On phones all tabs
  share one, and a tab loads its page again when you come back to it.
- **Back, Forward, Reload and Home** sit in one bar. Drag it by its dots to either end of the tabs or the address bar, or to
  a row of its own; with the keyboard, use the arrow keys on the dots. The app remembers the place. Home shows the start
  page and pauses the page, and Back returns to it.
- Links for a new tab open one, as does a click with ⌘ or Ctrl or the middle button. Pages can only open windows after a
  click. Sign-in windows on macOS and Windows open as a separate window, but as a tab while the VPN is on.
- Except on Windows and Android, resting the pointer on a link to another site, or touching it, already connects to that
  site, so the page opens sooner. It asks the site for nothing until you click.
- The address bar suggests your bookmarks and past pages. What you type goes to Google only when you search.
- **Private tabs** (Ctrl+Shift+N, on a Mac ⌘⇧N) keep no history, and share cookies only with each other until the last one closes.
  On Android they need an up-to-date Android System WebView.
- **Clear browsing data** in Settings deletes the history and what sites have stored. Bookmarks stay.
- Files from pages go to your Downloads folder, or on iPhones to the Files app. Phones ask first. On Android this needs the
  VPN to be off, because Android's download service goes around it.
- **Camera and microphone:** the app asks for each site, except on Linux, where sites do not get them.
- On Windows, Microsoft's SmartScreen warns about dangerous pages and downloads.
- The open tabs come back after the app closes or crashes. Each one loads once you choose it.
- **Bookmarks** come over from Chrome, Edge, Brave, Vivaldi and Opera on the same computer with one button in the Bookmarks
  panel, and from any other browser through the `.html` file that it exports. They are copied once, not kept in sync.
- **Reader Mode** shows only the title and text of an article, without pictures.
- If a page crashes, it loads again by itself, but not twice within 30 seconds.
- **New versions.** At launch the app asks GitHub for the latest release, through the VPN if that is on, and says so on the
  start page if there is a newer one. "Update" installs it on computers, once releases are signed for that
  ([docs/signing.md](docs/signing.md)) and while the VPN is off. Otherwise the button leads to the installers. Not on
  iPhones, which can't install it from there.
- **Default browser.** Settings > Default browser has links from other apps open here. On Windows and Mac the system asks
  you to confirm. On Linux it needs the `.deb` or `.rpm`.
- **Problems.** After an error in the app itself, the start page offers a filled-in report for GitHub. Nothing is sent
  unless you send it there. A crash of the system's web engine is not recorded.
- **Passwords**, on computers: type the password in the page, then press the key in the address bar and "Save". The key
  also fills it in later, only on the same site and only when you press it. Passwords are in the system's own password
  store. `logins.json` in the app's data folder has only the sites and user names.
- Bookmarks and the last 500 pages are kept in `browser.json` in the app's data folder.

`node tests/tabs.mjs <app>` checks these in the Linux app with real clicks and keys, `tests/links.mjs` the links from
other apps, and `tests/passwords.mjs` the passwords.

## VPN
The VPN uses OpenVPN. Open the VPN panel and press Connect: "Best available server" takes a free server that
works, or choose a country and server yourself. To use your own provider or server, add its `.ovpn` file. If that names
other files, such as `ca.crt`, choose them together with it.

- **Free servers.** They come from [VPN Gate](https://www.vpngate.net), a project of the University of Tsukuba, as
  collected by [9xN/auto-ovpn](https://github.com/9xN/auto-ovpn). Volunteers run them. Whoever runs one can see which
  sites you visit, and may keep records. Their files also accept any server with a certificate from Let's Encrypt, so
  someone in control of your network could pose as one. Sites that use https stay encrypted either way.
- **Spreading out.** The app tries the free servers in a random order that favors fast ones, so people don't all end up
  on the same server. The speed is what VPN Gate measured, shared by the people who were on the server when the list was
  made. If the connection breaks, it first tries the server it was using.
- **Servers that don't work.** Volunteers' servers come and go. A free server counts as connected only once Google can be
  reached through it. If yours doesn't work or goes away, another one in the same country takes over, and the panel says
  which one is in use. If none works while you connect, the app gets the latest list and tries once more.
- **Changing servers.** Press "Try another server", or choose one, while the VPN is on. The button leads back to the server you had only if no other one works. The old one stays in use until the new one works.
- **Updates.** The app gets the current list from GitHub by itself once a week, through the VPN if that is on. It only
  takes addresses from it, no other settings. `node tests/update-servers.mjs` refreshes the list that ships with the app.
- **Speed on far servers.** Addresses of sites are kept for up to 10 minutes, so that only the first connection waits for
  a lookup, and a slow DNS server or site address does not hold up the others.
- It covers the pages and video downloads in LeanBrowser, not other apps. "Open in system browser" goes outside it.
- Name lookups go through the tunnel too, to the DNS server from the file or the VPN server, or 1.1.1.1 if there
  is none.
- While the VPN is on and the server cannot be reached, pages do not load. They only load directly again once you turn
  the VPN off. If it was on when the app closed, it is on at the next launch.
- WebRTC (video calls in a page) is switched off while the VPN is on, because it goes around proxies.
- It needs macOS 14 or iOS 17, or later. On Android it needs an up-to-date Android System WebView.
- On Windows and Linux, pages opened with the VPN on keep their own cookies, so you sign in to sites separately.
- Your files, including their private keys, usernames and passwords, are kept in `vpn.json` in the app's data folder, readable only by your user
  account on macOS and Linux.
- If the server only routes some addresses, such as those of an office, the others do not load while the VPN is on.
- WireGuard is put aside for now. Its code and tests are still here, and starting the app with `LEANBROWSER_WIREGUARD=1`
  brings it back. WireGuard files from an earlier version are kept, but not shown.
- It works over UDP and TCP, with AES-GCM, ChaCha20-Poly1305 or AES-CBC, `tls-auth`, `tls-crypt` and
  `tls-crypt-v2`. Not supported: one-time codes and other extra sign-in steps, `tap` devices, static keys, `fragment`,
  proxies, keys locked with a password, Blowfish (`BF-CBC`), compressed data, and servers older than TLS 1.2.

## Video downloads

The download button saves the video in the current tab. The first time it asks for a folder, and then keeps using it
until you press "Change" in the Video Downloader panel or the folder is gone.

- Before the first download the app gets its tools from GitHub, about 115 MB on a Mac:
  [yt-dlp](https://github.com/yt-dlp/yt-dlp), which it keeps up to date, [deno](https://github.com/denoland/deno), and
  [ffmpeg](https://github.com/eugeneware/ffmpeg-static). It checks their SHA-256 sums. On Linux, install `ffmpeg` yourself.
- Up to 1080p it prefers H.264, which every player opens. "Best" takes the sharpest version, in any format.
- It does not save copy-protected (DRM) video, live streams that are still going on, or videos that a site only shows
  after signing in.
- With the VPN on, downloads and the tools go through it.
- **Phones** do not let apps run such tools. There the app saves videos by itself (`downloads/src/direct.rs`), to the Files app or
  the gallery: those that a page has as a file or as an HLS stream. It does not save from YouTube or other sites that hide
  their videos, or DASH streams, and has no "only the sound".

`DOWNLOAD_TEST=1 cargo test -p lean-browser-downloads` gets the real tools and saves videos from a local web server.

## Partners
LeanBrowser is free and earns from partner links, which are marked as such. Nothing about the user is sent to show them.

- **VPN offer:** a paid VPN under the free servers in the VPN panel.
- **Tiles:** up to 6 extra tiles on the start page.

Both come from `ui/partners.json`, and nothing shows while it is empty. Apps look for a newer list on GitHub Pages at
every launch, and use the one they were built with if there is none. The Pages workflow publishes it from `main`. That
does not work while the repository is private on GitHub's free plan, and a change then needs a new release. The link needs to be the one
that the partner gave LeanBrowser, or it earns nothing:
```json
{
  "vpn": { "name": "Example VPN", "url": "https://example.com/?ref=lean", "text": "Up to 120 characters about the offer." },
  "tiles": [{ "name": "Example Hotels", "url": "https://example.com/?ref=lean" }]
}
```

- **Search deal:** built in but off, so searches go to Google. To turn it on, fill in `SEARCH_DEAL` in
  `core/src/partners.rs` and release a new version.

## Ad strip (off)
One line of text at the bottom of the window, or a small Google AdMob banner on phones. It is switched off by `AD_STRIP`
in `src-tauri/src/ads.rs`; only the pull request builds for phones turn it on, to keep it working. Once it is on:

- The text ads come from `ui/ads.json`, like the partners. Each entry needs a `text` of up to 90 characters and an
  `https://` `url`.
- The banner also needs the IDs from [apps.admob.com](https://apps.admob.com) in `src-tauri/src/ads.rs`,
  `browser-view/android/src/main/AndroidManifest.xml` and `src-tauri/Info.ios.plist`, and an app that is in the app
  stores. Google's ads track people and do not go through the VPN, so the app asks for consent where Google requires it,
  and shows none while the VPN is on.
- `--features test-ads` on the phone commands below shows Google's test ads.

## Quick start

### 1. Test the Rust core anywhere
```bash
cargo test
```

### 2. Run / build the desktop app (macOS, Windows, or Linux with WebKitGTK)
Prerequisites:
- Rust + Cargo
- Tauri CLI: `cargo install tauri-cli --version "^2"`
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

With `openvpn` installed, on Linux or macOS, it also runs against the real OpenVPN server (needs admin rights):
```bash
OVPNSERVER=$PWD/tests/ovpnserver.mjs WGSERVER=/tmp/wgserver cargo test -p lean-browser-tunnel
```

The ad blocker is tested in the Linux app, against a page with ads of its own:
```bash
xvfb-run -a node tests/shield.mjs src-tauri/target/release/lean-browser
```

## Privacy

[PRIVACY.md](PRIVACY.md) says what the app keeps and sends. Change it before a change to the app that makes it untrue.

## License

LeanBrowser is not open source: all rights reserved. See [LICENSE](LICENSE).
