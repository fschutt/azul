//! The optional node firewall (NETOPS17, node.toml `[firewall] enabled`, off by default): one
//! nf_tables table `inet azlin` that init applies through netlink ([`super::nl`]) right after the
//! network is up, before s3d starts. For servers without a Hetzner firewall in front (Robot's is
//! not available with the 10G uplink).
//!
//! The input chain drops by default and accepts: loopback; established and related traffic (the
//! replies to the node's own HTTPS, DNS and NTP); ICMP and ICMPv6 (path MTU discovery, IPv6
//! neighbour discovery); DHCP replies (UDP 67 -> 68, before the lease there is no connection to
//! relate to); the S3 port(s) and the iroh UDP port from anyone; the cluster port from the block's
//! peers only (the set `peers4`, which s3d keeps current from Turso through
//! [`PEERS_FILE`]); the admin port from `admin_from` (anyone when empty: the admin token guards
//! it). Output is not filtered.
//!
//! PID 1 rules: a failure to apply (a kernel without nf_tables, a refused rule) is logged, written
//! to [`super::netx`]'s status file (s3d turns it into an event that reaches Turso) and retried
//! every [`RETRY_SECS`]; it never stops the boot. The cluster port stays mutual TLS with pinned
//! keys either way, the admin port needs its token either way.

use std::net::Ipv4Addr;

use azlin_proto::node_toml::NodeToml;
use serde_json::{json, Value};

/// The nf_tables table (family inet: IPv4 and IPv6 in one).
pub const TABLE: &str = "azlin";
/// Its input chain.
pub const CHAIN: &str = "input";
/// The set of the block's peers (IPv4) the cluster port is open to.
pub const PEERS_SET: &str = "peers4";
/// Where s3d leaves the peers for init (`{"peers": ["203.0.113.11", ...]}`), in a directory s3d
/// owns.
pub const PEERS_DIR: &str = "/run/azlin/firewall";
/// The peers file in [`PEERS_DIR`].
pub const PEERS_FILE: &str = "/run/azlin/firewall/peers.json";
/// The largest peers file init reads.
pub const MAX_PEERS_BYTES: u64 = 64 * 1024;
/// The most peers the set holds (a block has 3 to 6 nodes; private and public addresses both).
pub const MAX_PEERS: usize = 256;
/// The most `admin_from` ranges.
pub const MAX_ADMIN_FROM: usize = 16;
/// How often a failed apply is tried again.
pub const RETRY_SECS: u64 = 60;

/// What the ruleset opens, from node.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// TCP ports open to everyone: S3 (and the first-boot plain port).
    pub tcp_any: Vec<u16>,
    /// UDP ports open to everyone: iroh.
    pub udp_any: Vec<u16>,
    /// The cluster port, open to [`Plan::peers`] only.
    pub cluster_port: u16,
    /// The admin port, open to [`Plan::admin_from`] (everyone when empty).
    pub admin_port: u16,
    pub admin_from: Vec<(Ipv4Addr, u8)>,
    pub peers: Vec<Ipv4Addr>,
    /// What node.toml said that the plan could not take (a bad CIDR, a peer that is no IPv4).
    pub warnings: Vec<String>,
}

/// The plan from node.toml's ports, `[tls] plain_port`, `[iroh] port` and `[firewall]`.
pub fn plan(node: &NodeToml) -> Plan {
    let _ = node;
    Plan {
        tcp_any: Vec::new(),
        udp_any: Vec::new(),
        cluster_port: 0,
        admin_port: 0,
        admin_from: Vec::new(),
        peers: Vec::new(),
        warnings: Vec::new(),
    }
}

/// The batch that replaces the table with `plan`'s ruleset: one transaction, so the node is never
/// half filtered. Sequence numbers start at `seq`; the second value lists those to acknowledge.
pub fn ruleset_batch(plan: &Plan, seq: u32) -> (Vec<u8>, Vec<u32>) {
    let _ = (plan, seq);
    (Vec::new(), Vec::new())
}

/// The batch that removes the table (the firewall turned off).
pub fn remove_batch(seq: u32) -> (Vec<u8>, Vec<u32>) {
    let _ = seq;
    (Vec::new(), Vec::new())
}

/// The batch that replaces the peers set's elements (flush, then the new ones), atomically.
pub fn peers_batch(peers: &[Ipv4Addr], seq: u32) -> (Vec<u8>, Vec<u32>) {
    let _ = (peers, seq);
    (Vec::new(), Vec::new())
}

/// The peers in a peers file s3d wrote: at most [`MAX_PEERS`] IPv4 addresses, sorted, without
/// repeats; anything else is refused whole.
pub fn parse_peers(bytes: &[u8]) -> Result<Vec<Ipv4Addr>, String> {
    let _ = bytes;
    Err("not built".into())
}

/// Where a batch goes: the kernel ([`Kernel`]), a fake in the tests.
pub trait Netfilter {
    /// Sends `batch`, waiting for the acknowledgement of each of `acks`.
    fn send(&mut self, batch: &[u8], acks: &[u32]) -> Result<(), String>;
}

/// The kernel's nf_tables over `NETLINK_NETFILTER`.
pub struct Kernel;

impl Netfilter for Kernel {
    fn send(&mut self, batch: &[u8], acks: &[u32]) -> Result<(), String> {
        let sock = super::nl::Socket::open(libc::NETLINK_NETFILTER)
            .map_err(|e| format!("netlink (netfilter): {e}; the kernel may lack CONFIG_NF_TABLES"))?;
        match sock.transact(batch, acks) {
            Ok(super::nl::Reply::Acked) => Ok(()),
            Ok(super::nl::Reply::Refused { seq, errno }) => Err(format!(
                "nf_tables refused message {seq}: {}",
                super::nl::errno_words(errno)
            )),
            Err(e) => Err(format!("nf_tables: {e}")),
        }
    }
}

/// The firewall's state in init.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firewall {
    /// node.toml `[firewall] enabled`.
    pub enabled: bool,
    pub plan: Option<Plan>,
    /// The ruleset is in the kernel.
    pub applied: bool,
    /// Why the last apply or peers update failed.
    pub error: Option<String>,
    /// When the last apply was tried (init's monotonic seconds).
    pub tried_at: Option<u64>,
    /// The peers in the set now.
    pub peers: Vec<Ipv4Addr>,
    /// The peers file's (length, modified) when last read.
    pub peers_seen: Option<(u64, i64)>,
    seq: u32,
}

impl Firewall {
    /// The firewall of `node` at boot: applied when enabled (a left-over table removed when not).
    /// Never fails: what went wrong is in [`Firewall::error`].
    pub fn boot(node: Option<&NodeToml>, nf: &mut dyn Netfilter, now: u64) -> Firewall {
        let _ = (node, nf, now);
        Firewall {
            enabled: false,
            plan: None,
            applied: false,
            error: None,
            tried_at: None,
            peers: Vec::new(),
            peers_seen: None,
            seq: 1,
        }
    }

    /// The peers s3d named (`peers`: from [`PEERS_FILE`]): the set updated when they changed. A
    /// failed apply is tried again every [`RETRY_SECS`].
    pub fn tick(&mut self, peers: Option<Vec<Ipv4Addr>>, nf: &mut dyn Netfilter, now: u64) {
        let _ = (peers, nf, now);
    }

    /// `firewall` in the status file (`/admin/status` `net.firewall`): `state` is `off`, `on` or
    /// `failed`.
    pub fn status_json(&self) -> Value {
        json!({})
    }
}

#[cfg(test)]
mod tests {
    use super::super::nl::{self, attrs, messages};
    use super::*;
    use azlin_proto::keys::Seed;
    use azlin_proto::node_toml::{Dev, Firewall as FwCfg, Iroh, Ports, Tls};

    fn node(fw: FwCfg) -> NodeToml {
        NodeToml {
            node_id: 3,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: None,
            master_keys: vec![],
            net: vec![],
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Ports {
                s3: 443,
                cluster: 7000,
                admin: 9100,
            },
            data_dirs: vec![],
            bind: None,
            dev: Dev::default(),
            iroh: Iroh::default(),
            tls: Tls {
                enabled: true,
                plain_port: Some(9000),
                plain_after_cert: false,
                extra_roots: vec![],
            },
            firewall: fw,
            vswitch: None,
        }
    }

    fn on() -> FwCfg {
        FwCfg {
            enabled: true,
            admin_from: vec!["198.51.100.0/24".into(), "192.0.2.7".into(), "bogus".into()],
            peers: vec!["203.0.113.11".into(), "203.0.113.12".into(), "2001:db8::1".into()],
        }
    }

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn the_plan_opens_s3_and_iroh_to_anyone_the_cluster_port_to_peers_and_admin_to_admin_from() {
        let p = plan(&node(on()));
        assert_eq!(p.tcp_any, vec![443, 9000], "S3 and the first-boot plain port");
        assert_eq!(p.udp_any, vec![7001], "S3 over iroh");
        assert_eq!((p.cluster_port, p.admin_port), (7000, 9100));
        assert_eq!(p.admin_from, vec![(ip("198.51.100.0"), 24), (ip("192.0.2.7"), 32)]);
        assert_eq!(p.peers, vec![ip("203.0.113.11"), ip("203.0.113.12")]);
        assert_eq!(p.warnings.len(), 2, "the bad CIDR and the IPv6 peer: {:?}", p.warnings);
        let mut random = node(on());
        random.iroh.port = Some(0);
        assert!(plan(&random).udp_any.is_empty(), "a random iroh port cannot be opened");
        assert!(plan(&random).warnings.iter().any(|w| w.contains("iroh")));
    }

    /// The messages of a batch: `(nf_tables message type, attributes)`.
    fn decode(b: &[u8]) -> Vec<(u16, Vec<u8>)> {
        messages(b)
            .into_iter()
            .map(|(typ, _, _, body)| (typ, body.get(4..).unwrap_or(&[]).to_vec()))
            .collect()
    }

    fn names_of_rule(body: &[u8]) -> Vec<String> {
        let a = attrs(body);
        let exprs = a.iter().find(|x| x.typ == 4).expect("NFTA_RULE_EXPRESSIONS");
        attrs(exprs.payload)
            .iter()
            .map(|el| {
                let inner = attrs(el.payload);
                let name = inner.iter().find(|x| x.typ == 1).unwrap().payload;
                String::from_utf8_lossy(&name[..name.len() - 1]).to_string()
            })
            .collect()
    }

    #[test]
    fn the_ruleset_is_one_atomic_batch_that_replaces_the_table_and_drops_by_default() {
        let p = plan(&node(on()));
        let (b, acks) = ruleset_batch(&p, 100);
        let msgs = decode(&b);
        let types: Vec<u16> = msgs.iter().map(|(t, _)| *t).collect();
        let nft = |m: u16| (10u16 << 8) | m;
        assert_eq!(types.first(), Some(&0x10), "BATCH_BEGIN");
        assert_eq!(types.last(), Some(&0x11), "BATCH_END");
        assert_eq!(
            &types[1..7],
            &[nft(0), nft(2), nft(0), nft(9), nft(12), nft(3)],
            "the table made, deleted and made again (an old ruleset goes in the same \
             transaction), the set, its peers, the chain"
        );
        let rules: Vec<&(u16, Vec<u8>)> = msgs.iter().filter(|(t, _)| *t == nft(6)).collect();
        assert!(rules.len() >= 9, "{} rules", rules.len());
        assert_eq!(acks.len(), msgs.len() - 2, "every message but the batch markers");
        // the chain: hook input, priority 0, policy drop, type filter
        let chain = attrs(&msgs[6].1);
        let hook = chain.iter().find(|a| a.typ == 4).unwrap();
        let h = attrs(hook.payload);
        assert_eq!(h[0].payload, &1u32.to_be_bytes(), "NF_INET_LOCAL_IN");
        assert_eq!(h[1].payload, &0u32.to_be_bytes(), "priority 0");
        assert_eq!(chain.iter().find(|a| a.typ == 5).unwrap().payload, &0u32.to_be_bytes(), "policy drop");
        assert_eq!(chain.iter().find(|a| a.typ == 7).unwrap().payload, b"filter\0");
        // the cluster port: ipv4, tcp, dport 7000, saddr in @peers4
        let cluster = rules
            .iter()
            .find(|(_, body)| names_of_rule(body).contains(&"lookup".to_string()))
            .expect("a rule looks the source up in the peers set");
        assert!(cluster.1.windows(2).any(|w| w == 7000u16.to_be_bytes()));
        assert!(cluster.1.windows(7).any(|w| w == b"peers4\0"));
        // every rule ends in a verdict
        for (_, body) in &rules {
            assert_eq!(names_of_rule(body).last().map(String::as_str), Some("immediate"));
        }
        // the peers are in the set from the start
        let elems = &msgs[5].1;
        assert!(elems.windows(4).any(|w| w == [203, 0, 113, 11]));
        assert!(elems.windows(4).any(|w| w == [203, 0, 113, 12]));
        let (none, _) = ruleset_batch(&Plan { peers: vec![], ..p }, 1);
        assert!(
            !decode(&none).iter().any(|(t, _)| *t == nft(12)),
            "no peers yet: no element message (the kernel refuses an empty one)"
        );
    }

    #[test]
    fn a_peers_update_flushes_and_refills_the_set_in_one_batch() {
        let (b, acks) = peers_batch(&[ip("203.0.113.13"), ip("10.42.0.12")], 5);
        let msgs = decode(&b);
        let nft = |m: u16| (10u16 << 8) | m;
        let types: Vec<u16> = msgs.iter().map(|(t, _)| *t).collect();
        assert_eq!(types, vec![0x10, nft(14), nft(12), 0x11]);
        assert!(!attrs(&msgs[1].1).iter().any(|a| a.typ == 3), "a DELSETELEM without elements flushes");
        assert!(msgs[2].1.windows(4).any(|w| w == [10, 42, 0, 12]));
        assert_eq!(acks.len(), 2);
        let (b, _) = remove_batch(9);
        let types: Vec<u16> = decode(&b).iter().map(|(t, _)| *t).collect();
        assert_eq!(types, vec![0x10, nft(0), nft(2), 0x11], "made (if missing), then deleted");
    }

    #[test]
    fn the_peers_file_is_a_bounded_list_of_ipv4_addresses_or_refused_whole() {
        assert_eq!(
            parse_peers(br#"{"peers": ["203.0.113.12", "203.0.113.11", "203.0.113.12"]}"#),
            Ok(vec![ip("203.0.113.11"), ip("203.0.113.12")])
        );
        assert_eq!(parse_peers(br#"{"peers": []}"#), Ok(vec![]));
        assert!(parse_peers(br#"{"peers": ["203.0.113.12", "2001:db8::1"]}"#).is_err());
        assert!(parse_peers(br#"{"peers": ["0.0.0.0"]}"#).is_err(), "no wildcard");
        assert!(parse_peers(br#"{"peers": "203.0.113.12"}"#).is_err());
        assert!(parse_peers(b"not json").is_err());
        let many: Vec<String> = (0..300).map(|i| format!("\"10.0.{}.{}\"", i / 250, i % 250 + 1)).collect();
        let big = format!("{{\"peers\": [{}]}}", many.join(","));
        assert!(parse_peers(big.as_bytes()).is_err(), "more than {MAX_PEERS}");
    }

    /// A kernel stand-in: refuses while `fail` is set, records what it was sent.
    struct Fake {
        fail: Option<String>,
        sent: Vec<Vec<u8>>,
    }

    impl Netfilter for Fake {
        fn send(&mut self, batch: &[u8], acks: &[u32]) -> Result<(), String> {
            assert!(!acks.is_empty());
            self.sent.push(batch.to_vec());
            match &self.fail {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    #[test]
    fn a_firewall_the_kernel_refuses_leaves_the_node_serving_says_why_and_is_tried_again() {
        let mut nf = Fake {
            fail: Some("netlink (netfilter): Protocol not supported".into()),
            sent: vec![],
        };
        let n = node(on());
        let mut fw = Firewall::boot(Some(&n), &mut nf, 10);
        assert!(fw.enabled && !fw.applied);
        assert!(fw.error.as_deref().unwrap_or("").contains("Protocol not supported"));
        assert_eq!(fw.status_json()["state"], "failed");
        assert!(fw.status_json()["error"].as_str().unwrap().contains("not supported"));
        fw.tick(None, &mut nf, 10 + RETRY_SECS - 1);
        assert_eq!(nf.sent.len(), 1, "not again before the retry interval");
        nf.fail = None;
        fw.tick(None, &mut nf, 10 + RETRY_SECS);
        assert!(fw.applied && fw.error.is_none(), "{:?}", fw.error);
        assert_eq!(fw.status_json()["state"], "on");
        // s3d names the peers: only the set changes
        fw.tick(Some(vec![ip("203.0.113.11"), ip("203.0.113.14")]), &mut nf, 200);
        let last = decode(nf.sent.last().unwrap());
        assert_eq!(last.len(), 4, "a peers batch, not the whole ruleset");
        assert_eq!(fw.peers, vec![ip("203.0.113.11"), ip("203.0.113.14")]);
        let sent = nf.sent.len();
        fw.tick(Some(vec![ip("203.0.113.11"), ip("203.0.113.14")]), &mut nf, 201);
        assert_eq!(nf.sent.len(), sent, "the same peers: nothing sent");
        assert_eq!(fw.status_json()["peers"], 2);
    }

    #[test]
    fn with_the_firewall_off_nothing_filters_and_a_left_over_table_is_removed() {
        let mut nf = Fake { fail: None, sent: vec![] };
        let fw = Firewall::boot(Some(&node(FwCfg::default())), &mut nf, 1);
        assert!(!fw.enabled && !fw.applied && fw.error.is_none());
        assert_eq!(fw.status_json()["state"], "off");
        assert_eq!(nf.sent.len(), 1, "the removal of a table a previous boot left (kexec keeps none, a test kernel might)");
        let nft = |m: u16| (10u16 << 8) | m;
        assert!(decode(&nf.sent[0]).iter().any(|(t, _)| *t == nft(2)));
        // a kernel without nf_tables and the firewall off: nothing to say
        let mut none = Fake { fail: Some("Protocol not supported".into()), sent: vec![] };
        let fw = Firewall::boot(Some(&node(FwCfg::default())), &mut none, 1);
        assert!(fw.error.is_none(), "off is off, whatever the kernel has");
        let fw = Firewall::boot(None, &mut none, 1);
        assert_eq!(fw.status_json()["state"], "off", "no node.toml");
        let _ = nl::align(1);
    }
}
