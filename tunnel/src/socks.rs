//! The local SOCKS5 proxy (RFC 1928) that the web views connect to. The same port also speaks
//! HTTP CONNECT, for the video downloader.

use crate::engine::Command;
use crate::link::Network;
use smoltcp::wire::DnsQueryType;
use std::io::{self, ErrorKind};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Notify};
use tokio::time::timeout;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

const MAX_HTTP_HEAD: usize = 16 * 1024;

const VERSION: u8 = 5;
const SUCCEEDED: u8 = 0;
const NOT_ALLOWED: u8 = 2;
const HOST_UNREACHABLE: u8 = 4;
const COMMAND_NOT_SUPPORTED: u8 = 7;

/// Opens the port, waiting a moment for an earlier tunnel that is still letting go of it.
pub async fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    for _ in 0..20 {
        if let Ok(listener) = bind(addr) {
            return Ok(listener);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bind(addr)
}

fn bind(addr: SocketAddr) -> io::Result<TcpListener> {
    let socket = tokio::net::TcpSocket::new_v4()?;
    // Lets the same port be opened again. On Windows it would let another app take it.
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(addr)?;
    socket.listen(256)
}

/// Accepts connections until the task is aborted. The web views only know this port, so a lost
/// listener is replaced on the same one.
pub async fn serve(mut listener: TcpListener, dialer: Dialer, rebind: Arc<Notify>) {
    let Ok(addr) = listener.local_addr() else {
        return;
    };
    loop {
        tokio::select! {
            accepted = listener.accept() => if let Ok((stream, _)) = accepted {
                let dialer = dialer.clone();
                tokio::spawn(async move { let _ = handle(stream, dialer).await; });
                continue;
            },
            _ = rebind.notified() => {}
        }
        drop(listener);
        listener = loop {
            if let Ok(listener) = listen(addr).await {
                break listener;
            }
        };
    }
}

/// Opens connections inside the tunnel.
#[derive(Clone)]
pub struct Dialer {
    commands: mpsc::Sender<Command>,
    network: Arc<RwLock<Network>>,
}

impl Dialer {
    pub fn new(commands: mpsc::Sender<Command>, network: Arc<RwLock<Network>>) -> Self {
        Self { commands, network }
    }

    /// Whether the server gave this client an IPv4 and an IPv6 address.
    fn versions(&self) -> (bool, bool) {
        let network = self.network.read().unwrap();
        let has = |v4| network.addresses.iter().any(|a| a.addr.is_ipv4() == v4);
        (has(true), has(false))
    }

    fn usable(&self, addr: IpAddr) -> bool {
        let (ipv4, ipv6) = self.versions();
        let has_address = if addr.is_ipv4() { ipv4 } else { ipv6 };
        let network = self.network.read().unwrap();
        has_address && network.allowed.iter().any(|net| net.contains(addr))
    }

    async fn dial(&self, host: Host, port: u16) -> Result<DuplexStream, u8> {
        let addrs = match host {
            Host::Addr(addr) => vec![addr],
            Host::Name(name) => self.resolve(&name).await,
        };
        if addrs.is_empty() {
            return Err(HOST_UNREACHABLE);
        }
        // Addresses that the server does not route are refused. Going around the tunnel for
        // them would show the site the user's own address.
        let usable = addrs.into_iter().filter(|addr| self.usable(*addr));
        let mut error = NOT_ALLOWED;
        for addr in usable {
            let (reply, stream) = oneshot::channel();
            let command = Command::Connect(SocketAddr::new(addr, port), reply);
            if self.commands.send(command).await.is_err() {
                return Err(HOST_UNREACHABLE);
            }
            match stream.await {
                Ok(stream) => return Ok(stream),
                Err(_) => error = HOST_UNREACHABLE,
            }
        }
        Err(error)
    }

    async fn resolve(&self, name: &str) -> Vec<IpAddr> {
        let (ipv4, ipv6) = self.versions();
        for (enabled, kind) in [(ipv4, DnsQueryType::A), (ipv6, DnsQueryType::Aaaa)] {
            if !enabled {
                continue;
            }
            let (reply, addrs) = oneshot::channel();
            let command = Command::Resolve(name.to_string(), kind, reply);
            if self.commands.send(command).await.is_err() {
                break;
            }
            match addrs.await {
                Ok(addrs) if !addrs.is_empty() => return addrs,
                _ => {}
            }
        }
        Vec::new()
    }
}

enum Host {
    Addr(IpAddr),
    Name(String),
}

async fn handle(mut client: TcpStream, dialer: Dialer) -> io::Result<()> {
    client.set_nodelay(true)?;
    let version = client.read_u8().await?;
    if version != VERSION {
        return handle_http(client, version, dialer).await;
    }

    // Greeting: the login methods on offer. Answer with "no login".
    let methods = client.read_u8().await?;
    client.read_exact(&mut vec![0; methods.into()]).await?;
    client.write_all(&[VERSION, 0]).await?;

    // Request: version, command, reserved, address type, address, port.
    let mut head = [0; 4];
    client.read_exact(&mut head).await?;
    let host = match head[3] {
        1 => Host::Addr(Ipv4Addr::from(client.read_u32().await?).into()),
        4 => Host::Addr(Ipv6Addr::from(client.read_u128().await?).into()),
        3 => {
            let mut name = vec![0; client.read_u8().await?.into()];
            client.read_exact(&mut name).await?;
            let name = String::from_utf8(name).map_err(|_| ErrorKind::InvalidData)?;
            // Some clients send plain addresses as names.
            name.parse().map_or(Host::Name(name), Host::Addr)
        }
        _ => return Err(ErrorKind::InvalidData.into()),
    };
    let port = client.read_u16().await?;
    if head[1] != 1 {
        return answer(&mut client, COMMAND_NOT_SUPPORTED).await;
    }

    match timeout(CONNECT_TIMEOUT, dialer.dial(host, port)).await {
        Ok(Ok(mut site)) => {
            answer(&mut client, SUCCEEDED).await?;
            tokio::io::copy_bidirectional(&mut client, &mut site).await?;
            Ok(())
        }
        Ok(Err(code)) => answer(&mut client, code).await,
        Err(_) => answer(&mut client, HOST_UNREACHABLE).await,
    }
}

async fn answer(client: &mut TcpStream, code: u8) -> io::Result<()> {
    client
        .write_all(&[VERSION, code, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
}

/// The same for programs without SOCKS support, such as ffmpeg, using HTTP's CONNECT method. It
/// covers https only: plain http is refused, so that it does not go around the tunnel unnoticed.
async fn handle_http(mut client: TcpStream, first: u8, dialer: Dialer) -> io::Result<()> {
    let mut head = vec![first];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > MAX_HTTP_HEAD {
            return Err(ErrorKind::InvalidData.into());
        }
        head.push(client.read_u8().await?);
    }
    let head = String::from_utf8(head).map_err(|_| ErrorKind::InvalidData)?;
    let mut words = head.split(' ');
    let target = match words.next() {
        Some("CONNECT") => words.next().and_then(|t| t.rsplit_once(':')),
        _ => None,
    };
    let Some((host, port)) = target.and_then(|(h, p)| Some((h, p.parse().ok()?))) else {
        return client
            .write_all(b"HTTP/1.1 501 Not Implemented\r\nContent-Length: 0\r\n\r\n")
            .await;
    };
    let host = host.trim_matches(['[', ']']);
    let host = host
        .parse()
        .map_or_else(|_| Host::Name(host.to_string()), Host::Addr);
    match timeout(CONNECT_TIMEOUT, dialer.dial(host, port)).await {
        Ok(Ok(mut site)) => {
            client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await?;
            tokio::io::copy_bidirectional(&mut client, &mut site).await?;
            Ok(())
        }
        _ => {
            client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await
        }
    }
}
