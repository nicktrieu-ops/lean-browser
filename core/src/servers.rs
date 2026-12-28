//! The free servers that come with the app: VPN Gate's, as collected by
//! <https://github.com/9xN/auto-ovpn>. They differ only in their address, so that is all that is
//! kept of them, and all that is taken from an update.

use crate::openvpn::{parse_openvpn_config, OpenVpnProfile, UnrelatedServers};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

const BUILT_IN: &str = include_str!("../servers/servers.tsv");
const SHARED: &str = include_str!("../servers/servers.ovpn");
const MOST: usize = 500;
/// For a list that does not say how many people are on a server: about the middle of those that do.
const USUAL_SESSIONS: u64 = 60;
/// What LeanBrowser searches with, so a server that does not lead there is of no use.
const SITE: &str = "www.google.com:443";

/// Picks whichever of the servers answers first, starting with a few that are likely fast.
pub const BEST: &str = "Best available server";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub name: String,
    /// Two letters, such as "JP".
    pub country: String,
    /// In bits per second, as measured by VPN Gate.
    pub speed: u64,
    /// How many people were on it when the list was made.
    #[serde(skip)]
    sessions: u64,
    #[serde(skip)]
    remote: String,
}

impl Server {
    fn new(country: &str, host: &str, port: &str, proto: &str, speed: &str, sessions: &str) -> Option<Self> {
        let host: Ipv4Addr = host.parse().ok()?;
        let port: u16 = port.parse().ok()?;
        let local = host.is_private()
            || host.is_loopback()
            || host.is_link_local()
            || host.is_unspecified()
            || host.is_multicast()
            || host.is_broadcast();
        let country_ok = country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase());
        if local || port == 0 || !country_ok || !matches!(proto, "tcp" | "udp") {
            return None;
        }
        Some(Self {
            name: format!("{country} {host}:{port}"),
            country: country.into(),
            speed: speed.parse().unwrap_or(0),
            sessions: sessions.parse().unwrap_or(USUAL_SESSIONS),
            remote: format!("remote {host} {port} {proto}"),
        })
    }

    /// What one more person can expect of it. Not everyone loads something at the same time, and the
    /// number of people is out of date. Counting 40 more keeps an empty server from getting too
    /// large a share of the new ones: with 30 of the servers working, the first one gets about 11%.
    fn speed_each(&self) -> u64 {
        self.speed / (self.sessions + 40)
    }
}

/// The servers, best first.
#[derive(Debug, Clone)]
pub struct ServerList(Vec<Server>);

impl Default for ServerList {
    fn default() -> Self {
        Self::parse(BUILT_IN).expect("the built-in list has servers")
    }
}

impl ServerList {
    /// Reads a list as written by [`Self::to_text`].
    pub fn parse(text: &str) -> Option<Self> {
        Self::collect(text.lines().map(|line| {
            let mut parts = line.split('\t');
            let mut next = || parts.next();
            Server::new(next()?, next()?, next()?, next()?, next()?, next().unwrap_or(""))
        }))
    }

    /// Reads the `data.json` of auto-ovpn. `None` if there is no usable server in it.
    pub fn parse_update(json: &str) -> Option<Self> {
        #[derive(Deserialize)]
        struct Entry {
            countryshort: String,
            speed: String,
            #[serde(default)]
            numvpnsessions: String,
            openvpn_configdata_base64: String,
        }
        let data: serde_json::Value = serde_json::from_str(json).ok()?;
        let entries = data.get(0)?.get("servers")?.as_array()?;
        Self::collect(entries.iter().map(|entry| {
            let entry = Entry::deserialize(entry).ok()?;
            let config = STANDARD.decode(entry.openvpn_configdata_base64).ok()?;
            let config = String::from_utf8(config).ok()?;
            let words = |option| {
                let mut lines = config.lines().map(str::split_whitespace);
                lines.find_map(|mut line| (line.next()? == option).then_some(line))
            };
            let mut remote = words("remote")?;
            Server::new(
                &entry.countryshort,
                remote.next()?,
                remote.next()?,
                words("proto")?.next()?,
                &entry.speed,
                &entry.numvpnsessions,
            )
        }))
    }

    fn collect(servers: impl Iterator<Item = Option<Server>>) -> Option<Self> {
        let mut list: Vec<Server> = Vec::new();
        for server in servers.flatten() {
            if list.len() < MOST && list.iter().all(|s| s.name != server.name) {
                list.push(server);
            }
        }
        (!list.is_empty()).then_some(Self(list))
    }

    pub fn to_text(&self) -> String {
        let line = |s: &Server| {
            let remote = s.remote.trim_start_matches("remote ").replace(' ', "\t");
            format!("{}\t{remote}\t{}\t{}\n", s.country, s.speed, s.sessions)
        };
        self.0.iter().map(line).collect()
    }

    /// Keeps the server with this name if the new list, this one, does not have it.
    pub fn keep(&mut self, old: &Self, name: &str) {
        if self.0.iter().all(|s| s.name != name) {
            self.0
                .extend(old.0.iter().find(|s| s.name == name).cloned());
        }
    }

    pub fn servers(&self) -> &[Server] {
        &self.0
    }

    /// The profile for [`BEST`] or for the server with this name. Volunteers' servers come and go,
    /// so the others in the same country stand in for one that does not work.
    pub fn profile(&self, name: &str) -> Option<OpenVpnProfile> {
        let mut servers: Vec<&Server> = self.0.iter().collect();
        let mut none_works = "None of the free servers works from here right now. Check your \
             internet connection, and that this network allows VPNs"
            .to_string();
        if name != BEST {
            let chosen = self.0.iter().find(|s| s.name == name)?;
            servers.retain(|s| s.country == chosen.country);
            // Keeps the order of the rest.
            servers.sort_by_key(|s| s.name != name);
            none_works = match servers.len() {
                1 => format!(
                    "This server does not work right now. Choose another one, or \"{BEST}\""
                ),
                _ => format!(
                    "This server and the others in its country do not work right now. Choose \
                     another country, or \"{BEST}\""
                ),
            };
        }
        let remotes: Vec<_> = servers.iter().map(|s| s.remote.as_str()).collect();
        let config = format!("{}\n{SHARED}", remotes.join("\n"));
        let mut profile = parse_openvpn_config(name, &config).ok()?;
        profile.unrelated_servers = Some(UnrelatedServers {
            site: SITE.into(),
            prefer_first: name != BEST,
            speeds: servers.iter().map(|s| s.speed_each()).collect(),
            avoid: None,
            none_works,
        });
        Some(profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(config: &str) -> Option<ServerList> {
        let config = STANDARD.encode(config);
        ServerList::parse_update(&format!(
            r#"[{{"servers":[{{"countryshort":"JP","speed":"5000","numvpnsessions":"15","openvpn_configdata_base64":"{config}"}},{{}}]}}, 1]"#
        ))
    }

    #[test]
    fn has_built_in_servers() {
        let list = ServerList::default();
        assert_eq!(list.servers().len(), BUILT_IN.lines().count());
        assert_eq!(list.to_text(), BUILT_IN);
        let best = list.profile(BEST).unwrap();
        assert_eq!(best.remotes.len(), list.servers().len());
        for server in list.servers() {
            let profile = list.profile(&server.name).unwrap();
            let same_country = |s: &&Server| s.country == server.country;
            let count = list.servers().iter().filter(same_country).count();
            assert_eq!(profile.remotes.len(), count);
            assert!(server.name.ends_with(&profile.remotes[0].to_string()));
            let servers = profile.unrelated_servers.unwrap();
            assert!(servers.prefer_first);
            assert_eq!(servers.speeds.len(), count);
            assert_eq!(servers.speeds[0], server.speed_each());
        }
        assert!(list.profile("JP 1.2.3.4:5").is_none());
    }

    #[test]
    fn takes_only_addresses_from_an_update() {
        let list =
            update("proto udp\r\nremote 1.2.3.4 1195\r\nup evil.sh\r\n<ca>\nx\n</ca>").unwrap();
        assert_eq!(list.to_text(), "JP\t1.2.3.4\t1195\tudp\t5000\t15\n");
        let profile = list.profile(BEST).unwrap();
        assert_eq!(profile.unrelated_servers.as_ref().unwrap().speeds, [90]);
        // A list that an earlier version saved has no number of people.
        let saved = ServerList::parse("JP\t1.2.3.4\t1195\tudp\t6500\n").unwrap();
        assert_eq!(saved.servers()[0].speed_each(), 65);
        assert!(!profile.remotes[0].tcp);
        assert!(!profile.raw_config.contains("evil"));

        let (old, mut new) = (ServerList::default(), list.clone());
        new.keep(&old, &old.servers()[0].name);
        new.keep(&old, "JP 1.2.3.4:1195");
        new.keep(&old, BEST);
        assert_eq!(new.servers().len(), 2);
        assert_eq!(profile.ca, ServerList::default().profile(BEST).unwrap().ca);
    }

    #[test]
    fn refuses_bad_updates() {
        for config in [
            "proto tcp\nremote 192.168.1.1 443",
            "proto tcp\nremote 127.0.0.1 443",
            "proto tcp\nremote server.example 443",
            "proto tcp\nremote 1.2.3.4 99999",
            "proto icmp\nremote 1.2.3.4 443",
            "remote 1.2.3.4 443",
        ] {
            assert!(update(config).is_none(), "{config}");
        }
        assert!(ServerList::parse_update("<html>").is_none());
        assert!(ServerList::parse("").is_none());
    }
}
