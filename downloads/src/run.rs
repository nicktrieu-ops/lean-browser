//! Runs yt-dlp for one download, one attempt after the other.

use crate::Tools;
use lean_browser_core::downloader::{explain, is_protected, is_unsupported, Attempt, Output};
use lean_browser_core::{DownloadJob, DownloadManager};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

const NOTHING_SAVED: &str = "Nothing was saved. If this is a live stream, it can only be saved once it is over.";

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Title(String),
    Percent(f32),
}

/// A download that can be stopped from another thread.
#[derive(Clone, Default)]
pub struct Running(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    child: Option<Child>,
    stopped: bool,
}

impl Running {
    pub fn stop(&self) {
        let mut state = self.0.lock().unwrap();
        state.stopped = true;
        if let Some(child) = &mut state.child {
            let _ = child.kill();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.0.lock().unwrap().stopped
    }

    /// Saves the video and returns its file, or the reason in words for the person.
    /// `proxy` is asked before each attempt, because the VPN may have changed.
    pub fn save(
        &self,
        tools: &Tools,
        job: &DownloadJob,
        attempts: &[Attempt],
        proxy: &dyn Fn() -> Result<Option<String>, String>,
        update: &mut dyn FnMut(Update),
    ) -> Result<PathBuf, String> {
        let mut error: Option<String> = None;
        for attempt in attempts {
            let mut args = DownloadManager::build_ytdlp_args(job, attempt);
            let mut first = vec![
                "--ffmpeg-location".to_string(),
                tools.ffmpeg.to_string_lossy().into(),
                "--js-runtimes".into(),
                format!("deno:{}", tools.deno.display()),
            ];
            if let Some(proxy) = proxy()? {
                first.extend(["--proxy".into(), proxy]);
            }
            args.splice(0..0, first);
            // Given only the address of a video, yt-dlp makes a title from that. The page's is better.
            let has_title = attempt.page.is_some();
            let mut update = |new: Update| match new {
                Update::Title(_) if has_title => {}
                new => update(new),
            };
            match self.run(tools, &args, &mut update) {
                Ok(Some(file)) => return Ok(file),
                Ok(None) => return Err(NOTHING_SAVED.into()),
                Err(_) if self.is_stopped() => return Err("Cancelled".into()),
                Err(new) => {
                    let protected = is_protected(&new);
                    if protected || error.as_deref().is_none_or(is_unsupported) {
                        error = Some(new);
                    }
                    if protected {
                        break;
                    }
                }
            }
        }
        Err(explain(&error.unwrap_or_default()))
    }

    /// Runs yt-dlp once. The error is what it wrote.
    fn run(&self, tools: &Tools, args: &[String], update: &mut dyn FnMut(Update)) -> Result<Option<PathBuf>, String> {
        let mut command = Command::new(&tools.ytdlp);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            // No console window.
            std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        }
        let (stdout, mut stderr) = {
            let mut state = self.0.lock().unwrap();
            if state.stopped {
                return Err(String::new());
            }
            let mut child = command.spawn().map_err(|e| format!("yt-dlp did not start: {e}"))?;
            let pipes = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
            state.child = Some(child);
            pipes
        };
        let errors = std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stderr.read_to_end(&mut text);
            String::from_utf8_lossy(&text).into_owned()
        });

        let mut file = None;
        let mut progress = Progress::default();
        for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
            match Output::parse(&String::from_utf8_lossy(&line)) {
                Some(Output::Title(title)) => update(Update::Title(title)),
                Some(Output::Percent(percent)) => update(Update::Percent(progress.add(percent))),
                Some(Output::File(path)) => file = Some(path),
                None => {}
            }
        }
        let errors = errors.join().unwrap_or_default();
        // Its output is closed, so it is about to end.
        let child = self.0.lock().unwrap().child.take();
        let status = child.ok_or("yt-dlp is gone")?.wait().map_err(|e| e.to_string())?;
        if status.success() {
            return Ok(file);
        }
        let error = errors.lines().rev().find(|line| line.starts_with("ERROR:"));
        Err(error.unwrap_or(errors.trim()).to_string())
    }
}

/// Makes one percentage of the picture and the sound, which yt-dlp gets one after the other. The
/// first is nearly all of it. For streams yt-dlp guesses the size, so its numbers also go back a bit.
#[derive(Default)]
struct Progress {
    last: f32,
    second: bool,
    shown: f32,
}

impl Progress {
    fn add(&mut self, percent: f32) -> f32 {
        if self.last >= 100.0 && percent < 100.0 {
            self.second = true;
        }
        self.last = percent;
        let total = if self.second { 90.0 + percent * 0.1 } else { percent * 0.9 };
        self.shown = self.shown.max(total);
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_only_goes_up() {
        let mut progress = Progress::default();
        let shown: Vec<_> = [10.0, 60.0, 50.0, 100.0, 0.0, 50.0, 100.0].map(|p| progress.add(p)).into();
        assert_eq!(shown, [9.0, 54.0, 54.0, 90.0, 90.0, 95.0, 100.0]);
    }
}
