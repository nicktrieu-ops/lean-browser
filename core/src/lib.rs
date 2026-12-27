pub mod adblock;
pub mod ads;
pub mod downloader;
pub mod openvpn;
pub mod partners;
pub mod reader;
pub mod servers;
pub mod store;
pub mod update;
pub mod vpn;

pub use adblock::{AdBlockStats, AdBlocker};
pub use ads::Ad;
pub use downloader::{
    Attempt, DetectedMedia, DownloadJob, DownloadManager, DownloadQuality, DownloadStatus, MediaKind,
    PageVideo,
};
pub use openvpn::{Login, OpenVpnProfile};
pub use reader::{Article, READER_SCAN};
pub use servers::{Server, ServerList, BEST};
pub use store::{Bookmark, BrowserSettings, BrowserStore, HistoryEntry};
pub use vpn::{IpNet, VpnManager, VpnProfile, VpnState, VpnStatus, WireGuardProfile};

/// Unified browser state owned by desktop (Tauri) and future mobile (FFI) shells.
#[derive(Debug, Default)]
pub struct BrowserCore {
    pub downloader: DownloadManager,
    pub vpn: VpnManager,
    pub store: BrowserStore,
}

impl BrowserCore {
    pub fn new() -> Self {
        Self::default()
    }
}
