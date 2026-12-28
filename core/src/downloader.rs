use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Known media extensions detectable directly from network requests.
const MEDIA_EXTENSIONS: &[&str] = &[
    ".mp4", ".webm", ".mkv", ".mov", ".m4v", ".m3u8", ".mpd", ".mp3", ".m4a", ".ogg",
];

/// Domains supported by yt-dlp where the page URL itself is downloadable.
const VIDEO_SITE_HINTS: &[&str] = &[
    "youtube.com/watch",
    "youtu.be/",
    "vimeo.com/",
    "dailymotion.com/video",
    "twitch.tv/",
    "reddit.com/r/",
    "x.com/",
    "twitter.com/",
    "tiktok.com/",
    "instagram.com/reel",
    "facebook.com/watch",
    "bilibili.com/video",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    DirectVideo,
    HlsStream,
    DashStream,
    Audio,
    PageVideo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadQuality {
    Best,
    P1080,
    P720,
    P480,
    AudioOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadStatus {
    /// Getting the download tools, or looking for the video.
    Preparing,
    Downloading,
    Completed,
    Cancelled,
    Failed(String),
}

impl DownloadStatus {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Preparing | Self::Downloading)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedMedia {
    pub url: String,
    pub kind: MediaKind,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadJob {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub output_dir: PathBuf,
    pub quality: DownloadQuality,
    pub status: DownloadStatus,
    pub progress_percent: f32,
    /// The saved file, once completed.
    pub file: Option<PathBuf>,
}

/// What the page in the current tab says about itself. `PAGE_SCAN` collects it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PageVideo {
    pub url: String,
    pub title: String,
    /// Addresses of the video itself, the most likely one first.
    pub media: Vec<String>,
    /// The video that is showing is copy-protected.
    pub protected: bool,
    /// How the browser calls itself, since some sites only give the video to the same one.
    #[serde(default)]
    pub agent: String,
}

/// Runs in the page and returns a `PageVideo`. The video that is playing, or else the biggest one,
/// is the one the person means.
pub const PAGE_SCAN: &str = r#"(() => {
  const area = (v) => { const r = v.getBoundingClientRect(); return r.width * r.height; };
  const playing = (v) => !v.paused && !v.ended;
  const videos = [...document.querySelectorAll("video")]
    .sort((a, b) => playing(b) - playing(a) || area(b) - area(a));
  const video = videos[0];
  const direct = video ? [video.currentSrc, video.src, ...[...video.querySelectorAll("source")].map((s) => s.src)] : [];
  // A player that feeds the video in pieces hides its address, but the page did load the playlist.
  const lists = performance.getEntriesByType("resource").map((e) => e.name)
    .filter((u) => /\.(m3u8|mpd)([?#]|$)/i.test(u));
  const media = [...new Set([...direct, ...(video ? lists : [])])].filter((u) => /^https?:/i.test(u));
  return { url: location.href, title: document.title, media: media.slice(0, 3), protected: !!(video && (video.mediaKeys || video.webkitKeys)), agent: navigator.userAgent };
})()"#;

pub const PROTECTED: &str = "This video is copy-protected, so it can't be saved.";
pub const NO_VIDEO: &str = "No video that can be saved was found on this page.";

/// One way to get the video. They are tried in order until one works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    pub url: String,
    /// Only use yt-dlp's support for this particular site, do not search the page for any video.
    pub known_sites_only: bool,
    /// The page that shows the video, and its title, when `url` is the video itself.
    pub page: Option<(String, String)>,
}

impl Attempt {
    pub fn link(url: impl Into<String>) -> Self {
        Self { url: url.into(), known_sites_only: false, page: None }
    }
}

/// A line that yt-dlp printed because of `build_ytdlp_args`.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    Title(String),
    Percent(f32),
    File(PathBuf),
}

impl Output {
    pub fn parse(line: &str) -> Option<Self> {
        let (kind, value) = line.trim().strip_prefix('@')?.split_once(' ')?;
        match kind {
            "title" => Some(Self::Title(value.to_string())),
            "percent" => value.trim().trim_end_matches('%').parse().ok().map(Self::Percent),
            "file" => Some(Self::File(value.into())),
            _ => None,
        }
    }
}

/// The ways to save the video in a tab, or why that is not possible.
pub fn attempts_for_page(page: &PageVideo) -> Result<Vec<Attempt>, String> {
    if page.protected {
        return Err(PROTECTED.into());
    }
    if is_youtube_list(&page.url) {
        return Err("This page lists many videos. Open the one you want, then press download.".into());
    }
    let mut attempts = vec![Attempt { known_sites_only: true, ..Attempt::link(&page.url) }];
    attempts.extend(page.media.iter().map(|url| Attempt {
        page: Some((page.url.clone(), page.title.clone())),
        ..Attempt::link(url)
    }));
    attempts.push(Attempt::link(&page.url));
    Ok(attempts)
}

/// Whether an address in lower case is on a site, such as "x.com/", or on a part of it. "netflix.com/"
/// only ends the same.
fn is_on_site(url: &str, site: &str) -> bool {
    let address = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (host, path) = address.split_once('/').unwrap_or((address, ""));
    let (site_host, site_path) = site.split_once('/').unwrap_or((site, ""));
    let same_host = host.strip_suffix(site_host).is_some_and(|sub| sub.is_empty() || sub.ends_with('.'));
    same_host && path.starts_with(site_path)
}

/// Whether an address belongs to YouTube, whose rules and those of the app stores don't let phone apps
/// save its videos.
pub fn is_youtube(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    ["youtube.com/", "youtu.be/", "youtube-nocookie.com/", "googlevideo.com/"].iter().any(|site| is_on_site(&url, site))
}

/// The home page, a channel or search results: yt-dlp would pick some video from the list.
fn is_youtube_list(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else { return false };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    (host == "youtube.com" || host.ends_with(".youtube.com"))
        && !["watch", "shorts/", "live/", "embed/", "clip/"].iter().any(|p| path.starts_with(p))
}

/// Whether the video is protected, so that no other way may be tried.
pub fn is_protected(error: &str) -> bool {
    error.contains("DRM")
}

/// Whether yt-dlp just does not know the page, so that another error says more.
pub fn is_unsupported(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    ["unsupported url", "no suitable", "no video", "no media"].iter().any(|text| error.contains(text))
}

/// Puts yt-dlp's error in plain words.
pub fn explain(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    let has = |texts: &[&str]| texts.iter().any(|text| lower.contains(text));
    if is_protected(error) {
        PROTECTED.into()
    } else if is_unsupported(error) {
        NO_VIDEO.into()
    } else if has(&["not a bot"]) {
        "The site refused the download because it takes it for a robot. Try again later, or with the VPN turned off or on.".into()
    } else if has(&["sign in", "log in", "login", "logged-in", "cookies", "private video"]) {
        "The site only gives this video to people who are signed in, so LeanBrowser can't save it.".into()
    } else if has(&["no space left", "not enough space"]) {
        "The disk is full.".into()
    } else if has(&["permission denied", "operation not permitted", "read-only file system"]) {
        "LeanBrowser may not write to this folder. Choose another one.".into()
    } else {
        // "ERROR: [site] id: What went wrong; please report this issue on ..."
        let text = error.trim_start_matches("ERROR: ").split("; please report").next().unwrap_or(error);
        format!("The download failed: {}", text.trim())
    }
}

#[derive(Debug, Default)]
pub struct DownloadManager {
    next_id: u64,
    jobs: Vec<DownloadJob>,
}

impl DownloadManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sniffs a URL from navigation or network activity to see if it looks like downloadable media.
    pub fn detect_media(url: &str) -> Option<DetectedMedia> {
        let lower = url.to_ascii_lowercase();
        let path_only = lower.split(['?', '#']).next().unwrap_or(&lower);

        if MEDIA_EXTENSIONS.iter().any(|ext| path_only.ends_with(ext)) {
            let (kind, label) = if path_only.ends_with(".m3u8") {
                (MediaKind::HlsStream, "HLS Stream (.m3u8)")
            } else if path_only.ends_with(".mpd") {
                (MediaKind::DashStream, "DASH Stream (.mpd)")
            } else if path_only.ends_with(".mp3")
                || path_only.ends_with(".m4a")
                || path_only.ends_with(".ogg")
            {
                (MediaKind::Audio, "Audio File")
            } else {
                (MediaKind::DirectVideo, "Direct Video")
            };

            return Some(DetectedMedia {
                url: url.to_string(),
                kind,
                label: label.to_string(),
            });
        }

        if VIDEO_SITE_HINTS.iter().any(|hint| is_on_site(&lower, hint)) {
            return Some(DetectedMedia {
                url: url.to_string(),
                kind: MediaKind::PageVideo,
                label: "Page Video (yt-dlp)".to_string(),
            });
        }

        None
    }

    /// Adds a job for one page, or returns `Err` with the job that is already saving it.
    pub fn enqueue(
        &mut self,
        url: impl Into<String>,
        title: impl Into<String>,
        output_dir: PathBuf,
        quality: DownloadQuality,
    ) -> Result<DownloadJob, DownloadJob> {
        let url = url.into();
        if let Some(job) = self.jobs.iter().find(|j| j.url == url && j.status.is_active()) {
            return Err(job.clone());
        }
        self.next_id += 1;
        let job = DownloadJob {
            id: self.next_id,
            url,
            title: title.into(),
            output_dir,
            quality,
            status: DownloadStatus::Preparing,
            progress_percent: 0.0,
            file: None,
        };
        self.jobs.push(job.clone());
        Ok(job)
    }

    pub fn jobs(&self) -> &[DownloadJob] {
        &self.jobs
    }

    pub fn job_mut(&mut self, id: u64) -> Option<&mut DownloadJob> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    /// Builds the `yt-dlp` argument vector. `Output` reads what it makes yt-dlp print.
    /// Uses `--concurrent-fragments 8` for HLS/DASH speed and leaves muxing to `ffmpeg`.
    pub fn build_ytdlp_args(job: &DownloadJob, attempt: &Attempt) -> Vec<String> {
        let format_selector = match job.quality {
            DownloadQuality::Best => "bv*+ba/b",
            DownloadQuality::P1080 => "bv*[height<=1080]+ba/b[height<=1080]/bv*+ba/b",
            DownloadQuality::P720 => "bv*[height<=720]+ba/b[height<=720]/bv*+ba/b",
            DownloadQuality::P480 => "bv*[height<=480]+ba/b[height<=480]/bv*+ba/b",
            DownloadQuality::AudioOnly => "ba/b",
        };
        let name = match &attempt.page {
            Some((_, title)) if !title.trim().is_empty() => file_name(title).replace('%', "%%"),
            _ => "%(title).120B".to_string(),
        };

        let mut args: Vec<String> = [
            "--ignore-config",
            "--no-playlist",
            "--playlist-items",
            "1",
            // A live stream would go on until it ends.
            "--match-filters",
            "!is_live",
            "--concurrent-fragments",
            "8",
            "--color",
            "never",
            "--encoding",
            "utf-8",
            "--newline",
            "--progress",
            "--progress-template",
            "download:@percent %(progress._percent_str)s",
            "--print",
            "before_dl:@title %(title)s",
            "--print",
            "after_move:@file %(filepath)s",
            "-f",
            format_selector,
            "-P",
        ]
        .map(String::from)
        .into();
        args.push(job.output_dir.to_string_lossy().to_string());
        args.push("-o".into());
        // The id keeps two videos with the same title apart.
        args.push(format!("{name} [%(id).60B].%(ext)s"));

        if matches!(job.quality, DownloadQuality::AudioOnly) {
            // Not `-x`, which needs ffprobe as well.
            args.extend(["--recode-video", "mp3", "--ppa", "VideoConvertor:-vn -q:a 2"].map(String::from));
        } else {
            args.extend(["--merge-output-format", "mp4"].map(String::from));
        }
        if !matches!(job.quality, DownloadQuality::Best | DownloadQuality::AudioOnly) {
            // Every player opens H.264. QuickTime does not open the VP9 that YouTube prefers.
            let sort = "vcodec:h264,lang,quality,res,fps,hdr:12,acodec:aac";
            args.extend(["-S", sort].map(String::from));
        }
        if attempt.known_sites_only {
            args.extend(["--ies", "all,-generic"].map(String::from));
        }
        if let Some((page, _)) = &attempt.page {
            args.extend(["--referer".into(), page.clone()]);
        }
        // Nothing after this is read as an option.
        args.extend(["--".into(), attempt.url.clone()]);
        args
    }
}

/// A page title as the start of a file name.
pub fn file_name(title: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { ' ' } else { c })
        .collect();
    let words = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut end = words.len().min(120);
    while !words.is_char_boundary(end) {
        end -= 1;
    }
    let name = words[..end].trim_matches(['.', ' ']);
    if name.is_empty() { "Video".into() } else { name.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_direct_hls_and_video_pages() {
        let mp4 = DownloadManager::detect_media("https://cdn.example.com/clip.mp4?token=abc").unwrap();
        assert_eq!(mp4.kind, MediaKind::DirectVideo);

        let hls = DownloadManager::detect_media("https://stream.example.com/master.m3u8").unwrap();
        assert_eq!(hls.kind, MediaKind::HlsStream);

        let yt = DownloadManager::detect_media("https://www.youtube.com/watch?v=dQw4w9WgXcQ").unwrap();
        assert_eq!(yt.kind, MediaKind::PageVideo);

        assert!(DownloadManager::detect_media("https://x.com/a/status/1").is_some());
        for other in [
            "https://example.com/article",
            "https://www.netflix.com/browse",
            "https://www.dropbox.com/home",
            "https://example.com/?next=https://vimeo.com/1",
        ] {
            assert!(DownloadManager::detect_media(other).is_none(), "{other}");
        }
    }

    fn job(quality: DownloadQuality) -> DownloadJob {
        DownloadManager::new().enqueue("https://vimeo.com/1", "", "/tmp".into(), quality).unwrap()
    }

    fn page(url: &str) -> PageVideo {
        PageVideo { url: url.into(), title: "100% fun: a/b".into(), ..Default::default() }
    }

    #[test]
    fn builds_fast_ytdlp_args() {
        let args = DownloadManager::build_ytdlp_args(&job(DownloadQuality::P720), &Attempt::link("-x"));
        assert!(args.windows(2).any(|a| a == ["--concurrent-fragments", "8"]));
        assert_eq!(args[args.len() - 2..], ["--", "-x"]);
    }

    #[test]
    fn tries_the_site_then_the_video_in_the_page_then_a_search() {
        let mut page = page("https://example.com/post");
        page.media = vec!["https://cdn.example.com/a.m3u8".into()];
        let attempts = attempts_for_page(&page).unwrap();
        let urls: Vec<_> = attempts.iter().map(|a| (a.url.as_str(), a.known_sites_only)).collect();
        assert_eq!(
            urls,
            [(page.url.as_str(), true), (page.media[0].as_str(), false), (page.url.as_str(), false)]
        );
        let args = DownloadManager::build_ytdlp_args(&job(DownloadQuality::Best), &attempts[1]);
        assert!(args.contains(&"100%% fun a b [%(id).60B].%(ext)s".to_string()));
        assert!(args.windows(2).any(|a| a == ["--referer", "https://example.com/post"]));
    }

    #[test]
    fn refuses_protected_videos_and_lists() {
        let protected = PageVideo { protected: true, ..page("https://example.com/film") };
        assert_eq!(attempts_for_page(&protected).unwrap_err(), PROTECTED);
        for list in ["https://www.youtube.com/", "https://m.youtube.com/@channel", "https://youtube.com"] {
            assert!(attempts_for_page(&page(list)).is_err(), "{list}");
        }
        for video in ["https://www.youtube.com/watch?v=a", "https://www.youtube.com/shorts/a", "https://notyoutube.com/"] {
            assert!(attempts_for_page(&page(video)).is_ok(), "{video}");
        }
    }

    #[test]
    fn knows_youtube() {
        for url in ["https://m.youtube.com/watch?v=1", "https://YOUTU.BE/1", "https://r4---sn.googlevideo.com/videoplayback"] {
            assert!(is_youtube(url), "{url}");
        }
        for url in ["https://notyoutube.com/watch", "https://example.com/youtube.com/"] {
            assert!(!is_youtube(url), "{url}");
        }
    }

    #[test]
    fn does_not_save_a_page_twice_at_once() {
        let mut manager = DownloadManager::new();
        let add = |m: &mut DownloadManager| m.enqueue("https://a.b/", "", "/tmp".into(), DownloadQuality::Best);
        let first = add(&mut manager).unwrap();
        assert_eq!(add(&mut manager).unwrap_err().id, first.id);
        manager.job_mut(first.id).unwrap().status = DownloadStatus::Completed;
        assert!(add(&mut manager).is_ok());
    }

    #[test]
    fn reads_ytdlp_output() {
        assert_eq!(Output::parse("@percent   42.5%"), Some(Output::Percent(42.5)));
        assert_eq!(Output::parse("@title A b"), Some(Output::Title("A b".into())));
        assert_eq!(Output::parse("@percent NA"), None);
        assert_eq!(Output::parse("[info] x"), None);
        assert_eq!(explain("ERROR: [DRM] The requested site is known to use DRM protection."), PROTECTED);
        assert_eq!(explain("ERROR: Unsupported URL: https://a.b"), NO_VIDEO);
        assert_eq!(
            explain("ERROR: [x] 1: Timed out; please report this issue on GitHub"),
            "The download failed: [x] 1: Timed out"
        );
    }
}
