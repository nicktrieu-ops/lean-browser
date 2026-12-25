//! The programs that save a video. The app gets them by itself before the first download:
//!
//! - yt-dlp finds the video. Sites change all the time, so it is kept up to date.
//! - deno runs the scripts that YouTube wants an answer from. It gives them no access to the computer.
//! - ffmpeg puts picture and sound together.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const UPDATE_EVERY: Duration = Duration::from_secs(3 * 24 * 60 * 60);
const YTDLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const DENO: &str = "https://github.com/denoland/deno/releases/download/v2.9.10";
const FFMPEG: &str = "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1";
/// Far more than any of these, so that a broken server cannot fill the disk.
const MAX_SIZE: u64 = 400 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Tools {
    pub ytdlp: PathBuf,
    pub deno: PathBuf,
    pub ffmpeg: PathBuf,
}

/// The files for this kind of computer: yt-dlp's name, and deno's and ffmpeg's with their SHA-256.
struct Builds {
    ytdlp: &'static str,
    deno: (&'static str, &'static str),
    /// `None` on Linux, where the ready-made ones crash on some videos and every distribution has it.
    ffmpeg: Option<(&'static str, &'static str)>,
}

fn builds() -> Result<Builds, String> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Builds {
            ytdlp: "yt-dlp_macos",
            deno: (
                "deno-aarch64-apple-darwin",
                "ca251cc3a3e5372d6e3e45fe897f618b85b810996d23397d5c07c2581e7d0b85",
            ),
            ffmpeg: Some((
                "ffmpeg-darwin-arm64",
                "8923876afa8db5585022d7860ec7e589af192f441c56793971276d450ed3bbfa",
            )),
        },
        ("macos", _) => Builds {
            ytdlp: "yt-dlp_macos",
            deno: (
                "deno-x86_64-apple-darwin",
                "23cf3f22b41bed39eb3b417f75420125241a6813f82d2e13c582b3d7da54f26c",
            ),
            ffmpeg: Some((
                "ffmpeg-darwin-x64",
                "929b375c1182d956c51f7ac25e0b2b0411fb01f6f407aa15c9758efeb4242106",
            )),
        },
        ("windows", arch) => Builds {
            ytdlp: if arch == "aarch64" { "yt-dlp_win_arm64" } else { "yt-dlp_win" },
            deno: if arch == "aarch64" {
                (
                    "deno-aarch64-pc-windows-msvc",
                    "e596785f62cff5b634258f31b09bb13dc4ed5d545e8a6daad387d48821ca009f",
                )
            } else {
                (
                    "deno-x86_64-pc-windows-msvc",
                    "a450f28de01bcad49005eb4a1963883e871c19a0a1f642292882e5d079f3482d",
                )
            },
            // Windows on ARM runs this one too.
            ffmpeg: Some((
                "ffmpeg-win32-x64",
                "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77",
            )),
        },
        ("linux", "x86_64") => Builds {
            ytdlp: "yt-dlp_linux",
            deno: (
                "deno-x86_64-unknown-linux-gnu",
                "8ce63c0f2940d01c56d01c24669876398f2308ace98791f0648e882e09cb2b63",
            ),
            ffmpeg: None,
        },
        ("linux", "aarch64") => Builds {
            ytdlp: "yt-dlp_linux_aarch64",
            deno: (
                "deno-aarch64-unknown-linux-gnu",
                "1bd35139f9c0834e9b79d251584109cbe645954262f6378de313dae527d98e2c",
            ),
            ffmpeg: None,
        },
        (os, arch) => return Err(format!("Video downloads don't work on {os} {arch}.")),
    })
}

impl Tools {
    /// Gets what is missing or out of date into `folder`. `progress` hears the percentage of the
    /// download that is going on. Not for two threads at once.
    pub fn get(folder: &Path, agent: &ureq::Agent, progress: &dyn Fn(f32)) -> Result<Self, String> {
        let builds = builds()?;
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;

        let ytdlp = get_ytdlp(folder, agent, builds.ytdlp, progress)?;

        let (name, sha256) = builds.deno;
        let deno = folder.join(name).with_added(&sha256[..8]);
        if !deno.exists() {
            let zip = fetch(agent, &format!("{DENO}/{name}.zip"), sha256, progress)?;
            unzip(zip, &deno)?;
        }

        let ffmpeg = match builds.ffmpeg {
            Some((name, sha256)) => {
                let ffmpeg = folder.join(name).with_added(&sha256[..8]);
                if !ffmpeg.exists() {
                    let packed = fetch(agent, &format!("{FFMPEG}/{name}.gz"), sha256, progress)?;
                    install(&ffmpeg, |new| {
                        fs::create_dir(new)?;
                        let path = new.join(program("ffmpeg"));
                        io::copy(&mut flate2::read::GzDecoder::new(&packed[..]), &mut fs::File::create(&path)?)?;
                        make_executable(&path)
                    })?;
                }
                ffmpeg.join(program("ffmpeg"))
            }
            None => find_on_path("ffmpeg")
                .ok_or("Video downloads need ffmpeg. Install the ffmpeg package of your Linux system, then try again.")?,
        };

        Ok(Self {
            ytdlp: ytdlp.join(ytdlp_program(builds.ytdlp)),
            deno: deno.join(program("deno")),
            ffmpeg,
        })
    }
}

/// The folder of the newest yt-dlp. Without an answer from GitHub, the one from last time will do.
fn get_ytdlp(folder: &Path, agent: &ureq::Agent, name: &str, progress: &dyn Fn(f32)) -> Result<PathBuf, String> {
    // Names the folder in use. Its age says when GitHub was last asked.
    let current = folder.join("yt-dlp.txt");
    let installed = fs::read_to_string(&current)
        .ok()
        .map(|name| folder.join(name))
        .filter(|path| path.join(ytdlp_program(name)).exists());
    if let Some(path) = &installed {
        let age = fs::metadata(&current)
            .and_then(|m| m.modified())
            .map(|time| SystemTime::now().duration_since(time).unwrap_or_default());
        if age.is_ok_and(|age| age < UPDATE_EVERY) {
            return Ok(path.clone());
        }
    }

    let newest = || -> Result<PathBuf, String> {
        let file = format!("{name}.zip");
        let sums = agent
            .get(format!("{YTDLP}/SHA2-256SUMS"))
            .call()
            .and_then(|mut r| r.body_mut().read_to_string())
            .map_err(|e| offline(&e))?;
        let sha256 = sums
            .lines()
            .filter_map(|line| line.split_once("  "))
            .find(|(sum, name)| *name == file && sum.len() == 64)
            .map(|(sum, _)| sum)
            .ok_or("There is no yt-dlp for this computer.")?;
        let path = folder.join(name).with_added(&sha256[..8]);
        if !path.exists() {
            unzip(fetch(agent, &format!("{YTDLP}/{file}"), sha256, progress)?, &path)?;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        fs::write(&current, name).map_err(|e| e.to_string())?;
        Ok(path)
    };
    match (newest(), installed) {
        (Ok(path), old) => {
            if let Some(old) = old.filter(|old| *old != path) {
                // Fails on Windows while a download still uses it, which does no harm.
                let _ = fs::remove_dir_all(old);
            }
            Ok(path)
        }
        (Err(error), Some(old)) => {
            eprintln!("Could not update yt-dlp: {error}");
            Ok(old)
        }
        (Err(error), None) => Err(error),
    }
}

fn offline(error: &ureq::Error) -> String {
    format!("Could not get the download tools from GitHub: {error}")
}

/// Downloads a file and checks that it is the right one.
fn fetch(agent: &ureq::Agent, url: &str, sha256: &str, progress: &dyn Fn(f32)) -> Result<Vec<u8>, String> {
    let mut response = agent.get(url).call().map_err(|e| offline(&e))?;
    let size = response.body().content_length();
    let mut reader = response.body_mut().with_config().limit(MAX_SIZE).reader();
    let mut data = Vec::new();
    let mut chunk = vec![0; 256 * 1024];
    progress(0.0);
    loop {
        let n = reader.read(&mut chunk).map_err(|e| offline(&e.into()))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
        if let Some(size) = size.filter(|size| *size > 0) {
            progress(data.len() as f32 / size as f32 * 100.0);
        }
    }
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if sum != sha256 {
        return Err(format!("{url} is not the file it should be. Try again later."));
    }
    Ok(data)
}

fn unzip(data: Vec<u8>, to: &Path) -> Result<(), String> {
    install(to, |new| {
        zip::ZipArchive::new(io::Cursor::new(data))
            .and_then(|mut zip| zip.extract(new))
            .map_err(io::Error::other)
    })
}

/// Makes the folder `to`, which only appears once it is complete.
fn install(to: &Path, fill: impl FnOnce(&Path) -> io::Result<()>) -> Result<(), String> {
    let new = to.with_added("new");
    let _ = fs::remove_dir_all(&new);
    fill(&new)
        .and_then(|_| fs::rename(&new, to))
        .map_err(|e| format!("Could not save the download tools: {e}"))
}

fn program(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// yt-dlp_win.zip holds yt-dlp.exe, and yt-dlp_win_arm64.zip holds yt-dlp_arm64.exe. For the other
/// systems, the zip and the program have the same name.
fn ytdlp_program(name: &str) -> String {
    program(&name.replace("_win", ""))
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let found = std::env::split_paths(&paths).map(|dir| dir.join(name)).find(|path| path.is_file());
    found
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

trait WithAdded {
    fn with_added(&self, text: &str) -> PathBuf;
}

impl WithAdded for Path {
    /// "yt-dlp" becomes "yt-dlp-text".
    fn with_added(&self, text: &str) -> PathBuf {
        let mut name = self.file_name().unwrap_or_default().to_os_string();
        name.push("-");
        name.push(text);
        self.with_file_name(name)
    }
}
