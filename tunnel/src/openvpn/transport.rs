//! OpenVPN's packets on the network: one per datagram over UDP, or with their length in front
//! over TCP.

use crate::link::{bind_udp, resolve};
use lean_browser_core::openvpn::Remote;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::task::{ready, Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpStream, UdpSocket};

const MAX_PACKET: usize = 65_535;
/// Packets are dropped while this much is waiting to be sent.
const MAX_WAITING: usize = 512 * 1024;

pub enum Transport {
    Udp {
        socket: UdpSocket,
        server: SocketAddr,
        buffer: Vec<u8>,
    },
    Tcp {
        stream: TcpStream,
        input: Vec<u8>,
        output: Vec<u8>,
    },
}

impl Transport {
    pub async fn open(remote: &Remote) -> Result<Self, String> {
        // Addresses in a file may or may not have brackets.
        let host = remote.host.trim_matches(['[', ']']);
        let server = match host.parse() {
            Ok(addr) => SocketAddr::new(addr, remote.port),
            Err(_) => resolve(&remote.to_string()).await?,
        };
        if remote.tcp {
            let stream = TcpStream::connect(server)
                .await
                .map_err(|e| format!("Could not reach the server {remote}: {e}"))?;
            let _ = stream.set_nodelay(true);
            return Ok(Self::Tcp {
                stream,
                input: Vec::new(),
                output: Vec::new(),
            });
        }
        let socket = connected(server).map_err(|e| format!("Could not open a socket: {e}"))?;
        socket
            .writable()
            .await
            .map_err(|e| format!("Could not use the network: {e}"))?;
        Ok(Self::Udp {
            socket,
            server,
            buffer: vec![0; MAX_PACKET],
        })
    }

    /// Opens a new socket to the same server. Returns false if that needs a new session.
    pub fn rebind(&mut self) -> bool {
        match self {
            Self::Udp { socket, server, .. } => connected(*server).is_ok_and(|new| {
                *socket = new;
                true
            }),
            Self::Tcp { .. } => false,
        }
    }

    pub fn poll_receive(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<Vec<u8>>> {
        match self {
            Self::Udp { socket, buffer, .. } => loop {
                let mut buffer = ReadBuf::new(buffer);
                match ready!(socket.poll_recv(cx, &mut buffer)) {
                    Ok(()) => return Poll::Ready(Ok(buffer.filled().to_vec())),
                    // Such as "port unreachable" for an earlier packet. The timers will retry.
                    Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {}
                    Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
                    Err(e) => return Poll::Ready(Err(e)),
                }
            },
            Self::Tcp { stream, input, .. } => loop {
                if let Some((head, rest)) = input.split_at_checked(2) {
                    let length = usize::from(u16::from_be_bytes([head[0], head[1]]));
                    if let Some(packet) = rest.get(..length) {
                        let packet = packet.to_vec();
                        input.drain(..2 + length);
                        return Poll::Ready(Ok(packet));
                    }
                }
                let mut chunk = [0; 16 * 1024];
                let mut buffer = ReadBuf::new(&mut chunk);
                ready!(Pin::new(&mut *stream).poll_read(cx, &mut buffer))?;
                if buffer.filled().is_empty() {
                    return Poll::Ready(Err(io::ErrorKind::UnexpectedEof.into()));
                }
                input.extend(buffer.filled());
            },
        }
    }

    /// Sends a packet, or drops it if there is no room.
    pub fn send(&mut self, packet: &[u8]) {
        match self {
            Self::Udp { socket, .. } => {
                let _ = socket.try_send(packet);
            }
            Self::Tcp { stream, output, .. } => {
                if output.len() < MAX_WAITING {
                    output.extend((packet.len() as u16).to_be_bytes());
                    output.extend(packet);
                }
                if let Ok(sent) = stream.try_write(output) {
                    output.drain(..sent);
                }
            }
        }
    }

    /// Sends what is waiting, and asks to be woken once there is room for the rest.
    pub fn flush(&mut self, cx: &mut Context<'_>) {
        if let Self::Tcp { stream, output, .. } = self {
            while !output.is_empty() {
                // An error also shows up when receiving.
                let Poll::Ready(Ok(sent)) = Pin::new(&mut *stream).poll_write(cx, output) else {
                    break;
                };
                output.drain(..sent);
            }
        }
    }
}

fn connected(server: SocketAddr) -> io::Result<UdpSocket> {
    let socket = bind_udp(server)?;
    socket2::SockRef::from(&socket).connect(&server.into())?;
    Ok(socket)
}
