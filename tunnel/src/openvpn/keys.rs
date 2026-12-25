//! Encryption of the IP packets, and the framing for servers with compression.

use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use ring::{aead, hmac};

const TAG: usize = 16;
const IV: usize = 16;
/// Agree on new keys well before the packet counter runs out.
const RENEW_AT: u32 = 0xff00_0000;

/// Two pairs of a cipher and a signing key, one per direction.
pub struct StaticKey<'a>(&'a [u8; 256]);

impl<'a> StaticKey<'a> {
    pub fn new(bytes: &'a [u8; 256]) -> Self {
        Self(bytes)
    }

    pub fn cipher(&self, i: usize) -> &'a [u8] {
        &self.0[i * 128..][..64]
    }

    pub fn hmac(&self, i: usize) -> &'a [u8] {
        &self.0[i * 128 + 64..][..64]
    }
}

pub fn hmac_algorithm(name: &str) -> Result<hmac::Algorithm, String> {
    match name {
        "SHA1" => Ok(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY),
        "SHA256" => Ok(hmac::HMAC_SHA256),
        "SHA384" => Ok(hmac::HMAC_SHA384),
        "SHA512" => Ok(hmac::HMAC_SHA512),
        _ => Err(format!("LeanBrowser does not support \"auth {name}\"")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cipher {
    Aes128Gcm,
    Aes256Gcm,
    ChaCha20,
    Aes128Cbc,
    Aes192Cbc,
    Aes256Cbc,
}

/// What to offer a server that lets the client choose.
pub const OFFERED: &str = "AES-256-GCM:AES-128-GCM:CHACHA20-POLY1305";

impl Cipher {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.to_ascii_uppercase().as_str() {
            "AES-128-GCM" => Self::Aes128Gcm,
            "AES-256-GCM" => Self::Aes256Gcm,
            "CHACHA20-POLY1305" => Self::ChaCha20,
            "AES-128-CBC" => Self::Aes128Cbc,
            "AES-192-CBC" => Self::Aes192Cbc,
            "AES-256-CBC" => Self::Aes256Cbc,
            _ => return None,
        })
    }
}

#[allow(clippy::large_enum_variant)] // There are only a few of them.
enum Half {
    Aead(aead::LessSafeKey, [u8; 8]),
    Cbc(Cipher, Vec<u8>, hmac::Key),
}

impl Half {
    fn new(cipher: Cipher, auth: &str, keys: &StaticKey, i: usize) -> Result<Self, String> {
        let aead = |algorithm: &'static aead::Algorithm| {
            let key = aead::UnboundKey::new(algorithm, &keys.cipher(i)[..algorithm.key_len()]);
            let iv = keys.hmac(i)[..8].try_into().expect("8 bytes");
            Ok(Self::Aead(
                aead::LessSafeKey::new(key.map_err(|_| "Could not use the VPN key")?),
                iv,
            ))
        };
        let cbc = |length| {
            let algorithm = hmac_algorithm(auth)?;
            let hmac_length = algorithm.digest_algorithm().output_len();
            Ok(Self::Cbc(
                cipher,
                keys.cipher(i)[..length].to_vec(),
                hmac::Key::new(algorithm, &keys.hmac(i)[..hmac_length]),
            ))
        };
        match cipher {
            Cipher::Aes128Gcm => aead(&aead::AES_128_GCM),
            Cipher::Aes256Gcm => aead(&aead::AES_256_GCM),
            Cipher::ChaCha20 => aead(&aead::CHACHA20_POLY1305),
            Cipher::Aes128Cbc => cbc(16),
            Cipher::Aes192Cbc => cbc(24),
            Cipher::Aes256Cbc => cbc(32),
        }
    }
}

pub struct DataKeys {
    send: Half,
    receive: Half,
    sent: u32,
    replay: Replay,
}

impl DataKeys {
    pub fn new(cipher: Cipher, auth: &str, material: &[u8; 256]) -> Result<Self, String> {
        let keys = StaticKey::new(material);
        Ok(Self {
            send: Half::new(cipher, auth, &keys, 0)?,
            receive: Half::new(cipher, auth, &keys, 1)?,
            sent: 0,
            replay: Replay::default(),
        })
    }

    pub fn worn_out(&self) -> bool {
        self.sent >= RENEW_AT
    }

    /// Encrypts a packet and puts `head` in front.
    pub fn seal(&mut self, head: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        self.sent = self.sent.checked_add(1)?;
        let count = self.sent.to_be_bytes();
        let mut packet = Vec::with_capacity(head.len() + data.len() + 100);
        packet.extend(head);
        match &self.send {
            Half::Aead(key, iv) => {
                packet.extend(count);
                let aad = aead::Aad::from(signed_part(&packet).to_vec());
                packet.extend([0; TAG]);
                let start = packet.len();
                packet.extend(data);
                let tag = key
                    .seal_in_place_separate_tag(nonce(count, iv), aad, &mut packet[start..])
                    .ok()?;
                packet[start - TAG..start].copy_from_slice(tag.as_ref());
            }
            Half::Cbc(cipher, key, hmac) => {
                let iv: [u8; IV] = rand::random();
                let plain = [&count, data].concat();
                let encrypted = match cipher {
                    Cipher::Aes128Cbc => cbc_encrypt::<aes::Aes128>(key, &iv, &plain),
                    Cipher::Aes192Cbc => cbc_encrypt::<aes::Aes192>(key, &iv, &plain),
                    _ => cbc_encrypt::<aes::Aes256>(key, &iv, &plain),
                }?;
                let body = [&iv[..], &encrypted].concat();
                packet.extend(hmac::sign(hmac, &body).as_ref());
                packet.extend(body);
            }
        }
        Some(packet)
    }

    /// Decrypts a packet that has `head` bytes in front. `None` if it is not from the server, or
    /// was already received.
    pub fn open(&mut self, packet: &[u8], head: usize) -> Option<Vec<u8>> {
        let (count, data) = match &self.receive {
            Half::Aead(key, iv) => {
                let start = head + 4 + TAG;
                if packet.len() < start {
                    return None;
                }
                let count: [u8; 4] = packet[head..head + 4].try_into().ok()?;
                let aad = aead::Aad::from(signed_part(&packet[..head + 4]));
                let mut data = [&packet[start..], &packet[head + 4..start]].concat();
                let length = key
                    .open_in_place(nonce(count, iv), aad, &mut data)
                    .ok()?
                    .len();
                data.truncate(length);
                (count, data)
            }
            Half::Cbc(cipher, key, hmac) => {
                let length = hmac.algorithm().digest_algorithm().output_len();
                let (tag, body) = packet.get(head..)?.split_at_checked(length)?;
                hmac::verify(hmac, body, tag).ok()?;
                let (iv, data) = body.split_at_checked(IV)?;
                let iv = iv.try_into().ok()?;
                let mut data = match cipher {
                    Cipher::Aes128Cbc => cbc_decrypt::<aes::Aes128>(key, iv, data),
                    Cipher::Aes192Cbc => cbc_decrypt::<aes::Aes192>(key, iv, data),
                    _ => cbc_decrypt::<aes::Aes256>(key, iv, data),
                }?;
                let count = data.get(..4)?.try_into().ok()?;
                data.drain(..4);
                (count, data)
            }
        };
        self.replay
            .accept(u32::from_be_bytes(count))
            .then_some(data)
    }
}

/// The head is signed too, but only if it holds the number of this client.
fn signed_part(head_and_count: &[u8]) -> &[u8] {
    if head_and_count.len() == 8 {
        head_and_count
    } else {
        &head_and_count[1..]
    }
}

fn nonce(count: [u8; 4], iv: &[u8; 8]) -> aead::Nonce {
    let mut nonce = [0; 12];
    nonce[..4].copy_from_slice(&count);
    nonce[4..].copy_from_slice(iv);
    aead::Nonce::assume_unique_for_key(nonce)
}

fn cbc_encrypt<C>(key: &[u8], iv: &[u8; IV], data: &[u8]) -> Option<Vec<u8>>
where
    C: aes::cipher::BlockEncryptMut + aes::cipher::BlockCipher + aes::cipher::KeyInit,
{
    let cipher = cbc::Encryptor::<C>::new_from_slices(key, iv).ok()?;
    Some(cipher.encrypt_padded_vec_mut::<Pkcs7>(data))
}

fn cbc_decrypt<C>(key: &[u8], iv: &[u8; IV], data: &[u8]) -> Option<Vec<u8>>
where
    C: aes::cipher::BlockDecryptMut + aes::cipher::BlockCipher + aes::cipher::KeyInit,
{
    let cipher = cbc::Decryptor::<C>::new_from_slices(key, iv).ok()?;
    cipher.decrypt_padded_vec_mut::<Pkcs7>(data).ok()
}

/// Remembers which of the latest packets have arrived.
#[derive(Default)]
struct Replay {
    highest: u32,
    seen: u128,
}

impl Replay {
    fn accept(&mut self, count: u32) -> bool {
        if count > self.highest {
            let shift = count - self.highest;
            self.seen = self.seen.checked_shl(shift).unwrap_or(0) | 1;
            self.highest = count;
            return true;
        }
        let age = self.highest - count;
        if count == 0 || age >= 128 || self.seen >> age & 1 == 1 {
            return false;
        }
        self.seen |= 1 << age;
        true
    }
}

/// Servers with compression turned on expect a mark on every packet, compressed or not. This
/// client never compresses, since that can give away what is inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    None,
    /// `comp-lzo`: a byte in front.
    Front,
    /// `compress`: a byte in front, and the byte that was there moves to the end.
    Swap,
    /// `compress stub-v2`: only packets that start with the mark itself get one.
    V2,
}

const PLAIN: u8 = 0xfa;
const PLAIN_SWAP: u8 = 0xfb;
const MARK_V2: u8 = 0x50;

impl Framing {
    pub fn parse(option: &[String]) -> Self {
        match (option[0].as_str(), option.get(1).map(String::as_str)) {
            ("comp-lzo", _) | (_, Some("lzo")) => Self::Front,
            (_, Some("stub-v2" | "lz4-v2")) => Self::V2,
            (_, Some("migrate")) => Self::None,
            _ => Self::Swap,
        }
    }

    pub fn add(self, mut data: Vec<u8>) -> Vec<u8> {
        match self {
            Self::Front => data.insert(0, PLAIN),
            Self::Swap if !data.is_empty() => {
                data.push(data[0]);
                data[0] = PLAIN_SWAP;
            }
            Self::V2 if data.first() == Some(&MARK_V2) => {
                data.splice(0..0, [MARK_V2, 0]);
            }
            _ => {}
        }
        data
    }

    /// Fails for a packet that is compressed.
    pub fn remove(self, mut data: Vec<u8>) -> Result<Vec<u8>, ()> {
        match (self, data.first().copied()) {
            (Self::None, _) | (_, None) => {}
            (Self::V2, Some(MARK_V2)) => {
                if data.get(1) != Some(&0) {
                    return Err(());
                }
                data.drain(..2);
            }
            (Self::V2, _) => {}
            (_, Some(PLAIN)) => {
                data.remove(0);
            }
            (_, Some(PLAIN_SWAP)) => {
                data.swap_remove(0);
            }
            _ => return Err(()),
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_comes_off_again() {
        for framing in [Framing::None, Framing::Front, Framing::Swap, Framing::V2] {
            for data in [vec![], vec![0x45], vec![0x45, 1, 2], vec![MARK_V2, 9, 8]] {
                assert_eq!(framing.remove(framing.add(data.clone())), Ok(data));
            }
        }
        assert!(Framing::Front.remove(vec![0x66, 1]).is_err());
        assert!(Framing::V2.remove(vec![MARK_V2, 1]).is_err());
    }

    #[test]
    fn refuses_repeated_packets() {
        let mut replay = Replay::default();
        assert!(!replay.accept(0));
        assert!(replay.accept(1));
        assert!(!replay.accept(1));
        assert!(replay.accept(100));
        assert!(replay.accept(50));
        assert!(!replay.accept(50));
        assert!(replay.accept(1000));
        assert!(!replay.accept(100));
        assert!(!replay.accept(1000));
    }
}
