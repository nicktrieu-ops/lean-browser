//! Runs the tunnel against wireguard-go, an independent implementation (see tests/wgserver).
//! Needs the server's binary: `WGSERVER=/path/to/wgserver cargo test -p lean-browser-tunnel`.

mod common;

use common::{carry_traffic, dial, request};
use lean_browser_core::VpnProfile;
use lean_browser_tunnel::Tunnel;
use std::process::Stdio;
use std::time::Duration;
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
    Tunnel::start(&VpnProfile::parse("test", config).unwrap(), 0).await
}

#[tokio::test(flavor = "multi_thread")]
async fn carries_traffic() {
    let server = start_server(51831).await;
    let tunnel = connect(&server.config).await.unwrap();
    assert!(tunnel.is_up());
    assert_eq!(request(&tunnel, "GET /ip", b"").await, b"10.9.0.2");

    carry_traffic(&tunnel, 50_000_000).await;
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
