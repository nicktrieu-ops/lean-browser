//! One session with an OpenVPN server, from the first packet until either side ends it.
//!
//! Packets of two kinds share one connection. Control packets carry a TLS connection, and are
//! numbered, confirmed and sent again when lost. Inside it, both sides exchange key material, and
//! the server sends the settings. Data packets carry the IP packets, encrypted with those keys.
//! Every hour or so, new keys are agreed on over a new TLS connection.

use super::keys::{Cipher, DataKeys, OFFERED};
use super::settings::Settings;
use super::tls::prf;
use super::transport::Transport;
use super::wrap::Wrap;
use lean_browser_core::openvpn::{Login, OpenVpnProfile, Remote};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection};
use std::collections::{BTreeMap, VecDeque};
use std::future::poll_fn;
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime};

const SOFT_RESET: u8 = 3;
const CONTROL: u8 = 4;
const ACK: u8 = 5;
const DATA_V1: u8 = 6;
const HARD_RESET_CLIENT: u8 = 7;
const HARD_RESET_SERVER: u8 = 8;
const DATA_V2: u8 = 9;
const HARD_RESET_CLIENT_V3: u8 = 10;
const CONTROL_WITH_KEY: u8 = 11;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Some servers check a sign-in with another system, which takes a while.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(45);
const RENEW_TIMEOUT: Duration = Duration::from_secs(60);
const PUSH_RETRY: Duration = Duration::from_secs(5);
/// A gap this long between two ticks means that the device was asleep.
const ASLEEP: Duration = Duration::from_secs(30);
/// How much TLS data fits in one packet on any network.
const CHUNK: usize = 1100;
/// How many control packets may be on their way at once.
const WINDOW: usize = 4;
const MAX_EARLY: u32 = 64;
const MAX_MESSAGE: usize = 256 * 1024;
const RECEIVE_BATCH: usize = 256;

const PING: [u8; 16] = [
    0x2a, 0x18, 0x7b, 0xf3, 0x64, 0x1e, 0xb4, 0xcb, 0x07, 0xed, 0x2d, 0x0a, 0x98, 0x1f, 0xc7, 0x48,
];
/// Tells the server that this client leaves. From the server, that it restarts.
const EXIT: [u8; 17] = [
    0x28, 0x7f, 0x34, 0x6b, 0xd4, 0xef, 0x7a, 0x81, 0x2d, 0x56, 0xb8, 0xd3, 0xaf, 0xc5, 0x45, 0x9c,
    6,
];

/// Data packets version 2, keys from TLS, and longer sign-ins.
const IV_PROTO: u32 = 1 << 1 | 1 << 3 | 1 << 4;

#[derive(Debug)]
pub enum Failure {
    /// The server turned this client down. Trying again would not help.
    Refused(String),
    /// Another try, or another server, may work.
    Lost(String),
}

type Result<T> = std::result::Result<T, Failure>;

fn lost<T>(why: impl Into<String>) -> Result<T> {
    Err(Failure::Lost(why.into()))
}

struct Sent {
    id: u32,
    kind: u8,
    payload: Vec<u8>,
    at: Instant,
    wait: Duration,
}

/// Random bytes that both sides mix into the keys.
struct Material {
    secret: [u8; 48],
    random: [[u8; 32]; 2],
}

/// One TLS connection, and the packets that carry it.
struct Channel {
    key_id: u8,
    started: Instant,
    /// Set once the server has confirmed the first packet.
    tls: Option<ClientConnection>,
    next_id: u32,
    waiting: VecDeque<Vec<u8>>,
    sent: Vec<Sent>,
    /// The next packet to take in, and those that came before their turn.
    expected: u32,
    early: BTreeMap<u32, (u8, Vec<u8>)>,
    to_confirm: Vec<u32>,
    material: Option<Material>,
    server_random: Option<[[u8; 32]; 2]>,
    /// Decrypted text that is not complete yet.
    text: Vec<u8>,
    ready: bool,
}

impl Channel {
    fn new(key_id: u8, first_packet: u8, wrapped_key: Option<&[u8]>) -> Self {
        let mut channel = Self {
            key_id,
            started: Instant::now(),
            tls: None,
            next_id: 0,
            waiting: VecDeque::new(),
            sent: Vec::new(),
            expected: 0,
            early: BTreeMap::new(),
            to_confirm: Vec::new(),
            material: None,
            server_random: None,
            text: Vec::new(),
            ready: false,
        };
        channel.queue(first_packet, wrapped_key.unwrap_or_default().to_vec());
        channel
    }

    fn queue(&mut self, kind: u8, payload: Vec<u8>) {
        let now = Instant::now();
        self.sent.push(Sent {
            id: self.next_id,
            kind,
            payload,
            // Due right away.
            at: now,
            wait: Duration::ZERO,
        });
        self.next_id += 1;
    }
}

pub struct Session {
    profile: Arc<OpenVpnProfile>,
    tls: Arc<ClientConfig>,
    login: Option<Login>,
    transport: Transport,
    tcp: bool,
    server: String,
    wrap: Wrap,
    id: [u8; 8],
    server_id: Option<[u8; 8]>,
    /// The latest last. The one before it stays for a while, to confirm late packets.
    channels: Vec<Channel>,
    /// The latest first.
    keys: Vec<(u8, DataKeys)>,
    settings: Option<Settings>,
    pushed: String,
    asked_for_settings: Option<Instant>,
    sign_in_until: Instant,
    /// The server wants its wrapped key once more, with the first TLS packet.
    repeat_wrapped_key: bool,
    last_received: Instant,
    last_sent: Instant,
    last_tick: SystemTime,
}

impl Session {
    /// Address of the server.
    pub fn server(&self) -> &str {
        &self.server
    }

    /// Returns once the server has accepted this client.
    pub async fn connect(
        profile: Arc<OpenVpnProfile>,
        remote: &Remote,
        login: Option<Login>,
        tls: Arc<ClientConfig>,
    ) -> Result<Self> {
        let wrap = Wrap::new(&profile).map_err(Failure::Refused)?;
        let open = tokio::time::timeout(CONNECT_TIMEOUT, Transport::open(remote)).await;
        let transport = match open {
            Ok(transport) => transport.map_err(Failure::Lost)?,
            Err(_) => return lost(format!("The server {remote} did not answer")),
        };
        let first = match wrap.wrapped_key() {
            Some(_) => HARD_RESET_CLIENT_V3,
            None => HARD_RESET_CLIENT,
        };
        let now = Instant::now();
        let channel = Channel::new(0, first, None);
        let mut session = Self {
            profile,
            tls,
            login,
            transport,
            tcp: remote.tcp,
            server: remote.to_string(),
            wrap,
            id: rand::random(),
            server_id: None,
            channels: vec![channel],
            keys: Vec::new(),
            settings: None,
            pushed: String::new(),
            asked_for_settings: None,
            sign_in_until: now + SIGN_IN_TIMEOUT,
            repeat_wrapped_key: false,
            last_received: now,
            last_sent: now,
            last_tick: SystemTime::now(),
        };

        let mut timer = tokio::time::interval(Duration::from_millis(100));
        let mut received = VecDeque::new();
        poll_fn(|cx| {
            while timer.poll_tick(cx).is_ready() {
                session.tick()?;
            }
            session.poll(cx, &mut received)?;
            session.flush(cx);
            if session.settings.is_some() {
                return Poll::Ready(Ok(()));
            }
            let now = Instant::now();
            if session.server_id.is_none() && now > session.channels[0].started + CONNECT_TIMEOUT {
                return Poll::Ready(lost(format!(
                    "The server at {remote} did not answer. Check the profile, and that this network allows OpenVPN."
                )));
            }
            if now > session.sign_in_until {
                return Poll::Ready(lost(format!(
                    "The server at {remote} answered, but did not finish connecting"
                )));
            }
            Poll::Pending
        })
        .await?;
        Ok(session)
    }

    pub fn settings(&self) -> Option<&Settings> {
        self.settings.as_ref()
    }

    /// Takes in what has arrived, and adds IP packets to `received`.
    pub fn poll(&mut self, cx: &mut Context<'_>, received: &mut VecDeque<Vec<u8>>) -> Result<()> {
        for _ in 0..RECEIVE_BATCH {
            match self.transport.poll_receive(cx) {
                Poll::Pending => {
                    self.send_control();
                    return Ok(());
                }
                Poll::Ready(Ok(packet)) => self.receive(&packet, received)?,
                Poll::Ready(Err(e)) => {
                    return lost(format!("The connection to the server broke: {e}"))
                }
            }
        }
        self.send_control();
        cx.waker().wake_by_ref();
        Ok(())
    }

    pub fn flush(&mut self, cx: &mut Context<'_>) {
        self.transport.flush(cx);
    }

    /// Called a few times per second.
    pub fn tick(&mut self) -> Result<()> {
        let slept = self.last_tick.elapsed().is_ok_and(|passed| passed > ASLEEP);
        self.last_tick = SystemTime::now();
        if slept {
            return lost("The device was asleep");
        }

        if let Some(settings) = &self.settings {
            let (ping, restart) = (settings.ping, settings.restart);
            if restart.is_some_and(|limit| self.last_received.elapsed() > limit) {
                return lost("The server stopped answering");
            }
            if self.last_sent.elapsed() >= ping {
                self.send(PING.to_vec());
            }
            self.renew_keys()?;
        } else if self
            .asked_for_settings
            .is_some_and(|at| at.elapsed() >= PUSH_RETRY)
        {
            self.ask_for_settings()?;
        }
        self.send_control();
        Ok(())
    }

    fn renew_keys(&mut self) -> Result<()> {
        let worn_out = self.keys.first().is_some_and(|(_, keys)| keys.worn_out());
        let Some(latest) = self.channels.last() else {
            return Ok(());
        };
        let age = latest.started.elapsed();
        if !latest.ready {
            if age > RENEW_TIMEOUT {
                return lost("The server did not agree on new keys");
            }
        } else if worn_out
            || (self.profile.renew_after > 0 && age > Duration::from_secs(self.profile.renew_after))
        {
            // 0 is only for the first keys of a session.
            let key_id = latest.key_id % 7 + 1;
            self.start_channel(key_id);
        }
        Ok(())
    }

    fn start_channel(&mut self, key_id: u8) {
        self.channels.push(Channel::new(key_id, SOFT_RESET, None));
        if self.channels.len() > 2 {
            self.channels.remove(0);
        }
    }

    /// Moves to a new socket. Returns false if that needs a new session.
    pub fn rebind(&mut self) -> bool {
        // Without a number, the server only knows this client by its old address.
        self.settings.as_ref().is_some_and(|s| s.peer.is_some()) && self.transport.rebind()
    }

    /// Sends an IP packet to the server.
    pub fn send(&mut self, packet: Vec<u8>) {
        let (Some(settings), Some((key_id, keys))) = (&self.settings, self.keys.first_mut()) else {
            return;
        };
        let packet = settings.framing.add(packet);
        let sealed = match settings.peer {
            Some(peer) => {
                let [_, a, b, c] = peer.to_be_bytes();
                keys.seal(&[DATA_V2 << 3 | *key_id, a, b, c], &packet)
            }
            None => keys.seal(&[DATA_V1 << 3 | *key_id], &packet),
        };
        if let Some(sealed) = sealed {
            self.transport.send(&sealed);
            self.last_sent = Instant::now();
        }
    }

    fn receive(&mut self, packet: &[u8], received: &mut VecDeque<Vec<u8>>) -> Result<()> {
        let Some(&first) = packet.first() else {
            return Ok(());
        };
        let (kind, key_id) = (first >> 3, first & 7);
        let head = match kind {
            DATA_V1 => 1,
            DATA_V2 => 4,
            _ => return self.receive_control(kind, key_id, packet),
        };
        let Some(settings) = &self.settings else {
            return Ok(());
        };
        let data = self
            .keys
            .iter_mut()
            .filter(|(id, _)| *id == key_id)
            .find_map(|(_, keys)| keys.open(packet, head));
        let Some(data) = data else {
            return Ok(());
        };
        self.last_received = Instant::now();
        let Ok(data) = settings.framing.remove(data) else {
            return Err(Failure::Refused(
                "The server compresses its data, which LeanBrowser does not support".into(),
            ));
        };
        if data.starts_with(&EXIT) {
            return lost("The server is restarting");
        }
        // Anything else is an IP packet or one of OpenVPN's own messages.
        if data.first().is_some_and(|b| matches!(b >> 4, 4 | 6)) {
            received.push_back(data);
        }
        Ok(())
    }

    fn receive_control(&mut self, kind: u8, key_id: u8, packet: &[u8]) -> Result<()> {
        let Some(body) = self.wrap.open(packet) else {
            return Ok(());
        };
        let sender: [u8; 8] = packet[1..9].try_into().expect("8 bytes");
        let Some(message) = ControlMessage::parse(&body, kind == ACK) else {
            return Ok(());
        };
        // Whatever confirms our packets has to name our session.
        if message.receiver.is_some_and(|id| id != self.id) {
            return Ok(());
        }
        match self.server_id {
            None if kind == HARD_RESET_SERVER && message.receiver.is_some() => {
                self.server_id = Some(sender);
                self.repeat_wrapped_key =
                    self.wrap.wrapped_key().is_some() && wants_key_again(message.payload);
            }
            Some(id) if id == sender => {}
            _ => return Ok(()),
        }
        self.last_received = Instant::now();

        let known = self.channels.iter().any(|c| c.key_id == key_id);
        let settled = self.channels.last().is_some_and(|c| c.ready);
        let current = self.channels.last().map(|c| c.key_id);
        if kind == SOFT_RESET && settled && current != Some(key_id) && message.id == Some(0) {
            // Numbers are used again after a while.
            self.channels.retain(|c| c.key_id != key_id);
            self.start_channel(key_id);
        } else if !known {
            return Ok(());
        }
        let Some(index) = self.channels.iter().position(|c| c.key_id == key_id) else {
            return Ok(());
        };

        let channel = &mut self.channels[index];
        channel.sent.retain(|s| !message.confirms.contains(&s.id));
        if let Some(id) = message.id {
            if id >= channel.expected.saturating_add(MAX_EARLY) {
                return Ok(());
            }
            // Confirm repeats as well: the server may have missed the first confirmation.
            if !channel.to_confirm.contains(&id) {
                channel.to_confirm.push(id);
            }
            if id >= channel.expected {
                channel.early.insert(id, (kind, message.payload.to_vec()));
            }
        }
        self.advance(index)
    }

    /// Goes as far with a TLS connection as the packets so far allow.
    fn advance(&mut self, index: usize) -> Result<()> {
        let channel = &mut self.channels[index];
        // The server's first packet and the confirmation of ours can come separately.
        if channel.tls.is_none() && channel.sent.iter().all(|s| s.id != 0) {
            let name = ServerName::from(std::net::IpAddr::from(Ipv4Addr::UNSPECIFIED));
            let tls = ClientConnection::new(self.tls.clone(), name)
                .map_err(|e| Failure::Refused(e.to_string()))?;
            channel.tls = Some(tls);
        }
        let Some(tls) = &mut channel.tls else {
            return Ok(());
        };

        while let Some((kind, payload)) = channel.early.remove(&channel.expected) {
            channel.expected += 1;
            let mut payload = &payload[..];
            while kind == CONTROL && !payload.is_empty() {
                match tls.read_tls(&mut payload) {
                    Ok(0) | Err(_) => return lost("The server sent too much at once"),
                    Ok(_) => {}
                }
                if let Err(error) = tls.process_new_packets() {
                    return Err(explain(error));
                }
                let mut plain = Vec::new();
                // "Would block" once everything is read.
                let _ = tls.reader().read_to_end(&mut plain);
                channel.text.extend(plain);
                if channel.text.len() > MAX_MESSAGE {
                    return lost("The server sent too much at once");
                }
            }
        }

        if !tls.is_handshaking() && channel.material.is_none() {
            let material = Material {
                secret: random(),
                random: [random(), random()],
            };
            let message = key_message(&self.profile, self.tcp, self.login.as_ref(), &material);
            let _ = tls.writer().write_all(&message);
            channel.material = Some(material);
        }
        if channel.material.is_some() && channel.server_random.is_none() {
            if let Some((random, length)) = parse_key_message(&channel.text) {
                channel.server_random = Some(random);
                channel.text.drain(..length);
                if self.settings.is_some() {
                    self.derive_keys(index)?;
                } else {
                    self.ask_for_settings()?;
                }
            }
        }

        while self.channels[index].server_random.is_some() {
            let text = &mut self.channels[index].text;
            let Some(end) = text.iter().position(|b| *b == 0) else {
                break;
            };
            let line: Vec<u8> = text.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line[..end]).into_owned();
            self.handle_line(index, &line)?;
        }
        self.collect_tls(index);
        Ok(())
    }

    fn collect_tls(&mut self, index: usize) {
        let channel = &mut self.channels[index];
        let Some(tls) = &mut channel.tls else { return };
        let mut output = Vec::new();
        while tls.wants_write() {
            if tls.write_tls(&mut output).is_err() {
                break;
            }
        }
        let chunks = output.chunks(CHUNK).map(<[u8]>::to_vec);
        channel.waiting.extend(chunks);
    }

    fn ask_for_settings(&mut self) -> Result<()> {
        self.asked_for_settings = Some(Instant::now());
        if let Some(tls) = &mut self.channels[0].tls {
            let _ = tls.writer().write_all(b"PUSH_REQUEST\0");
        }
        self.collect_tls(0);
        Ok(())
    }

    fn handle_line(&mut self, index: usize, line: &str) -> Result<()> {
        let (kind, rest) = line.split_once(',').unwrap_or((line, ""));
        match kind {
            "PUSH_REPLY" if self.settings.is_none() => {
                self.pushed.push_str(rest);
                self.pushed.push(',');
                // 2 announces another part.
                if rest.split(',').any(|o| o.trim() == "push-continuation 2") {
                    return Ok(());
                }
                let settings = Settings::new(&self.profile, self.login.as_ref(), &self.pushed)
                    .map_err(Failure::Refused)?;
                if settings.token.is_some() {
                    self.login = settings.token.clone();
                }
                self.settings = Some(settings);
                self.derive_keys(index)
            }
            "PUSH_REPLY" => {
                // Renews the token that stands in for the password.
                let token = rest.split(',').find_map(|o| o.strip_prefix("auth-token "));
                if let (Some(token), Some(login)) = (token, &mut self.login) {
                    login.password = token.into();
                }
                Ok(())
            }
            "AUTH_FAILED" if rest.starts_with("CRV1:") => Err(Failure::Refused(EXTRA_STEP.into())),
            "AUTH_FAILED" if rest.starts_with("TEMP") => {
                lost("The server cannot sign anyone in right now")
            }
            "AUTH_FAILED" => {
                let what = if self.login.is_some() {
                    "The server did not accept the username or password"
                } else {
                    "The server refused this profile"
                };
                Err(Failure::Refused(if rest.is_empty() {
                    what.into()
                } else {
                    format!("{what}: {rest}")
                }))
            }
            "INFO_PRE" | "INFO"
                if ["OPEN_URL", "WEB_AUTH", "CR_TEXT"]
                    .iter()
                    .any(|step| rest.starts_with(step)) =>
            {
                Err(Failure::Refused(EXTRA_STEP.into()))
            }
            "AUTH_PENDING" => {
                let seconds = rest.strip_prefix("timeout ").and_then(|s| s.parse().ok());
                let wait = Duration::from_secs(seconds.unwrap_or(60).min(300));
                self.sign_in_until = Instant::now() + wait;
                Ok(())
            }
            "RESTART" | "HALT" | "EXIT" => lost("The server ended the connection"),
            _ => Ok(()),
        }
    }

    fn derive_keys(&mut self, index: usize) -> Result<()> {
        let channel = &mut self.channels[index];
        let (Some(settings), Some(tls), Some(ours), Some(theirs), Some(server_id)) = (
            &self.settings,
            &channel.tls,
            // The secret is not needed after this.
            &channel.material,
            &channel.server_random,
            &self.server_id,
        ) else {
            return Ok(());
        };
        let mut keys = [0; 256];
        if settings.export_keys {
            tls.export_keying_material(&mut keys, b"EXPORTER-OpenVPN-datakeys", None)
                .map_err(|e| Failure::Refused(format!("Could not derive the VPN keys: {e}")))?;
        } else {
            let mut master = [0; 48];
            let seeds = [&ours.random[0][..], &theirs[0]];
            prf(&ours.secret, "OpenVPN master secret", &seeds, &mut master);
            let seeds = [&ours.random[1][..], &theirs[1], &self.id, server_id];
            prf(&master, "OpenVPN key expansion", &seeds, &mut keys);
        }
        let keys =
            DataKeys::new(settings.cipher, &self.profile.auth, &keys).map_err(Failure::Refused)?;
        channel.ready = true;
        // The keys before these stay, for packets that are still on their way.
        self.keys.insert(0, (channel.key_id, keys));
        self.keys.truncate(2);
        Ok(())
    }

    /// Sends control packets that are due, and confirms those that came in.
    fn send_control(&mut self) {
        for channel in &mut self.channels {
            while channel.sent.len() < WINDOW {
                let Some(mut payload) = channel.waiting.pop_front() else {
                    break;
                };
                let mut kind = CONTROL;
                if std::mem::take(&mut self.repeat_wrapped_key) {
                    kind = CONTROL_WITH_KEY;
                    // Has to fit in the same packet.
                    let room = CHUNK.saturating_sub(self.wrap.wrapped_key().map_or(0, <[u8]>::len));
                    if payload.len() > room {
                        channel.waiting.push_front(payload.split_off(room));
                    }
                }
                channel.queue(kind, payload);
            }

            let now = Instant::now();
            let repeats_key = |s: &Sent| s.kind == CONTROL_WITH_KEY && now >= s.at + s.wait;
            if channel.to_confirm.is_empty() && channel.sent.iter().any(repeats_key) {
                // The server keeps nothing until this packet, which so has to confirm its first.
                channel.to_confirm.push(0);
            }
            let mut confirm = |limit: usize, receiver: Option<[u8; 8]>| {
                let count = channel.to_confirm.len().min(limit);
                let mut body = vec![count as u8];
                if let (1.., Some(receiver)) = (count, receiver) {
                    for id in channel.to_confirm.drain(..count) {
                        body.extend(id.to_be_bytes());
                    }
                    body.extend(receiver);
                } else {
                    body[0] = 0;
                }
                body
            };
            let mut packets = Vec::new();
            for sent in &mut channel.sent {
                if now < sent.at + sent.wait {
                    continue;
                }
                sent.at = now;
                sent.wait = (sent.wait * 2).clamp(Duration::from_secs(1), Duration::from_secs(8));
                let mut body = confirm(4, self.server_id);
                body.extend(sent.id.to_be_bytes());
                body.extend(&sent.payload);
                packets.push((sent.kind, body));
            }
            while self.server_id.is_some() {
                let body = confirm(8, self.server_id);
                if body.len() == 1 {
                    break;
                }
                packets.push((ACK, body));
            }
            for (kind, body) in packets {
                let mut head = [0; 9];
                head[0] = kind << 3 | channel.key_id;
                head[1..].copy_from_slice(&self.id);
                let mut packet = self.wrap.seal(head, &body);
                if matches!(kind, HARD_RESET_CLIENT_V3 | CONTROL_WITH_KEY) {
                    packet.extend(self.wrap.wrapped_key().unwrap_or_default());
                }
                self.transport.send(&packet);
            }
        }
    }
}

impl Drop for Session {
    /// Frees this client's place on the server, which may allow only a few at once.
    fn drop(&mut self) {
        self.send(EXIT.to_vec());
    }
}

const EXTRA_STEP: &str =
    "The server asks for an extra sign-in step, which LeanBrowser does not support yet";

struct ControlMessage<'a> {
    confirms: Vec<u32>,
    /// Whose packets are confirmed.
    receiver: Option<[u8; 8]>,
    id: Option<u32>,
    payload: &'a [u8],
}

impl<'a> ControlMessage<'a> {
    fn parse(body: &'a [u8], only_confirms: bool) -> Option<Self> {
        let (&count, rest) = body.split_first()?;
        let (ids, mut rest) = rest.split_at_checked(usize::from(count) * 4)?;
        let number = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        let mut receiver = None;
        if count > 0 {
            let (id, after) = rest.split_at_checked(8)?;
            receiver = id.try_into().ok();
            rest = after;
        }
        let mut id = None;
        if !only_confirms {
            let (bytes, after) = rest.split_at_checked(4)?;
            id = Some(number(bytes));
            rest = after;
        }
        Some(Self {
            confirms: ids.chunks(4).map(number).collect(),
            receiver,
            id,
            payload: rest,
        })
    }
}

/// Looks for the flag "resend the wrapped key" in the server's first packet, a list of a type,
/// a length and a value each.
fn wants_key_again(mut payload: &[u8]) -> bool {
    while let Some((head, rest)) = payload.split_at_checked(4) {
        let length = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let Some((value, rest)) = rest.split_at_checked(length) else {
            return false;
        };
        if head[..2] == [0, 1] && value.len() == 2 {
            return value[1] & 1 == 1;
        }
        payload = rest;
    }
    false
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    rand::fill(&mut bytes[..]);
    bytes
}

fn push_text(message: &mut Vec<u8>, text: &str) {
    message.extend((text.len() as u16 + 1).to_be_bytes());
    message.extend(text.as_bytes());
    message.push(0);
}

fn key_message(
    profile: &OpenVpnProfile,
    tcp: bool,
    login: Option<&Login>,
    material: &Material,
) -> Vec<u8> {
    // Four zeros, and the only method there is.
    let mut message = vec![0, 0, 0, 0, 2];
    message.extend(material.secret);
    message.extend(material.random.concat());

    // Servers without negotiation go by the cipher in here, and log other differences.
    let cipher = profile.cipher.as_deref();
    let proto = if tcp { "TCPv4_CLIENT" } else { "UDPv4" };
    push_text(
        &mut message,
        &format!(
            "V4,dev-type tun,link-mtu 1549,tun-mtu 1500,proto {proto},cipher {},auth {},keysize 256,key-method 2,tls-client",
            cipher.unwrap_or("AES-256-GCM"),
            profile.auth
        ),
    );
    match login {
        Some(login) => {
            push_text(&mut message, &login.username);
            push_text(&mut message, &login.password);
        }
        None => message.extend([0; 4]),
    }

    let platform = match std::env::consts::OS {
        "macos" => "mac",
        "windows" => "win",
        other => other,
    };
    let mut ciphers = OFFERED.to_string();
    if let Some(cipher) = cipher.filter(|c| Cipher::parse(c).is_some()) {
        if !OFFERED.split(':').any(|c| c == cipher) {
            ciphers = format!("{ciphers}:{cipher}");
        }
    }
    push_text(
        &mut message,
        &format!(
            "IV_VER=2.6.0\nIV_PLAT={platform}\nIV_NCP=2\nIV_CIPHERS={ciphers}\nIV_PROTO={IV_PROTO}\nIV_COMP_STUB=1\nIV_COMP_STUBv2=1\nIV_LZO_STUB=1\nIV_GUI_VER=LeanBrowser\n"
        ),
    );
    message
}

/// The server's half of the key material, and the length of the message, once it is complete.
/// Empty texts that may follow are skipped later.
fn parse_key_message(text: &[u8]) -> Option<([[u8; 32]; 2], usize)> {
    let random = [
        text.get(5..37)?.try_into().ok()?,
        text.get(37..69)?.try_into().ok()?,
    ];
    let length = text.get(69..71)?;
    let end = 71 + usize::from(u16::from_be_bytes([length[0], length[1]]));
    (text.len() >= end).then_some((random, end))
}

fn explain(error: rustls::Error) -> Failure {
    Failure::Refused(match error {
        rustls::Error::InvalidCertificate(why) => {
            let why = match why {
                rustls::CertificateError::Other(why) => why.to_string(),
                why => why.to_string(),
            };
            format!("Could not make sure that this is the right server: {why}")
        }
        rustls::Error::AlertReceived(alert) => {
            format!("The server refused the certificate or settings in this profile ({alert:?})")
        }
        error => format!("Could not set up a secure connection with the server: {error}"),
    })
}
