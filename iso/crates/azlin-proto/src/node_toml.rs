//! `node.toml`: the node's identity and network configuration, provisioned once, never in the image (§4.8).

use serde::{Deserialize, Serialize};

use crate::keys::Seed;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeToml {
    pub node_id: u64,
    pub seed: Seed,
    /// Turso JWT for this node.
    pub control_token: String,
    /// Dev builds only (cargo feature `dev`): overrides the compiled-in control URL (§10).
    #[serde(default)]
    pub control_url: Option<String>,
    /// SHA-256 (hex) of the admin bearer token (§7.2).
    #[serde(default)]
    pub admin_token_sha256: Option<String>,
    #[serde(default)]
    pub net: Vec<Net>,
    #[serde(default)]
    pub dns: Vec<String>,
    /// The NTP servers `init` sets the clock from ([`ntp_servers`]: none named = [`DEFAULT_NTP`],
    /// `["off"]` = none).
    #[serde(default)]
    pub ntp: Vec<String>,
    #[serde(default)]
    pub ports: Ports,
    /// Process mode only: directories that stand in for the data disks (one per "disk").
    #[serde(default)]
    pub data_dirs: Vec<String>,
    /// Process mode only: bind address for the listeners (default `0.0.0.0` in the image, `127.0.0.1` locally).
    #[serde(default)]
    pub bind: Option<String>,
    #[serde(default)]
    pub dev: Dev,
    /// "S3 over iroh": which relays the node's endpoint uses and whether it publishes its addresses.
    #[serde(default)]
    pub iroh: Iroh,
}

/// The node's iroh endpoint. Nothing set: n0's defaults (their public relays, and the node's address
/// published to and resolved from n0's DNS, iroh.link). A block that runs its own relay names it; a
/// local stack names its relay and keeps its nodes out of n0's DNS.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct Iroh {
    /// Relay URLs (`https://relay.example`); empty means n0's public relays when `address_lookup` is
    /// n0's, none otherwise.
    #[serde(default)]
    pub relays: Vec<String>,
    /// `n0` (the default) or `none`: no publishing to or resolving from n0's DNS.
    #[serde(default)]
    pub address_lookup: Option<String>,
}

impl Iroh {
    /// Whether the node announces itself to n0's DNS (`address_lookup` unset or `n0`).
    pub fn n0_lookup(&self) -> bool {
        !matches!(self.address_lookup.as_deref(), Some("none"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Net {
    pub iface: String,
    #[serde(default)]
    pub dhcp: bool,
    #[serde(default)]
    pub addr: Vec<String>,
    #[serde(default)]
    pub gateway4: Option<String>,
    #[serde(default)]
    pub gateway6: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ports {
    pub s3: u16,
    pub cluster: u16,
    pub admin: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Ports {
            s3: 9000,
            cluster: 7000,
            admin: 9100,
        }
    }
}

/// Knobs that exist only in `dev` builds and in tests (§16.4: clocks, faults).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Dev {
    /// Report this release instead of the binary's version (canary routing tests, D53).
    #[serde(default)]
    pub release_override: Option<String>,
    /// Seconds added to the node's clock (chaos: clock skew).
    #[serde(default)]
    pub clock_offset_secs: i64,
    /// Poll interval for Turso in seconds (10 in phase 0, 30 in production).
    #[serde(default)]
    pub poll_interval_secs: Option<u64>,
    /// How old the control cache may be before writes are refused (default 24 h).
    #[serde(default)]
    pub cache_max_age_secs: Option<u64>,
    /// Repair rate cap in bytes per second (default 50 MB/s).
    #[serde(default)]
    pub repair_rate_bytes: Option<u64>,
    /// Shortened retention for tests (seconds): flagged -> cold, cold -> purge.
    #[serde(default)]
    pub delete_flag_secs: Option<i64>,
    #[serde(default)]
    pub delete_purge_secs: Option<i64>,
    /// Extra release signing keys this node trusts (base64 Ed25519): the dev environment's key.
    #[serde(default)]
    pub release_pubkeys: Vec<String>,
    /// How often the node looks at `desired_release` (60 s in production, 3 s in dev).
    #[serde(default)]
    pub upgrade_poll_secs: Option<u64>,
    /// How long a node drains before it hands over to the new release (60 s in production: health
    /// interval + DNS TTL; 2 s in dev).
    #[serde(default)]
    pub drain_secs: Option<u64>,
}

/// The NTP servers `init` asks when `node.toml` names none: Hetzner's, then the public pool.
pub const DEFAULT_NTP: [&str; 4] = [
    "ntp1.hetzner.de",
    "ntp2.hetzner.com",
    "ntp3.hetzner.net",
    "pool.ntp.org",
];

/// The NTP servers to ask for `node.toml`'s `ntp`: the list (blank entries dropped), else
/// [`DEFAULT_NTP`]; `["off"]` asks none - a VM keeps its host's clock, and a node without a way
/// out would otherwise wait for an answer at every boot.
pub fn ntp_servers(configured: &[String]) -> Vec<String> {
    if configured
        .iter()
        .any(|s| s.trim().eq_ignore_ascii_case("off"))
    {
        return Vec::new();
    }
    let given: Vec<String> = configured
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if given.is_empty() {
        DEFAULT_NTP.iter().map(|s| s.to_string()).collect()
    } else {
        given
    }
}

impl NodeToml {
    pub fn parse(s: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(s)
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("node.toml serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let n = NodeToml {
            node_id: 1,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: Some("libsql://127.0.0.1:8080?tls=0".into()),
            admin_token_sha256: None,
            net: vec![Net {
                iface: "eth0".into(),
                dhcp: true,
                ..Default::default()
            }],
            dns: vec!["185.12.64.1".into()],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec!["/tmp/d0".into()],
            bind: None,
            dev: Dev::default(),
            iroh: Iroh {
                relays: vec!["http://10.0.2.2:3340".into()],
                address_lookup: Some("none".into()),
            },
        };
        let s = n.to_toml();
        let back = NodeToml::parse(&s).unwrap();
        assert_eq!(back.node_id, 1);
        assert_eq!(back.seed.0, n.seed.0);
        assert_eq!(back.ports.s3, 9000);
        assert_eq!(back.iroh, n.iroh);
        assert!(!back.iroh.n0_lookup());
        // a node.toml from before the section: n0's defaults
        let old = s.split("[iroh]").next().unwrap();
        assert_eq!(NodeToml::parse(old).unwrap().iroh, Iroh::default());
    }

    #[test]
    fn ntp_off_asks_no_server_so_an_offline_vm_boots_without_waiting_for_one() {
        assert!(ntp_servers(&["off".to_string()]).is_empty());
        assert!(ntp_servers(&[" OFF ".to_string()]).is_empty());
        assert_eq!(
            ntp_servers(&["10.0.2.2".to_string(), " ".to_string()]),
            vec!["10.0.2.2".to_string()],
            "blank entries are dropped"
        );
        assert_eq!(ntp_servers(&[]), DEFAULT_NTP.map(String::from).to_vec());
    }
}
