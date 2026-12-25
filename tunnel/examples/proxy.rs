//! Runs only the tunnel: `cargo run -p lean-browser-tunnel --example proxy client.conf`, then for
//! example `curl --proxy socks5h://127.0.0.1:PORT https://example.com`.

use lean_browser_core::vpn::parse_wireguard_config;
use lean_browser_tunnel::Tunnel;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    let path = std::env::args().nth(1).ok_or("Usage: proxy client.conf")?;
    let config = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let tunnel = Tunnel::start(&parse_wireguard_config("proxy", &config)?, 0).await?;
    println!("{}", tunnel.proxy());
    std::future::pending().await
}
