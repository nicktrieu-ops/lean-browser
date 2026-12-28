//! Reads OpenVPN `.ovpn` files.

use std::fmt;

const VERBATIM: &[&str] = &[
    "ca",
    "cert",
    "key",
    "extra-certs",
    "tls-auth",
    "tls-crypt",
    "tls-crypt-v2",
    "crl-verify",
    "auth-user-pass",
];

/// What a server may also send after connecting. See [`split_option`] for the format.
const PUSHABLE: &[&str] = &[
    "ifconfig",
    "ifconfig-ipv6",
    "route",
    "route-ipv6",
    "redirect-gateway",
    "dhcp-option",
    "comp-lzo",
    "compress",
    "ping",
    "ping-restart",
];

#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub username: String,
    pub password: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Login")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub host: String,
    pub port: u16,
    pub tcp: bool,
}

impl fmt::Display for Remote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.host, self.port)
    }
}

/// An extra key that hides or signs the packets that set up the connection. The text is as in
/// the file.
#[derive(Clone)]
pub enum ControlKey {
    /// `tls-auth`, with the key direction.
    Auth(String, Option<u8>),
    /// `tls-crypt`
    Crypt(String),
    /// `tls-crypt-v2`
    CryptV2(String),
}

/// The name that the server's certificate must have (`verify-x509-name`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerName {
    Subject(String),
    Name(String),
    NamePrefix(String),
}

/// A parsed OpenVPN `.ovpn` file.
#[derive(Clone)]
pub struct OpenVpnProfile {
    pub name: String,
    /// The servers to try, in this order unless `random` is set.
    pub remotes: Vec<Remote>,
    pub random: bool,
    /// Set if the servers have different owners. Not something a file can ask for.
    pub unrelated_servers: Option<UnrelatedServers>,
    pub ca: String,
    /// The client certificate and its private key.
    pub cert: Option<(String, String)>,
    pub crl: Option<String>,
    pub control_key: Option<ControlKey>,
    /// Only accept certificates that are marked as a server's.
    pub require_server_cert: bool,
    pub server_name: Option<ServerName>,
    /// The `cipher` and `auth` lines, in upper case.
    pub cipher: Option<String>,
    pub auth: String,
    /// Seconds after which to agree on new keys, 0 for never.
    pub renew_after: u64,
    /// Lines that a server may also push.
    pub options: Vec<Vec<String>>,
    /// `pull-filter` lines: whether to accept, and the start of the pushed option.
    pub filters: Vec<(bool, String)>,
    pub asks_login: bool,
    pub login: Option<Login>,
    pub raw_config: String,
}

/// Servers with different owners: one that refuses or is slow says nothing about the others, and
/// one that lets clients in may still not lead anywhere.
#[derive(Debug, Clone)]
pub struct UnrelatedServers {
    /// `host:port` of a site. A server counts only once it can be reached through it.
    pub site: String,
    /// Start with the first server, and give it a real chance before the others are tried as well.
    pub prefer_first: bool,
    /// What one person can expect of each server, in bits per second. The faster ones are more likely
    /// to be tried early, but not always the same ones, so that the users spread across them.
    pub speeds: Vec<u64>,
    /// The `host:port` to try only when all others fail: the user asked for another server.
    pub avoid: Option<String>,
    /// What to say when none of them works.
    pub none_works: String,
}

/// Leaves the keys out, so they cannot end up in a log.
impl fmt::Debug for OpenVpnProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenVpnProfile")
            .field("name", &self.name)
            .field("remotes", &self.remotes)
            .finish_non_exhaustive()
    }
}

/// Splits a line into words, honoring quotes, backslashes and comments.
pub fn split_option(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some('\''), _) => word.get_or_insert_default().push(c),
            (_, '\\') => word.get_or_insert_default().extend(chars.next()),
            (Some(_), _) => word.get_or_insert_default().push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            (None, '#' | ';') if word.is_none() => break,
            (None, _) if c.is_whitespace() => words.extend(word.take()),
            (None, _) => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

fn is_tcp(proto: &str) -> bool {
    proto.starts_with("tcp")
}

pub fn parse_openvpn_config(name: impl Into<String>, raw: &str) -> Result<OpenVpnProfile, String> {
    let mut remotes: Vec<(String, Option<u16>, Option<bool>)> = Vec::new();
    let mut default_port = 1194;
    let mut default_tcp = false;
    let mut key_direction = None;
    let mut tls_auth = None;
    let mut tls_crypt = None;
    let mut cert = None;
    let mut key = None;
    let mut ca = None;
    let mut other_files = Vec::new();
    // Where the current <connection> block's servers start, and its own port and protocol.
    let mut block: Option<(usize, Option<u16>, Option<bool>)> = None;
    let mut profile = OpenVpnProfile {
        name: name.into(),
        remotes: Vec::new(),
        random: false,
        unrelated_servers: None,
        ca: String::new(),
        cert: None,
        crl: None,
        control_key: None,
        require_server_cert: false,
        server_name: None,
        cipher: None,
        auth: "SHA1".into(),
        renew_after: 3600,
        options: Vec::new(),
        filters: Vec::new(),
        asks_login: false,
        login: None,
        raw_config: raw.to_string(),
    };

    let mut lines = raw.trim_start_matches('\u{feff}').lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(tag) = trimmed
            .strip_prefix('<')
            .and_then(|t| t.strip_suffix('>'))
            .filter(|t| VERBATIM.contains(t))
        {
            let end = format!("</{tag}>");
            let mut text = String::new();
            loop {
                match lines.next() {
                    Some(line) if line.trim() == end => break,
                    Some(line) => {
                        text.push_str(line.trim_end());
                        text.push('\n');
                    }
                    None => return Err(format!("The OpenVPN file ends inside <{tag}>")),
                }
            }
            match tag {
                "ca" => ca = Some(text),
                // OpenVPN sends these along with the certificate.
                "cert" => cert = Some(text + cert.as_deref().unwrap_or("")),
                "extra-certs" => cert = Some(cert.unwrap_or_default() + &text),
                "key" => key = Some(text),
                "tls-auth" => tls_auth = Some(text),
                "tls-crypt" => tls_crypt = Some(ControlKey::Crypt(text)),
                "tls-crypt-v2" => tls_crypt = Some(ControlKey::CryptV2(text)),
                "crl-verify" => profile.crl = Some(text),
                _ => {
                    profile.asks_login = true;
                    let mut lines = text.lines();
                    if let (Some(username), Some(password)) = (lines.next(), lines.next()) {
                        profile.login = Some(Login {
                            username: username.into(),
                            password: password.into(),
                        });
                    }
                }
            }
            continue;
        }
        match trimmed {
            "<connection>" => {
                block = Some((remotes.len(), None, None));
                continue;
            }
            "</connection>" => {
                if let Some((start, port, tcp)) = block.take() {
                    for remote in &mut remotes[start..] {
                        remote.1 = remote.1.or(port);
                        remote.2 = remote.2.or(tcp);
                    }
                }
                continue;
            }
            _ => {}
        }

        let mut words = split_option(trimmed);
        let Some(option) = words
            .first()
            .map(|w| w.trim_start_matches("--").to_string())
        else {
            continue;
        };
        words[0] = option.clone();
        let arg = |i: usize| words.get(i).map(String::as_str);
        let unsupported = |what: &str| {
            Err(format!(
                "LeanBrowser does not support OpenVPN files that use {what}"
            ))
        };
        match option.as_str() {
            "remote" => {
                let host = arg(1).ok_or("The OpenVPN file has a remote line without a server")?;
                let port = match arg(2) {
                    Some(port) => Some(port.parse().map_err(|_| format!("Invalid port: {port}"))?),
                    None => None,
                };
                remotes.push((host.into(), port, arg(3).map(is_tcp)));
            }
            "port" | "rport" => {
                let port = arg(1).and_then(|p| p.parse().ok()).ok_or("Invalid port")?;
                match &mut block {
                    Some(block) => block.1 = Some(port),
                    None => default_port = port,
                }
            }
            "proto" => {
                let tcp = is_tcp(arg(1).unwrap_or(""));
                match &mut block {
                    Some(block) => block.2 = Some(tcp),
                    None => default_tcp = tcp,
                }
            }
            "remote-random" => profile.random = true,
            "dev" | "dev-type" if arg(1).is_some_and(|d| d.starts_with("tap")) => {
                return unsupported("a \"tap\" device")
            }
            "secret" => return unsupported("a static key (secret)"),
            "fragment" => return unsupported("fragment"),
            "http-proxy" | "socks-proxy" => return unsupported("a proxy"),
            "pkcs12" => return unsupported("a pkcs12 file"),
            "static-challenge" => return unsupported("a one-time code (static-challenge)"),
            "peer-fingerprint" => return unsupported("peer-fingerprint"),
            "key-direction" => key_direction = arg(1).and_then(|d| d.parse().ok()),
            "auth-user-pass" => profile.asks_login = true,
            "ca" | "cert" | "key" | "extra-certs" | "tls-auth" | "tls-crypt" | "tls-crypt-v2"
            | "crl-verify" => {
                if option == "tls-auth" {
                    key_direction = arg(2).and_then(|d| d.parse().ok()).or(key_direction);
                }
                if let Some(file) = arg(1).filter(|f| *f != "[inline]") {
                    other_files.push(file.to_string());
                }
            }
            "remote-cert-tls" => match arg(1) {
                Some("server") => profile.require_server_cert = true,
                _ => return unsupported("remote-cert-tls for anything but a server"),
            },
            "verify-x509-name" => {
                let name = arg(1).unwrap_or("").to_string();
                profile.server_name = Some(match arg(2) {
                    None | Some("subject") => ServerName::Subject(name),
                    Some("name") => ServerName::Name(name),
                    Some("name-prefix") => ServerName::NamePrefix(name),
                    Some(_) => return unsupported("this kind of verify-x509-name"),
                });
            }
            "cipher" => profile.cipher = arg(1).map(str::to_uppercase),
            "auth" => profile.auth = arg(1).unwrap_or("SHA1").to_uppercase(),
            "reneg-sec" => {
                profile.renew_after = arg(1).and_then(|s| s.parse().ok()).unwrap_or(3600)
            }
            "keepalive" => {
                for (option, value) in [("ping", arg(1)), ("ping-restart", arg(2))] {
                    if let Some(value) = value {
                        profile.options.push(vec![option.into(), value.into()]);
                    }
                }
            }
            "pull-filter" => {
                let start = arg(2).unwrap_or("").to_string();
                profile.filters.push((arg(1) == Some("accept"), start));
            }
            _ if PUSHABLE.contains(&option.as_str()) => profile.options.push(words),
            // The rest does not matter here, such as scripts and settings of the system's network.
            _ => {}
        }
    }

    if !other_files.is_empty() {
        return Err(format!(
            "This profile also needs {}. Choose it together with the .ovpn file.",
            other_files.join(", ")
        ));
    }
    if remotes.is_empty() {
        return Err("The OpenVPN file has no server (a line that starts with \"remote\")".into());
    }
    profile.remotes = remotes
        .into_iter()
        .map(|(host, port, tcp)| Remote {
            host,
            port: port.unwrap_or(default_port),
            tcp: tcp.unwrap_or(default_tcp),
        })
        .collect();
    profile.ca = ca.ok_or("The OpenVPN file has no <ca> certificate")?;
    profile.cert = match (cert, key) {
        (Some(cert), Some(key)) => Some((cert, key)),
        (None, None) => None,
        _ => return Err("The OpenVPN file needs both <cert> and <key>, or neither".into()),
    };
    profile.control_key =
        tls_crypt.or_else(|| tls_auth.map(|key| ControlKey::Auth(key, key_direction)));
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
client
dev tun
proto udp
remote nl.example.vpn 1194
remote de.example.vpn 443 tcp # backup
<connection>
remote se.example.vpn
port 80
proto tcp-client
</connection>
remote us.example.vpn
auth-user-pass
cipher aes-256-cbc
auth SHA512
remote-cert-tls server
verify-x509-name "My Server" name
key-direction 1
pull-filter ignore "ifconfig-ipv6 "
comp-lzo no
up /etc/openvpn/update-resolv-conf
<ca>
-----BEGIN CERTIFICATE-----
# not a comment
-----END CERTIFICATE-----
</ca>
<tls-auth>
secret
</tls-auth>
"#;

    #[test]
    fn parses_a_profile() {
        let profile = parse_openvpn_config("NL", SAMPLE).unwrap();
        let remotes: Vec<_> = profile
            .remotes
            .iter()
            .map(|r| (r.host.as_str(), r.port, r.tcp))
            .collect();
        assert_eq!(
            remotes,
            [
                ("nl.example.vpn", 1194, false),
                ("de.example.vpn", 443, true),
                ("se.example.vpn", 80, true),
                ("us.example.vpn", 1194, false),
            ]
        );
        assert!(profile.asks_login && profile.login.is_none());
        assert!(profile.require_server_cert);
        assert!(profile.ca.contains("# not a comment"));
        assert_eq!(profile.cipher.as_deref(), Some("AES-256-CBC"));
        assert_eq!(
            profile.server_name,
            Some(ServerName::Name("My Server".into()))
        );
        assert_eq!(profile.filters, [(false, "ifconfig-ipv6 ".to_string())]);
        assert_eq!(profile.options, [["comp-lzo", "no"]]);
        assert!(matches!(
            &profile.control_key,
            Some(ControlKey::Auth(key, Some(1))) if key == "secret\n"
        ));
        assert!(!format!("{profile:?}").contains("secret"));
    }

    #[test]
    fn explains_what_is_wrong() {
        for (from, to, message) in [
            ("dev tun", "dev tap0", "tap"),
            ("key-direction 1", "tls-crypt ta.key", "ta.key"),
            (
                "key-direction 1",
                "static-challenge \"Code\" 1",
                "one-time code",
            ),
            ("</ca>", "", "ends inside <ca>"),
            ("<ca>", "<cert>", "ends inside <cert>"),
            ("remote ", "remot ", "no server"),
            ("de.example.vpn 443", "de.example.vpn 4430000", "port"),
        ] {
            let broken = SAMPLE.replace(from, to);
            let error = parse_openvpn_config("Bad", &broken).unwrap_err();
            assert!(error.contains(message), "{to}: {error}");
        }
    }

    #[test]
    fn splits_like_openvpn() {
        assert_eq!(
            split_option(r#"a "b c" 'd\e' f\ g ;h"#),
            ["a", "b c", r"d\e", "f g"]
        );
        assert_eq!(split_option("a b#c \"\" # d"), ["a", "b#c", ""]);
        assert!(split_option("# remark").is_empty());
    }

    #[test]
    fn takes_a_login_from_the_file() {
        let config = SAMPLE.replace(
            "auth-user-pass",
            "<auth-user-pass>\nme\npass word\n</auth-user-pass>",
        );
        let login = parse_openvpn_config("NL", &config).unwrap().login.unwrap();
        assert_eq!(
            (login.username, login.password),
            ("me".into(), "pass word".into())
        );
    }
}
