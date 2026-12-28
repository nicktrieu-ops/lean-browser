//! Saves videos the way phones do, from a web server in this test. Needs ffmpeg and ffprobe.

use lean_browser_core::{DownloadQuality, PageVideo};
use lean_browser_downloads::{Direct, Saved};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

/// Answers with what is in the folder. It knows no ranges, unless `ranges` is set.
fn serve(folder: PathBuf, ranges: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
            let request = lines.next().unwrap_or_default();
            let headers: Vec<_> = lines.take_while(|line| !line.is_empty()).map(|l| l.to_ascii_lowercase()).collect();
            let has = |text: &str| headers.iter().any(|line| line.starts_with(text));
            let name = request.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
            let kind = match name.rsplit('.').next() {
                Some("mp4") => "video/mp4",
                Some("html") => "text/html",
                _ => "application/octet-stream",
            };
            let mut status = "200 OK";
            let mut body = std::fs::read(folder.join(&name)).unwrap_or_default();
            // As sites do that only serve their own pages.
            if !has("referer: http://page.example/") || !has("user-agent: test browser") {
                (status, body) = ("403 Forbidden", Vec::new());
            }
            let range = headers.iter().find_map(|line| line.strip_prefix("range: bytes=")?.split_once('-'));
            if let Some((from, to)) = range.filter(|_| ranges) {
                body = body[from.parse().unwrap()..=to.parse().unwrap()].to_vec();
                status = "206 Partial Content";
            }
            let length = body.len();
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(&body);
        }
    });
    address
}

fn ffmpeg(folder: &Path, args: &str) {
    let mut command = Command::new("ffmpeg");
    let done = command.args(["-v", "error", "-y"]).args(args.split(' ')).current_dir(folder).status().unwrap();
    assert!(done.success(), "ffmpeg {args}: {done}");
}

/// The kinds of streams in a file, and its length in seconds. Fails if a part of it is damaged.
fn look(file: &Path) -> (String, u32) {
    let check = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(file).args(["-f", "null", "-"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&check.stderr), "", "{}", file.display());
    let probe = |entries| {
        let args = ["-v", "error", "-of", "csv=p=0", "-show_entries", entries];
        let output = Command::new("ffprobe").args(args).arg(file).output().unwrap();
        String::from_utf8(output.stdout).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let seconds: f32 = probe("format=duration").parse().unwrap();
    // For a transport stream it names each one twice.
    let mut kinds: Vec<_> = probe("stream=codec_type").split(' ').map(String::from).collect();
    kinds.sort();
    kinds.dedup();
    (kinds.join(" "), seconds.round() as u32)
}

#[test]
fn saves_files_and_streams() {
    let folder = std::env::temp_dir().join(format!("lean-direct-{}", std::process::id()));
    let web = folder.join("web");
    std::fs::create_dir_all(&web).unwrap();
    ffmpeg(&web, "-f lavfi -i testsrc=d=6:s=640x360 -f lavfi -i sine=d=6 -c:v libx264 -g 25 -pix_fmt yuv420p -c:a aac clip.mp4");
    std::fs::write(web.join("key"), b"0123456789abcdef").unwrap();
    std::fs::write(web.join("key.txt"), "key\nkey\n").unwrap();
    ffmpeg(&web, "-i clip.mp4 -c copy -hls_time 1 -hls_list_size 0 -hls_key_info_file key.txt secret.m3u8");
    ffmpeg(&web, "-i clip.mp4 -an -c copy -hls_time 1 -hls_list_size 0 -hls_segment_type fmp4 -hls_flags single_file picture.m3u8");
    ffmpeg(&web, "-i clip.mp4 -vn -c copy -hls_time 1 -hls_list_size 0 -hls_segment_type fmp4 -hls_flags single_file sound.m3u8");
    let main = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"s\",URI=\"sound.m3u8\"\n\
        #EXT-X-STREAM-INF:BANDWIDTH=1,RESOLUTION=640x360,AUDIO=\"s\"\npicture.m3u8\n";
    std::fs::write(web.join("main.m3u8"), main).unwrap();
    std::fs::write(web.join("page.html"), "<p>Not a video").unwrap();

    let stop = AtomicBool::new(false);
    let save = |media: &[String], takes_ts| -> Result<Saved, String> {
        let page = PageVideo {
            url: "http://page.example/".into(),
            media: media.to_vec(),
            agent: "test browser".into(),
            ..Default::default()
        };
        let last = std::cell::Cell::new(0.0);
        let direct = Direct { agent: ureq::Agent::new_with_defaults(), page: &page, quality: DownloadQuality::P1080, takes_ts, stop: &stop };
        let out = folder.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let saved = direct.save(&out, &|percent| {
            assert!(percent >= last.replace(percent) && percent <= 100.0);
        })?;
        assert_eq!(last.get(), 100.0);
        Ok(saved)
    };

    for ranges in [true, false] {
        let site = serve(web.clone(), ranges);
        let at = |name: &str| format!("{site}/{name}");

        let saved = save(&[at("clip.mp4")], false).unwrap();
        assert_eq!(std::fs::read(&saved.video).unwrap(), std::fs::read(web.join("clip.mp4")).unwrap());

        // The first address may not be the video.
        let saved = save(&[at("page.html"), at("secret.m3u8")], true).unwrap();
        assert_eq!(saved.video.extension().unwrap(), "ts");
        assert_eq!((look(&saved.video), saved.audio), (("audio video".into(), 6), None));
        assert!(save(&[at("secret.m3u8")], false).unwrap_err().contains("on a computer"));

        let saved = save(&[at("main.m3u8")], false).unwrap();
        assert_eq!(look(&saved.video), ("video".into(), 6));
        assert_eq!(look(&saved.audio.unwrap()), ("audio".into(), 6));
    }

    let site = serve(web.clone(), false);
    assert_eq!(save(&[format!("{site}/page.html")], true).unwrap_err(), "No video that can be saved was found on this page.");
    assert!(save(&[], true).unwrap_err().contains("on a computer"));
    assert!(save(&["https://www.youtube.com/video.mp4".into()], true).unwrap_err().contains("YouTube"));
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(save(&[format!("{site}/clip.mp4")], true).unwrap_err(), "Cancelled");
    std::fs::remove_dir_all(folder).unwrap();
}
