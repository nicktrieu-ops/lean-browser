use crate::openvpn::{parse_openvpn_config, Login, OpenVpnProfile};
use crate::servers::{Server, ServerList};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VpnState {
    #[default]
    Disconnected,
    Connecting,
    /// The server has answered, and pages load through it.
    Connected {
        server_name: String,
        endpoint: String,
    },
    /// The server stopped answering. Pages do not load until it is back.
    Reconnecting,
    Error(String),
}

/// An address with a prefix length, such as `10.0.0.0/8`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpNet {
    pub addr: IpAddr,
    pub prefix: u8,
}

impl IpNet {
    pub fn parse(text: &str) -> Option<Self> {
        let (addr, prefix) = match text.split_once('/') {
            Some((addr, prefix)) => (addr.parse().ok()?, Some(prefix.parse().ok()?)),
            None => (text.parse().ok()?, None),
        };
        let max = if matches!(addr, IpAddr::V4(_)) {
            32
        } else {
            128
        };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Self { addr, prefix })
    }

    pub fn contains(&self, other: IpAddr) -> bool {
        match (self.addr, other) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                let shift = 32 - u32::from(self.prefix);
                u32::from(a).checked_shr(shift) == u32::from(b).checked_shr(shift)
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                let shift = 128 - u32::from(self.prefix);
                u128::from(a).checked_shr(shift) == u128::from(b).checked_shr(shift)
            }
            _ => false,
        }
    }
}

/// A parsed WireGuard `.conf` file.
#[derive(Clone)]
pub struct WireGuardProfile {
    pub name: String,
    pub private_key: [u8; 32],
    pub addresses: Vec<IpNet>,
    pub dns: Vec<IpAddr>,
    pub mtu: Option<u16>,
    pub public_key: [u8; 32],
    pub preshared_key: Option<[u8; 32]>,
    /// `host:port` of the server.
    pub endpoint: String,
    pub allowed_ips: Vec<IpNet>,
    pub persistent_keepalive: Option<u16>,
    pub raw_config: String,
}

/// Leaves the keys out, so they cannot end up in a log.
impl fmt::Debug for WireGuardProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuardProfile")
            .field("name", &self.name)
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum VpnProfile {
    WireGuard(Box<WireGuardProfile>),
    OpenVpn(Box<OpenVpnProfile>),
}

impl VpnProfile {
    /// Reads a WireGuard `.conf` or an OpenVPN `.ovpn` file, whichever it turns out to be.
    pub fn parse(name: impl Into<String>, raw: &str) -> Result<Self, String> {
        let mut lines = raw.lines().map(|l| l.trim().to_ascii_lowercase());
        if lines.any(|l| l == "[interface]" || l == "[peer]") {
            return parse_wireguard_config(name, raw).map(|p| Self::WireGuard(Box::new(p)));
        }
        let mut words = raw.lines().filter_map(|l| l.split_whitespace().next());
        if words.any(|w| ["client", "remote", "<ca>", "tls-client"].contains(&w)) {
            return parse_openvpn_config(name, raw).map(|p| Self::OpenVpn(Box::new(p)));
        }
        Err("This is neither a WireGuard .conf nor an OpenVPN .ovpn file".into())
    }

    pub fn name(&self) -> &str {
        match self {
            Self::WireGuard(p) => &p.name,
            Self::OpenVpn(p) => &p.name,
        }
    }

    pub fn raw_config(&self) -> &str {
        match self {
            Self::WireGuard(p) => &p.raw_config,
            Self::OpenVpn(p) => &p.raw_config,
        }
    }

    /// The server, or the first of them.
    pub fn endpoint(&self) -> String {
        match self {
            Self::WireGuard(p) => p.endpoint.clone(),
            Self::OpenVpn(p) => p
                .remotes
                .first()
                .map(ToString::to_string)
                .unwrap_or_default(),
        }
    }

    /// Whether the server wants a username and password.
    pub fn asks_login(&self) -> bool {
        matches!(self, Self::OpenVpn(p) if p.asks_login)
    }

    pub fn is_wireguard(&self) -> bool {
        matches!(self, Self::WireGuard(_))
    }

    pub fn login(&self) -> Option<&Login> {
        match self {
            Self::OpenVpn(p) => p.login.as_ref(),
            Self::WireGuard(_) => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VpnStatus {
    pub state: VpnState,
    /// The profile that pages go through, set while the VPN is on. Filled in by the shell.
    pub active_profile: Option<String>,
    pub profiles: Vec<String>,
    /// The profiles that need a username and password, with the saved username or "".
    pub logins: BTreeMap<String, String>,
    /// The servers that come with the app, best first.
    pub servers: Vec<Server>,
}

/// The imported profiles, and the state of the tunnel as reported by the shell that runs it.
#[derive(Debug, Default)]
pub struct VpnManager {
    state: VpnState,
    profiles: Vec<VpnProfile>,
    pub servers: ServerList,
}

impl VpnManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a profile, in place of one with the same name.
    pub fn add(&mut self, profile: VpnProfile) {
        self.remove(profile.name());
        self.profiles.push(profile);
    }

    pub fn set_login(&mut self, name: &str, login: Login) {
        for profile in &mut self.profiles {
            if let VpnProfile::OpenVpn(profile) = profile {
                if profile.name == name {
                    profile.login = Some(login.clone());
                }
            }
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.profiles.retain(|p| p.name() != name);
    }

    /// An imported profile, or one of the servers that come with the app.
    pub fn profile(&self, name: &str) -> Option<VpnProfile> {
        let imported = self.profiles.iter().find(|p| p.name() == name).cloned();
        imported.or_else(|| {
            let profile = self.servers.profile(name)?;
            Some(VpnProfile::OpenVpn(Box::new(profile)))
        })
    }

    pub fn profiles(&self) -> &[VpnProfile] {
        &self.profiles
    }

    pub fn set_state(&mut self, state: VpnState) {
        self.state = state;
    }

    pub fn status(&self) -> VpnStatus {
        VpnStatus {
            state: self.state.clone(),
            active_profile: None,
            profiles: self.profiles.iter().map(|p| p.name().into()).collect(),
            logins: self
                .profiles
                .iter()
                .filter(|p| p.asks_login())
                .map(|p| {
                    let username = p.login().map(|l| l.username.clone());
                    (p.name().into(), username.unwrap_or_default())
                })
                .collect(),
            servers: self.servers.servers().to_vec(),
        }
    }
}

fn parse_key(field: &str, value: &str) -> Result<[u8; 32], String> {
    STANDARD
        .decode(value)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| format!("{field} is not a valid WireGuard key"))
}

fn parse_list<T>(
    field: &str,
    value: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<Vec<T>, String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| parse(item).ok_or_else(|| format!("{field} has an invalid address: {item}")))
        .collect()
}

pub fn parse_wireguard_config(
    name: impl Into<String>,
    raw: &str,
) -> Result<WireGuardProfile, String> {
    let mut has_interface = false;
    let mut peers = 0;
    let mut private_key = None;
    let mut public_key = None;
    let mut preshared_key = None;
    let mut addresses = Vec::new();
    let mut endpoint = None;
    let mut dns = Vec::new();
    let mut mtu = None;
    let mut allowed_ips = Vec::new();
    let mut persistent_keepalive = None;
    let mut section = String::new();

    for line in raw.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed.to_ascii_lowercase();
            match section.as_str() {
                "[interface]" => has_interface = true,
                "[peer]" => peers += 1,
                _ => {}
            }
            continue;
        }

        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let val = val.trim();

        match (section.as_str(), key.as_str()) {
            ("[interface]", "privatekey") => private_key = Some(parse_key("PrivateKey", val)?),
            ("[interface]", "address") => {
                addresses.extend(parse_list("Address", val, IpNet::parse)?)
            }
            // Entries that are not addresses are search domains, which a browser has no use for.
            ("[interface]", "dns") => dns.extend(
                val.split(',')
                    .filter_map(|s| s.trim().parse::<IpAddr>().ok()),
            ),
            ("[interface]", "mtu") => mtu = val.parse().ok(),
            ("[peer]", "publickey") => public_key = Some(parse_key("PublicKey", val)?),
            ("[peer]", "presharedkey") => preshared_key = Some(parse_key("PresharedKey", val)?),
            ("[peer]", "endpoint") => endpoint = Some(val.to_string()),
            ("[peer]", "allowedips") => {
                allowed_ips.extend(parse_list("AllowedIPs", val, IpNet::parse)?)
            }
            ("[peer]", "persistentkeepalive") => persistent_keepalive = val.parse().ok(),
            _ => {}
        }
    }

    if !has_interface || peers == 0 {
        return Err("WireGuard config must contain both [Interface] and [Peer] sections".into());
    }
    if peers > 1 {
        return Err("WireGuard configs with more than one [Peer] are not supported".into());
    }
    if addresses.is_empty() {
        return Err("WireGuard config is missing [Interface] Address".into());
    }
    if allowed_ips.is_empty() {
        return Err("WireGuard config is missing [Peer] AllowedIPs".into());
    }

    Ok(WireGuardProfile {
        name: name.into(),
        private_key: private_key.ok_or("WireGuard config is missing PrivateKey")?,
        addresses,
        dns,
        mtu,
        public_key: public_key.ok_or("WireGuard config is missing PublicKey")?,
        preshared_key,
        endpoint: endpoint.ok_or("WireGuard config is missing [Peer] Endpoint")?,
        allowed_ips,
        persistent_keepalive,
        raw_config: raw.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_WG: &str = r#"
[Interface]
PrivateKey = cHJpdmF0ZWtleXBsYWNlaG9sZGVyMDAwMDAwMDAwMDA=
Address = 10.66.66.2/32, fd00::2/128
DNS = 1.1.1.1, 1.0.0.1, corp.example

[Peer]
PublicKey = cHVibGlja2V5cGxhY2Vob2xkZXIwMDAwMDAwMDAwMDA=
Endpoint = sg1.example.vpn:51820
AllowedIPs = 0.0.0.0/0, ::/0
PersistentKeepalive = 25
"#;

    #[test]
    fn parses_a_profile() {
        let profile = parse_wireguard_config("Singapore", SAMPLE_WG).unwrap();
        assert_eq!(&profile.private_key[..10], b"privatekey");
        assert_eq!(profile.addresses.len(), 2);
        assert_eq!(profile.dns.len(), 2);
        assert_eq!(profile.allowed_ips.len(), 2);
        assert_eq!(profile.persistent_keepalive, Some(25));
        assert!(!format!("{profile:?}").contains("cHJpdmF0"));
    }

    #[test]
    fn importing_never_reports_a_connection() {
        let mut vpn = VpnManager::new();
        for _ in 0..2 {
            vpn.add(VpnProfile::parse("Singapore", SAMPLE_WG).unwrap());
        }
        assert_eq!(vpn.status().profiles, ["Singapore"]);
        assert_eq!(vpn.status().state, VpnState::Disconnected);
        vpn.remove("Singapore");
        assert!(vpn.status().profiles.is_empty());
    }

    #[test]
    fn recognizes_the_kind_of_file() {
        let ovpn = "client\nremote a.example\nauth-user-pass\n<ca>\nx\n</ca>\n";
        let profile = VpnProfile::parse("A", ovpn).unwrap();
        assert_eq!(profile.endpoint(), "a.example:1194");
        let mut vpn = VpnManager::new();
        vpn.add(profile);
        assert_eq!(vpn.status().logins["A"], "");
        let login = Login {
            username: "me".into(),
            password: "secret".into(),
        };
        vpn.set_login("A", login);
        assert_eq!(vpn.status().logins["A"], "me");
        assert!(!format!("{vpn:?}").contains("secret"));
        assert!(VpnProfile::parse("B", "hello").is_err());
    }

    #[test]
    fn rejects_invalid_configs() {
        for (from, to) in [
            ("[Peer]", "[Other]"),
            ("cHVibGlja2V5", "short"),
            ("10.66.66.2/32", "10.66.66.2/33"),
            ("Endpoint", "Nothing"),
            ("AllowedIPs", "Nothing"),
        ] {
            let broken = SAMPLE_WG.replace(from, to);
            assert!(parse_wireguard_config("Bad", &broken).is_err(), "{to}");
        }
    }

    #[test]
    fn matches_networks() {
        let net = |s| IpNet::parse(s).unwrap();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(net("0.0.0.0/0").contains(ip("8.8.8.8")));
        assert!(!net("0.0.0.0/0").contains(ip("::1")));
        assert!(net("10.1.0.0/16").contains(ip("10.1.2.3")));
        assert!(!net("10.1.0.0/16").contains(ip("10.2.2.3")));
        assert!(net("::/0").contains(ip("2606:4700::1")));
        assert!(!net("1.2.3.4").contains(ip("1.2.3.5")));
    }
}
