//! The TCP/IP stack on top of the VPN session, both driven by one task.

use crate::link::{Link, Network};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::dns::{self, GetQueryResultError, QueryHandle};
use smoltcp::socket::tcp::{self, CongestionControl, State};
use smoltcp::time::Instant as StackInstant;
use smoltcp::wire::{DnsQueryType, HardwareAddress, IpAddress, IpCidr};
use std::collections::VecDeque;
use std::future::{poll_fn, Future};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Sleep;

/// How much of a download can be on its way at once, which limits its speed on far servers: this
/// carries 80 Mbit/s with 200 ms there and back. Memory is only used once data fills it.
const RECEIVE_BUFFER: usize = 2 * 1024 * 1024;
const SEND_BUFFER: usize = 128 * 1024;
const PIPE_BUFFER: usize = 64 * 1024;
const TICK: Duration = Duration::from_millis(250);

pub enum Command {
    Connect(SocketAddr, oneshot::Sender<DuplexStream>),
    /// Asks one of the `dns_servers`, by its place among them.
    Resolve(String, DnsQueryType, usize, oneshot::Sender<Vec<IpAddr>>),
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
    socket: SocketHandle,
    handle: QueryHandle,
    reply: oneshot::Sender<Vec<IpAddr>>,
}

pub struct Engine {
    link: Link,
    network: Arc<RwLock<Network>>,
    packets: PacketQueue,
    interface: Interface,
    sockets: SocketSet<'static>,
    /// One for each of the `dns_servers`.
    dns: Vec<SocketHandle>,
    dns_servers: Vec<IpAddress>,
    connections: Vec<Connection>,
    queries: Vec<Query>,
    next_port: u16,
    commands: mpsc::Receiver<Command>,
    timer: Pin<Box<Sleep>>,
    last_tick: Instant,
    up: Arc<AtomicBool>,
    error: Arc<OnceLock<String>>,
}

pub fn interface(packets: &mut PacketQueue) -> Interface {
    let mut config = Config::new(HardwareAddress::Ip);
    config.random_seed = rand::random();
    let mut interface = Interface::new(config, packets, StackInstant::now());
    // There is no real gateway on a tunnel, any address will do.
    let _ = interface
        .routes_mut()
        .add_default_ipv4_route(Ipv4Addr::new(0, 0, 0, 1));
    let _ = interface
        .routes_mut()
        .add_default_ipv6_route(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1));
    interface
}

pub fn set_addresses(interface: &mut Interface, network: &Network) {
    interface.update_ip_addrs(|list| {
        list.clear();
        for net in &network.addresses {
            // The prefix does not matter: everything is sent to the server.
            let _ = list.push(IpCidr::new(net.addr.into(), net.prefix));
        }
    });
}

pub fn dns_servers(network: &Network) -> Vec<IpAddress> {
    let mut servers: Vec<IpAddress> = network.dns.iter().take(4).map(|a| (*a).into()).collect();
    if servers.is_empty() {
        servers.push(IpAddress::v4(1, 1, 1, 1));
    }
    servers
}

impl Engine {
    /// `network` is what the link has reported, and follows it when the link connects again.
    pub fn new(
        link: Link,
        network: Arc<RwLock<Network>>,
        commands: mpsc::Receiver<Command>,
        up: Arc<AtomicBool>,
        error: Arc<OnceLock<String>>,
    ) -> Self {
        let mut packets = PacketQueue::new(network.read().unwrap().mtu);
        let interface = interface(&mut packets);
        let sockets = SocketSet::new(Vec::new());

        let mut engine = Self {
            link,
            network,
            packets,
            interface,
            sockets,
            dns: Vec::new(),
            dns_servers: Vec::new(),
            connections: Vec::new(),
            queries: Vec::new(),
            next_port: rand::random_range(FIRST_PORT..=u16::MAX),
            commands,
            timer: Box::pin(tokio::time::sleep(TICK)),
            last_tick: Instant::now(),
            up,
            error,
        };
        engine.apply_network();
        engine
    }

    fn apply_network(&mut self) {
        let network = self.network.read().unwrap();
        set_addresses(&mut self.interface, &network);
        let servers = dns_servers(&network);
        // The same servers will still answer the open questions, which are sent again.
        if servers == self.dns_servers {
            return;
        }
        // The dropped replies tell those who asked.
        self.queries.clear();
        for socket in self.dns.drain(..) {
            self.sockets.remove(socket);
        }
        self.dns_servers.clone_from(&servers);
        for server in servers {
            let socket = dns::Socket::new(&[server], Vec::new());
            self.dns.push(self.sockets.add(socket));
        }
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
        if let Some(network) = self.link.poll(cx, &mut self.packets.received) {
            let moved = network.addresses != self.network.read().unwrap().addresses;
            *self.network.write().unwrap() = network;
            self.apply_network();
            if moved {
                // Sites know the open connections by the old address.
                for connection in &self.connections {
                    self.sockets
                        .get_mut::<tcp::Socket>(connection.handle)
                        .abort();
                }
            }
        }
        if self.last_tick.elapsed() >= TICK {
            self.last_tick = Instant::now();
            self.link.tick();
        }
        self.up.store(self.link.is_up(), Ordering::Relaxed);
        if let Some(error) = self.link.error() {
            self.error.get_or_init(|| error.to_string());
        }

        // Moving data can free up room for more, so go on until nothing happens.
        loop {
            let moved = self.serve_connections(cx);
            let polled =
                self.interface
                    .poll(StackInstant::now(), &mut self.packets, &mut self.sockets);
            self.finish_queries();
            for packet in self.packets.outgoing.drain(..) {
                self.link.send(packet);
            }
            if !moved && polled == smoltcp::iface::PollResult::None {
                break;
            }
        }

        self.link.flush(cx);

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
            Command::Resolve(name, kind, server, reply) => {
                // On an error the dropped reply tells the caller.
                let Some(&socket) = self.dns.get(server) else {
                    return;
                };
                let query = self.sockets.get_mut::<dns::Socket>(socket).start_query(
                    self.interface.context(),
                    &name,
                    kind,
                );
                if let Ok(handle) = query {
                    self.queries.push(Query {
                        socket,
                        handle,
                        reply,
                    });
                }
            }
            Command::Rebind => self.link.rebind(),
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
        let mut waiting = Vec::new();
        for query in self.queries.drain(..) {
            let socket = self.sockets.get_mut::<dns::Socket>(query.socket);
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

pub const FIRST_PORT: u16 = 49_152;

/// The network device of the TCP/IP stack: packets that came out of, or go into, the tunnel.
pub struct PacketQueue {
    pub received: VecDeque<Vec<u8>>,
    pub outgoing: VecDeque<Vec<u8>>,
    mtu: usize,
}

impl PacketQueue {
    pub fn new(mtu: usize) -> Self {
        Self {
            received: VecDeque::new(),
            outgoing: VecDeque::new(),
            mtu,
        }
    }
}

pub struct Received(Vec<u8>);
pub struct Outgoing<'a>(&'a mut VecDeque<Vec<u8>>);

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
