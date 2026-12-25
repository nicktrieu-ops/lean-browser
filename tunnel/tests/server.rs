//! Runs the tunnel against wireguard-go, an independent implementation (see tests/wgserver).
//! Needs the server's binary: `WGSERVER=/path/to/wgserver cargo test -p lean-browser-tunnel`.

use lean_browser_core::vpn::parse_wireguard_config;
use lean_browser_tunnel::Tunnel;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::time::timeout;

struct Server {
    child: Child,
    config: String,
}

async fn start_server(port: u16) -> Server {
    let binary = std::env::var("WGSERVER").expect("WGSERVER must be the path of the test server");
    let conf = std::env::temp_dir().join(format!("lean-wg-{port}.conf"));
    let mut child = Command::new(binary)
        .arg("-port")
        .arg(port.to_string())
        .arg("-conf")
        .arg(&conf)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert_eq!(lines.next_line().await.unwrap().as_deref(), Some("READY"));
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    let config = std::fs::read_to_string(conf).unwrap();
    Server { child, config }
}

async fn connect(config: &str) -> Result<Tunnel, String> {
    Tunnel::start(&parse_wireguard_config("test", config).unwrap(), 0).await
}

/// Opens a connection through the proxy. The error is the SOCKS reply code.
async fn dial(tunnel: &Tunnel, host: &str) -> Result<TcpStream, u8> {
    let mut stream = TcpStream::connect(tunnel.proxy()).await.map_err(|_| 0)?;
    let mut request = vec![5, 1, 0, 5, 1, 0, 3, host.len() as u8];
    request.extend(host.as_bytes());
    request.extend(80u16.to_be_bytes());
    stream.write_all(&request).await.unwrap();
    let mut reply = [0; 12];
    stream.read_exact(&mut reply).await.unwrap();
    match reply[3] {
        0 => Ok(stream),
        code => Err(code),
    }
}

async fn request(tunnel: &Tunnel, head: &str, body: &[u8]) -> Vec<u8> {
    let mut stream = dial(tunnel, "lean.vpn").await.expect("proxy refused");
    let head = format!("{head} HTTP/1.1\r\nHost: lean.vpn\r\nConnection: close\r\n");
    let length = format!("Content-Length: {}\r\n\r\n", body.len());
    stream.write_all((head + &length).as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let start = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    assert!(response.starts_with(b"HTTP/1.1 200"));
    response.split_off(start)
}

#[tokio::test(flavor = "multi_thread")]
async fn carries_traffic() {
    let server = start_server(51831).await;
    let tunnel = connect(&server.config).await.unwrap();
    assert!(tunnel.is_up());
    assert_eq!(request(&tunnel, "GET /ip", b"").await, b"10.9.0.2");

    let size = 50_000_000;
    let started = Instant::now();
    let data = request(&tunnel, &format!("GET /bytes?n={size}"), b"").await;
    println!(
        "download: {:.0} Mbit/s",
        size as f64 * 8e-6 / started.elapsed().as_secs_f64()
    );
    assert_eq!(data.len(), size);
    assert!(data
        .chunks(64 * 1024)
        .all(|block| block.iter().enumerate().all(|(i, b)| *b == (i % 251) as u8)));

    let started = Instant::now();
    let answer = request(&tunnel, "POST /upload", &vec![7; 10_000_000]).await;
    println!(
        "upload: {:.0} Mbit/s",
        80.0 / started.elapsed().as_secs_f64()
    );
    assert_eq!(answer, b"10000000");

    let started = Instant::now();
    let requests = (0..100).map(|_| request(&tunnel, "GET /bytes?n=100000", b""));
    for data in join_all(requests).await {
        assert_eq!(data.len(), 100_000);
    }
    println!("100 at once: {:.1} s", started.elapsed().as_secs_f64());
}

async fn join_all<F: std::future::Future>(futures: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut futures: Vec<_> = futures.map(|f| (Box::pin(f), None)).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (future, output) in &mut futures {
            if output.is_none() {
                match future.as_mut().poll(cx) {
                    std::task::Poll::Ready(value) => *output = Some(value),
                    std::task::Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    futures
        .into_iter()
        .filter_map(|(_, output)| output)
        .collect()
}

#[tokio::test]
async fn refuses_what_the_server_does_not_route() {
    let server = start_server(51832).await;
    let tunnel = connect(&server.config).await.unwrap();
    assert_eq!(dial(&tunnel, "127.0.0.1").await.unwrap_err(), 2);
    assert_eq!(dial(&tunnel, "1.1.1.1").await.unwrap_err(), 2);
    assert_eq!(dial(&tunnel, "elsewhere.example").await.unwrap_err(), 4);
}

#[tokio::test]
async fn reports_a_server_that_does_not_answer() {
    let server = start_server(51833).await;
    // Another client's key, which the server does not know.
    let line = server
        .config
        .lines()
        .find(|l| l.starts_with("PrivateKey"))
        .unwrap();
    let stranger = server
        .config
        .replace(line, &format!("PrivateKey = {}=", "A".repeat(43)));
    assert!(connect(&stranger)
        .await
        .is_err_and(|e| e.contains("did not answer")));
}

#[tokio::test]
async fn loads_nothing_while_the_server_is_gone_and_recovers() {
    let mut server = start_server(51834).await;
    let tunnel = connect(&server.config).await.unwrap();
    server.child.kill().await.unwrap();
    let blocked = timeout(Duration::from_secs(4), dial(&tunnel, "lean.vpn")).await;
    assert!(!matches!(blocked, Ok(Ok(_))));

    let _server = start_server(51834).await;
    tunnel.wake().await;
    let answer = timeout(Duration::from_secs(30), request(&tunnel, "GET /ip", b"")).await;
    assert_eq!(answer.unwrap(), b"10.9.0.2");
}

#[tokio::test]
async fn speaks_http_connect() {
    let server = start_server(51836).await;
    let tunnel = connect(&server.config).await.unwrap();
    for (request, answer) in [
        ("CONNECT lean.vpn:80 HTTP/1.1", "HTTP/1.1 200"),
        ("CONNECT 1.1.1.1:443 HTTP/1.1", "HTTP/1.1 502"),
        ("GET http://lean.vpn/ip HTTP/1.1", "HTTP/1.1 501"),
    ] {
        let mut stream = TcpStream::connect(tunnel.proxy()).await.unwrap();
        let request = format!("{request}\r\nHost: lean.vpn\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut reply = [0; 12];
        stream.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply, answer.as_bytes());
    }
}

#[tokio::test]
async fn closes_the_proxy_when_dropped() {
    let server = start_server(51835).await;
    let tunnel = connect(&server.config).await.unwrap();
    let proxy = tunnel.proxy();
    drop(tunnel);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(TcpStream::connect(proxy).await.is_err());
}
