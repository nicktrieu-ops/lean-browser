//! What the tests of both kinds of VPN share: connections through the tunnel to the pages that
//! the test servers offer.

use lean_browser_tunnel::Tunnel;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Opens a connection through the proxy. The error is the SOCKS reply code.
pub async fn dial(tunnel: &Tunnel, host: &str) -> Result<TcpStream, u8> {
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

pub async fn request(tunnel: &Tunnel, head: &str, body: &[u8]) -> Vec<u8> {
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

/// Checks big and many transfers, and prints how fast they are.
pub async fn carry_traffic(tunnel: &Tunnel, size: usize) {
    let started = Instant::now();
    let data = request(tunnel, &format!("GET /bytes?n={size}"), b"").await;
    println!(
        "download: {:.0} Mbit/s",
        size as f64 * 8e-6 / started.elapsed().as_secs_f64()
    );
    assert_eq!(data.len(), size);
    assert!(data
        .chunks(64 * 1024)
        .all(|block| block.iter().enumerate().all(|(i, b)| *b == (i % 251) as u8)));

    let started = Instant::now();
    let answer = request(tunnel, "POST /upload", &vec![7; 10_000_000]).await;
    println!(
        "upload: {:.0} Mbit/s",
        80.0 / started.elapsed().as_secs_f64()
    );
    assert_eq!(answer, b"10000000");

    let started = Instant::now();
    let requests = (0..100).map(|_| request(tunnel, "GET /bytes?n=100000", b""));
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
