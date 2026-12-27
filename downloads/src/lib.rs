//! Saves videos: with yt-dlp on computers, and by itself on phones, which do not let apps run other
//! programs.

mod direct;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod run;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod tools;

pub use direct::{Direct, Saved};
pub use ureq::Agent;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use run::{Running, Update};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use tools::Tools;
