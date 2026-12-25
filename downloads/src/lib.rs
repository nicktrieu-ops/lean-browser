//! Saves videos with yt-dlp, on computers. Phones do not let apps run other programs.

mod run;
mod tools;

pub use run::{Running, Update};
pub use tools::Tools;
