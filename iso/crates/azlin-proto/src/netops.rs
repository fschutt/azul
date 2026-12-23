//! The node's network operations the operator steers through Turso. Nodes poll Turso
//! and take no commands over ssh; the operator's channel is the signed `node_config` table
//! (`Ctl::node_config_set` signs a row, every node verifies it at its poll):
//!
//! - `dns_forget:<name>` = `<unix seconds> all` or `<unix seconds> <node id>,<node id>`: "this
//!   name really does not exist any more - forget it" (`azctl dns forget`): the nodes it names drop
//!   the name's stale answer from their resolver's cache and `dns-cache.json` ([`DnsForget`]);
//!
//! - `vswitch_addr:<node id>` = `<IPv4>`: the node's address on the vSwitch (`azctl vswitch set`),
//!   written once its VLAN is up; a node dials a peer's cluster port there when both have one
//!   ([`cluster_target`]);
//!
//! and the pure rules both sides share: which zones a node calls its own (an NXDOMAIN there keeps
//! the stale answer, [`own_zones`]), which addresses its firewall opens the cluster port to
//! ([`peers_of`]).

use std::collections::BTreeMap;

use crate::control::ControlSnapshot;

/// The `node_config` key prefix of a forget request: `dns_forget:<name>`.
pub const DNS_FORGET_PREFIX: &str = "dns_forget:";
/// The most forget requests a node reads per poll (the newest).
pub const MAX_FORGETS: usize = 64;
/// A forget request older than this is ignored: a stale answer is served 7 days at most
/// (`azinit::util::dns::SERVE_STALE_SECS`), after that the name is gone anyway.
pub const FORGET_MAX_AGE_SECS: crate::units::Secs = crate::units::Secs::new(7 * 86_400);

/// `s` as a DNS name compares: trimmed, lower case, no trailing dot.
pub fn normalize_name(s: &str) -> String {
    s.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Whether `name` (normalized) can be a host name a node resolves: 1-253 bytes of labels of 1-63
/// letters, digits, hyphens and underscores, not starting or ending with a hyphen.
pub fn valid_dns_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// A forget request (`azctl dns forget <name> [--node <id>|--all]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DnsForget {
    /// The name, normalized.
    pub name: String,
    /// When the operator asked (unix seconds): a node applies each request once.
    pub at: i64,
    /// The nodes it is for; none: every node.
    pub nodes: Option<Vec<i64>>,
}

impl DnsForget {
    /// The `node_config` key.
    pub fn key(&self) -> String {
        format!("{DNS_FORGET_PREFIX}{}", self.name)
    }

    /// The `node_config` value: `<at> all` or `<at> <id>,<id>`.
    pub fn value(&self) -> String {
        match &self.nodes {
            None => format!("{} all", self.at),
            Some(ids) => {
                let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
                format!("{} {}", self.at, ids.join(","))
            }
        }
    }

    /// A request from its row; none when the key or the value is not one (an emptied row is a
    /// withdrawn request).
    pub fn parse(key: &str, value: &str) -> Option<DnsForget> {
        let name = normalize_name(key.strip_prefix(DNS_FORGET_PREFIX)?);
        if !valid_dns_name(&name) {
            return None;
        }
        let (at, scope) = value.trim().split_once(' ')?;
        let at: i64 = at.parse().ok()?;
        let nodes = match scope.trim() {
            "all" => None,
            list => {
                let mut ids = Vec::new();
                for id in list.split(',') {
                    ids.push(id.trim().parse::<i64>().ok()?);
                }
                if ids.is_empty() {
                    return None;
                }
                Some(ids)
            }
        };
        Some(DnsForget { name, at, nodes })
    }

    /// Whether node `node_id` is to forget the name.
    pub fn applies_to(&self, node_id: i64) -> bool {
        self.nodes.as_ref().is_none_or(|ids| ids.contains(&node_id))
    }
}

/// The forget requests in `config` (the `node_config` rows) for node `node_id`, at most
/// [`FORGET_MAX_AGE_SECS`] old at `now`: the newest [`MAX_FORGETS`], oldest first.
pub fn forgets_for(config: &BTreeMap<String, String>, node_id: i64, now: i64) -> Vec<DnsForget> {
    let mut out: Vec<DnsForget> = config
        .range(DNS_FORGET_PREFIX.to_string()..)
        .take_while(|(k, _)| k.starts_with(DNS_FORGET_PREFIX))
        .filter_map(|(k, v)| DnsForget::parse(k, v))
        .filter(|f| {
            f.applies_to(node_id) && now.saturating_sub(f.at) <= FORGET_MAX_AGE_SECS.to_i64()
        })
        .collect();
    out.sort_by_key(|f| f.at);
    let extra = out.len().saturating_sub(MAX_FORGETS);
    out.drain(..extra);
    out
}

/// The host of a URL (`https://b1.s3.azlin.io:8443/x` -> `b1.s3.azlin.io`), lower case; none
/// without `://` or for an empty host.
pub fn url_host(url: &str) -> Option<String> {
    let (_, rest) = url.trim().split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => match authority.rsplit_once(':') {
            Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => h,
            _ => authority,
        },
    };
    let host = normalize_name(host);
    (!host.is_empty()).then_some(host)
}

/// The most peers a node's firewall set holds (a block has 3 to 6 nodes, a public and a private
/// address each).
pub const MAX_PEERS: usize = 256;

/// The addresses the node `me`'s firewall opens the cluster port to (`/run/azlin/firewall/peers.json`):
/// every other node of the block at every IPv4 address it is known by: its public IPv4 (`ipv4`),
/// the host of its `cluster_addr` (when that is an IPv4 address) and its vSwitch address. The
/// first two differ when a node is dialed at an address that is not its public one (a VM behind
/// its host's NAT connects from the host's address). Sorted, no repeats, at most [`MAX_PEERS`].
pub fn peers_of(snap: &ControlSnapshot, me: i64) -> Vec<String> {
    let mut out: Vec<std::net::Ipv4Addr> = Vec::new();
    for n in snap.nodes.iter().filter(|n| n.id != me) {
        if let Some(ip) = n.ipv4.as_deref().and_then(|ip| ip.trim().parse().ok()) {
            out.push(ip);
        }
        let host = n.cluster_addr.rsplit_once(':').map(|(h, _)| h);
        if let Some(ip) = host.and_then(|h| h.trim().parse().ok()) {
            out.push(ip);
        }
        if let Some(ip) = private_addr(&snap.node_config, n.id) {
            out.push(ip);
        }
    }
    out.sort();
    out.dedup();
    out.truncate(MAX_PEERS);
    out.iter().map(|ip| ip.to_string()).collect()
}

/// The `node_config` key prefix of a node's vSwitch address: `vswitch_addr:<node id>`.
pub const VSWITCH_ADDR_PREFIX: &str = "vswitch_addr:";

/// The `node_config` key of node `id`'s vSwitch address.
pub fn vswitch_key(id: i64) -> String {
    format!("{VSWITCH_ADDR_PREFIX}{id}")
}

/// Node `id`'s vSwitch address from the `node_config` rows (none: no row, an emptied one, or one
/// that is no private IPv4 address).
pub fn private_addr(config: &BTreeMap<String, String>, id: i64) -> Option<std::net::Ipv4Addr> {
    let ip: std::net::Ipv4Addr = config.get(&vswitch_key(id))?.trim().parse().ok()?;
    ip.is_private().then_some(ip)
}

/// Where to dial a peer's cluster port: its vSwitch address (with `cluster_addr`'s port) when
/// both this node (`mine`, only once its VLAN is up) and the peer (`theirs`) have one, else its
/// `cluster_addr` as before.
pub fn cluster_target(
    cluster_addr: &str,
    mine: Option<std::net::Ipv4Addr>,
    theirs: Option<std::net::Ipv4Addr>,
) -> String {
    match (mine, theirs) {
        (Some(_), Some(theirs)) => format!("{theirs}:{}", cluster_port(cluster_addr)),
        _ => cluster_addr.to_string(),
    }
}

/// The port of a `cluster_addr` (`host:port`, `[v6]:port`); 7000 when it names none.
fn cluster_port(cluster_addr: &str) -> u16 {
    let tail = match cluster_addr.rsplit_once(']') {
        Some((_, after)) => after,
        None => cluster_addr,
    };
    tail.rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .unwrap_or(7000)
}

/// Every `host:port` a node's cluster port answers at: its `cluster_addr` and, with a vSwitch
/// address, that one on the same port (the pins take the node's key at both).
pub fn cluster_addrs(snap: &ControlSnapshot, node: &crate::control::Node) -> Vec<String> {
    let mut out = vec![node.cluster_addr.clone()];
    if let Some(p) = private_addr(&snap.node_config, node.id) {
        out.push(format!("{p}:{}", cluster_port(&node.cluster_addr)));
    }
    out
}

/// A `[vswitch]` section a node can bring up: a VLAN id 1-4094, a private IPv4 address with a
/// prefix of 8 to 30 bits, an MTU of 576 to 9000. The address and its prefix.
pub fn validate_vswitch(v: &crate::node_toml::Vswitch) -> Result<(std::net::Ipv4Addr, u8), String> {
    if !(1..=4094).contains(&v.vlan_id) {
        return Err(format!("vlan_id {} is no VLAN id (1-4094)", v.vlan_id));
    }
    if !(576..=9000).contains(&v.mtu) {
        return Err(format!(
            "mtu {} is out of 576-9000 (a provider's private network may carry no more than 1400)",
            v.mtu
        ));
    }
    let (ip, prefix) = v
        .address
        .trim()
        .split_once('/')
        .ok_or_else(|| format!("address {:?} needs its prefix (10.42.0.11/24)", v.address))?;
    let ip: std::net::Ipv4Addr = ip
        .parse()
        .map_err(|_| format!("address {:?} is no IPv4 address", v.address))?;
    let prefix: u8 = prefix
        .parse()
        .ok()
        .filter(|p| (8..=30).contains(p))
        .ok_or_else(|| format!("address {:?}: the prefix is 8 to 30 bits", v.address))?;
    if !ip.is_private() {
        return Err(format!(
            "address {ip} is not private (10/8, 172.16/12, 192.168/16)"
        ));
    }
    let host_bits = 32 - u32::from(prefix);
    let host = u32::from(ip) & (u32::MAX >> (32 - host_bits));
    if host == 0 || host == (u32::MAX >> (32 - host_bits)) {
        return Err(format!(
            "address {ip}/{prefix} is the network or its broadcast address"
        ));
    }
    Ok((ip, prefix))
}

/// The most zones [`own_zones`] names.
pub const MAX_OWN_ZONES: usize = 16;

/// The zones a node calls its own (an NXDOMAIN for a name in them keeps its stale answer, RFC 8767
/// for every other name): the parent domain of the block endpoint's host and of every node's
/// public URL host (`b1.s3.azlin.io` -> `s3.azlin.io`: every node and block name), and the
/// failover domain (`node_config` `failover_domain`). No IP address, no single label, no
/// top-level domain alone; at most [`MAX_OWN_ZONES`].
pub fn own_zones(snap: &ControlSnapshot) -> Vec<String> {
    let parent = |host: String| -> Option<String> {
        if host.parse::<std::net::IpAddr>().is_ok() {
            return None;
        }
        let (_, zone) = host.split_once('.')?;
        // a zone of two labels at least: never a top-level domain alone
        (zone.contains('.') && valid_dns_name(zone)).then(|| zone.to_string())
    };
    let hosts = snap
        .block
        .iter()
        .map(|b| b.endpoint.as_str())
        .chain(snap.nodes.iter().map(|n| n.public_url.as_str()))
        .filter_map(url_host);
    let mut out: Vec<String> = Vec::new();
    for zone in hosts.filter_map(parent) {
        if !out.contains(&zone) && out.len() < MAX_OWN_ZONES {
            out.push(zone);
        }
    }
    if let Some(d) = snap.node_config.get(crate::control::FAILOVER_DOMAIN_KEY) {
        let d = normalize_name(d);
        if crate::control::valid_domain(&d) && !out.contains(&d) && out.len() < MAX_OWN_ZONES {
            out.push(d);
        }
    }
    out
}

/// The most `[firewall] admin_from` ranges a node uses.
pub const MAX_ADMIN_FROM: usize = 16;

/// `a.b.c.d` or `a.b.c.d/len` as (network, len), the host bits cleared; none for anything else.
pub fn parse_cidr4(s: &str) -> Option<(std::net::Ipv4Addr, u8)> {
    let s = s.trim();
    let (ip, len) = match s.split_once('/') {
        Some((ip, len)) => (ip, len.parse::<u8>().ok().filter(|l| *l <= 32)?),
        None => (s, 32),
    };
    let ip: std::net::Ipv4Addr = ip.parse().ok()?;
    Some((std::net::Ipv4Addr::from(u32::from(ip) & mask_of(len)), len))
}

/// The mask of a prefix length (`/0` holds everything, `/32` one address).
fn mask_of(len: u8) -> u32 {
    u32::MAX
        .checked_shl(32u32.saturating_sub(u32::from(len)))
        .unwrap_or(0)
}

/// Which build an `admin_from` list is read for (ARCH28 RF21, AR4-1 step 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    /// A release build opens the admin port only to a named list that holds less than half of IPv4:
    /// the empty list (anyone) and a list of half the internet or more are refused.
    Release,
    /// A dev build takes the empty list too (anyone; the admin token still guards the port).
    Dev,
}

impl Build {
    /// The build a binary is: `dev` is its dev feature.
    #[must_use]
    pub const fn of(dev: bool) -> Build {
        if dev {
            Build::Dev
        } else {
            Build::Release
        }
    }
}

/// Why a list is no `admin_from` for the build it was read for. The words are the ones init, s3d
/// and azctl print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A release build: an empty list opens the admin port to anyone.
    Empty,
    /// A release build: the list holds half of IPv4 or more ([`covers_half`]); init would clear it
    /// and nobody would reach the admin port until the rescue system rewrote node.toml.
    CoversHalf,
    /// An entry that is no IPv4 range: a name, an IPv6 address, a length over 32.
    NotIpv4(String),
    /// More than [`MAX_ADMIN_FROM`] ranges (the number, repeats dropped).
    TooMany(usize),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Empty => f.write_str(
                "a release build opens the admin port only to admin_from ranges: an empty list is refused",
            ),
            Refusal::CoversHalf => f.write_str(
                "a release build opens the admin port to none of half the internet or more: name the operator's own ranges",
            ),
            Refusal::NotIpv4(entry) => {
                write!(f, "{entry:?} is no IPv4 range (a.b.c.d or a.b.c.d/len)")
            }
            Refusal::TooMany(n) => write!(f, "{n} ranges: at most {MAX_ADMIN_FROM}"),
        }
    }
}

impl std::error::Error for Refusal {}

/// The `admin_from` list of a node's `[firewall]` (ARCH28 RF21, AR4-1 step 6): the IPv4 ranges its
/// admin port is open to, read by one rule for init's plan, s3d's `POST /admin/firewall` and azctl's
/// `firewall set`, `firewall sync` and `config set`. It has no other constructor than
/// [`AdminFrom::parse`], so a value is a list that was read for a build: every entry an IPv4 range
/// written as `network/len` without repeats, at most [`MAX_ADMIN_FROM`], and for a release build
/// non-empty and under half of IPv4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdminFrom {
    ranges: Vec<(std::net::Ipv4Addr, u8)>,
}

impl AdminFrom {
    /// `list` read for `build`. Empty entries are skipped (an empty list opens the admin port to
    /// anyone: a dev build takes it, a release build does not); a hostname or an IPv6 address is a
    /// refusal, not a `/32` of something else.
    pub fn parse(list: &[String], build: Build) -> Result<AdminFrom, Refusal> {
        let mut ranges: Vec<(std::net::Ipv4Addr, u8)> = Vec::new();
        for entry in list.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let range = parse_cidr4(entry).ok_or_else(|| Refusal::NotIpv4(entry.to_string()))?;
            if !ranges.contains(&range) {
                ranges.push(range);
            }
        }
        if ranges.len() > MAX_ADMIN_FROM {
            return Err(Refusal::TooMany(ranges.len()));
        }
        if build == Build::Release {
            if ranges.is_empty() {
                return Err(Refusal::Empty);
            }
            if covers_half(&ranges) {
                return Err(Refusal::CoversHalf);
            }
        }
        Ok(AdminFrom { ranges })
    }

    /// Whether the list is empty: the admin port is open to anyone (a dev build only).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Whether the firewall lets `peer` reach the admin port under this list: some range holds it,
    /// or the list is empty (anyone). An IPv4-mapped IPv6 address counts as the IPv4 address it
    /// maps; any other IPv6 address is in no range (the lists are IPv4 only, and s3d binds IPv4).
    #[must_use]
    pub fn admits(&self, peer: std::net::IpAddr) -> bool {
        if self.ranges.is_empty() {
            return true;
        }
        let ip = match peer {
            std::net::IpAddr::V4(a) => a,
            std::net::IpAddr::V6(a) => match a.to_ipv4_mapped() {
                Some(a) => a,
                None => return false,
            },
        };
        self.ranges
            .iter()
            .any(|(net, len)| u32::from(ip) & mask_of(*len) == u32::from(*net))
    }

    /// The ranges as (network, prefix length), what the firewall's rules are made of.
    #[must_use]
    pub fn ranges(&self) -> &[(std::net::Ipv4Addr, u8)] {
        &self.ranges
    }

    /// The ranges as `network/len`, the form node.toml and the firewall rules take.
    #[must_use]
    pub fn to_strings(&self) -> Vec<String> {
        self.ranges
            .iter()
            .map(|(net, len)| format!("{net}/{len}"))
            .collect()
    }
}

/// An `admin_from` list for node.toml's `[firewall]` as [`AdminFrom::parse`] reads it for a dev
/// build, written as `network/len` strings. For the callers that do not hold an [`AdminFrom`] yet;
/// a release build's rule is `AdminFrom::parse(list, Build::Release)`.
pub fn admin_from(list: &[String]) -> Result<Vec<String>, String> {
    AdminFrom::parse(list, Build::Dev)
        .map(|from| from.to_strings())
        .map_err(|why| why.to_string())
}

/// Whether `ranges` (network, prefix length) cover half of IPv4 or more, overlaps counted twice
/// (an upper bound). A release build opens the admin port to none of such a list (init clears
/// it): the one rule of init's plan, of s3d's refusal and of azctl's warning (REVIEW28 B2-4).
pub fn covers_half(ranges: &[(std::net::Ipv4Addr, u8)]) -> bool {
    ranges
        .iter()
        .map(|(_, len)| 1u64 << (32 - u32::from((*len).min(32))))
        .sum::<u64>()
        >= 1 << 31
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{Block, Node};

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// REVIEW28 C2-7: which addresses a list lets in. A range holds its hosts and not its
    /// neighbours; /0 holds everyone; an empty list (a dev build's "anyone") lets everyone in; an
    /// IPv4 address mapped into IPv6 is the IPv4 address, another IPv6 address is in no range.
    #[test]
    fn c2_7_an_admin_from_says_whether_it_admits_the_caller() {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap();
        let from = |v: &[&str]| AdminFrom::parse(&strings(v), Build::Dev).unwrap();
        let office = from(&["198.51.100.0/24", "192.0.2.7/32"]);
        assert!(office.admits(ip("198.51.100.77")));
        assert!(office.admits(ip("192.0.2.7")));
        assert!(!office.admits(ip("198.51.101.1")), "the next /24");
        assert!(!office.admits(ip("192.0.2.8")), "the next host of a /32");
        assert!(from(&["0.0.0.0/0"]).admits(ip("203.0.113.9")));
        assert!(from(&[]).admits(ip("203.0.113.9")), "anyone");
        assert!(from(&[]).admits(ip("2001:db8::1")), "anyone, IPv6 too");
        assert!(office.admits(ip("::ffff:198.51.100.77")), "mapped IPv4");
        assert!(!office.admits(ip("2001:db8::1")), "IPv6 is in no range");
    }

    /// ARCH28 RF21 (AR4-1 step 6): one rule reads an `admin_from` list for init's plan, s3d's
    /// request and azctl's commands. Every build: ranges as `network/len` without repeats or empty
    /// entries; a name, an IPv6 address or a length over 32 is a refusal naming the entry (not a
    /// `/32` of something else); more than MAX_ADMIN_FROM is too many. A release build also refuses
    /// the empty list (anyone) and a list of half of IPv4 or more; a dev build takes both.
    #[test]
    fn rf21_one_rule_reads_an_admin_from_list_for_a_build() {
        let parse = |v: &[&str], b| AdminFrom::parse(&strings(v), b);
        let given = ["198.51.100.7", " 192.0.2.77/24 ", "", "192.0.2.0/24"];
        for build in [Build::Release, Build::Dev] {
            let got = parse(&given, build).unwrap();
            assert_eq!(got.to_strings(), ["198.51.100.7/32", "192.0.2.0/24"]);
            assert!(!got.is_empty());
            for bad in ["my-office", "2001:db8::/32", "10.0.0.0/33", "198.51.100"] {
                match parse(&["198.51.100.7", bad], build) {
                    Err(Refusal::NotIpv4(entry)) => assert_eq!(entry, bad),
                    other => panic!("{bad} in {build:?}: {other:?}"),
                }
            }
            let many: Vec<String> = (0..=MAX_ADMIN_FROM)
                .map(|i| format!("10.0.{i}.0/24"))
                .collect();
            assert_eq!(
                AdminFrom::parse(&many, build),
                Err(Refusal::TooMany(MAX_ADMIN_FROM + 1))
            );
            let own: Vec<String> = many[..MAX_ADMIN_FROM].to_vec();
            assert_eq!(
                AdminFrom::parse(&own, build).unwrap().to_strings(),
                own,
                "the most is taken"
            );
        }
        // anyone: a dev build takes the empty list (and a list of blanks), a release build does not
        for blank in [&[][..], &["", "  "]] {
            assert!(parse(blank, Build::Dev).unwrap().is_empty());
            assert_eq!(parse(blank, Build::Release), Err(Refusal::Empty));
        }
        // half of IPv4 or more: a dev build takes it, a release build does not
        for wide in [
            &["0.0.0.0/0"][..],
            &["203.0.113.7/0"],
            &["128.0.0.0/1"],
            &["0.0.0.0/1", "128.0.0.0/1"],
        ] {
            assert!(parse(wide, Build::Dev).is_ok(), "{wide:?}");
            assert_eq!(
                parse(wide, Build::Release),
                Err(Refusal::CoversHalf),
                "{wide:?}"
            );
        }
        let own = parse(&["10.0.0.0/8", "198.51.100.7"], Build::Release).unwrap();
        assert_eq!(own.to_strings(), ["10.0.0.0/8", "198.51.100.7/32"]);
        // the build of a binary
        assert_eq!(Build::of(true), Build::Dev);
        assert_eq!(Build::of(false), Build::Release);
    }

    /// The words of a refusal are the words every caller prints: what the entry was, what is the
    /// limit, why a release build refuses the list.
    #[test]
    fn rf21_a_refusal_says_what_was_wrong() {
        assert!(Refusal::Empty.to_string().contains("admin_from"));
        assert!(Refusal::Empty.to_string().contains("empty list"));
        assert!(Refusal::CoversHalf
            .to_string()
            .contains("half the internet"));
        let bad = Refusal::NotIpv4("my-office".into()).to_string();
        assert!(bad.contains("my-office") && bad.contains("IPv4"), "{bad}");
        let many = Refusal::TooMany(17).to_string();
        assert!(many.contains("17") && many.contains("at most 16"), "{many}");
    }

    /// `admin_from()` is the same rule for the callers that hold no `AdminFrom` yet: for a dev build.
    #[test]
    fn rf21_admin_from_is_the_dev_rule_written_as_strings() {
        for list in [
            &["198.51.100.7", " 192.0.2.77/24 ", "", "192.0.2.0/24"][..],
            &[],
            &["0.0.0.0/0"],
            &["my-office"],
            &["10.0.0.0/33", "198.51.100.7"],
        ] {
            let list = strings(list);
            let again = AdminFrom::parse(&list, Build::Dev)
                .map(|from| from.to_strings())
                .map_err(|why| why.to_string());
            assert_eq!(admin_from(&list), again, "{list:?}");
        }
    }

    /// REVIEW28 B2-4: a list that covers half of IPv4 or more is no list of the operator's own
    /// ranges: `0.0.0.0/0`, `203.0.113.7/0` (masked to the same), the two halves.
    #[test]
    fn covers_half_names_the_lists_a_release_build_cannot_open_the_admin_port_to() {
        let ranges = |v: &[&str]| {
            v.iter()
                .map(|s| parse_cidr4(s).unwrap())
                .collect::<Vec<_>>()
        };
        for yes in [
            &["0.0.0.0/0"][..],
            &["203.0.113.7/0"],
            &["128.0.0.0/1"],
            &["0.0.0.0/1"],
            &["0.0.0.0/1", "128.0.0.0/1"],
            // two quarters are exactly half: the sum of the sizes reaches 2^31
            &["0.0.0.0/2", "64.0.0.0/2"],
        ] {
            assert!(covers_half(&ranges(yes)), "{yes:?}");
        }
        for no in [
            &["10.0.0.0/8"][..],
            &["198.51.100.7/32"],
            &["192.0.2.0/24", "198.51.100.0/24"],
            // a quarter, an eighth, a sixteenth and a thirty-second: 15/16 of half, one /5 short
            &["0.0.0.0/2", "64.0.0.0/3", "96.0.0.0/4", "112.0.0.0/5"],
        ] {
            assert!(!covers_half(&ranges(no)), "{no:?}");
        }
        assert!(!covers_half(&[]), "an empty list is not half of anything");
    }

    #[test]
    fn admin_from_takes_ipv4_ranges_as_networks_and_refuses_anything_else_or_too_many() {
        let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let given = list(&["198.51.100.7", " 192.0.2.77/24 ", "", "192.0.2.0/24"]);
        let got = admin_from(&given);
        assert_eq!(got.unwrap(), vec!["198.51.100.7/32", "192.0.2.0/24"]);
        assert_eq!(admin_from(&[]).unwrap(), Vec::<String>::new(), "anyone");
        let bad = admin_from(&list(&["198.51.100.7", "my-office"])).unwrap_err();
        assert!(bad.contains("my-office"), "{bad}");
        assert!(admin_from(&list(&["2001:db8::/32"])).is_err(), "IPv4 only");
        assert!(admin_from(&list(&["10.0.0.0/33"])).is_err());
        let many: Vec<String> = (0..=MAX_ADMIN_FROM)
            .map(|i| format!("10.0.{i}.0/24"))
            .collect();
        assert!(admin_from(&many).unwrap_err().contains("at most"));
        assert_eq!(parse_cidr4("10.1.2.3/8"), Some(([10, 0, 0, 0].into(), 8)));
        assert_eq!(parse_cidr4("0.0.0.0/0"), Some(([0, 0, 0, 0].into(), 0)));
    }

    fn config(rows: &[(&str, &str)]) -> BTreeMap<String, String> {
        rows.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_forget_request_names_its_nodes_or_all_and_round_trips_through_its_row() {
        let all = DnsForget {
            name: "n3.s3.azlin.io".into(),
            at: 1_760_000_000,
            nodes: None,
        };
        assert_eq!(all.key(), "dns_forget:n3.s3.azlin.io");
        assert_eq!(all.value(), "1760000000 all");
        assert_eq!(
            DnsForget::parse(&all.key(), &all.value()),
            Some(all.clone())
        );
        assert!(all.applies_to(1) && all.applies_to(7));
        let some = DnsForget {
            name: "n3.s3.azlin.io".into(),
            at: 1_760_000_000,
            nodes: Some(vec![2, 5]),
        };
        assert_eq!(some.value(), "1760000000 2,5");
        assert_eq!(
            DnsForget::parse(&some.key(), &some.value()),
            Some(some.clone())
        );
        assert!(some.applies_to(5) && !some.applies_to(1));
        // what is not a request
        assert_eq!(DnsForget::parse("failover_domain", "1760000000 all"), None);
        assert_eq!(DnsForget::parse("dns_forget:", "1760000000 all"), None);
        assert_eq!(DnsForget::parse("dns_forget:n3..azlin.io", "1 all"), None);
        assert_eq!(
            DnsForget::parse("dns_forget:n3.s3.azlin.io", "soon all"),
            None
        );
        assert_eq!(
            DnsForget::parse("dns_forget:n3.s3.azlin.io", "1760000000"),
            None
        );
        assert_eq!(
            DnsForget::parse("dns_forget:n3.s3.azlin.io", "1760000000 x,2"),
            None
        );
        assert_eq!(
            DnsForget::parse("dns_forget:n3.s3.azlin.io", ""),
            None,
            "an emptied row: withdrawn"
        );
        assert_eq!(
            DnsForget::parse("dns_forget:N3.S3.Azlin.io.", "1760000000 all").map(|f| f.name),
            Some("n3.s3.azlin.io".to_string()),
            "the name compares normalized"
        );
    }

    #[test]
    fn a_node_reads_the_requests_for_it_younger_than_a_week_and_at_most_sixty_four() {
        let now = 1_760_000_000;
        let cfg = config(&[
            ("dns_forget:n3.s3.azlin.io", "1759999000 all"),
            ("dns_forget:n4.s3.azlin.io", "1759999500 2"),
            ("dns_forget:old.s3.azlin.io", "1759000000 all"),
            ("dns_forget:bad", "garbage"),
            ("failover_domain", "azlin-dns-failover.com"),
        ]);
        let mine = forgets_for(&cfg, 1, now);
        assert_eq!(
            mine.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            vec!["n3.s3.azlin.io"],
            "not node 2's, not one older than a week, not a broken row"
        );
        let many: BTreeMap<String, String> = (0..100)
            .map(|i| {
                (
                    format!("dns_forget:n{i}.s3.azlin.io"),
                    format!("{} all", now - 100 + i),
                )
            })
            .collect();
        let got = forgets_for(&many, 1, now);
        assert_eq!(got.len(), MAX_FORGETS);
        assert_eq!(
            got.first().map(|f| f.at),
            Some(now - 100 + 36),
            "the newest 64, oldest first"
        );
        assert_eq!(got.last().map(|f| f.at), Some(now - 1));
    }

    #[test]
    fn a_dns_name_is_labels_of_letters_digits_hyphens_and_underscores() {
        assert!(valid_dns_name("n3.s3.azlin.io"));
        assert!(valid_dns_name("_acme-challenge.azlin-dns-failover.com"));
        assert!(valid_dns_name("localhost"));
        assert!(!valid_dns_name(""));
        assert!(!valid_dns_name("a..b"));
        assert!(!valid_dns_name("-a.b"));
        assert!(!valid_dns_name("a b.c"));
        assert!(!valid_dns_name("a/b"));
        assert!(!valid_dns_name(&"a".repeat(64)));
        assert!(!valid_dns_name(&format!("{}.io", "a.".repeat(130))));
    }

    fn node(id: i64, url: &str) -> Node {
        Node {
            id,
            block_id: 1,
            slot: id as u32,
            name: format!("n{id}"),
            sign_pubkey: String::new(),
            mesh_id: String::new(),
            box_pubkey: String::new(),
            cluster_addr: format!("203.0.113.{id}:7000"),
            public_url: url.into(),
            desired_release: None,
            created_at: 0,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        }
    }

    #[test]
    fn a_peer_is_let_in_at_every_address_it_is_known_by() {
        // a node whose cluster address is not its public IPv4 (a VM behind the host's NAT, where
        // peers connect from the host's address; a server dialed at a second address) still
        // reaches the cluster port of the others
        let mut snap = ControlSnapshot::default();
        let mut b = node(2, "http://127.0.0.1:9002");
        b.ipv4 = Some("127.0.0.1".into());
        b.cluster_addr = "10.0.2.2:17002".into();
        let mut c = node(3, "https://n3.s3.azlin.io");
        c.ipv4 = Some("203.0.113.3".into()); // dialed at 203.0.113.3:7000 too: one entry
        snap.nodes = vec![node(1, "https://n1.s3.azlin.io"), b, c];
        assert_eq!(
            peers_of(&snap, 1),
            vec![
                "10.0.2.2".to_string(),
                "127.0.0.1".to_string(),
                "203.0.113.3".to_string()
            ]
        );
    }

    #[test]
    fn the_cluster_port_opens_to_every_other_node_s_public_ipv4() {
        let mut snap = ControlSnapshot::default();
        let mut a = node(1, "https://n1.s3.azlin.io");
        a.ipv4 = Some("203.0.113.1".into());
        let mut b = node(2, "https://n2.s3.azlin.io");
        b.ipv4 = None; // its cluster_addr names it: 203.0.113.2:7000
        let mut c = node(3, "https://n3.s3.azlin.io");
        c.ipv4 = Some("203.0.113.3".into());
        let mut d = node(4, "https://n4.s3.azlin.io");
        d.ipv4 = None;
        d.cluster_addr = "n4.internal:7000".into(); // a name: nothing to open by address
        snap.nodes = vec![c, a, b, d];
        assert_eq!(
            peers_of(&snap, 1),
            vec!["203.0.113.2".to_string(), "203.0.113.3".to_string()],
            "not itself, sorted, no name"
        );
    }

    #[test]
    fn the_cluster_port_is_dialed_on_the_vswitch_when_both_nodes_have_an_address_there() {
        let mut cfg = config(&[
            ("vswitch_addr:1", "10.42.0.11"),
            ("vswitch_addr:2", "10.42.0.12"),
            ("vswitch_addr:3", ""),
            ("vswitch_addr:4", "203.0.113.4"),
            ("vswitch_addr:5", "not an address"),
        ]);
        let ip = |s: &str| s.parse::<std::net::Ipv4Addr>().unwrap();
        assert_eq!(private_addr(&cfg, 1), Some(ip("10.42.0.11")));
        assert_eq!(private_addr(&cfg, 3), None, "an emptied row: off");
        assert_eq!(
            private_addr(&cfg, 4),
            None,
            "a public address is no vSwitch address"
        );
        assert_eq!(private_addr(&cfg, 5), None);
        assert_eq!(private_addr(&cfg, 9), None);
        assert_eq!(vswitch_key(2), "vswitch_addr:2");
        let peer = "203.0.113.12:7000";
        assert_eq!(
            cluster_target(peer, Some(ip("10.42.0.11")), Some(ip("10.42.0.12"))),
            "10.42.0.12:7000"
        );
        assert_eq!(
            cluster_target(peer, None, Some(ip("10.42.0.12"))),
            peer,
            "this node has none"
        );
        assert_eq!(
            cluster_target(peer, Some(ip("10.42.0.11")), None),
            peer,
            "the peer has none"
        );
        assert_eq!(
            cluster_target(
                "[2001:db8::2]:7001",
                Some(ip("10.0.0.1")),
                Some(ip("10.0.0.2"))
            ),
            "10.0.0.2:7001"
        );
        assert_eq!(
            cluster_target("n2.internal", Some(ip("10.0.0.1")), Some(ip("10.0.0.2"))),
            "10.0.0.2:7000",
            "no port: the default"
        );
        // the pins: the node's key at both addresses; the firewall: both addresses of every other node
        let mut snap = ControlSnapshot::default();
        let mut a = node(1, "https://n1.s3.azlin.io");
        a.ipv4 = Some("203.0.113.11".into());
        let mut b = node(2, "https://n2.s3.azlin.io");
        b.ipv4 = Some("203.0.113.12".into());
        snap.nodes = vec![a, b.clone()];
        cfg.remove("vswitch_addr:4");
        snap.node_config = cfg;
        assert_eq!(
            cluster_addrs(&snap, &b),
            vec![
                "203.0.113.2:7000".to_string(),
                "10.42.0.12:7000".to_string()
            ]
        );
        assert_eq!(
            peers_of(&snap, 1),
            vec![
                "10.42.0.12".to_string(),
                "203.0.113.2".to_string(),
                "203.0.113.12".to_string()
            ],
            "its vSwitch address, its IPv4 and the address it is dialed at"
        );
    }

    #[test]
    fn a_vswitch_section_needs_a_vlan_id_a_private_address_with_a_prefix_and_a_sane_mtu() {
        use crate::node_toml::Vswitch;
        let v = |vlan_id: u16, address: &str, mtu: u16| Vswitch {
            vlan_id,
            address: address.into(),
            mtu,
            iface: None,
        };
        assert_eq!(
            validate_vswitch(&v(4000, "10.42.0.11/24", 1400)),
            Ok(("10.42.0.11".parse().unwrap(), 24))
        );
        assert!(
            validate_vswitch(&v(0, "10.42.0.11/24", 1400)).is_err(),
            "VLAN 0 is untagged"
        );
        assert!(validate_vswitch(&v(4095, "10.42.0.11/24", 1400)).is_err());
        assert!(
            validate_vswitch(&v(4000, "10.42.0.11", 1400)).is_err(),
            "a prefix is needed"
        );
        assert!(
            validate_vswitch(&v(4000, "203.0.113.5/24", 1400)).is_err(),
            "not private"
        );
        assert!(
            validate_vswitch(&v(4000, "10.42.0.0/24", 1400)).is_err(),
            "the network itself"
        );
        assert!(
            validate_vswitch(&v(4000, "10.42.0.255/24", 1400)).is_err(),
            "the broadcast address"
        );
        assert!(validate_vswitch(&v(4000, "10.42.0.11/31", 1400)).is_err());
        assert!(validate_vswitch(&v(4000, "10.42.0.11/24", 100)).is_err());
        assert!(
            validate_vswitch(&v(100, "192.168.7.2/16", 9000)).is_ok(),
            "any VLAN id from 1 to 4094"
        );
    }

    #[test]
    fn a_node_calls_the_block_domain_and_the_failover_domain_its_own() {
        let mut snap = ControlSnapshot {
            block: Some(Block {
                id: 1,
                name: "b1".into(),
                endpoint: "https://b1.s3.azlin.io".into(),
                box_pubkey: String::new(),
                k: 2,
                m: 1,
                backend: "local".into(),
                created_at: 0,
            }),
            nodes: vec![
                node(1, "https://n1.s3.azlin.io"),
                node(2, "https://N2.S3.azlin.io:8443/"),
                node(3, "http://203.0.113.3:9000"),
            ],
            ..Default::default()
        };
        snap.node_config
            .insert("failover_domain".into(), "Azlin-DNS-Failover.com.".into());
        assert_eq!(
            own_zones(&snap),
            vec![
                "s3.azlin.io".to_string(),
                "azlin-dns-failover.com".to_string()
            ]
        );
        // a dev block addressed by IP: no zone; a bare top-level domain never
        let dev = ControlSnapshot {
            nodes: vec![
                node(1, "http://127.0.0.1:9001"),
                node(2, "http://localhost:9002"),
            ],
            ..Default::default()
        };
        assert!(own_zones(&dev).is_empty());
        let short = ControlSnapshot {
            nodes: vec![node(1, "https://azlin.io")],
            ..Default::default()
        };
        assert!(own_zones(&short).is_empty(), "the parent of azlin.io is io");
        assert_eq!(
            url_host("https://b1.s3.azlin.io:8443/x").as_deref(),
            Some("b1.s3.azlin.io")
        );
        assert_eq!(
            url_host("http://[2001:db8::1]:9000").as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(url_host("b1.s3.azlin.io"), None);
    }
}
