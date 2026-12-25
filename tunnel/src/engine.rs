//! The WireGuard session and the TCP/IP stack on top of it, all driven by one task.

use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use lean_browser_core::WireGuardProfile;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::dns::{self, GetQueryResultError, QueryHandle};
use smoltcp::socket::tcp::{self, CongestionControl, State};
use smoltcp::time::Instant as StackInstant;
use smoltcp::wire::{DnsQueryType, HardwareAddress, IpAddress, IpCidr};
use socket2::{Domain, Socket, Type};
use std::collections::VecDeque;
use std::future::{poll_fn, Future};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Sleep;

/// Small enough for every network, including mobile ones that drop larger WireGuard packets.
const DEFAULT_MTU: usize = 1280;
const RECEIVE_BUFFER: usize = 512 * 1024;
const SEND_BUFFER: usize = 128 * 1024;
const UDP_BUFFER: usize = 4 * 1024 * 1024;
const PIPE_BUFFER: usize = 64 * 1024;
const MAX_PACKET: usize = 65_535;
/// How many packets to take in before giving the connections a turn.
const RECEIVE_BATCH: usize = 256;
const TICK: Duration = Duration::from_millis(250);
/// WireGuard sessions end after 180 seconds. Renewing earlier keeps an idle tunnel up.
const RENEW_AFTER: Duration = Duration::from_secs(120);
const DEAD_AFTER: Duration = Duration::from_secs(180);
/// A live server answers any data within 10 seconds, if only with an empty packet.
const SILENT_AFTER: Duration = Duration::from_secs(20);
const HANDSHAKE_RETRY: Duration = Duration::from_secs(5);

pub enum Command {
    Connect(SocketAddr, oneshot::Sender<DuplexStream>),
    Resolve(String, DnsQueryType, oneshot::Sender<Vec<IpAddr>>),
    Rebind,
}

struct Connection {
    handle: SocketHandle,
    port: u16,
    pipe: DuplexStream,
    /// Hands the other end of the pipe to the proxy once the site has accepted the connection.
    pending: Option<(oneshot::Sender<DuplexStream>, DuplexStream)>,
    /// The browser will not send any more.
    sent_all: bool,
    /// The site will not send any more, and the browser has been told.
    received_all: bool,
    /// Closed in the last round, so that round could still tell the site.
    dead: bool,
}

struct Query {
    handle: QueryHandle,
    reply: oneshot::Sender<Vec<IpAddr>>,
}

pub struct Engine {
    udp: UdpSocket,
    endpoint: SocketAddr,
    wireguard: Tunn,
    last_handshake_attempt: Instant,
    /// When the first data was sent that the server has not reacted to.
    unanswered_since: Option<Instant>,
    packets: PacketQueue,
    interface: Interface,
    sockets: SocketSet<'static>,
    dns: SocketHandle,
    connections: Vec<Connection>,
    queries: Vec<Query>,
    next_port: u16,
    commands: mpsc::Receiver<Command>,
    timer: Pin<Box<Sleep>>,
    last_tick: Instant,
    up: Arc<AtomicBool>,
    ready: Option<oneshot::Sender<()>>,
    /// Scratch space for encrypted and decrypted packets.
    input: Vec<u8>,
    output: Vec<u8>,
}

impl Engine {
    pub async fn new(
        profile: &WireGuardProfile,
        endpoint: SocketAddr,
        commands: mpsc::Receiver<Command>,
        up: Arc<AtomicBool>,
        ready: oneshot::Sender<()>,
    ) -> Result<Self, String> {
        let udp = bind_udp(endpoint).map_err(|e| format!("Could not open a socket: {e}"))?;
        let wireguard = Tunn::new(
            StaticSecret::from(profile.private_key),
            PublicKey::from(profile.public_key),
            profile.preshared_key,
            Some(
                profile
                    .persistent_keepalive
                    .filter(|s| *s > 0)
                    .unwrap_or(25),
            ),
            rand::random::<u32>() >> 8,
            None,
        );

        let mtu = profile.mtu.map_or(DEFAULT_MTU, usize::from);
        let mut packets = PacketQueue::new(mtu.clamp(1280, 9000));
        let mut config = Config::new(HardwareAddress::Ip);
        config.random_seed = rand::random();
        let mut interface = Interface::new(config, &mut packets, StackInstant::now());
        interface.update_ip_addrs(|list| {
            for net in &profile.addresses {
                // The prefix does not matter: everything is sent to the server.
                let _ = list.push(IpCidr::new(net.addr.into(), net.prefix));
            }
        });
        // There is no real gateway on a tunnel, any address will do.
        let _ = interface
            .routes_mut()
            .add_default_ipv4_route(Ipv4Addr::new(0, 0, 0, 1));
        let _ = interface
            .routes_mut()
            .add_default_ipv6_route(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1));

        let mut dns_servers: Vec<IpAddress> =
            profile.dns.iter().take(4).map(|a| (*a).into()).collect();
        if dns_servers.is_empty() {
            dns_servers.push(IpAddress::v4(1, 1, 1, 1));
        }
        let mut sockets = SocketSet::new(Vec::new());
        let dns = sockets.add(dns::Socket::new(&dns_servers, Vec::new()));

        let mut engine = Self {
            udp,
            endpoint,
            wireguard,
            last_handshake_attempt: Instant::now(),
            unanswered_since: None,
            packets,
            interface,
            sockets,
            dns,
            connections: Vec::new(),
            queries: Vec::new(),
            next_port: rand::random_range(FIRST_PORT..=u16::MAX),
            commands,
            timer: Box::pin(tokio::time::sleep(TICK)),
            last_tick: Instant::now(),
            up,
            ready: Some(ready),
            input: vec![0; MAX_PACKET],
            output: vec![0; MAX_PACKET],
        };
        engine
            .udp
            .writable()
            .await
            .map_err(|e| format!("Could not use the network: {e}"))?;
        engine.start_handshake();
        Ok(engine)
    }

    /// Runs until the task is aborted.
    pub async fn run(mut self) {
        poll_fn(|cx| self.poll(cx)).await
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        while let Poll::Ready(command) = self.commands.poll_recv(cx) {
            match command {
                Some(command) => self.handle(command),
                None => return Poll::Ready(()),
            }
        }
        self.receive(cx);
        if self.last_tick.elapsed() >= TICK {
            self.last_tick = Instant::now();
            self.tick();
        }

        // Moving data can free up room for more, so go on until nothing happens.
        loop {
            let moved = self.serve_connections(cx);
            let polled =
                self.interface
                    .poll(StackInstant::now(), &mut self.packets, &mut self.sockets);
            self.finish_queries();
            self.send_packets();
            if !moved && polled == smoltcp::iface::PollResult::None {
                break;
            }
        }

        let delay = self
            .interface
            .poll_delay(StackInstant::now(), &self.sockets)
            .map_or(TICK, |d| Duration::from(d).min(TICK));
        self.timer
            .as_mut()
            .reset(tokio::time::Instant::now() + delay.max(Duration::from_millis(1)));
        if self.timer.as_mut().poll(cx).is_ready() {
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Connect(addr, reply) => self.connect(addr, reply),
            Command::Resolve(name, kind, reply) => {
                let socket = self.sockets.get_mut::<dns::Socket>(self.dns);
                // On an error the dropped reply tells the caller.
                if let Ok(handle) = socket.start_query(self.interface.context(), &name, kind) {
                    self.queries.push(Query { handle, reply });
                }
            }
            Command::Rebind => {
                if let Ok(udp) = bind_udp(self.endpoint) {
                    self.udp = udp;
                }
                self.start_handshake();
            }
        }
    }

    fn connect(&mut self, addr: SocketAddr, reply: oneshot::Sender<DuplexStream>) {
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(vec![0; RECEIVE_BUFFER]),
            tcp::SocketBuffer::new(vec![0; SEND_BUFFER]),
        );
        socket.set_nagle_enabled(false);
        socket.set_congestion_control(CongestionControl::Cubic);
        // Without timestamps, a server that resends lost packets waits twice as long each time.
        socket.set_tsval_generator(Some(|| StackInstant::now().total_millis() as u32));
        socket.set_keep_alive(Some(smoltcp::time::Duration::from_secs(30)));
        socket.set_timeout(Some(smoltcp::time::Duration::from_secs(90)));
        let port = self.free_port();
        if socket
            .connect(self.interface.context(), addr, port)
            .is_err()
        {
            return;
        }
        let (pipe, browser_end) = tokio::io::duplex(PIPE_BUFFER);
        self.connections.push(Connection {
            handle: self.sockets.add(socket),
            port,
            pipe,
            pending: Some((reply, browser_end)),
            sent_all: false,
            received_all: false,
            dead: false,
        });
    }

    fn free_port(&mut self) -> u16 {
        loop {
            let port = self.next_port;
            self.next_port = port.checked_add(1).unwrap_or(FIRST_PORT);
            if self.connections.iter().all(|c| c.port != port) {
                return port;
            }
        }
    }

    /// Moves data between the sites and the browser. Returns whether there was any.
    fn serve_connections(&mut self, cx: &mut Context<'_>) -> bool {
        let sockets = &mut self.sockets;
        let mut moved = false;
        self.connections.retain_mut(|connection| {
            if connection.dead {
                sockets.remove(connection.handle);
                return false;
            }
            let socket = sockets.get_mut::<tcp::Socket>(connection.handle);
            moved |= connection.serve(socket, cx);
            true
        });
        moved
    }

    fn finish_queries(&mut self) {
        let socket = self.sockets.get_mut::<dns::Socket>(self.dns);
        let mut waiting = Vec::new();
        for query in self.queries.drain(..) {
            match socket.get_query_result(query.handle) {
                Ok(addrs) => {
                    let _ = query
                        .reply
                        .send(addrs.iter().map(|a| IpAddr::from(*a)).collect());
                }
                Err(GetQueryResultError::Pending) => waiting.push(query),
                // The dropped reply tells the caller.
                Err(GetQueryResultError::Failed) => {}
            }
        }
        self.queries = waiting;
    }

    fn receive(&mut self, cx: &mut Context<'_>) {
        let mut input = std::mem::take(&mut self.input);
        for _ in 0..RECEIVE_BATCH {
            let mut buffer = ReadBuf::new(&mut input);
            match self.udp.poll_recv_from(cx, &mut buffer) {
                Poll::Pending => {
                    self.input = input;
                    return;
                }
                // Such as "port unreachable" for an earlier packet. The timers will retry.
                Poll::Ready(Err(_)) => break,
                Poll::Ready(Ok(_)) => {
                    let length = buffer.filled().len();
                    self.decrypt(&input[..length]);
                }
            }
        }
        self.input = input;
        cx.waker().wake_by_ref();
    }

    fn decrypt(&mut self, datagram: &[u8]) {
        let mut result = self.wireguard.decapsulate(None, datagram, &mut self.output);
        if !matches!(result, TunnResult::Err(_)) {
            self.unanswered_since = None;
        }
        loop {
            match result {
                TunnResult::WriteToNetwork(packet) => {
                    send(&self.udp, self.endpoint, packet);
                    // There may be more to send, which an empty datagram asks for.
                    result = self.wireguard.decapsulate(None, &[], &mut self.output);
                }
                TunnResult::WriteToTunnelV4(packet, _) | TunnResult::WriteToTunnelV6(packet, _) => {
                    self.packets.received.push_back(packet.to_vec());
                    break;
                }
                TunnResult::Done | TunnResult::Err(_) => break,
            }
        }
        self.update_state();
    }

    fn send_packets(&mut self) {
        while let Some(packet) = self.packets.outgoing.pop_front() {
            if let TunnResult::WriteToNetwork(data) =
                self.wireguard.encapsulate(&packet, &mut self.output)
            {
                self.unanswered_since.get_or_insert_with(Instant::now);
                send(&self.udp, self.endpoint, data);
            }
        }
    }

    fn tick(&mut self) {
        if let TunnResult::WriteToNetwork(packet) = self.wireguard.update_timers(&mut self.output) {
            send(&self.udp, self.endpoint, packet);
        }
        let stale = !self.answering()
            || self
                .wireguard
                .time_since_last_handshake()
                .is_none_or(|age| age >= RENEW_AFTER);
        if stale && self.last_handshake_attempt.elapsed() >= HANDSHAKE_RETRY {
            self.start_handshake();
        }
        self.update_state();
    }

    fn start_handshake(&mut self) {
        self.last_handshake_attempt = Instant::now();
        if let TunnResult::WriteToNetwork(packet) = self
            .wireguard
            .format_handshake_initiation(&mut self.output, true)
        {
            send(&self.udp, self.endpoint, packet);
        }
    }

    fn answering(&self) -> bool {
        self.unanswered_since
            .is_none_or(|since| since.elapsed() < SILENT_AFTER)
    }

    fn update_state(&mut self) {
        let up = self
            .wireguard
            .time_since_last_handshake()
            .is_some_and(|age| age < DEAD_AFTER)
            && self.answering();
        self.up.store(up, Ordering::Relaxed);
        if up {
            if let Some(ready) = self.ready.take() {
                let _ = ready.send(());
            }
        }
    }
}

impl Connection {
    fn serve(&mut self, socket: &mut tcp::Socket, cx: &mut Context<'_>) -> bool {
        let mut moved = false;

        if let Some((reply, browser_end)) = self.pending.take() {
            if reply.is_closed() {
                socket.abort();
            } else if socket.may_send() {
                let _ = reply.send(browser_end);
            } else if socket.is_open() {
                self.pending = Some((reply, browser_end));
                return false;
            }
        }

        while socket.can_recv() {
            let pipe = Pin::new(&mut self.pipe);
            let written = socket.recv(|data| match pipe.poll_write(cx, data) {
                Poll::Ready(Ok(n)) => (n, Ok(n)),
                Poll::Ready(Err(e)) => (0, Err(e)),
                Poll::Pending => (0, Ok(0)),
            });
            match written {
                Ok(Ok(0)) => break,
                Ok(Ok(_)) => moved = true,
                // The browser hung up.
                Ok(Err(_)) | Err(_) => socket.abort(),
            }
        }

        while !self.sent_all && socket.can_send() {
            let pipe = Pin::new(&mut self.pipe);
            let read = socket.send(|space| {
                let mut buffer = ReadBuf::new(space);
                match pipe.poll_read(cx, &mut buffer) {
                    Poll::Ready(Ok(())) => (buffer.filled().len(), Some(buffer.filled().len())),
                    Poll::Ready(Err(_)) => (0, Some(0)),
                    Poll::Pending => (0, None),
                }
            });
            match read {
                Ok(None) => break,
                Ok(Some(0)) | Err(_) => {
                    self.sent_all = true;
                    socket.close();
                    moved = true;
                }
                Ok(Some(_)) => moved = true,
            }
        }

        if !self.received_all
            && !socket.may_recv()
            && Pin::new(&mut self.pipe).poll_shutdown(cx).is_ready()
        {
            self.received_all = true;
        }
        if matches!(socket.state(), State::Closed | State::TimeWait) && !socket.can_recv() {
            self.dead = true;
            moved = true;
        }
        moved
    }
}

const FIRST_PORT: u16 = 49_152;

fn bind_udp(endpoint: SocketAddr) -> io::Result<UdpSocket> {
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

/// A packet that cannot be sent right now is dropped, as on any network. TCP sends it again.
fn send(udp: &UdpSocket, endpoint: SocketAddr, packet: &[u8]) {
    let _ = udp.try_send_to(packet, endpoint);
}

/// The network device of the TCP/IP stack: packets that came out of, or go into, the tunnel.
struct PacketQueue {
    received: VecDeque<Vec<u8>>,
    outgoing: VecDeque<Vec<u8>>,
    mtu: usize,
}

impl PacketQueue {
    fn new(mtu: usize) -> Self {
        Self {
            received: VecDeque::new(),
            outgoing: VecDeque::new(),
            mtu,
        }
    }
}

struct Received(Vec<u8>);
struct Outgoing<'a>(&'a mut VecDeque<Vec<u8>>);

impl Device for PacketQueue {
    type RxToken<'a> = Received;
    type TxToken<'a> = Outgoing<'a>;

    fn receive(&mut self, _now: StackInstant) -> Option<(Received, Outgoing<'_>)> {
        let packet = self.received.pop_front()?;
        Some((Received(packet), Outgoing(&mut self.outgoing)))
    }

    fn transmit(&mut self, _now: StackInstant) -> Option<Outgoing<'_>> {
        Some(Outgoing(&mut self.outgoing))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ip;
        capabilities.max_transmission_unit = self.mtu;
        capabilities
    }
}

impl RxToken for Received {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Outgoing<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = vec![0; len];
        let result = f(&mut packet);
        self.0.push_back(packet);
        result
    }
}
