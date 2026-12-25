//! The outer layer of the packets that set up the connection: `tls-auth`, `tls-crypt` and
//! `tls-crypt-v2`.

use super::keys::{hmac_algorithm, StaticKey};
use aes::cipher::{KeyIvInit, StreamCipher};
use base64::{engine::general_purpose::STANDARD, Engine};
use lean_browser_core::openvpn::{ControlKey, OpenVpnProfile};
use ring::hmac;
use std::time::{SystemTime, UNIX_EPOCH};

type Aes256Ctr = ctr::Ctr128BE<aes::Aes256>;

/// The packet's kind and the sender's session.
const HEAD: usize = 9;
const STAMP: usize = 8;
const CRYPT_TAG: usize = 32;

pub enum Wrap {
    Plain,
    Auth {
        send: hmac::Key,
        receive: hmac::Key,
        count: u32,
    },
    Crypt {
        send: (hmac::Key, [u8; 32]),
        receive: (hmac::Key, [u8; 32]),
        count: u32,
        /// For `tls-crypt-v2`: this client's key as only the server can read it.
        wrapped_key: Option<Vec<u8>>,
    },
}

impl Wrap {
    pub fn new(profile: &OpenVpnProfile) -> Result<Self, String> {
        let crypt = |keys: &[u8], count, wrapped_key| {
            let keys = StaticKey::new(keys.try_into().ok()?);
            let half = |i: usize| {
                let key = hmac::Key::new(hmac::HMAC_SHA256, &keys.hmac(i)[..32]);
                Some((key, keys.cipher(i)[..32].try_into().ok()?))
            };
            Some(Self::Crypt {
                send: half(1)?,
                receive: half(0)?,
                count,
                wrapped_key,
            })
        };
        match &profile.control_key {
            None => Ok(Self::Plain),
            Some(ControlKey::Auth(text, direction)) => {
                let keys = static_key(text).ok_or("The <tls-auth> key is not readable")?;
                let keys = StaticKey::new(&keys);
                let algorithm = hmac_algorithm(&profile.auth)?;
                let length = algorithm.digest_algorithm().output_len();
                let key = |i: usize| hmac::Key::new(algorithm, &keys.hmac(i)[..length]);
                let (send, receive) = match direction {
                    None => (0, 0),
                    Some(0) => (0, 1),
                    Some(_) => (1, 0),
                };
                Ok(Self::Auth {
                    send: key(send),
                    receive: key(receive),
                    count: 0,
                })
            }
            Some(ControlKey::Crypt(text)) => static_key(text)
                .and_then(|keys| crypt(&keys, 0, None))
                .ok_or_else(|| "The <tls-crypt> key is not readable".into()),
            Some(ControlKey::CryptV2(text)) => {
                let base64: String = text.lines().filter(|l| !l.starts_with('-')).collect();
                STANDARD
                    .decode(base64.trim())
                    .ok()
                    .filter(|bytes| bytes.len() > 256)
                    // This count tells the server that the wrapped key can be sent again.
                    .and_then(|b| crypt(&b[..256], 0x0f00_0000, Some(b[256..].to_vec())))
                    .ok_or_else(|| "The <tls-crypt-v2> key is not readable".into())
            }
        }
    }

    pub fn wrapped_key(&self) -> Option<&[u8]> {
        match self {
            Self::Crypt { wrapped_key, .. } => wrapped_key.as_deref(),
            _ => None,
        }
    }

    pub fn seal(&mut self, head: [u8; HEAD], body: &[u8]) -> Vec<u8> {
        let mut packet = head.to_vec();
        match self {
            Self::Plain => packet.extend(body),
            Self::Auth { send, count, .. } => {
                let stamp = stamp(count);
                let tag = sign(send, &[&stamp, &head, body]);
                packet.extend(tag.as_ref());
                packet.extend(stamp);
                packet.extend(body);
            }
            Self::Crypt { send, count, .. } => {
                let stamp = stamp(count);
                let tag = sign(&send.0, &[&head, &stamp, body]);
                packet.extend(stamp);
                packet.extend(tag.as_ref());
                let start = packet.len();
                packet.extend(body);
                ctr(&send.1, tag.as_ref(), &mut packet[start..]);
            }
        }
        packet
    }

    /// The body of a packet, or `None` if it did not come from the server.
    pub fn open(&self, packet: &[u8]) -> Option<Vec<u8>> {
        let (head, rest) = packet.split_at_checked(HEAD)?;
        match self {
            Self::Plain => Some(rest.to_vec()),
            Self::Auth { receive, .. } => {
                let length = receive.algorithm().digest_algorithm().output_len();
                let (tag, signed) = rest.split_at_checked(length)?;
                let (stamp, body) = signed.split_at_checked(STAMP)?;
                verify(receive, &[stamp, head, body], tag)?;
                Some(body.to_vec())
            }
            Self::Crypt { receive, .. } => {
                let (stamp, rest) = rest.split_at_checked(STAMP)?;
                let (tag, body) = rest.split_at_checked(CRYPT_TAG)?;
                let mut body = body.to_vec();
                ctr(&receive.1, tag, &mut body);
                verify(&receive.0, &[head, stamp, &body], tag)?;
                Some(body)
            }
        }
    }
}

fn stamp(count: &mut u32) -> [u8; STAMP] {
    *count += 1;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let seconds = now.map_or(0, |d| d.as_secs()) as u32;
    let mut stamp = [0; STAMP];
    stamp[..4].copy_from_slice(&count.to_be_bytes());
    stamp[4..].copy_from_slice(&seconds.to_be_bytes());
    stamp
}

fn sign(key: &hmac::Key, parts: &[&[u8]]) -> hmac::Tag {
    let mut context = hmac::Context::with_key(key);
    parts.iter().for_each(|part| context.update(part));
    context.sign()
}

fn verify(key: &hmac::Key, parts: &[&[u8]], tag: &[u8]) -> Option<()> {
    hmac::verify(key, &parts.concat(), tag).ok()
}

fn ctr(key: &[u8; 32], tag: &[u8], data: &mut [u8]) {
    let iv: &[u8; 16] = tag[..16].try_into().expect("tags are longer");
    Aes256Ctr::new(key.into(), iv.into()).apply_keystream(data);
}

/// Reads the hex digits of an "OpenVPN Static key V1".
fn static_key(text: &str) -> Option<[u8; 256]> {
    let digits: Vec<u8> = text
        .lines()
        .map(str::trim)
        .skip_while(|l| !l.starts_with("-----BEGIN"))
        .skip(1)
        .take_while(|l| !l.starts_with('-'))
        .flat_map(str::bytes)
        .collect();
    let bytes: Option<Vec<u8>> = digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    bytes?.try_into().ok()
}
