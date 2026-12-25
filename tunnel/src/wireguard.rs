//! The WireGuard session.

use crate::link::{bind_udp, resolve, Network, DEFAULT_MTU};
use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use lean_browser_core::WireGuardProfile;
use std::collections::VecDeque;
use std::future::poll_fn;
use std::net::SocketAddr;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::ReadBuf;
use tokio::net::UdpSocket;

const MAX_PACKET: usize = 65_535;
/// How many packets to take in before giving the connections a turn.
const RECEIVE_BATCH: usize = 256;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// WireGuard sessions end after 180 seconds. Renewing earlier keeps an idle tunnel up.
const RENEW_AFTER: Duration = Duration::from_secs(120);
const DEAD_AFTER: Duration = Duration::from_secs(180);
/// A live server answers any data within 10 seconds, if only with an empty packet.
const SILENT_AFTER: Duration = Duration::from_secs(20);
const HANDSHAKE_RETRY: Duration = Duration::from_secs(5);

pub struct WireGuard {
    udp: UdpSocket,
    endpoint: SocketAddr,
    session: Tunn,
    last_handshake_attempt: Instant,
    /// When the first data was sent that the server has not reacted to.
    unanswered_since: Option<Instant>,
    /// Scratch space for encrypted and decrypted packets.
    input: Vec<u8>,
    output: Vec<u8>,
}

impl WireGuard {
    pub async fn connect(profile: &WireGuardProfile) -> Result<(Self, Network), String> {
        let endpoint = resolve(&profile.endpoint).await?;
        let udp = bind_udp(endpoint).map_err(|e| format!("Could not open a socket: {e}"))?;
        udp.writable()
            .await
            .map_err(|e| format!("Could not use the network: {e}"))?;
        let session = Tunn::new(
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
        let mut link = Self {
            udp,
            endpoint,
            session,
            last_handshake_attempt: Instant::now(),
            unanswered_since: None,
            input: vec![0; MAX_PACKET],
            output: vec![0; MAX_PACKET],
        };
        link.start_handshake();
        tokio::time::timeout(CONNECT_TIMEOUT, link.answered())
            .await
            .map_err(|_| {
                format!(
                    "The server at {} did not answer. Check the config, and that this network allows WireGuard.",
                    profile.endpoint
                )
            })?;
        let network = Network {
            server: profile.endpoint.clone(),
            addresses: profile.addresses.clone(),
            dns: profile.dns.clone(),
            allowed: profile.allowed_ips.clone(),
            mtu: profile
                .mtu
                .map_or(DEFAULT_MTU, usize::from)
                .clamp(1280, 9000),
        };
        Ok((link, network))
    }

    async fn answered(&mut self) {
        let mut timer = tokio::time::interval(Duration::from_millis(250));
        let mut received = VecDeque::new();
        poll_fn(|cx| {
            while timer.poll_tick(cx).is_ready() {
                self.tick();
            }
            self.receive(cx, &mut received);
            if self.is_up() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await
    }

    pub fn receive(&mut self, cx: &mut Context<'_>, received: &mut VecDeque<Vec<u8>>) {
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
                    self.decrypt(&input[..length], received);
                }
            }
        }
        self.input = input;
        cx.waker().wake_by_ref();
    }

    fn decrypt(&mut self, datagram: &[u8], received: &mut VecDeque<Vec<u8>>) {
        let mut result = self.session.decapsulate(None, datagram, &mut self.output);
        if !matches!(result, TunnResult::Err(_)) {
            self.unanswered_since = None;
        }
        loop {
            match result {
                TunnResult::WriteToNetwork(packet) => {
                    send(&self.udp, self.endpoint, packet);
                    // There may be more to send, which an empty datagram asks for.
                    result = self.session.decapsulate(None, &[], &mut self.output);
                }
                TunnResult::WriteToTunnelV4(packet, _) | TunnResult::WriteToTunnelV6(packet, _) => {
                    received.push_back(packet.to_vec());
                    break;
                }
                TunnResult::Done | TunnResult::Err(_) => break,
            }
        }
    }

    pub fn send(&mut self, packet: &[u8]) {
        if let TunnResult::WriteToNetwork(data) = self.session.encapsulate(packet, &mut self.output)
        {
            self.unanswered_since.get_or_insert_with(Instant::now);
            send(&self.udp, self.endpoint, data);
        }
    }

    pub fn tick(&mut self) {
        if let TunnResult::WriteToNetwork(packet) = self.session.update_timers(&mut self.output) {
            send(&self.udp, self.endpoint, packet);
        }
        let stale = !self.answering()
            || self
                .session
                .time_since_last_handshake()
                .is_none_or(|age| age >= RENEW_AFTER);
        if stale && self.last_handshake_attempt.elapsed() >= HANDSHAKE_RETRY {
            self.start_handshake();
        }
    }

    pub fn rebind(&mut self) {
        if let Ok(udp) = bind_udp(self.endpoint) {
            self.udp = udp;
        }
        self.start_handshake();
    }

    fn start_handshake(&mut self) {
        self.last_handshake_attempt = Instant::now();
        if let TunnResult::WriteToNetwork(packet) = self
            .session
            .format_handshake_initiation(&mut self.output, true)
        {
            send(&self.udp, self.endpoint, packet);
        }
    }

    fn answering(&self) -> bool {
        self.unanswered_since
            .is_none_or(|since| since.elapsed() < SILENT_AFTER)
    }

    pub fn is_up(&self) -> bool {
        self.session
            .time_since_last_handshake()
            .is_some_and(|age| age < DEAD_AFTER)
            && self.answering()
    }
}

/// A packet that cannot be sent right now is dropped, as on any network. TCP sends it again.
fn send(udp: &UdpSocket, endpoint: SocketAddr, packet: &[u8]) {
    let _ = udp.try_send_to(packet, endpoint);
}
