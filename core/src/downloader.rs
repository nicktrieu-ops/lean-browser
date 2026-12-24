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
    Queued,
    Downloading,
    Completed,
    Failed(String),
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
    pub output_dir: PathBuf,
    pub quality: DownloadQuality,
    pub status: DownloadStatus,
    pub progress_percent: f32,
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

        if VIDEO_SITE_HINTS.iter().any(|hint| lower.contains(hint)) {
            return Some(DetectedMedia {
                url: url.to_string(),
                kind: MediaKind::PageVideo,
                label: "Page Video (yt-dlp)".to_string(),
            });
        }

        None
    }

    pub fn enqueue(&mut self, url: impl Into<String>, output_dir: PathBuf, quality: DownloadQuality) -> DownloadJob {
        self.next_id += 1;
        let job = DownloadJob {
            id: self.next_id,
            url: url.into(),
            output_dir,
            quality,
            status: DownloadStatus::Queued,
            progress_percent: 0.0,
        };
        self.jobs.push(job.clone());
        job
    }

    pub fn jobs(&self) -> &[DownloadJob] {
        &self.jobs
    }

    pub fn update_status(&mut self, id: u64, status: DownloadStatus, progress_percent: f32) -> bool {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.status = status;
            job.progress_percent = progress_percent.clamp(0.0, 100.0);
            return true;
        }
        false
    }

    /// Builds the exact `yt-dlp` argument vector for fast multi-connection downloads.
    /// Uses `--concurrent-fragments 8` for HLS/DASH speed and leaves muxing to `ffmpeg` if available.
    pub fn build_ytdlp_args(job: &DownloadJob) -> Vec<String> {
        let format_selector = match job.quality {
            DownloadQuality::Best => "bv*+ba/b",
            DownloadQuality::P1080 => "bv*[height<=1080]+ba/b[height<=1080]/b",
            DownloadQuality::P720 => "bv*[height<=720]+ba/b[height<=720]/b",
            DownloadQuality::P480 => "bv*[height<=480]+ba/b[height<=480]/b",
            DownloadQuality::AudioOnly => "ba/b",
        };

        let mut args = vec![
            "--no-playlist".to_string(),
            "--concurrent-fragments".to_string(),
            "8".to_string(),
            "--newline".to_string(),
            "-f".to_string(),
            format_selector.to_string(),
            "-P".to_string(),
            job.output_dir.to_string_lossy().to_string(),
            "-o".to_string(),
            "%(title).120s.%(ext)s".to_string(),
        ];

        if matches!(job.quality, DownloadQuality::AudioOnly) {
            args.push("-x".to_string());
            args.push("--audio-format".to_string());
            args.push("mp3".to_string());
        } else {
            args.push("--merge-output-format".to_string());
            args.push("mp4".to_string());
        }

        args.push(job.url.clone());
        args
    }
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

        assert!(DownloadManager::detect_media("https://example.com/article").is_none());
    }

    #[test]
    fn builds_fast_ytdlp_args() {
        let mut mgr = DownloadManager::new();
        let job = mgr.enqueue("https://vimeo.com/12345", PathBuf::from("/tmp"), DownloadQuality::P720);
        let args = DownloadManager::build_ytdlp_args(&job);
        assert!(args.contains(&"--concurrent-fragments".to_string()));
        assert!(args.contains(&"8".to_string()));
        assert!(args.contains(&"https://vimeo.com/12345".to_string()));
    }
}
