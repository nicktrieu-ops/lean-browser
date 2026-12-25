//! Runs only the tunnel: `cargo run -p lean-browser-tunnel --example proxy client.conf` (or .ovpn), then for
//! example `curl --proxy socks5h://127.0.0.1:PORT https://example.com`.

use lean_browser_core::VpnProfile;
use lean_browser_tunnel::Tunnel;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    let path = std::env::args()
        .nth(1)
        .ok_or("Usage: proxy client.conf|client.ovpn")?;
    let config = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let tunnel = Tunnel::start(&VpnProfile::parse("proxy", &config)?, 0).await?;
    println!("{}", tunnel.proxy());
    std::future::pending().await
}
