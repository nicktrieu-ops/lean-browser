//! Saves a video without yt-dlp, which phones do not let apps run: a video file, or a stream in
//! pieces (HLS). The video comes as it is, so the app may have to put it in another container.

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use lean_browser_core::downloader::{is_youtube, NO_VIDEO, PROTECTED};
use lean_browser_core::{DownloadQuality, PageVideo};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use ureq::{Agent, Body};
use url::Url;

const YOUTUBE: &str = "YouTube doesn't let phone apps save its videos. LeanBrowser can save them on a computer.";
const LIVE: &str = "This is a live stream. It can only be saved once it is over.";
const NOT_ON_PHONES: &str = "This site gives its videos in a form that LeanBrowser can only save on a computer.";
/// How many pieces of a stream to get at the same time.
const AT_ONCE: usize = 4;
/// More than a playlist or a piece of a stream ever has.
const MOST_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub video: PathBuf,
    /// The sound, if the site keeps it apart.
    pub audio: Option<PathBuf>,
}

pub struct Direct<'a> {
    pub agent: Agent,
    pub page: &'a PageVideo,
    pub quality: DownloadQuality,
    /// Whether the app can do something with MPEG transport streams.
    pub takes_ts: bool,
    pub stop: &'a AtomicBool,
}

/// One of the pieces that make up a stream.
#[derive(Debug, Clone, PartialEq)]
struct Piece {
    url: Url,
    /// Where it starts in the file, and how long it is.
    range: Option<(u64, u64)>,
    /// The address of the key, and the number to start with.
    key: Option<(Url, [u8; 16])>,
}

impl Direct<'_> {
    /// Saves the video into `folder`, which is only for this one, and reports the percentage.
    pub fn save(&self, folder: &Path, percent: &dyn Fn(f32)) -> Result<Saved, String> {
        if self.page.protected {
            return Err(PROTECTED.into());
        }
        if is_youtube(&self.page.url) || self.page.media.iter().any(|url| is_youtube(url)) {
            return Err(YOUTUBE.into());
        }
        let mut error = None;
        for media in &self.page.media {
            match self.save_one(media, folder, percent) {
                Err(why) if !self.stop.load(Ordering::SeqCst) => _ = error.get_or_insert(why),
                result => return result,
            }
        }
        // A video without an address is one that the page puts together by itself.
        Err(error.unwrap_or_else(|| NOT_ON_PHONES.into()))
    }

    fn save_one(&self, media: &str, folder: &Path, percent: &dyn Fn(f32)) -> Result<Saved, String> {
        let url = Url::parse(media).map_err(|e| e.to_string())?;
        let mut response = self.get(&url, None)?;
        let kind = response.headers().get("content-type").and_then(|v| v.to_str().ok());
        let kind = kind.unwrap_or_default().to_ascii_lowercase();
        let path = url.path().to_ascii_lowercase();
        if path.ends_with(".mpd") || kind.contains("dash+xml") {
            return Err(NOT_ON_PHONES.into());
        }
        if path.ends_with(".m3u8") || kind.contains("mpegurl") {
            return self.save_stream(&url, &text(response.body_mut())?, folder, percent);
        }
        let ending = match kind.split(';').next().unwrap_or_default() {
            "video/webm" => "webm",
            "video/quicktime" => "mov",
            kind if kind.starts_with("video/") => "mp4",
            "application/octet-stream" | "binary/octet-stream" | "" if path.ends_with(".webm") => "webm",
            "application/octet-stream" | "binary/octet-stream" | "" => "mp4",
            _ => return Err(NO_VIDEO.into()),
        };
        let size = response.body().content_length();
        let video = folder.join(format!("video.{ending}"));
        let mut file = File::create(&video).map_err(on_disk)?;
        let mut reader = response.into_body().into_reader();
        let (mut buffer, mut done) = (vec![0; 256 * 1024], 0u64);
        loop {
            self.go_on()?;
            let read = reader.read(&mut buffer).map_err(broken)?;
            if read == 0 {
                break;
            }
            file.write_all(&buffer[..read]).map_err(on_disk)?;
            done += read as u64;
            if let Some(size) = size.filter(|size| *size > 0) {
                percent((done as f32 / size as f32 * 100.0).min(100.0));
            }
        }
        if done == 0 || size.is_some_and(|size| done < size) {
            return Err(broken("it ended too early"));
        }
        Ok(Saved { video, audio: None })
    }

    fn save_stream(&self, url: &Url, list: &str, folder: &Path, percent: &dyn Fn(f32)) -> Result<Saved, String> {
        if !list.trim_start().starts_with("#EXTM3U") {
            return Err(NO_VIDEO.into());
        }
        let (video, audio) = match choose(url, list, &self.quality) {
            Some(chosen) => chosen,
            None => (url.clone(), None),
        };
        let read = |url: &Url| pieces(url, &text(self.get(url, None)?.body_mut())?);
        let video_pieces = if video == *url { pieces(url, list)? } else { read(&video)? };
        let audio_pieces = audio.as_ref().map(read).transpose()?;
        let all = video_pieces.len() + audio_pieces.as_ref().map_or(0, Vec::len);
        let video = self.join(&video_pieces, folder, "video", &|done| percent(done as f32 / all as f32 * 100.0))?;
        let audio = audio_pieces.map(|list| {
            let before = video_pieces.len();
            self.join(&list, folder, "audio", &|done| percent((before + done) as f32 / all as f32 * 100.0))
        });
        Ok(Saved { video, audio: audio.transpose()? })
    }

    /// Puts the pieces of a stream one after the other in a file, which is how they are meant.
    fn join(&self, pieces: &[Piece], folder: &Path, name: &str, done: &dyn Fn(usize)) -> Result<PathBuf, String> {
        let mut target: Option<(PathBuf, File)> = None;
        let mut key: Option<(Url, Vec<u8>)> = None;
        for (round, some) in pieces.chunks(AT_ONCE).enumerate() {
            self.go_on()?;
            let loaded: Vec<_> = std::thread::scope(|scope| {
                let jobs: Vec<_> = some.iter().map(|piece| scope.spawn(|| self.load(piece))).collect();
                jobs.into_iter().map(|job| job.join().unwrap_or_else(|_| Err(broken("a piece got lost")))).collect()
            });
            for (piece, bytes) in some.iter().zip(loaded) {
                let mut bytes = bytes?;
                if let Some((url, iv)) = &piece.key {
                    if key.as_ref().is_none_or(|(known, _)| known != url) {
                        key = Some((url.clone(), body(self.get(url, None)?.body_mut())?));
                    }
                    let key = &key.as_ref().expect("it was just set").1;
                    bytes = decrypt(key, iv, &bytes)?;
                }
                let file = match &mut target {
                    Some((_, file)) => file,
                    None => {
                        let ts = bytes.first() == Some(&0x47);
                        if ts && !self.takes_ts {
                            return Err(NOT_ON_PHONES.into());
                        }
                        let path = folder.join(format!("{name}.{}", if ts { "ts" } else { "mp4" }));
                        let file = File::create(&path).map_err(on_disk)?;
                        &mut target.insert((path, file)).1
                    }
                };
                file.write_all(&bytes).map_err(on_disk)?;
            }
            done((round * AT_ONCE + some.len()).min(pieces.len()));
        }
        target.map(|(path, _)| path).ok_or_else(|| NO_VIDEO.into())
    }

    fn load(&self, piece: &Piece) -> Result<Vec<u8>, String> {
        let mut last = String::new();
        // A long video has hundreds of pieces, so now and then one fails.
        for _ in 0..3 {
            self.go_on()?;
            let bytes = self.get(&piece.url, piece.range).and_then(|mut response| {
                let whole = response.status() != 206;
                let bytes = body(response.body_mut())?;
                Ok((whole, bytes))
            });
            match (bytes, piece.range) {
                // The server ignored the range.
                (Ok((true, bytes)), Some((start, length))) => {
                    let part = bytes.get(start as usize..(start + length) as usize);
                    return part.map(<[u8]>::to_vec).ok_or_else(|| broken("a piece is too short"));
                }
                (Ok((_, bytes)), _) => return Ok(bytes),
                (Err(error), _) => last = error,
            }
        }
        Err(last)
    }

    fn get(&self, url: &Url, range: Option<(u64, u64)>) -> Result<ureq::http::Response<Body>, String> {
        let mut request = self.agent.get(url.as_str()).header("Referer", &self.page.url);
        if !self.page.agent.is_empty() {
            request = request.header("User-Agent", &self.page.agent);
        }
        if let Some((start, length)) = range {
            request = request.header("Range", format!("bytes={start}-{}", start + length - 1));
        }
        request.call().map_err(|error| match error {
            ureq::Error::StatusCode(401 | 403) => {
                "The site refused the download. It may only give this video to people who are signed in.".into()
            }
            error => broken(error),
        })
    }

    fn go_on(&self) -> Result<(), String> {
        if self.stop.load(Ordering::SeqCst) { Err("Cancelled".into()) } else { Ok(()) }
    }
}

fn broken(error: impl std::fmt::Display) -> String {
    format!("The download failed: {error}")
}

fn on_disk(error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::StorageFull => "The phone is full.".into(),
        _ => format!("The video could not be written: {error}"),
    }
}

fn body(body: &mut Body) -> Result<Vec<u8>, String> {
    body.with_config().limit(MOST_BYTES).read_to_vec().map_err(broken)
}

fn text(from: &mut Body) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&body(from)?).into_owned())
}

fn decrypt(key: &[u8], iv: &[u8; 16], bytes: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv).map_err(broken)?;
    cipher.decrypt_padded_vec_mut::<Pkcs7>(bytes).map_err(broken)
}

/// The values after the colon of a line such as `#EXT-X-KEY:METHOD=AES-128,URI="key,1"`.
fn attribute(line: &str, name: &str) -> Option<String> {
    let mut rest = line.split_once(':')?.1;
    while let Some((key, after)) = rest.split_once('=') {
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let (value, next) = quoted.split_once('"')?;
                (value, next.strip_prefix(',').unwrap_or(next))
            }
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if key.trim() == name {
            return Some(value.trim().to_string());
        }
        rest = next;
    }
    None
}

/// From a list of versions, the best one that is not better than wanted, with its sound if that is
/// apart. `None` if it is not such a list.
fn choose(base: &Url, list: &str, quality: &DownloadQuality) -> Option<(Url, Option<Url>)> {
    let limit = match quality {
        DownloadQuality::P480 => 480,
        DownloadQuality::P720 => 720,
        DownloadQuality::P1080 => 1080,
        DownloadQuality::Best | DownloadQuality::AudioOnly => u64::MAX,
    };
    let mut lines = list.lines().map(str::trim);
    let mut versions = Vec::new();
    while let Some(line) = lines.next() {
        if !line.starts_with("#EXT-X-STREAM-INF:") {
            continue;
        }
        let Some(address) = lines.by_ref().find(|line| !line.is_empty() && !line.starts_with('#')) else { break };
        // The shorter side, so that upright videos count the same.
        let size = attribute(line, "RESOLUTION").unwrap_or_default();
        let size = size.split_once('x').map(|(w, h)| (w.parse().unwrap_or(0u64), h.parse().unwrap_or(0u64)));
        let height = size.map_or(0, |(w, h)| w.min(h));
        let rate: u64 = attribute(line, "BANDWIDTH").and_then(|rate| rate.parse().ok()).unwrap_or(0);
        versions.push((height, rate, address, attribute(line, "AUDIO")));
    }
    let fitting = versions.iter().filter(|v| v.0 <= limit).max_by_key(|v| (v.0, v.1));
    let (.., address, group) = fitting.or_else(|| versions.iter().min_by_key(|v| (v.0, v.1)))?;
    let sounds = || {
        list.lines().map(str::trim).filter(|line| {
            line.starts_with("#EXT-X-MEDIA:")
                && attribute(line, "TYPE").as_deref() == Some("AUDIO")
                && attribute(line, "GROUP-ID") == *group
        })
    };
    let main = sounds().find(|line| attribute(line, "DEFAULT").as_deref() == Some("YES"));
    let sound = group.as_ref().and_then(|_| main.or_else(|| sounds().next()));
    // Without an address of its own, the sound is in the video.
    let sound = sound.and_then(|line| attribute(line, "URI")).and_then(|uri| base.join(&uri).ok());
    Some((base.join(address).ok()?, sound))
}

/// The pieces of one version, in order.
fn pieces(base: &Url, list: &str) -> Result<Vec<Piece>, String> {
    if !list.lines().any(|line| line.trim() == "#EXT-X-ENDLIST") {
        return Err(LIVE.into());
    }
    let join = |uri: &str| base.join(uri).map_err(broken);
    let (mut found, mut number) = (Vec::<Piece>::new(), 0u128);
    let mut key: Option<(Url, Option<[u8; 16]>)> = None;
    let mut range: Option<(u64, u64)> = None;
    let mut end = 0;
    let parse_range = |text: &str, end: u64| {
        let (length, start) = text.split_once('@').map_or((text, None), |(l, s)| (l, Some(s)));
        let start = start.map_or(Some(end), |start| start.trim().parse().ok());
        Some((start?, length.trim().parse::<u64>().ok().filter(|length| *length > 0)?))
    };
    for line in list.lines().map(str::trim) {
        if let Some(first) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            number = first.trim().parse().unwrap_or(0);
        } else if line.starts_with("#EXT-X-KEY:") {
            key = match attribute(line, "METHOD").as_deref() {
                Some("NONE") => None,
                Some("AES-128") if attribute(line, "KEYFORMAT").is_none_or(|format| format == "identity") => {
                    let iv = attribute(line, "IV").and_then(|iv| {
                        let hex = iv.trim_start_matches("0x").trim_start_matches("0X").to_string();
                        u128::from_str_radix(&hex, 16).ok()
                    });
                    let uri = attribute(line, "URI").ok_or_else(|| broken("the key is missing"))?;
                    Some((join(&uri)?, iv.map(u128::to_be_bytes)))
                }
                _ => return Err(PROTECTED.into()),
            };
        } else if line.starts_with("#EXT-X-MAP:") {
            let uri = attribute(line, "URI").ok_or_else(|| broken("the start is missing"))?;
            let range = attribute(line, "BYTERANGE").and_then(|text| parse_range(&text, 0));
            let iv = |given: Option<[u8; 16]>| given.unwrap_or_default();
            let start = Piece { url: join(&uri)?, range, key: key.clone().map(|(url, given)| (url, iv(given))) };
            // Some lists name it again after each break.
            if !found.contains(&start) {
                found.push(start);
            }
        } else if let Some(text) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            range = parse_range(text, end);
        } else if !line.is_empty() && !line.starts_with('#') {
            if let Some((start, length)) = range {
                end = start + length;
            }
            let key = key.clone().map(|(url, iv)| (url, iv.unwrap_or(number.to_be_bytes())));
            found.push(Piece { url: join(line)?, range: range.take(), key });
            number += 1;
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_the_version_and_its_sound() {
        let base = Url::parse("https://a.example/v/main.m3u8?token=1").unwrap();
        let list = "#EXTM3U\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Deutsch, x\",DEFAULT=NO,URI=\"de.m3u8\"\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"English\",DEFAULT=YES,URI=\"/en.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=900,CODECS=\"avc1,mp4a\",RESOLUTION=640x360,AUDIO=\"a\"\nlow.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=5000,RESOLUTION=1080x1920,AUDIO=\"a\"\nhigh.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=3000,RESOLUTION=1280x720\nhttps://b.example/mid.m3u8\n";
        let get = |quality| {
            let (video, audio) = choose(&base, list, &quality).unwrap();
            (video.to_string(), audio.map(|url| url.to_string()))
        };
        let english = Some("https://a.example/en.m3u8".to_string());
        assert_eq!(get(DownloadQuality::Best), ("https://a.example/v/high.m3u8".into(), english.clone()));
        assert_eq!(get(DownloadQuality::P720), ("https://b.example/mid.m3u8".into(), None));
        assert_eq!(get(DownloadQuality::P480), ("https://a.example/v/low.m3u8".into(), english));
        assert_eq!(choose(&base, "#EXTM3U\n#EXTINF:4,\n1.ts\n", &DownloadQuality::Best), None);
    }

    #[test]
    fn reads_the_pieces() {
        let base = Url::parse("https://a.example/v/list.m3u8").unwrap();
        let list = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-MAP:URI=\"all.mp4\",BYTERANGE=\"100@0\"\n\
            #EXTINF:4,\n#EXT-X-BYTERANGE:50@100\nall.mp4\n#EXTINF:4,\n#EXT-X-BYTERANGE:60\nall.mp4\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"key\"\n#EXTINF:4,\nlast.ts\n#EXT-X-ENDLIST\n";
        let found = pieces(&base, list).unwrap();
        let ranges: Vec<_> = found.iter().map(|piece| piece.range).collect();
        assert_eq!(ranges, [Some((0, 100)), Some((100, 50)), Some((150, 60)), None]);
        let (key, iv) = found[3].key.clone().unwrap();
        assert_eq!((key.as_str(), iv), ("https://a.example/v/key", 9u128.to_be_bytes()));

        assert_eq!(pieces(&base, "#EXTM3U\n#EXTINF:4,\n1.ts\n").unwrap_err(), LIVE);
        let protected = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://1\"\n1.mp4\n#EXT-X-ENDLIST";
        assert_eq!(pieces(&base, protected).unwrap_err(), PROTECTED);
    }
}
