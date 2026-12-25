//! What the server tells a client after it has signed in.

use super::keys::{Cipher, Framing};
use crate::link::{Network, DEFAULT_MTU};
use lean_browser_core::openvpn::{split_option, Login, OpenVpnProfile};
use lean_browser_core::IpNet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

/// OpenVPN's own default for clients.
const RESTART_AFTER: Duration = Duration::from_secs(120);

#[derive(Debug)]
pub struct Settings {
    pub network: Network,
    pub cipher: Cipher,
    pub framing: Framing,
    /// The number of this client, which the server uses to recognize it on another network.
    pub peer: Option<u32>,
    /// Derive the packet keys with TLS's own exporter.
    pub export_keys: bool,
    pub ping: Duration,
    /// Connect again after this much silence.
    pub restart: Option<Duration>,
    /// Use this from now on instead of the password.
    pub token: Option<Login>,
}

impl Settings {
    /// `pushed` holds the options of the server's reply, separated by commas.
    pub fn new(
        profile: &OpenVpnProfile,
        login: Option<&Login>,
        pushed: &str,
    ) -> Result<Self, String> {
        let pushed = pushed
            .split(',')
            .filter(|option| {
                let filter = profile.filters.iter().find(|(_, f)| option.starts_with(f));
                filter.is_none_or(|(accept, _)| *accept)
            })
            .map(split_option);

        let mut addresses = Vec::new();
        let mut allowed = Vec::new();
        let mut dns = Vec::new();
        let mut cipher = profile.cipher.clone();
        let mut framing = Framing::None;
        let mut peer = None;
        let mut export_keys = false;
        let mut ping = Duration::from_secs(10);
        let mut restart = Some(RESTART_AFTER);
        let mut token = None;
        let mut token_user = None;

        for option in profile.options.iter().cloned().chain(pushed) {
            let arg = |i: usize| option.get(i).map(String::as_str);
            let seconds = || arg(1).and_then(|s| s.parse().ok());
            match arg(0).unwrap_or("") {
                "ifconfig" => {
                    if let Some(addr) = arg(1).and_then(|a| a.parse::<Ipv4Addr>().ok()) {
                        addresses.retain(|a: &IpNet| !a.addr.is_ipv4());
                        addresses.push(host(addr.into()));
                        // The other end's address, or a mask, depending on the server's layout.
                        allowed.extend(net(arg(1), arg(2)));
                    }
                }
                "ifconfig-ipv6" => {
                    if let Some(net) = arg(1).and_then(IpNet::parse) {
                        addresses.retain(|a: &IpNet| a.addr.is_ipv4());
                        addresses.push(host(net.addr));
                        allowed.push(net);
                    }
                }
                "route" => allowed.extend(net(arg(1), arg(2).or(Some("255.255.255.255")))),
                "route-ipv6" => allowed.extend(arg(1).and_then(IpNet::parse)),
                "redirect-gateway" => {
                    if !option.iter().any(|o| o == "!ipv4") {
                        allowed.push(all(Ipv4Addr::UNSPECIFIED.into()));
                    }
                    if option.iter().any(|o| o == "ipv6") {
                        allowed.push(all(Ipv6Addr::UNSPECIFIED.into()));
                    }
                }
                "dhcp-option" if matches!(arg(1), Some("DNS" | "DNS6")) => {
                    dns.extend(arg(2).and_then(|a| a.parse::<IpAddr>().ok()))
                }
                "cipher" => cipher = arg(1).map(Into::into),
                "comp-lzo" | "compress" => framing = Framing::parse(&option),
                "peer-id" => peer = arg(1).and_then(|p| p.parse().ok()),
                "key-derivation" => export_keys = arg(1) == Some("tls-ekm"),
                "protocol-flags" => export_keys |= option.iter().any(|o| o == "tls-ekm"),
                "ping" => {
                    if let Some(s) = seconds().filter(|s| *s > 0) {
                        ping = Duration::from_secs(s);
                    }
                }
                "ping-restart" => {
                    if let Some(s) = seconds() {
                        restart = (s > 0).then(|| Duration::from_secs(s));
                    }
                }
                "auth-token" => token = arg(1).map(String::from),
                "auth-token-user" => {
                    token_user = arg(1)
                        .and_then(|user| base64::Engine::decode(&BASE64, user).ok())
                        .and_then(|user| String::from_utf8(user).ok())
                }
                _ => {}
            }
        }

        if addresses.is_empty() {
            return Err("The server did not give this device an address".into());
        }
        let cipher = cipher.unwrap_or_else(|| "BF-CBC".into());
        let username = token_user.or(login.map(|l| l.username.clone()));
        Ok(Self {
            network: Network {
                server: String::new(),
                addresses,
                dns,
                allowed,
                mtu: DEFAULT_MTU,
            },
            cipher: Cipher::parse(&cipher).ok_or_else(|| {
                format!("The server uses {cipher} encryption, which LeanBrowser does not support")
            })?,
            framing,
            peer,
            export_keys,
            ping,
            restart,
            token: token.map(|password| Login {
                username: username.unwrap_or_default(),
                password,
            }),
        })
    }
}

const BASE64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn host(addr: IpAddr) -> IpNet {
    let prefix = if addr.is_ipv4() { 32 } else { 128 };
    IpNet { addr, prefix }
}

fn all(addr: IpAddr) -> IpNet {
    IpNet { addr, prefix: 0 }
}

/// An address with a mask, or without one if the second part is an address as well.
fn net(addr: Option<&str>, mask: Option<&str>) -> Option<IpNet> {
    let addr: Ipv4Addr = addr?.parse().ok()?;
    let mask: Ipv4Addr = mask?.parse().ok()?;
    let bits = u32::from(mask);
    if bits.leading_ones() + bits.trailing_zeros().min(32) == 32 {
        let prefix = bits.leading_ones() as u8;
        let addr = addr.into();
        return Some(IpNet { addr, prefix });
    }
    Some(host(mask.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lean_browser_core::openvpn::parse_openvpn_config;

    fn settings(config: &str, pushed: &str) -> Result<Settings, String> {
        let config = format!("remote a.example\n<ca>\nx\n</ca>\n{config}");
        let login = Login {
            username: "me".into(),
            password: "x".into(),
        };
        Settings::new(
            &parse_openvpn_config("A", &config).unwrap(),
            Some(&login),
            pushed,
        )
    }

    fn allows(settings: &Settings, addr: &str) -> bool {
        let addr = addr.parse().unwrap();
        settings.network.allowed.iter().any(|n| n.contains(addr))
    }

    #[test]
    fn reads_a_provider_reply() {
        let pushed =
            "redirect-gateway def1,dhcp-option DNS 10.8.8.1,sndbuf 524288,explicit-exit-notify,\
            comp-lzo no,route-gateway 10.8.8.1,topology subnet,ping 60,ping-restart 180,\
            ifconfig 10.8.8.5 255.255.255.0,peer-id 3,cipher AES-256-GCM,auth-token abc";
        let settings = settings("cipher AES-256-CBC", pushed).unwrap();
        assert_eq!(settings.network.addresses, [host([10, 8, 8, 5].into())]);
        assert_eq!(settings.network.dns, [IpAddr::from([10, 8, 8, 1])]);
        assert!(allows(&settings, "8.8.8.8") && !allows(&settings, "2606::1"));
        assert_eq!(settings.cipher, Cipher::Aes256Gcm);
        assert_eq!(settings.framing, Framing::Front);
        assert_eq!(settings.peer, Some(3));
        assert_eq!(settings.restart, Some(Duration::from_secs(180)));
        let token = settings.token.unwrap();
        assert_eq!((&*token.username, &*token.password), ("me", "abc"));
    }

    #[test]
    fn follows_the_routes() {
        let pushed = "route 192.168.7.0 255.255.255.0,route 10.1.1.1,topology net30,\
            ifconfig 10.8.0.6 10.8.0.5,ifconfig-ipv6 fd00::5/64 fd00::1,route-ipv6 2000::/3";
        let v4_only = settings(
            "cipher AES-128-GCM\npull-filter ignore \"route-ipv6\"",
            pushed,
        );
        assert!(!allows(&v4_only.unwrap(), "2606::1"));
        let settings = settings("cipher AES-128-GCM", pushed).unwrap();
        for addr in ["192.168.7.9", "10.1.1.1", "10.8.0.5", "2606::1", "fd00::9"] {
            assert!(allows(&settings, addr), "{addr}");
        }
        assert!(!allows(&settings, "8.8.8.8") && !allows(&settings, "10.1.1.2"));
        assert!(settings.token.is_none());
    }

    #[test]
    fn refuses_old_encryption() {
        let error = settings("", "ifconfig 10.8.0.2 255.255.255.0").unwrap_err();
        assert!(error.contains("BF-CBC"));
        assert!(settings("cipher AES-256-CBC", "ping 5").is_err());
    }
}
