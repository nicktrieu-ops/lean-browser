//! Gets the real tools and saves real videos from a web server in this test. It needs the internet:
//!
//!   DOWNLOAD_TEST=1 cargo test -p lean-browser-downloads

use lean_browser_core::downloader::{attempts_for_page, Attempt};
use lean_browser_core::{DownloadManager, DownloadQuality, PageVideo};
use lean_browser_downloads::{Running, Tools, Update};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

fn serve(folder: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
            let request = lines.next().unwrap_or_default();
            while lines.next().is_some_and(|line| !line.is_empty()) {}
            let name = request.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
            let kind = match name.rsplit('.').next() {
                Some("mp4") => "video/mp4",
                Some("m3u8") => "application/vnd.apple.mpegurl",
                Some("ts") => "video/mp2t",
                _ => "text/html",
            };
            let (status, body) = match std::fs::read(folder.join(&name)) {
                Ok(body) => ("200 OK", body),
                Err(_) => ("404 Not Found", Vec::new()),
            };
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            if !request.starts_with("HEAD") {
                let _ = stream.write_all(&body);
            }
        }
    });
    address
}

/// Networks that check encrypted traffic need their own certificate, from SSL_CERT_FILE.
fn tls() -> ureq::tls::TlsConfig {
    use ureq::tls::{parse_pem, PemItem, RootCerts, TlsConfig};
    let Some(pem) = std::env::var_os("SSL_CERT_FILE").and_then(|path| std::fs::read(path).ok()) else {
        return TlsConfig::default();
    };
    let certs = parse_pem(&pem).filter_map(|item| match item {
        Ok(PemItem::Certificate(cert)) => Some(cert),
        _ => None,
    });
    TlsConfig::builder().root_certs(RootCerts::from(certs)).build()
}

fn ffmpeg(tools: &Tools, folder: &Path, args: &str) {
    let done = Command::new(&tools.ffmpeg)
        .args(["-v", "error", "-y"])
        .args(args.split(' '))
        .current_dir(folder)
        .status()
        .unwrap();
    assert!(done.success(), "ffmpeg {args}: {done}");
}

#[test]
fn saves_videos() {
    if std::env::var_os("DOWNLOAD_TEST").is_none() {
        eprintln!("Skipped, because DOWNLOAD_TEST is not set");
        return;
    }
    let folder = std::env::temp_dir().join(format!("lean-downloads-{}", std::process::id()));
    let (web, out) = (folder.join("web"), folder.join("Saved videos"));
    std::fs::create_dir_all(&web).unwrap();
    std::fs::create_dir_all(&out).unwrap();

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls())
        .proxy(ureq::Proxy::try_from_env())
        .build()
        .into();
    let tools = Tools::get(&folder.join("tools"), &agent, &|_| {}).unwrap();
    // The second time, everything is there.
    Tools::get(&folder.join("tools"), &agent, &|_| panic!("downloaded again")).unwrap();
    let deno = Command::new(&tools.deno).arg("--version").output().unwrap();
    assert!(deno.status.success());

    ffmpeg(
        &tools,
        &web,
        "-f lavfi -i testsrc=d=6:s=640x360 -f lavfi -i sine=d=6 -c:v libx264 -pix_fmt yuv420p -c:a aac clip.mp4",
    );
    ffmpeg(&tools, &web, "-i clip.mp4 -c copy -hls_time 2 -hls_list_size 0 list.m3u8");
    std::fs::write(web.join("page.html"), "<title>Page</title><p>The player hides its video.").unwrap();
    let site = serve(web);

    let save = |attempts: &[Attempt], quality| {
        let job = DownloadManager::new().enqueue("page", "", out.clone(), quality).unwrap();
        let mut percent = 0.0;
        let result = Running::default().save(&tools, &job, attempts, &|| Ok(None), &mut |update| {
            if let Update::Percent(new) = update {
                percent = new;
            }
        });
        result.map(|file| {
            assert!(percent >= 90.0, "stopped at {percent}%");
            assert!(std::fs::metadata(&file).unwrap().len() > 10_000);
            file.file_name().unwrap().to_string_lossy().to_string()
        })
    };
    let mut page = PageVideo {
        url: format!("{site}/page.html"),
        title: "Tom & Jerry: 100% né".into(),
        ..Default::default()
    };

    page.media = vec![format!("{site}/clip.mp4")];
    let file = save(&attempts_for_page(&page).unwrap(), DownloadQuality::P720);
    assert_eq!(file.unwrap(), "Tom & Jerry 100% né [clip].mp4");

    page.media = vec![format!("{site}/list.m3u8")];
    let file = save(&attempts_for_page(&page).unwrap(), DownloadQuality::P1080);
    assert_eq!(file.unwrap(), "Tom & Jerry 100% né [list].mp4");

    let file = save(&attempts_for_page(&page).unwrap(), DownloadQuality::AudioOnly);
    assert_eq!(file.unwrap(), "Tom & Jerry 100% né [list].mp3");

    page.media.clear();
    let error = save(&attempts_for_page(&page).unwrap(), DownloadQuality::P720).unwrap_err();
    assert_eq!(error, "No video that can be saved was found on this page.");

    std::fs::remove_dir_all(folder).unwrap();
}
