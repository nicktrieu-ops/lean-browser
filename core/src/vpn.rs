use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VpnState {
    Disconnected,
    Connecting,
    Connected { server_name: String, endpoint: String },
    Error(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireGuardProfile {
    pub name: String,
    pub endpoint: String,
    pub address: String,
    pub dns: Vec<String>,
    /// Stored in memory only when imported; never echoed in status snapshots.
    #[serde(skip_serializing)]
    pub raw_config: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VpnStatus {
    pub state: VpnState,
    pub active_profile: Option<String>,
    pub profiles: Vec<String>,
}

#[derive(Debug, Default)]
pub struct VpnManager {
    state: VpnState,
    active_profile: Option<String>,
    profiles: Vec<WireGuardProfile>,
}

impl Default for VpnState {
    fn default() -> Self {
        Self::Disconnected
    }
}

impl VpnManager {
    pub fn new() -> Self {
        Self {
            state: VpnState::Disconnected,
            active_profile: None,
            profiles: Vec::new(),
        }
    }

    /// Parses and validates a WireGuard `.conf` profile (BYO config, Mullvad, Proton, Cloudflare WARP WG, etc.).
    pub fn import_config(&mut self, name: impl Into<String>, raw_config: &str) -> Result<WireGuardProfile, String> {
        let profile = parse_wireguard_config(name, raw_config)?;
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.name == profile.name) {
            *existing = profile.clone();
        } else {
            self.profiles.push(profile.clone());
        }
        Ok(profile)
    }

    pub fn connect(&mut self, profile_name: &str) -> Result<VpnStatus, String> {
        let profile = self
            .profiles
            .iter()
            .find(|p| p.name == profile_name)
            .ok_or_else(|| format!("WireGuard profile '{profile_name}' not found"))?;

        self.active_profile = Some(profile.name.clone());
        self.state = VpnState::Connected {
            server_name: profile.name.clone(),
            endpoint: profile.endpoint.clone(),
        };
        Ok(self.status())
    }

    pub fn disconnect(&mut self) -> VpnStatus {
        self.state = VpnState::Disconnected;
        self.active_profile = None;
        self.status()
    }

    pub fn status(&self) -> VpnStatus {
        VpnStatus {
            state: self.state.clone(),
            active_profile: self.active_profile.clone(),
            profiles: self.profiles.iter().map(|p| p.name.clone()).collect(),
        }
    }

    pub fn active_profile_ref(&self) -> Option<&WireGuardProfile> {
        let name = self.active_profile.as_deref()?;
        self.profiles.iter().find(|p| p.name == name)
    }
}

pub fn parse_wireguard_config(name: impl Into<String>, raw: &str) -> Result<WireGuardProfile, String> {
    let mut has_interface = false;
    let mut has_peer = false;
    let mut private_key_present = false;
    let mut public_key_present = false;
    let mut address = None;
    let mut endpoint = None;
    let mut dns = Vec::new();
    let mut section = "";

    for line in raw.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed;
            if trimmed == "[Interface]" {
                has_interface = true;
            } else if trimmed == "[Peer]" {
                has_peer = true;
            }
            continue;
        }

        let Some((key, val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let val = val.trim();

        match (section, key.as_str()) {
            ("[Interface]", "privatekey") => private_key_present = !val.is_empty(),
            ("[Interface]", "address") => address = Some(val.to_string()),
            ("[Interface]", "dns") => {
                dns = val.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            }
            ("[Peer]", "publickey") => public_key_present = !val.is_empty(),
            ("[Peer]", "endpoint") => endpoint = Some(val.to_string()),
            _ => {}
        }
    }

    if !has_interface || !has_peer {
        return Err("WireGuard config must contain both [Interface] and [Peer] sections".into());
    }
    if !private_key_present || !public_key_present {
        return Err("WireGuard config is missing PrivateKey or PublicKey".into());
    }
    let address = address.ok_or("WireGuard config is missing [Interface] Address")?;
    let endpoint = endpoint.ok_or("WireGuard config is missing [Peer] Endpoint")?;

    Ok(WireGuardProfile {
        name: name.into(),
        endpoint,
        address,
        dns,
        raw_config: raw.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_WG: &str = r#"
[Interface]
PrivateKey = cHJpdmF0ZWtleXBsYWNlaG9sZGVyMDAwMDAwMDAwMDA=
Address = 10.66.66.2/32
DNS = 1.1.1.1, 1.0.0.1

[Peer]
PublicKey = cHVibGlja2V5cGxhY2Vob2xkZXIwMDAwMDAwMDAwMDA=
Endpoint = sg1.example.vpn:51820
AllowedIPs = 0.0.0.0/0, ::/0
"#;

    #[test]
    fn imports_connects_and_disconnects_wireguard_profile() {
        let mut vpn = VpnManager::new();
        let profile = vpn.import_config("Singapore Fast", SAMPLE_WG).unwrap();
        assert_eq!(profile.endpoint, "sg1.example.vpn:51820");
        assert_eq!(profile.dns, vec!["1.1.1.1", "1.0.0.1"]);

        let status = vpn.connect("Singapore Fast").unwrap();
        assert!(matches!(status.state, VpnState::Connected { .. }));

        let disconnected = vpn.disconnect();
        assert_eq!(disconnected.state, VpnState::Disconnected);
    }

    #[test]
    fn rejects_invalid_config() {
        let mut vpn = VpnManager::new();
        assert!(vpn.import_config("Bad", "[Interface]\nAddress = 10.0.0.2/32").is_err());
    }
}
