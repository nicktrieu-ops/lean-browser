//! A VPN tunnel that lives inside the app, for WireGuard and OpenVPN servers.
//!
//! The web views are pointed at a SOCKS5 proxy on this machine. Its connections and DNS lookups are
//! made by a small TCP/IP stack (smoltcp) whose packets go to the VPN server.
//! Nothing is installed in the system, so no admin rights are needed, and only LeanBrowser's pages
//! use the tunnel. There is no way around it either: when the server is gone, pages do not load.

mod engine;
mod link;
mod openvpn;
mod socks;
mod wireguard;

use engine::{Command, Engine};
use lean_browser_core::VpnProfile;
use link::{Link, Network};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Notify};
use tokio::task::JoinHandle;

/// Finds mistakes in a profile that show without connecting, such as an unreadable key.
pub fn check(profile: &VpnProfile) -> Result<(), String> {
    match profile {
        VpnProfile::WireGuard(_) => Ok(()),
        VpnProfile::OpenVpn(profile) => openvpn::check(profile),
    }
}

/// A running tunnel. Dropping it closes the proxy and every connection through it.
pub struct Tunnel {
    proxy: SocketAddr,
    up: Arc<AtomicBool>,
    error: Arc<OnceLock<String>>,
    network: Arc<RwLock<Network>>,
    commands: mpsc::Sender<Command>,
    rebind: Arc<Notify>,
    tasks: [JoinHandle<()>; 2],
}

/// A session with a server that nothing uses yet, so another tunnel can still be running.
pub struct Connected(Link, Network);

impl Connected {
    /// Returns once the server has answered. Must run inside a Tokio runtime.
    pub async fn to(profile: &VpnProfile) -> Result<Self, String> {
        let (link, network) = Link::connect(profile).await?;
        Ok(Self(link, network))
    }
}

impl Tunnel {
    /// Connects to the server and returns once it has answered. Must run inside a Tokio runtime.
    /// `port` is the local port for the proxy, 0 for any.
    pub async fn start(profile: &VpnProfile, port: u16) -> Result<Self, String> {
        Self::serve(Connected::to(profile).await?, port).await
    }

    /// Opens the proxy on `port`, which no other tunnel may have in use.
    pub async fn serve(connected: Connected, port: u16) -> Result<Self, String> {
        let Connected(link, network) = connected;
        let network = Arc::new(RwLock::new(network));
        let up = Arc::new(AtomicBool::new(true));
        let error = Arc::new(OnceLock::new());
        let (commands, command_rx) = mpsc::channel(64);
        let engine = Engine::new(link, network.clone(), command_rx, up.clone(), error.clone());
        let listener = socks::listen(SocketAddr::from(([127, 0, 0, 1], port)))
            .await
            .map_err(|e| format!("Could not start the local proxy: {e}"))?;
        let proxy = listener.local_addr().map_err(|e| e.to_string())?;
        let rebind = Arc::new(Notify::new());
        let dialer = socks::Dialer::new(commands.clone(), network.clone());
        Ok(Self {
            proxy,
            up,
            error,
            network,
            commands,
            rebind: rebind.clone(),
            tasks: [
                tokio::spawn(engine.run()),
                tokio::spawn(socks::serve(listener, dialer, rebind)),
            ],
        })
    }

    /// Address of the SOCKS5 proxy that leads into the tunnel.
    pub fn proxy(&self) -> SocketAddr {
        self.proxy
    }

    /// Address of the server in use.
    pub fn server(&self) -> String {
        self.network.read().unwrap().server.clone()
    }

    /// Whether the server is answering.
    pub fn is_up(&self) -> bool {
        self.up.load(Ordering::Relaxed)
    }

    /// Why the server turned this client away after it was connected. The tunnel does not come back
    /// after that, but still keeps pages from going around it.
    pub fn error(&self) -> Option<&str> {
        self.error.get().map(String::as_str)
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
