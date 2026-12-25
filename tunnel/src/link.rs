//! The session with the VPN server, whichever kind it is.

use crate::openvpn::OpenVpn;
use crate::wireguard::WireGuard;
use lean_browser_core::{IpNet, VpnProfile};
use socket2::{Domain, Socket, Type};
use std::collections::VecDeque;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::task::Context;
use tokio::net::UdpSocket;

/// Small enough for every network, including mobile ones that drop larger packets.
pub const DEFAULT_MTU: usize = 1280;
const UDP_BUFFER: usize = 4 * 1024 * 1024;

/// How to use the network behind the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    /// Address of the server that leads there.
    pub server: String,
    pub addresses: Vec<IpNet>,
    pub dns: Vec<IpAddr>,
    /// The addresses that can be reached through the server.
    pub allowed: Vec<IpNet>,
    pub mtu: usize,
}

pub enum Link {
    WireGuard(Box<WireGuard>),
    OpenVpn(Box<OpenVpn>),
}

impl Link {
    /// Returns once the server has answered and accepted this client.
    pub async fn connect(profile: &VpnProfile) -> Result<(Self, Network), String> {
        match profile {
            VpnProfile::WireGuard(profile) => {
                let (link, network) = WireGuard::connect(profile).await?;
                Ok((Self::WireGuard(Box::new(link)), network))
            }
            VpnProfile::OpenVpn(profile) => {
                let (link, network) = OpenVpn::connect(profile).await?;
                Ok((Self::OpenVpn(Box::new(link)), network))
            }
        }
    }

    /// Takes in what has arrived. Returns the network if it may have changed.
    pub fn poll(
        &mut self,
        cx: &mut Context<'_>,
        received: &mut VecDeque<Vec<u8>>,
    ) -> Option<Network> {
        match self {
            Self::WireGuard(link) => {
                link.receive(cx, received);
                None
            }
            Self::OpenVpn(link) => link.poll(cx, received),
        }
    }

    /// Called a few times per second.
    pub fn tick(&mut self) {
        match self {
            Self::WireGuard(link) => link.tick(),
            Self::OpenVpn(link) => link.tick(),
        }
    }

    /// Sends an IP packet, or drops it if that is not possible right now. TCP sends it again.
    pub fn send(&mut self, packet: Vec<u8>) {
        match self {
            Self::WireGuard(link) => link.send(&packet),
            Self::OpenVpn(link) => link.send(packet),
        }
    }

    pub fn flush(&mut self, cx: &mut Context<'_>) {
        if let Self::OpenVpn(link) = self {
            link.flush(cx);
        }
    }

    pub fn is_up(&self) -> bool {
        match self {
            Self::WireGuard(link) => link.is_up(),
            Self::OpenVpn(link) => link.is_up(),
        }
    }

    /// Why the link has given up, if it has. It stays that way.
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::WireGuard(_) => None,
            Self::OpenVpn(link) => link.error(),
        }
    }

    /// Replaces sockets that the system may have closed.
    pub fn rebind(&mut self) {
        match self {
            Self::WireGuard(link) => link.rebind(),
            Self::OpenVpn(link) => link.rebind(),
        }
    }
}

pub async fn resolve(endpoint: &str) -> Result<SocketAddr, String> {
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

pub fn bind_udp(endpoint: SocketAddr) -> io::Result<UdpSocket> {
    let any: SocketAddr = if endpoint.is_ipv4() {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    } else {
        (Ipv6Addr::UNSPECIFIED, 0).into()
    };
    let socket = Socket::new(Domain::for_address(any), Type::DGRAM, None)?;
    // Many downloads at once arrive in bursts. The system may allow less, which still works.
    let _ = socket.set_recv_buffer_size(UDP_BUFFER);
    let _ = socket.set_send_buffer_size(UDP_BUFFER);
    socket.set_nonblocking(true)?;
    socket.bind(&any.into())?;
    UdpSocket::from_std(socket.into())
}
