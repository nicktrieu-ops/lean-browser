//! A WireGuard tunnel that lives inside the app.
//!
//! The web views are pointed at a SOCKS5 proxy on this machine. Its connections and DNS lookups are
//! made by a small TCP/IP stack (smoltcp) whose packets go to the WireGuard server (boringtun).
//! Nothing is installed in the system, so no admin rights are needed, and only LeanBrowser's pages
//! use the tunnel. There is no way around it either: when the server is gone, pages do not load.

mod engine;
mod socks;

use engine::{Command, Engine};
use lean_browser_core::WireGuardProfile;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, Notify};
use tokio::task::JoinHandle;

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// A running tunnel. Dropping it closes the proxy and every connection through it.
pub struct Tunnel {
    proxy: SocketAddr,
    up: Arc<AtomicBool>,
    commands: mpsc::Sender<Command>,
    rebind: Arc<Notify>,
    tasks: [JoinHandle<()>; 2],
}

impl Tunnel {
    /// Connects to the server and returns once it has answered. Must run inside a Tokio runtime.
    /// `port` is the local port for the proxy, 0 for any.
    pub async fn start(profile: &WireGuardProfile, port: u16) -> Result<Self, String> {
        let endpoint = resolve_endpoint(&profile.endpoint).await?;
        let up = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = oneshot::channel();
        let (commands, command_rx) = mpsc::channel(64);
        let engine = Engine::new(profile, endpoint, command_rx, up.clone(), ready_tx).await?;
        let listener = socks::listen(SocketAddr::from(([127, 0, 0, 1], port)))
            .await
            .map_err(|e| format!("Could not start the local proxy: {e}"))?;
        let proxy = listener.local_addr().map_err(|e| e.to_string())?;
        let rebind = Arc::new(Notify::new());
        let dialer = socks::Dialer::new(commands.clone(), profile);
        let tunnel = Self {
            proxy,
            up,
            commands,
            rebind: rebind.clone(),
            tasks: [
                tokio::spawn(engine.run()),
                tokio::spawn(socks::serve(listener, dialer, rebind)),
            ],
        };

        // On failure this drops, and so stops, the tunnel.
        match tokio::time::timeout(HANDSHAKE_TIMEOUT, ready_rx).await {
            Ok(Ok(())) => Ok(tunnel),
            _ => Err(format!(
                "The server at {} did not answer. Check the config, and that this network allows WireGuard.",
                profile.endpoint
            )),
        }
    }

    /// Address of the SOCKS5 proxy that leads into the tunnel.
    pub fn proxy(&self) -> SocketAddr {
        self.proxy
    }

    /// Whether the server is answering.
    pub fn is_up(&self) -> bool {
        self.up.load(Ordering::Relaxed)
    }

    /// Recovers after a network change, or after the app was in the background, where phones may
    /// close its sockets.
    pub async fn wake(&self) {
        let _ = self.commands.send(Command::Rebind).await;
        if TcpStream::connect(self.proxy).await.is_err() {
            self.rebind.notify_one();
        }
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

async fn resolve_endpoint(endpoint: &str) -> Result<SocketAddr, String> {
    let addrs: Vec<_> = tokio::net::lookup_host(endpoint)
        .await
        .map_err(|e| format!("Could not find the server {endpoint}: {e}"))?
        .collect();
    addrs
        .iter()
        .find(|a| a.is_ipv4())
        .or(addrs.first())
        .copied()
        .ok_or_else(|| format!("Could not find the server {endpoint}"))
}
