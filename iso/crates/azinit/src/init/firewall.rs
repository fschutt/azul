//! The node firewall (node.toml `[firewall]`, on unless the local stack turns it off): one
//! nf_tables table `inet azlin` that init applies through netlink ([`super::nl`]) right after the
//! network is up, before s3d starts. A server may have no provider firewall in front (some are
//! not available with a 10G uplink), so this is the filter every node has. A release build keeps it on
//! whatever `enabled` says, and opens the admin port only to `admin_from` (none when it is
//! empty); the local stack's switches (`enabled = false`, an empty `admin_from` meaning anyone)
//! work in a dev build only (OD6, `azlin_proto::node_toml::Firewall::policy`).
//!
//! The input chain drops by default and accepts: loopback; established and related traffic (the
//! replies to the node's own HTTPS, DNS and NTP); ICMP and ICMPv6 (path MTU discovery, IPv6
//! neighbour discovery); DHCP replies (UDP 67 -> 68, before the lease there is no connection to
//! relate to); the S3 port(s), the iroh UDP port and the UDP port of the door for `azlin/1`
//! (`[native]`, only when node.toml has the section) from anyone; the cluster port from the block's
//! peers only (the set `peers4`, which s3d keeps current from Turso through [`PEERS_FILE`]); the
//! admin port from `admin_from` (IPv4 ranges: an operator on IPv6 alone does not reach it).
//! The listeners bind 0.0.0.0 behind it (OD6).
//!
//! The output chain drops by default too. Every program may answer, and beyond that a program sends
//! only what its user has a [`Sender`] for: init asks for the time, for names and for an address, s3d
//! talks to the other nodes and to the services in node.toml, the log shipper to its database. So a
//! log shipper that somebody took over cannot reach the cluster port of another node. A program that
//! runs as a user without a [`Sender`] sends nothing: a new program of the node gets one here. A QUIC
//! server is the wide place: a client has any port, so from the ports of iroh and `azlin/1` a packet
//! may go to every port from [`CLIENT_PORTS`] up, at any address.
//!
//! Like everything in PID 1, a failure to apply (a kernel without nf_tables, a refused rule) never
//! stops init. It is logged, written to [`super::netx`]'s status file (s3d turns it into an
//! event that reaches Turso, and the watcher pages on it) and retried every [`RETRY_SECS`]. The
//! cluster port lets in only the servers of the cluster either way, and the admin port TLS with its
//! token either way.
//!
//! In a release build s3d does not start while the first apply has not worked (REVIEW28 B7-8): the
//! first applies are tried every [`BOOT_RETRY`], and after [`MINIMAL_AFTER`] refusals init applies
//! the minimal table ([`minimal_batch`]: default drop, loopback, established traffic, ICMP, DHCP
//! replies, the S3 port(s), the door for `azlin/1`, and the same allow-lists for the cluster port - a rule per peer, no set -
//! and the admin port; it has no output chain) and s3d starts behind it, with a `firewall-minimal` line in the log and the
//! boot status; the full ruleset is tried again every [`RETRY_SECS`], and the minimal table follows
//! the peers s3d names meanwhile. If the minimal table is refused too, s3d starts as it always did
//! and the `firewall` alert pages. [`Firewall::start_verdict`] says which.

use std::net::Ipv4Addr;

use azlin_proto::admin_doc::{FirewallState, FirewallStatus};
use azlin_proto::netops::{AdminFrom, Build, Refusal};
use azlin_proto::node_toml::NodeToml;
use azlin_syscalls::reach::Connects;

use super::between_programs::lines_of;
use super::locks::Locked;
use super::supervisor::{COPY_UID, LOGSHIP_UID, ROWS_UID, S3D_UID};
use crate::contract::started::{LogDatabase, LogSettings, StoreSettings};
use crate::s3d::node_rows::RowsSettings;
use crate::s3d::offsite::program::CopySettings;
use crate::s3d::raft::clock::servers::PORT as TIME_SERVERS;
use crate::util::dns::Proto;

/// The nf_tables table (family inet: IPv4 and IPv6 in one).
pub const TABLE: &str = "azlin";
/// Its input chain.
pub const CHAIN: &str = "input";
/// Its output chain.
pub const CHAIN_OUT: &str = "output";
/// The lowest port a client of a QUIC server has. The ports below belong to services (DNS, NTP,
/// HTTPS), and the node's QUIC servers open no conversation with those.
pub const CLIENT_PORTS: u16 = 1024;
/// The set of the block's peers (IPv4) the cluster port is open to.
pub const PEERS_SET: &str = "peers4";
/// Where s3d leaves the peers for init (`{"peers": ["203.0.113.11", ...]}`), in a directory s3d
/// owns, and the peers file there (defined with s3d's writer).
pub use crate::s3d::netops::{PEERS_DIR, PEERS_FILE};
/// The largest peers file init reads.
pub const MAX_PEERS_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(64 * 1024);
/// The most peers the set holds (a block has 3 to 6 nodes; private and public addresses both).
pub const MAX_PEERS: usize = azlin_proto::netops::MAX_PEERS;
/// The most `admin_from` ranges.
pub const MAX_ADMIN_FROM: usize = azlin_proto::netops::MAX_ADMIN_FROM;
/// How often a failed apply is tried again.
pub const RETRY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);
/// How often the first applies of a boot are tried again, until [`MINIMAL_AFTER`] of them failed:
/// s3d waits for them (release build), so they come quickly.
pub const BOOT_RETRY: azlin_proto::units::Secs = azlin_proto::units::Secs::new(5);
/// How many applies of the full ruleset may fail, before one has worked, before the minimal table
/// is tried (ARCH28 decision Q26).
pub const MINIMAL_AFTER: u32 = 5;
/// What the status says while only the minimal table is in force: two states of a firewall that
/// is not the full ruleset are two keys (`firewall-minimal`, `firewall-unfiltered`), because one
/// that marked both read as one state to whoever looked for it (X-DELTA-NODE-INIT-19).
pub const MINIMAL_WARNING: &str = "firewall-minimal: only the minimal table is in force (loopback, established traffic, ICMP, DHCP replies, the S3 port(s), the azlin/1 port, the cluster port for the peers, the admin port for admin_from); the iroh port, the drop of invalid packets and the rules for outgoing packets wait for the full ruleset";
/// What the status says while neither the full ruleset nor the minimal table is in the kernel.
pub const UNFILTERED_WARNING: &str = "firewall-unfiltered: no filter is in force (the full ruleset and the minimal table were both refused), and s3d waits until one is";

/// What the programs of one user may send, besides answers: the output chain has a rule for each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    /// The user the program runs as.
    pub uid: u32,
    /// The TCP ports it connects to. The cluster port is open towards [`Plan::peers`] only.
    pub tcp: Connects,
    /// The UDP ports it sends to.
    pub udp: Vec<u16>,
}

/// What the ruleset opens, from node.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// TCP ports open to everyone: S3 (and the first-boot plain port).
    pub tcp_any: Vec<u16>,
    /// UDP ports open to everyone: iroh, and the door for `azlin/1`.
    pub udp_any: Vec<u16>,
    /// The UDP port of the door for `azlin/1` (`[native]`): one of [`Plan::udp_any`], and the one that
    /// the minimal table opens too, because without it no device reaches the node. None: node.toml has
    /// no such section, or leaves the port to the system.
    pub door: Option<u16>,
    /// The cluster port, open to [`Plan::peers`] only.
    pub cluster_port: u16,
    /// The admin port, open to [`Plan::admin_from`], or to anyone with [`Plan::admin_anyone`].
    pub admin_port: u16,
    /// The ranges the admin port is open to (network, prefix length).
    pub admin_from: Vec<(Ipv4Addr, u8)>,
    /// The admin port is open to anyone: node.toml names no range, in a dev build only.
    pub admin_anyone: bool,
    /// The cluster port's set: node.toml's boot peers, then what s3d names.
    pub peers: Vec<Ipv4Addr>,
    /// Who may send what.
    pub senders: Vec<Sender>,
    /// What node.toml said that the plan could not take (a bad CIDR, a peer that is no IPv4).
    pub warnings: Vec<String>,
}

/// The plan from node.toml's ports, `[tls] plain_port`, `[iroh] port`, `[native] port` and `[firewall]`, as a
/// dev build takes it ([`plan_for`]).
pub fn plan(node: &NodeToml) -> Plan {
    plan_for(node, false)
}

/// [`plan`] in a `release` build or not: a release build opens the admin port to `admin_from`
/// only, none when it is empty (OD6), and never to half the internet or more (`0.0.0.0/0`, or
/// `0.0.0.0/1` with `128.0.0.0/1`: the ranges left out, with a warning). A list whose every entry
/// is refused opens it to nobody in either build.
pub fn plan_for(node: &NodeToml, release: bool) -> Plan {
    let policy = node.firewall.policy(release);
    let mut warnings = Vec::new();
    let mut tcp_any = vec![node.ports.s3];
    if let Some(p) = node
        .tls
        .plain_port
        .filter(|p| *p != 0 && !tcp_any.contains(p))
    {
        tcp_any.push(p);
    }
    let mut udp_any = Vec::new();
    match node.iroh.udp_port() {
        0 => warnings.push(
            "[iroh] port = 0 (a random port): the firewall cannot open it; S3 over iroh reaches \
             this node only through a relay"
                .to_string(),
        ),
        p => udp_any.push(p),
    }
    let door = match node.native.as_ref().map(|native| native.port) {
        None => None,
        Some(0) => {
            warnings.push(
                "[native] port = 0 (a port of the system's choice): the firewall cannot open it, \
                 and no device reaches azlin/1 on this node"
                    .to_string(),
            );
            None
        }
        Some(port) => {
            if !udp_any.contains(&port) {
                udp_any.push(port);
            }
            Some(port)
        }
    };
    // the admin port's ranges, by the one rule (`AdminFrom::parse`, which s3d and azctl apply to a
    // list before they write it): an entry that is no IPv4 range is left out with the rule's words,
    // so the others still open what the operator named; the list as it stands is then read for this
    // build, and a list the rule refuses opens the admin port to nobody
    let mut named: Vec<(Ipv4Addr, u8)> = Vec::new();
    for entry in &node.firewall.admin_from {
        match AdminFrom::parse(std::slice::from_ref(entry), Build::Dev) {
            Ok(one) => {
                for range in one.ranges() {
                    if !named.contains(range) {
                        named.push(*range);
                    }
                }
            }
            Err(why) => warnings.push(format!("[firewall] admin_from {entry:?}: {why}: left out")),
        }
    }
    if named.len() > MAX_ADMIN_FROM {
        named.truncate(MAX_ADMIN_FROM);
        warnings.push(format!(
            "[firewall] admin_from: only the first {MAX_ADMIN_FROM} ranges are used"
        ));
    }
    let named: Vec<String> = named
        .iter()
        .map(|(net, len)| format!("{net}/{len}"))
        .collect();
    let admin_from = match AdminFrom::parse(&named, Build::of(!release)) {
        Ok(list) => list.ranges().to_vec(),
        // an empty list in a release build: the policy below says so
        Err(Refusal::Empty) => Vec::new(),
        Err(why) => {
            warnings.push(format!(
                "[firewall] admin_from {:?}: {why}",
                node.firewall.admin_from
            ));
            Vec::new()
        }
    };
    let mut peers = Vec::new();
    for p in node.firewall.peers.iter().take(MAX_PEERS) {
        match p.trim().parse::<Ipv4Addr>() {
            Ok(ip) if !ip.is_unspecified() && !ip.is_broadcast() => {
                if !peers.contains(&ip) {
                    peers.push(ip);
                }
            }
            _ => warnings.push(format!(
                "[firewall] peers {p:?} is no IPv4 address: left out"
            )),
        }
    }
    peers.sort();
    warnings.extend(policy.warnings);
    let senders = senders(node, &mut warnings);
    Plan {
        tcp_any,
        udp_any,
        door,
        cluster_port: node.ports.cluster,
        admin_port: node.ports.admin,
        admin_anyone: policy.admin_anyone && admin_from.is_empty(),
        admin_from,
        peers,
        senders,
        warnings,
    }
}

const ROOT: u32 = 0;
/// How the warnings call the store.
const S3D: &str = "s3d";
const DNS: u16 = 53;
const DHCP_SERVER: u16 = 67;
const NTP: u16 = 123;

/// Who may send what on the node of `node`. The TCP ports are the ones each program names for its own
/// locks ([`Locked::reach`]), so the two lists cannot differ.
///
/// The programs without a line send nothing: the one that has the keys, and the one that asks the
/// disks. The door has none either, though it answers strangers all day: init made its sockets, so
/// for the kernel they are root's, and their rule names the port they send from.
fn senders(node: &NodeToml, warnings: &mut Vec<String>) -> Vec<Sender> {
    let to_the_peers = node.ports.cluster;
    let mut connects = |who: &str, reach: Result<azlin_syscalls::reach::Reach, String>| match reach
    {
        Ok(reach) => {
            // the store connects there itself, to the other servers
            if who != S3D && names(&reach.tcp.connects, to_the_peers) {
                warnings.push(format!(
                    "{who} asks a service at port {to_the_peers}, the port of the servers among themselves: only an address in [firewall] peers is reached there"
                ));
            }
            reach.tcp.connects
        }
        // the program does not start with this address either, and says so itself
        Err(why) => {
            warnings.push(format!("{who} may not connect to anything: {why}"));
            Connects::To(Vec::new())
        }
    };
    // as init starts it: what the programs beside it do, it does not ask for itself
    let store = StoreSettings::of(node, &[]).with(&lines_of(node));
    let store = connects(S3D, store.reach());
    let logs = connects("the log shipper", log_settings(node).reach());
    let rows = connects(
        "the program that asks the control database",
        RowsSettings::of(node).reach(),
    );
    let copy = CopySettings::of(node)
        .map(|settings| connects("the program that copies off site", settings.reach()));
    let mut resolvers: Vec<u16> = node
        .dns
        .iter()
        .chain(&node.dns_fallback)
        .filter_map(|s| crate::util::dns::parse_server(s).ok())
        .filter(|server| server.proto == Proto::Udp)
        .map(|server| server.addr.port())
        .chain([DNS])
        .collect();
    resolvers.sort_unstable();
    resolvers.dedup();
    let mut senders = vec![
        Sender {
            uid: ROOT,
            tcp: Connects::To(vec![DNS]),
            udp: vec![DNS, DHCP_SERVER, NTP],
        },
        Sender {
            uid: S3D_UID,
            tcp: store,
            // the store asks signed time servers, for example before it deletes a file for good
            udp: [&resolvers[..], &[TIME_SERVERS]].concat(),
        },
        Sender {
            uid: LOGSHIP_UID,
            tcp: logs,
            udp: vec![DNS],
        },
        Sender {
            uid: ROWS_UID,
            tcp: rows,
            udp: resolvers.clone(),
        },
    ];
    // without a target there is no such program
    senders.extend(copy.map(|tcp| Sender {
        uid: COPY_UID,
        tcp,
        udp: resolvers,
    }));
    senders
}

fn names(connects: &Connects, port: u16) -> bool {
    match connects {
        Connects::To(ports) => ports.contains(&port),
        Connects::ToAnyPort => false,
    }
}

/// What the log shipper of this node is started with (`logship::settings_of` reads the same from the
/// text of node.toml).
fn log_settings(node: &NodeToml) -> LogSettings {
    let own = node
        .logs
        .as_ref()
        .filter(|logs| !logs.token.expose().trim().is_empty());
    LogSettings {
        node_id: node.node_id,
        database: match own {
            Some(logs) => LogDatabase::Own {
                address: logs.address.clone(),
                token: logs.token.clone(),
            },
            None => LogDatabase::Shared {
                control_url: node.control_url.clone(),
                token: node.control_token.clone(),
            },
        },
        control_roots: Vec::new(),
    }
}

/// The netmask of a prefix length.
fn mask4(len: u8) -> u32 {
    u32::MAX
        .checked_shl(32u32.saturating_sub(u32::from(len)))
        .unwrap_or(0)
}

// ---- nf_tables (include/uapi/linux/netfilter/nf_tables.h) -------------------------------------

const NFNL_SUBSYS_NFTABLES: u16 = 10;
const BATCH_BEGIN: u16 = 0x10;
const BATCH_END: u16 = 0x11;
const NFPROTO_INET: u8 = 1;
const NFPROTO_IPV4: u8 = 2;

const MSG_NEWTABLE: u16 = 0;
const MSG_DELTABLE: u16 = 2;
const MSG_NEWCHAIN: u16 = 3;
const MSG_NEWRULE: u16 = 6;
const MSG_NEWSET: u16 = 9;
const MSG_NEWSETELEM: u16 = 12;
const MSG_DELSETELEM: u16 = 14;

const TABLE_NAME: u16 = 1;
const CHAIN_TABLE: u16 = 1;
const CHAIN_NAME: u16 = 3;
const CHAIN_HOOK: u16 = 4;
const HOOK_HOOKNUM: u16 = 1;
const HOOK_PRIORITY: u16 = 2;
const CHAIN_POLICY: u16 = 5;
const CHAIN_TYPE: u16 = 7;
const RULE_TABLE: u16 = 1;
const RULE_CHAIN: u16 = 2;
const RULE_EXPRESSIONS: u16 = 4;
const LIST_ELEM: u16 = 1;
const EXPR_NAME: u16 = 1;
const EXPR_DATA: u16 = 2;
const DATA_VALUE: u16 = 1;
const DATA_VERDICT: u16 = 2;
const VERDICT_CODE: u16 = 1;
const SET_TABLE: u16 = 1;
const SET_NAME: u16 = 2;
const SET_FLAGS: u16 = 3;
const SET_KEY_TYPE: u16 = 4;
const SET_KEY_LEN: u16 = 5;
const SET_ID: u16 = 10;
const SET_ELEM_LIST_TABLE: u16 = 1;
const SET_ELEM_LIST_SET: u16 = 2;
const SET_ELEM_LIST_ELEMENTS: u16 = 3;
const SET_ELEM_LIST_SET_ID: u16 = 4;
const SET_ELEM_KEY: u16 = 1;

const NF_INET_LOCAL_IN: u32 = 1;
const NF_INET_LOCAL_OUT: u32 = 3;
const NF_DROP: u32 = 0;
const NF_ACCEPT: u32 = 1;
const REG_VERDICT: u32 = 0;
const REG_1: u32 = 1;
const CMP_EQ: u32 = 0;
const CMP_NEQ: u32 = 1;
const CMP_GTE: u32 = 5;
const META_IIF: u32 = 4;
const META_OIF: u32 = 5;
/// The user who opened the socket a packet comes from. A packet of the kernel has no socket, and a rule
/// with this key does not match it.
const META_SKUID: u32 = 10;
const META_NFPROTO: u32 = 15;
const META_L4PROTO: u32 = 16;
const PAYLOAD_NETWORK: u32 = 1;
const PAYLOAD_TRANSPORT: u32 = 2;
const CT_STATE: u32 = 0;
/// `NF_CT_STATE_BIT(IP_CT_ESTABLISHED) | NF_CT_STATE_BIT(IP_CT_RELATED)`.
const CT_ESTABLISHED_RELATED: u32 = 0x2 | 0x4;
const CT_INVALID: u32 = 0x1;
/// nft's datatype id of `ipv4_addr` (the set's key type, for `nft list`).
const TYPE_IPADDR: u32 = 7;
/// The peers set's id inside a batch (the lookup names it, the set may be new in the same one).
const PEERS_SET_ID: u32 = 1;
const IPPROTO_ICMP: u8 = 1;
const IPPROTO_TCP: u8 = 6;
const IPPROTO_UDP: u8 = 17;
const IPPROTO_ICMPV6: u8 = 58;

/// One nf_tables expression.
#[derive(Debug, Clone)]
enum Expr {
    /// Loads a packet meta key (`META_*`) into register 1.
    Meta(u32),
    /// Compares register 1 with the bytes (`CMP_*`); the rule ends when it does not match.
    Cmp(u32, Vec<u8>),
    /// Loads `len` bytes at `offset` of the network or transport header (`base`) into register 1.
    Payload { base: u32, offset: u32, len: u32 },
    /// Register 1 becomes (register 1 & `mask`) ^ `xor`.
    Bitwise { mask: Vec<u8>, xor: Vec<u8> },
    /// Loads a conntrack key (`CT_*`) into register 1.
    Ct(u32),
    /// Matches when register 1 is in the named set.
    Lookup(&'static str),
    /// Ends the rule with a verdict (`NF_ACCEPT`, `NF_DROP`).
    Verdict(u32),
}

fn data(m: super::nl::Msg, typ: u16, value: &[u8]) -> super::nl::Msg {
    m.begin(typ).attr(DATA_VALUE, value).end()
}

/// `e` as an `NFTA_LIST_ELEM` of a rule's expressions.
fn expr(m: super::nl::Msg, e: &Expr) -> super::nl::Msg {
    let (name, m) = match e {
        Expr::Meta(_) => ("meta", m),
        Expr::Cmp(..) => ("cmp", m),
        Expr::Payload { .. } => ("payload", m),
        Expr::Bitwise { .. } => ("bitwise", m),
        Expr::Ct(_) => ("ct", m),
        Expr::Lookup(_) => ("lookup", m),
        Expr::Verdict(_) => ("immediate", m),
    };
    let m = m.begin(LIST_ELEM).str(EXPR_NAME, name).begin(EXPR_DATA);
    let m = match e {
        // NFTA_META_DREG, NFTA_META_KEY
        Expr::Meta(key) => m.be32(1, REG_1).be32(2, *key),
        // NFTA_CMP_SREG, NFTA_CMP_OP, NFTA_CMP_DATA
        Expr::Cmp(op, value) => data(m.be32(1, REG_1).be32(2, *op), 3, value),
        // NFTA_PAYLOAD_DREG, _BASE, _OFFSET, _LEN
        Expr::Payload { base, offset, len } => m
            .be32(1, REG_1)
            .be32(2, *base)
            .be32(3, *offset)
            .be32(4, *len),
        // NFTA_BITWISE_SREG, _DREG, _LEN, _MASK, _XOR
        Expr::Bitwise { mask, xor } => {
            let len = u32::try_from(mask.len()).unwrap_or(4);
            let m = m.be32(1, REG_1).be32(2, REG_1).be32(3, len);
            data(data(m, 4, mask), 5, xor)
        }
        // NFTA_CT_DREG, NFTA_CT_KEY
        Expr::Ct(key) => m.be32(1, REG_1).be32(2, *key),
        // NFTA_LOOKUP_SET, _SREG, _SET_ID
        Expr::Lookup(set) => m.str(1, set).be32(2, REG_1).be32(4, PEERS_SET_ID),
        // NFTA_IMMEDIATE_DREG, NFTA_IMMEDIATE_DATA { NFTA_DATA_VERDICT { NFTA_VERDICT_CODE } }
        Expr::Verdict(code) => m
            .be32(1, REG_VERDICT)
            .begin(2)
            .begin(DATA_VERDICT)
            .be32(VERDICT_CODE, *code)
            .end()
            .end(),
    };
    m.end().end()
}

fn l4(proto: u8) -> [Expr; 2] {
    [Expr::Meta(META_L4PROTO), Expr::Cmp(CMP_EQ, vec![proto])]
}

fn dport(port: u16) -> [Expr; 2] {
    dport_is(CMP_EQ, port)
}

fn dport_is(op: u32, port: u16) -> [Expr; 2] {
    [
        Expr::Payload {
            base: PAYLOAD_TRANSPORT,
            offset: 2,
            len: 2,
        },
        Expr::Cmp(op, port.to_be_bytes().to_vec()),
    ]
}

fn sport(port: u16) -> [Expr; 2] {
    [
        Expr::Payload {
            base: PAYLOAD_TRANSPORT,
            offset: 0,
            len: 2,
        },
        Expr::Cmp(CMP_EQ, port.to_be_bytes().to_vec()),
    ]
}

fn from_user(uid: u32) -> [Expr; 2] {
    [
        Expr::Meta(META_SKUID),
        Expr::Cmp(CMP_EQ, uid.to_ne_bytes().to_vec()),
    ]
}

fn ipv4() -> [Expr; 2] {
    [
        Expr::Meta(META_NFPROTO),
        Expr::Cmp(CMP_EQ, vec![NFPROTO_IPV4]),
    ]
}

fn saddr4() -> Expr {
    Expr::Payload {
        base: PAYLOAD_NETWORK,
        offset: 12,
        len: 4,
    }
}

fn daddr4() -> Expr {
    Expr::Payload {
        base: PAYLOAD_NETWORK,
        offset: 16,
        len: 4,
    }
}

/// `iif lo accept`, or `oif lo accept` with [`META_OIF`] (the loopback is always ifindex 1).
fn rule_loopback(interface: u32) -> Vec<Expr> {
    vec![
        Expr::Meta(interface),
        Expr::Cmp(CMP_EQ, 1u32.to_ne_bytes().to_vec()),
        Expr::Verdict(NF_ACCEPT),
    ]
}

/// `ct state established,related accept`: the replies to the node's own traffic.
fn rule_established() -> Vec<Expr> {
    vec![
        Expr::Ct(CT_STATE),
        Expr::Bitwise {
            mask: CT_ESTABLISHED_RELATED.to_ne_bytes().to_vec(),
            xor: vec![0; 4],
        },
        Expr::Cmp(CMP_NEQ, vec![0; 4]),
        Expr::Verdict(NF_ACCEPT),
    ]
}

/// `ct state invalid drop`.
fn rule_invalid() -> Vec<Expr> {
    vec![
        Expr::Ct(CT_STATE),
        Expr::Bitwise {
            mask: CT_INVALID.to_ne_bytes().to_vec(),
            xor: vec![0; 4],
        },
        Expr::Cmp(CMP_NEQ, vec![0; 4]),
        Expr::Verdict(NF_DROP),
    ]
}

/// What keeps the link usable: ICMP and ICMPv6 (path MTU discovery, neighbour discovery) and DHCP
/// replies (udp sport 67 dport 68: before the lease there is no connection to relate to).
fn rules_link() -> Vec<Vec<Expr>> {
    let mut out = rules_icmp();
    out.push(
        [
            l4(IPPROTO_UDP).to_vec(),
            sport(DHCP_SERVER).to_vec(),
            dport(68).to_vec(),
            vec![Expr::Verdict(NF_ACCEPT)],
        ]
        .concat(),
    );
    out
}

/// ICMP and ICMPv6, accepted. On the way out they are the kernel's: no program of the node may open
/// a socket for them.
fn rules_icmp() -> Vec<Vec<Expr>> {
    [IPPROTO_ICMP, IPPROTO_ICMPV6]
        .map(|proto| [l4(proto).to_vec(), vec![Expr::Verdict(NF_ACCEPT)]].concat())
        .to_vec()
}

/// `tcp dport <port> accept` for each of the S3 ports.
fn rules_tcp_any(p: &Plan) -> Vec<Vec<Expr>> {
    p.tcp_any
        .iter()
        .map(|port| {
            [
                l4(IPPROTO_TCP).to_vec(),
                dport(*port).to_vec(),
                vec![Expr::Verdict(NF_ACCEPT)],
            ]
            .concat()
        })
        .collect()
}

/// `udp dport <port> accept`.
fn rule_udp_any(port: u16) -> Vec<Expr> {
    [
        l4(IPPROTO_UDP).to_vec(),
        dport(port).to_vec(),
        vec![Expr::Verdict(NF_ACCEPT)],
    ]
    .concat()
}

/// The input chain's rules, in order (each ends in its verdict).
fn rules(p: &Plan) -> Vec<Vec<Expr>> {
    let accept = || Expr::Verdict(NF_ACCEPT);
    let mut out: Vec<Vec<Expr>> = vec![rule_loopback(META_IIF), rule_established(), rule_invalid()];
    out.extend(rules_link());
    out.extend(rules_tcp_any(p));
    out.extend(p.udp_any.iter().map(|port| rule_udp_any(*port)));
    // the cluster port: ip saddr @peers4
    out.push(
        [
            ipv4().to_vec(),
            l4(IPPROTO_TCP).to_vec(),
            dport(p.cluster_port).to_vec(),
            vec![saddr4(), Expr::Lookup(PEERS_SET), accept()],
        ]
        .concat(),
    );
    out.extend(rules_admin(p));
    out
}

/// The output chain's rules, in order (each ends in its verdict): the loopback, answers and ICMP, then
/// the QUIC servers, then what each [`Sender`] may send.
fn rules_out(p: &Plan) -> Vec<Vec<Expr>> {
    let mut out = vec![rule_loopback(META_OIF), rule_established()];
    out.extend(rules_icmp());
    let iroh = p.udp_any.iter().filter(|port| Some(**port) != p.door);
    out.extend(iroh.map(|port| rule_quic(S3D_UID, *port)));
    if let Some(port) = p.door {
        // init opens these sockets and hands them to `azinit door`. For the kernel they stay init's, so
        // without the second rule the door could use them wherever init may send.
        out.push(rule_quic(ROOT, port));
        out.push(
            [
                l4(IPPROTO_UDP).to_vec(),
                sport(port).to_vec(),
                vec![Expr::Verdict(NF_DROP)],
            ]
            .concat(),
        );
    }
    out.extend(p.senders.iter().flat_map(|sender| rules_sender(p, sender)));
    out
}

/// `meta skuid <uid> udp sport <port> udp dport >= 1024 accept`: what a QUIC server sends when it is
/// not an answer in the eyes of the kernel, because the client was silent for a while or the server
/// looks for a way through the client's router.
///
/// iroh opens a second socket for IPv6, on a port that the system picks. No rule names that one, so
/// nobody reaches iroh over IPv6: IPv4 and the relay are left.
fn rule_quic(uid: u32, port: u16) -> Vec<Expr> {
    [
        from_user(uid).to_vec(),
        l4(IPPROTO_UDP).to_vec(),
        sport(port).to_vec(),
        dport_is(CMP_GTE, CLIENT_PORTS).to_vec(),
        vec![Expr::Verdict(NF_ACCEPT)],
    ]
    .concat()
}

/// `meta skuid <uid> tcp dport <port> accept`, one rule for each port of `sender`.
fn rules_sender(p: &Plan, sender: &Sender) -> Vec<Vec<Expr>> {
    let rule = |proto: u8, to: Vec<Expr>| {
        [
            from_user(sender.uid).to_vec(),
            l4(proto).to_vec(),
            to,
            vec![Expr::Verdict(NF_ACCEPT)],
        ]
        .concat()
    };
    let mut out: Vec<Vec<Expr>> = match &sender.tcp {
        Connects::ToAnyPort => vec![rule(IPPROTO_TCP, Vec::new())],
        Connects::To(ports) => ports
            .iter()
            .map(|port| {
                let mut to = dport(*port).to_vec();
                if *port == p.cluster_port {
                    to.extend(ipv4());
                    to.extend([daddr4(), Expr::Lookup(PEERS_SET)]);
                }
                rule(IPPROTO_TCP, to)
            })
            .collect(),
    };
    out.extend(
        sender
            .udp
            .iter()
            .map(|port| rule(IPPROTO_UDP, dport(*port).to_vec())),
    );
    out
}

/// The rules that open the admin port: to anyone only when a dev build's node.toml names no
/// range, else to each range of `admin_from` (an IPv4 rule with the range's mask and network).
fn rules_admin(p: &Plan) -> Vec<Vec<Expr>> {
    let accept = || Expr::Verdict(NF_ACCEPT);
    let mut out: Vec<Vec<Expr>> = Vec::new();
    if p.admin_anyone {
        out.push(
            [
                l4(IPPROTO_TCP).to_vec(),
                dport(p.admin_port).to_vec(),
                vec![accept()],
            ]
            .concat(),
        );
    }
    for (net, len) in &p.admin_from {
        out.push(
            [
                ipv4().to_vec(),
                l4(IPPROTO_TCP).to_vec(),
                dport(p.admin_port).to_vec(),
                vec![
                    saddr4(),
                    Expr::Bitwise {
                        mask: mask4(*len).to_be_bytes().to_vec(),
                        xor: vec![0; 4],
                    },
                    Expr::Cmp(CMP_EQ, net.octets().to_vec()),
                    accept(),
                ],
            ]
            .concat(),
        );
    }
    out
}

/// `ip saddr <peer> tcp dport <cluster port> accept`: the cluster port open to one peer, by a rule
/// of its own and not by the set ([`PEERS_SET`]).
fn rule_cluster_peer(port: u16, peer: Ipv4Addr) -> Vec<Expr> {
    [
        ipv4().to_vec(),
        l4(IPPROTO_TCP).to_vec(),
        dport(port).to_vec(),
        vec![
            saddr4(),
            Expr::Cmp(CMP_EQ, peer.octets().to_vec()),
            Expr::Verdict(NF_ACCEPT),
        ],
    ]
    .concat()
}

/// The rules of the minimal table: loopback, established traffic, the link's upkeep, the S3
/// port(s), the door for `azlin/1`, the cluster port for each of the peers and the admin port for `admin_from` - the full
/// ruleset's own allow-lists, and nothing that needs a set (the peers are a rule each, no lookup),
/// so a kernel that refused the full ruleset for a set has the least to refuse. The optional extras
/// stay out (the iroh UDP port, the drop of invalid packets). A table that closed the cluster and
/// the admin port isolated every node of the block from its peers and from the operator the moment
/// the one kernel they all share refused the full ruleset (X-DELTA-NODE-INIT-3).
fn rules_minimal(p: &Plan) -> Vec<Vec<Expr>> {
    let mut out = vec![rule_loopback(META_IIF), rule_established()];
    out.extend(rules_link());
    out.extend(rules_tcp_any(p));
    out.extend(p.door.map(rule_udp_any));
    out.extend(
        p.peers
            .iter()
            .take(MAX_PEERS)
            .map(|peer| rule_cluster_peer(p.cluster_port, *peer)),
    );
    out.extend(rules_admin(p));
    out
}

/// Builds a batch: BATCH_BEGIN, the messages `parts` adds, BATCH_END. Returns the bytes and the
/// sequence numbers to acknowledge (every message but the markers).
fn batch(seq: u32, parts: impl FnOnce(&mut Vec<Vec<u8>>, &mut u32)) -> (Vec<u8>, Vec<u32>) {
    use super::nl::{Msg, F_REQUEST};
    let marker = |typ: u16, seq: u32| {
        let mut h = vec![0u8, 0u8];
        h.extend_from_slice(&NFNL_SUBSYS_NFTABLES.to_be_bytes());
        Msg::new(typ, F_REQUEST, seq).raw(&h).finish()
    };
    let mut msgs = Vec::new();
    let mut next = seq.wrapping_add(1);
    parts(&mut msgs, &mut next);
    let mut out = marker(BATCH_BEGIN, seq);
    let acks: Vec<u32> = (seq.wrapping_add(1)..next).collect();
    for m in msgs {
        out.extend(m);
    }
    out.extend(marker(BATCH_END, next));
    (out, acks)
}

/// An nf_tables message of `msg` in family inet.
fn nft(msg: u16, flags: u16, seq: &mut u32) -> super::nl::Msg {
    use super::nl::{Msg, F_ACK, F_REQUEST};
    let m = Msg::new(
        (NFNL_SUBSYS_NFTABLES << 8) | msg,
        F_REQUEST | F_ACK | flags,
        *seq,
    )
    .raw(&[NFPROTO_INET, 0, 0, 0]);
    *seq = seq.wrapping_add(1);
    m
}

fn elements(m: super::nl::Msg, peers: &[Ipv4Addr]) -> super::nl::Msg {
    let mut m = m.begin(SET_ELEM_LIST_ELEMENTS);
    for ip in peers.iter().take(MAX_PEERS) {
        m = data(m.begin(LIST_ELEM), SET_ELEM_KEY, &ip.octets()).end();
    }
    m.end()
}

/// The three messages that replace the table: made (so the delete never fails on a table that is
/// not there), deleted with whatever an earlier ruleset left in it, and made again - in one batch,
/// so the node is never half filtered.
fn replace_table(msgs: &mut Vec<Vec<u8>>, s: &mut u32) {
    use super::nl::F_CREATE;
    msgs.push(
        nft(MSG_NEWTABLE, F_CREATE, s)
            .str(TABLE_NAME, TABLE)
            .finish(),
    );
    msgs.push(nft(MSG_DELTABLE, 0, s).str(TABLE_NAME, TABLE).finish());
    msgs.push(
        nft(MSG_NEWTABLE, F_CREATE, s)
            .str(TABLE_NAME, TABLE)
            .finish(),
    );
}

/// The chain `name` at `hook` (`NF_INET_*`): priority 0, policy drop, type filter.
fn chain(s: &mut u32, name: &str, hook: u32) -> Vec<u8> {
    use super::nl::F_CREATE;
    nft(MSG_NEWCHAIN, F_CREATE, s)
        .str(CHAIN_TABLE, TABLE)
        .str(CHAIN_NAME, name)
        .begin(CHAIN_HOOK)
        .be32(HOOK_HOOKNUM, hook)
        .be32(HOOK_PRIORITY, 0)
        .end()
        .be32(CHAIN_POLICY, NF_DROP)
        .str(CHAIN_TYPE, "filter")
        .finish()
}

/// One rule appended to the chain `name`.
fn rule_message(s: &mut u32, name: &str, r: &[Expr]) -> Vec<u8> {
    use super::nl::{F_APPEND, F_CREATE};
    let mut m = nft(MSG_NEWRULE, F_CREATE | F_APPEND, s)
        .str(RULE_TABLE, TABLE)
        .str(RULE_CHAIN, name)
        .begin(RULE_EXPRESSIONS);
    for e in r {
        m = expr(m, e);
    }
    m.end().finish()
}

/// The batch that replaces the table with `plan`'s ruleset: one transaction, so the node is never
/// half filtered. Sequence numbers start at `seq`; the second value lists those to acknowledge.
pub fn ruleset_batch(plan: &Plan, seq: u32) -> (Vec<u8>, Vec<u32>) {
    use super::nl::F_CREATE;
    batch(seq, |msgs, s| {
        replace_table(msgs, s);
        msgs.push(
            nft(MSG_NEWSET, F_CREATE, s)
                .str(SET_TABLE, TABLE)
                .str(SET_NAME, PEERS_SET)
                .be32(SET_FLAGS, 0)
                .be32(SET_KEY_TYPE, TYPE_IPADDR)
                .be32(SET_KEY_LEN, 4)
                .be32(SET_ID, PEERS_SET_ID)
                .finish(),
        );
        if !plan.peers.is_empty() {
            let m = nft(MSG_NEWSETELEM, F_CREATE, s)
                .str(SET_ELEM_LIST_TABLE, TABLE)
                .str(SET_ELEM_LIST_SET, PEERS_SET)
                .be32(SET_ELEM_LIST_SET_ID, PEERS_SET_ID);
            msgs.push(elements(m, &plan.peers).finish());
        }
        msgs.push(chain(s, CHAIN, NF_INET_LOCAL_IN));
        for r in rules(plan) {
            msgs.push(rule_message(s, CHAIN, &r));
        }
        msgs.push(chain(s, CHAIN_OUT, NF_INET_LOCAL_OUT));
        for r in rules_out(plan) {
            msgs.push(rule_message(s, CHAIN_OUT, &r));
        }
    })
}

/// The batch that replaces the table with the MINIMAL one (REVIEW28 B7-8): default drop, loopback,
/// established traffic, the link's upkeep, the S3 port(s) of `plan` and its door for `azlin/1`, the
/// cluster port for each of its peers and the admin port for its `admin_from` - the full ruleset's allow-lists without a
/// set. It is what a node runs behind when the kernel refused the full ruleset [`MINIMAL_AFTER`]
/// times: a filter is better than none and better than a node that never starts, and one that
/// kept the node's peers and its operator out would have isolated every node of the block, which
/// share the kernel that refused (X-DELTA-NODE-INIT-3).
pub fn minimal_batch(plan: &Plan, seq: u32) -> (Vec<u8>, Vec<u32>) {
    batch(seq, |msgs, s| {
        replace_table(msgs, s);
        msgs.push(chain(s, CHAIN, NF_INET_LOCAL_IN));
        for r in rules_minimal(plan) {
            msgs.push(rule_message(s, CHAIN, &r));
        }
    })
}

/// The batch that removes the table (the firewall turned off): made first, so the delete never
/// fails on a table that is not there.
pub fn remove_batch(seq: u32) -> (Vec<u8>, Vec<u32>) {
    use super::nl::F_CREATE;
    batch(seq, |msgs, s| {
        msgs.push(
            nft(MSG_NEWTABLE, F_CREATE, s)
                .str(TABLE_NAME, TABLE)
                .finish(),
        );
        msgs.push(nft(MSG_DELTABLE, 0, s).str(TABLE_NAME, TABLE).finish());
    })
}

/// The batch that replaces the peers set's elements (flush, then the new ones), atomically.
pub fn peers_batch(peers: &[Ipv4Addr], seq: u32) -> (Vec<u8>, Vec<u32>) {
    use super::nl::F_CREATE;
    batch(seq, |msgs, s| {
        // a DELSETELEM without elements flushes the set
        msgs.push(
            nft(MSG_DELSETELEM, 0, s)
                .str(SET_ELEM_LIST_TABLE, TABLE)
                .str(SET_ELEM_LIST_SET, PEERS_SET)
                .finish(),
        );
        if !peers.is_empty() {
            let m = nft(MSG_NEWSETELEM, F_CREATE, s)
                .str(SET_ELEM_LIST_TABLE, TABLE)
                .str(SET_ELEM_LIST_SET, PEERS_SET);
            msgs.push(elements(m, peers).finish());
        }
    })
}

/// The peers in a peers file s3d wrote: at most [`MAX_PEERS`] IPv4 addresses, sorted, without
/// repeats; anything else is refused whole.
pub fn parse_peers(bytes: &[u8]) -> Result<Vec<Ipv4Addr>, String> {
    #[derive(serde::Deserialize)]
    struct File {
        /// The block's peers as s3d wrote them.
        peers: Vec<String>,
    }
    if bytes.len() as u64 > MAX_PEERS_BYTES.get() {
        return Err(format!(
            "more than {MAX_PEERS_BYTES} bytes",
            MAX_PEERS_BYTES = MAX_PEERS_BYTES.get()
        ));
    }
    let f: File = serde_json::from_slice(bytes).map_err(|e| format!("not a peers file: {e}"))?;
    if f.peers.len() > MAX_PEERS {
        return Err(format!("{} peers, more than {MAX_PEERS}", f.peers.len()));
    }
    let mut out = Vec::with_capacity(f.peers.len());
    for p in &f.peers {
        let ip: Ipv4Addr = p
            .trim()
            .parse()
            .map_err(|_| format!("{p:?} is no IPv4 address"))?;
        if ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() {
            return Err(format!("{ip} is no peer"));
        }
        out.push(ip);
    }
    out.sort();
    out.dedup();
    Ok(out)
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
        let sock = super::nl::Socket::open(Some(rustix::net::netlink::NETFILTER)).map_err(|e| {
            format!("netlink (netfilter): {e}; the kernel may lack CONFIG_NF_TABLES")
        })?;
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
    /// The ruleset to apply (none: off); a retry and a peers change build on it.
    pub plan: Option<Plan>,
    /// The ruleset is in the kernel.
    pub applied: bool,
    /// Why the last apply or peers update failed.
    pub error: Option<String>,
    /// When the last apply was tried (init's monotonic seconds).
    pub tried_at: Option<u64>,
    /// The peers in the set now.
    pub peers: Vec<Ipv4Addr>,
    /// The peers file as it looked when last read ([`super::netx::Stamp`]).
    pub peers_seen: Option<super::netx::Stamp>,
    /// The next batch's first netlink sequence number: each batch its own range.
    seq: u32,
    /// A release build: s3d waits for the first apply ([`Firewall::start_verdict`]).
    release: bool,
    /// The full ruleset was in the kernel at some time. From then on a failed update leaves the
    /// table that is there, and the minimal table is never put in its place.
    ever_applied: bool,
    /// The applies of the full ruleset that failed before it ever worked.
    tries: u32,
    /// The minimal table is in the kernel instead of the full ruleset.
    minimal: bool,
    /// The peers the minimal table in the kernel names (a rule each): it is put in again when
    /// s3d names others.
    minimal_peers: Vec<Ipv4Addr>,
    /// Why the minimal table was refused too (the last time it was tried): none while it is in force
    /// or has not been tried. It is tried again with every retry of the full ruleset.
    minimal_refusal: Option<String>,
}

/// Whether s3d may start, as far as the firewall says (REVIEW28 B7-8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// The ruleset is in the kernel, or this build does not wait for it.
    Go,
    /// Not yet: the first applies are being tried (the reason).
    Wait(String),
    /// The full ruleset was refused [`MINIMAL_AFTER`] times; the minimal table is in force.
    GoMinimal,
}

impl Firewall {
    /// The firewall of `node` at boot: applied when enabled (a left-over table removed when not).
    /// Never fails: what went wrong is in [`Firewall::error`].
    pub fn boot(node: Option<&NodeToml>, nf: &mut dyn Netfilter, now: u64) -> Firewall {
        Firewall::boot_for(
            node,
            nf,
            azlin_proto::units::Secs::new(now),
            !crate::s3d::BUILD.is_dev(),
        )
    }

    /// [`Firewall::boot`] at init's monotonic time `at`, for a `release` build or not.
    pub fn boot_for(
        node: Option<&NodeToml>,
        nf: &mut dyn Netfilter,
        at: azlin_proto::units::Secs,
        release: bool,
    ) -> Firewall {
        let now = at.get();
        // a release build keeps the firewall on whatever node.toml says (OD6)
        let on = |n: &NodeToml| n.firewall.policy(release).enabled;
        let mut fw = Firewall {
            enabled: node.is_some_and(on),
            plan: None,
            applied: false,
            error: None,
            tried_at: None,
            peers: Vec::new(),
            peers_seen: None,
            seq: 1,
            release,
            ever_applied: false,
            tries: 0,
            minimal: false,
            minimal_peers: Vec::new(),
            minimal_refusal: None,
        };
        match node.filter(|n| on(n)) {
            Some(n) => {
                let p = plan_for(n, release);
                for w in &p.warnings {
                    crate::initwarn!("firewall: {w}");
                }
                fw.peers = p.peers.clone();
                fw.plan = Some(p);
                fw.apply(nf, now);
            }
            None => {
                // Remove a table an earlier run left (a re-executed init, a test kernel). A kernel
                // without nf_tables has none to remove, which is no news.
                let (b, acks) = remove_batch(fw.next_seq());
                if nf.send(&b, &acks).is_ok() {
                    crate::initlog!("firewall: off (node.toml [firewall] enabled = false)");
                }
            }
        }
        fw
    }

    /// The first sequence number of the next batch: each batch has its own range (a ruleset has
    /// far fewer than 512 messages).
    fn next_seq(&mut self) -> u32 {
        let s = self.seq;
        self.seq = self.seq.wrapping_add(512);
        s
    }

    /// The plan with the peers in the set now (s3d names them after boot; the plan keeps
    /// node.toml's own).
    fn plan_now(&self) -> Option<Plan> {
        self.plan.clone().map(|mut p| {
            p.peers = self.peers.clone();
            p
        })
    }

    /// Applies the whole ruleset with the current peers.
    fn apply(&mut self, nf: &mut dyn Netfilter, now: u64) {
        let Some(p) = self.plan_now() else {
            return;
        };
        self.tried_at = Some(now);
        let (b, acks) = ruleset_batch(&p, self.next_seq());
        match nf.send(&b, &acks) {
            Ok(()) => {
                if self.error.is_some() || !self.applied {
                    crate::initlog!(
                        "firewall: on (tcp {:?} and udp {:?} open, {} from {} peer(s), {} from {})",
                        p.tcp_any,
                        p.udp_any,
                        p.cluster_port,
                        p.peers.len(),
                        p.admin_port,
                        if p.admin_anyone {
                            "anyone".to_string()
                        } else {
                            format!("{} range(s)", p.admin_from.len())
                        }
                    );
                }
                self.applied = true;
                self.error = None;
                self.ever_applied = true;
                self.tries = 0;
                self.minimal = false;
                self.minimal_peers.clear();
                self.minimal_refusal = None;
            }
            Err(e) => {
                let waits = self.release && !self.ever_applied;
                let msg = if waits {
                    format!(
                        "firewall: not applied ({e}); s3d waits for it, and starts behind the \
                         minimal table if {MINIMAL_AFTER} tries fail; tried again in \
                         {BOOT_RETRY} s",
                        BOOT_RETRY = BOOT_RETRY.get()
                    )
                } else {
                    format!(
                        "firewall: not applied ({e}); the node serves without it, the cluster port \
                         behind mutual TLS and the admin port behind its token; tried again in \
                         {RETRY_SECS} s",
                        RETRY_SECS = RETRY_SECS.get()
                    )
                };
                if self.error.as_deref() != Some(e.as_str()) {
                    crate::initwarn!("{msg}");
                    super::status::note_error(&msg);
                }
                self.applied = false;
                self.error = Some(e);
                if !self.ever_applied {
                    self.tries = self.tries.saturating_add(1);
                    // (a minimal table the kernel refused is tried again with every retry of the full
                    // ruleset: one transient refusal - a 5 s acknowledgement that did not come - left
                    // the node without a filter until the full ruleset applied, X-DELTA-NODE-INIT-19)
                    if self.release && self.tries >= MINIMAL_AFTER && !self.minimal {
                        self.apply_minimal(nf);
                    } else if self.minimal && self.minimal_peers != self.peers {
                        // the peers changed and the put-in-again before was refused
                        self.refresh_minimal(nf);
                    }
                }
            }
        }
    }

    /// Puts the minimal table in the kernel in place of the full ruleset that was refused
    /// [`MINIMAL_AFTER`] times: s3d then starts behind a filter that still admits the block's peers
    /// to the cluster port and `admin_from` to the admin port (a rule each, no set), and not behind
    /// none or never. The full ruleset is tried again every [`RETRY_SECS`]; when it works the
    /// minimal table is replaced by it, in the same batch. The peers s3d names later put the
    /// minimal table in again ([`Firewall::refresh_minimal`]).
    fn apply_minimal(&mut self, nf: &mut dyn Netfilter) {
        let Some(p) = self.plan_now() else {
            return;
        };
        let (b, acks) = minimal_batch(&p, self.next_seq());
        let msg = match nf.send(&b, &acks) {
            Ok(()) => {
                self.minimal = true;
                self.minimal_peers = p.peers.clone();
                let after = match self.minimal_refusal.take() {
                    Some(earlier) => format!(" (it was refused before: {earlier})"),
                    None => String::new(),
                };
                format!(
                    "firewall-minimal: the full ruleset was refused {} times; the minimal table is in force{after} (loopback, established traffic, ICMP, DHCP replies, tcp {:?}, azlin/1 on udp {:?}, the cluster port {} from {} peer(s), the admin port {} from {}); the full ruleset is tried again every {} s",
                    self.tries,
                    p.tcp_any,
                    p.door,
                    p.cluster_port,
                    p.peers.len(),
                    p.admin_port,
                    if p.admin_anyone {
                        "anyone".to_string()
                    } else {
                        format!("{} range(s)", p.admin_from.len())
                    },
                    RETRY_SECS.get()
                )
            }
            Err(e) => {
                // said when it is news: the first refusal, and one for another reason
                let news = self.minimal_refusal.as_deref() != Some(e.as_str());
                self.minimal_refusal = Some(e.clone());
                if !news {
                    return;
                }
                format!(
                    "firewall-unfiltered: the minimal table was refused too ({e}); s3d waits; both are tried again every {} s",
                    RETRY_SECS.get()
                )
            }
        };
        // (a warning is also the boot status' newest error)
        crate::initwarn!("{msg}");
    }

    /// The minimal table, put in again with the peers s3d names now. A refusal leaves the table
    /// that is in the kernel (a batch is one transaction), says so, and is tried again with the next
    /// retry of the full ruleset.
    fn refresh_minimal(&mut self, nf: &mut dyn Netfilter) {
        let Some(p) = self.plan_now() else {
            return;
        };
        let (b, acks) = minimal_batch(&p, self.next_seq());
        match nf.send(&b, &acks) {
            Ok(()) => {
                crate::initlog!(
                    "firewall-minimal: the cluster port is open to {} peer(s)",
                    p.peers.len()
                );
                self.minimal_peers = p.peers;
            }
            Err(e) => {
                crate::initwarn!(
                    "firewall-minimal: the minimal table was not put in again with the new peers ({e}); the table in the kernel names the earlier ones; tried again in {} s",
                    RETRY_SECS.get()
                );
            }
        }
    }

    /// Whether s3d may start (REVIEW28 B7-8). A release build waits for the first apply of the
    /// ruleset: it goes on when the ruleset is in the kernel, or behind the minimal table when the
    /// ruleset was refused [`MINIMAL_AFTER`] times and the minimal table worked. When that was refused
    /// too it waits: the alert pages, the log shipper sends the reason, and both tables are tried
    /// again. A dev build, a firewall turned off (dev only) and a ruleset that was in the kernel once
    /// do not wait.
    pub fn start_verdict(&self) -> Start {
        if !self.release || !self.enabled || self.ever_applied {
            return Start::Go;
        }
        if self.minimal {
            return Start::GoMinimal;
        }
        if let Some(why) = &self.minimal_refusal {
            return Start::Wait(format!(
                "a firewall: the kernel refused the ruleset and the minimal table ({why})"
            ));
        }
        Start::Wait(format!(
            "the firewall's ruleset is not in the kernel yet (try {} of {MINIMAL_AFTER})",
            self.tries.max(1)
        ))
    }

    /// Carries over what `earlier` knew about this boot: a ruleset that was in the kernel once. A
    /// firewall made again for a changed node.toml never replaces a table that worked with the
    /// minimal one. And the minimal table the earlier one put in the kernel is still there when this
    /// one's full ruleset was refused: it keeps the table's peers, the refusals counted (a made-again
    /// firewall started its tries over, said nothing of the minimal table in its status and put it
    /// in again from the start) and the refusal of a minimal table that never went in
    /// (X-DELTA-NODE-INIT-19).
    pub fn keep_history(&mut self, earlier: &Firewall) {
        self.ever_applied |= earlier.ever_applied;
        if !self.enabled || !earlier.enabled || self.applied || self.ever_applied {
            return;
        }
        self.tries = self.tries.max(earlier.tries);
        if earlier.minimal {
            self.minimal = true;
            self.minimal_peers = earlier.minimal_peers.clone();
        }
        if !self.minimal && self.minimal_refusal.is_none() {
            self.minimal_refusal = earlier.minimal_refusal.clone();
        }
    }

    /// The peers s3d named (`peers`: from [`PEERS_FILE`]): the set updated when they changed. A
    /// failed apply is tried again every [`RETRY_SECS`].
    pub fn tick(&mut self, peers: Option<Vec<Ipv4Addr>>, nf: &mut dyn Netfilter, now: u64) {
        if !self.enabled {
            return;
        }
        if !self.applied {
            if let Some(p) = peers {
                self.peers = p;
            }
            // the first applies of a boot come quickly, s3d waits for them; later ones every minute
            let every = if self.release && !self.ever_applied && self.tries < MINIMAL_AFTER {
                BOOT_RETRY
            } else {
                RETRY_SECS
            };
            let due = self
                .tried_at
                .is_none_or(|t| now.saturating_sub(t) >= every.get());
            if due {
                self.apply(nf, now);
            } else if self.minimal && self.minimal_peers != self.peers {
                // behind the minimal table: it follows the peers s3d names, at once (a node that
                // joined must reach the cluster port now, not at the next retry)
                self.refresh_minimal(nf);
            }
            return;
        }
        let Some(new) = peers.filter(|p| *p != self.peers) else {
            return;
        };
        let (b, acks) = peers_batch(&new, self.next_seq());
        match nf.send(&b, &acks) {
            Ok(()) => {
                crate::initlog!(
                    "firewall: the cluster port is open to {} peer(s)",
                    new.len()
                );
                self.peers = new;
                self.error = None;
            }
            Err(e) => {
                if self.error.as_deref() != Some(e.as_str()) {
                    let msg = format!("firewall: the peers set was not updated ({e}); the ruleset is applied again");
                    crate::initwarn!("{msg}");
                    super::status::note_error(&msg);
                }
                // the whole ruleset with the new peers at the next retry
                self.peers = new;
                self.applied = false;
                self.error = Some(e);
                self.tried_at = Some(now);
            }
        }
    }

    /// `firewall` in the status file (`/admin/status` `net.firewall`).
    pub fn status(&self) -> FirewallStatus {
        let state = match (self.enabled, self.applied) {
            (false, _) => FirewallState::Off,
            (true, true) => FirewallState::On,
            (true, false) => FirewallState::Failed,
        };
        let plan = self.plan.as_ref();
        FirewallStatus {
            state,
            enabled: self.enabled,
            applied: self.applied,
            error: self.error.clone(),
            peers: self.peers.len() as u64,
            tcp_any: plan.map(|p| p.tcp_any.clone()).unwrap_or_default(),
            udp_any: plan.map(|p| p.udp_any.clone()).unwrap_or_default(),
            admin_from: plan
                .map(|p| {
                    p.admin_from
                        .iter()
                        .map(|(n, l)| format!("{n}/{l}"))
                        .collect()
                })
                .unwrap_or_default(),
            warnings: plan
                .map(|p| p.warnings.clone())
                .unwrap_or_default()
                .into_iter()
                .chain(self.minimal.then(|| MINIMAL_WARNING.to_string()))
                .chain(
                    (self.minimal_refusal.is_some() && !self.minimal)
                        .then(|| UNFILTERED_WARNING.to_string()),
                )
                .collect(),
            minimal: self.minimal,
            // init's NetExtras sets it when it writes the status file
            failed_since: None,
        }
    }
}

#[cfg(test)]
#[path = "firewall_door_test.rs"]
mod door_test;

#[cfg(test)]
#[path = "firewall_out_test.rs"]
mod out_test;

#[cfg(test)]
mod tests {
    #[cfg(feature = "dev")]
    use super::super::nl;
    use super::super::nl::{attrs, messages};
    use super::*;
    use azlin_proto::keys::Seed;
    use azlin_proto::node_toml::{Dev, Firewall as FwCfg, Iroh, Ports, Tls};

    pub(super) fn node(fw: FwCfg) -> NodeToml {
        NodeToml {
            node_id: 3,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: None,
            admin_token_set_at: None,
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
                control_roots: vec![],
            },
            firewall: fw,
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: Default::default(),
            native: None,
            logs: None,
        }
    }

    pub(super) fn on() -> FwCfg {
        FwCfg {
            enabled: true,
            admin_from: vec!["198.51.100.0/24".into(), "192.0.2.7".into(), "bogus".into()],
            peers: vec![
                "203.0.113.11".into(),
                "203.0.113.12".into(),
                "2001:db8::1".into(),
            ],
        }
    }

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn the_plan_opens_s3_and_iroh_to_anyone_the_cluster_port_to_peers_and_admin_to_admin_from() {
        let p = plan(&node(on()));
        assert_eq!(
            p.tcp_any,
            vec![443, 9000],
            "S3 and the first-boot plain port"
        );
        assert_eq!(p.udp_any, vec![7001], "S3 over iroh");
        assert_eq!((p.cluster_port, p.admin_port), (7000, 9100));
        assert_eq!(
            p.admin_from,
            vec![(ip("198.51.100.0"), 24), (ip("192.0.2.7"), 32)]
        );
        assert_eq!(p.peers, vec![ip("203.0.113.11"), ip("203.0.113.12")]);
        assert_eq!(
            p.warnings.len(),
            2,
            "the bad CIDR and the IPv6 peer: {:?}",
            p.warnings
        );
        // the entry the one rule refuses is left out in the rule's words
        assert!(
            p.warnings
                .iter()
                .any(|w| w.contains("\"bogus\"") && w.contains("no IPv4 range")),
            "{:?}",
            p.warnings
        );
        let mut random = node(on());
        random.iroh.port = Some(0);
        assert!(
            plan(&random).udp_any.is_empty(),
            "a random iroh port cannot be opened"
        );
        assert!(plan(&random).warnings.iter().any(|w| w.contains("iroh")));
    }

    /// The input chain's rules that open the admin port of `p`.
    fn admin_rules(p: &Plan) -> Vec<Vec<Expr>> {
        let port = p.admin_port.to_be_bytes();
        rules(p)
            .into_iter()
            .filter(|r| {
                r.iter()
                    .any(|e| matches!(e, Expr::Cmp(op, v) if *op == CMP_EQ && v.as_slice() == port))
            })
            .collect()
    }

    /// K10-7 / OD6: the release plan, the one `Firewall::boot` builds (`plan_for(n, true)`), opens
    /// the admin port to `admin_from` only: an IPv4 rule with the range's mask and network, none
    /// for an empty list, a refused entry or the whole internet.
    #[test]
    fn k10_7_a_release_plan_opens_the_admin_port_to_admin_from_only() {
        let with = |admin_from: &[&str]| {
            node(FwCfg {
                enabled: true,
                admin_from: admin_from.iter().map(|s| s.to_string()).collect(),
                peers: vec![],
            })
        };
        // empty: nobody in a release build, anyone in a dev build
        let empty = plan_for(&with(&[]), true);
        assert!(!empty.admin_anyone);
        assert!(admin_rules(&empty).is_empty(), "{:?}", admin_rules(&empty));
        assert!(plan_for(&with(&[]), false).admin_anyone);
        assert_eq!(admin_rules(&plan_for(&with(&[]), false)).len(), 1);
        // a range: one rule, IPv4, the source masked to /24 and compared with the network
        let one = plan_for(&with(&["198.51.100.0/24"]), true);
        let rules = admin_rules(&one);
        assert_eq!(rules.len(), 1, "{rules:?}");
        let r = &rules[0];
        assert!(r.iter().any(
            |e| matches!(e, Expr::Cmp(op, v) if *op == CMP_EQ && v.as_slice() == [NFPROTO_IPV4])
        ));
        assert!(r.iter().any(|e| matches!(e, Expr::Bitwise { mask, .. } if mask.as_slice() == [0xff, 0xff, 0xff, 0x00])));
        assert!(r.iter().any(
            |e| matches!(e, Expr::Cmp(op, v) if *op == CMP_EQ && v.as_slice() == [198, 51, 100, 0])
        ));
        assert!(matches!(r.last(), Some(Expr::Verdict(v)) if *v == NF_ACCEPT));
        // a refused entry opens nothing, in either build
        for release in [true, false] {
            let bogus = plan_for(&with(&["bogus"]), release);
            assert!(!bogus.admin_anyone && bogus.admin_from.is_empty());
            assert!(admin_rules(&bogus).is_empty(), "release {release}");
        }
        // the whole internet: left out of a release build, with a warning
        let all = plan_for(&with(&["0.0.0.0/0"]), true);
        assert!(all.admin_from.is_empty() && !all.admin_anyone);
        assert!(admin_rules(&all).is_empty());
        assert!(
            all.warnings.iter().any(|w| w.contains("0.0.0.0/0")),
            "{:?}",
            all.warnings
        );
        assert_eq!(
            plan_for(&with(&["0.0.0.0/0"]), false).admin_from.len(),
            1,
            "a dev build takes it"
        );
        // TESTREVIEW27: two halves are the whole internet too; a /2 and smaller pass
        let halves = plan_for(&with(&["0.0.0.0/1", "128.0.0.0/1"]), true);
        assert!(halves.admin_from.is_empty() && admin_rules(&halves).is_empty());
        assert!(halves
            .warnings
            .iter()
            .any(|w| w.contains("half the internet")));
        let one_half = plan_for(&with(&["128.0.0.0/1"]), true);
        assert!(one_half.admin_from.is_empty(), "a /1 alone is half");
        let quarter = plan_for(&with(&["64.0.0.0/2", "198.51.100.0/24"]), true);
        assert_eq!(quarter.admin_from.len(), 2, "{:?}", quarter.warnings);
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
        let exprs = a
            .iter()
            .find(|x| x.typ == 4)
            .expect("NFTA_RULE_EXPRESSIONS");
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
        assert_eq!(
            acks.len(),
            msgs.len() - 2,
            "every message but the batch markers"
        );
        // the chain: hook input, priority 0, policy drop, type filter
        let chain = attrs(&msgs[6].1);
        let hook = chain.iter().find(|a| a.typ == 4).unwrap();
        let h = attrs(hook.payload);
        assert_eq!(h[0].payload, &1u32.to_be_bytes(), "NF_INET_LOCAL_IN");
        assert_eq!(h[1].payload, &0u32.to_be_bytes(), "priority 0");
        assert_eq!(
            chain.iter().find(|a| a.typ == 5).unwrap().payload,
            &0u32.to_be_bytes(),
            "policy drop"
        );
        assert_eq!(
            chain.iter().find(|a| a.typ == 7).unwrap().payload,
            b"filter\0"
        );
        // the cluster port: ipv4, tcp, dport 7000, saddr in @peers4
        let cluster = rules
            .iter()
            .find(|(_, body)| names_of_rule(body).contains(&"lookup".to_string()))
            .expect("a rule looks the source up in the peers set");
        assert!(cluster.1.windows(2).any(|w| w == 7000u16.to_be_bytes()));
        assert!(cluster.1.windows(7).any(|w| w == b"peers4\0"));
        // every rule ends in a verdict
        for (_, body) in &rules {
            assert_eq!(
                names_of_rule(body).last().map(String::as_str),
                Some("immediate")
            );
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
        assert!(
            !attrs(&msgs[1].1).iter().any(|a| a.typ == 3),
            "a DELSETELEM without elements flushes"
        );
        assert!(msgs[2].1.windows(4).any(|w| w == [10, 42, 0, 12]));
        assert_eq!(acks.len(), 2);
        let (b, _) = remove_batch(9);
        let types: Vec<u16> = decode(&b).iter().map(|(t, _)| *t).collect();
        assert_eq!(
            types,
            vec![0x10, nft(0), nft(2), 0x11],
            "made (if missing), then deleted"
        );
    }

    #[test]
    fn the_peers_file_is_a_bounded_list_of_ipv4_addresses_or_refused_whole() {
        assert_eq!(
            parse_peers(br#"{"peers": ["203.0.113.12", "203.0.113.11", "203.0.113.12"]}"#),
            Ok(vec![ip("203.0.113.11"), ip("203.0.113.12")])
        );
        assert_eq!(parse_peers(br#"{"peers": []}"#), Ok(vec![]));
        assert!(parse_peers(br#"{"peers": ["203.0.113.12", "2001:db8::1"]}"#).is_err());
        assert!(
            parse_peers(br#"{"peers": ["0.0.0.0"]}"#).is_err(),
            "no wildcard"
        );
        assert!(parse_peers(br#"{"peers": "203.0.113.12"}"#).is_err());
        assert!(parse_peers(b"not json").is_err());
        let many: Vec<String> = (0..300)
            .map(|i| format!("\"10.0.{}.{}\"", i / 250, i % 250 + 1))
            .collect();
        let big = format!("{{\"peers\": [{}]}}", many.join(","));
        assert!(
            parse_peers(big.as_bytes()).is_err(),
            "more than {MAX_PEERS}"
        );
    }

    /// A kernel stand-in: refuses while `fail` is set, records what it was sent.
    struct Fake {
        /// The kernel's refusal while set.
        fail: Option<String>,
        /// Every batch sent, in order.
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
        assert!(fw
            .error
            .as_deref()
            .unwrap_or("")
            .contains("Protocol not supported"));
        assert_eq!(fw.status().state, FirewallState::Failed);
        assert!(fw
            .status()
            .error
            .unwrap_or_default()
            .contains("not supported"));
        // a release build's first applies come every few seconds (s3d waits for them), a dev
        // build's every minute
        let every = if fw.release { BOOT_RETRY } else { RETRY_SECS }.get();
        fw.tick(None, &mut nf, 10 + every - 1);
        assert_eq!(nf.sent.len(), 1, "not again before the retry interval");
        nf.fail = None;
        fw.tick(None, &mut nf, 10 + every);
        assert!(fw.applied && fw.error.is_none(), "{:?}", fw.error);
        assert_eq!(fw.status().state, FirewallState::On);
        // s3d names the peers: only the set changes
        fw.tick(
            Some(vec![ip("203.0.113.11"), ip("203.0.113.14")]),
            &mut nf,
            200,
        );
        let last = decode(nf.sent.last().unwrap());
        assert_eq!(last.len(), 4, "a peers batch, not the whole ruleset");
        assert_eq!(fw.peers, vec![ip("203.0.113.11"), ip("203.0.113.14")]);
        let sent = nf.sent.len();
        fw.tick(
            Some(vec![ip("203.0.113.11"), ip("203.0.113.14")]),
            &mut nf,
            201,
        );
        assert_eq!(nf.sent.len(), sent, "the same peers: nothing sent");
        assert_eq!(fw.status().peers, 2);
    }

    /// A kernel that refuses the full ruleset (it holds the peers set) and takes the rest, or
    /// takes everything, or nothing.
    struct Picky {
        /// Every batch sent, in order.
        sent: Vec<Vec<u8>>,
        takes_full: bool,
        takes_minimal: bool,
    }

    impl Picky {
        fn new(takes_full: bool, takes_minimal: bool) -> Picky {
            Picky {
                sent: Vec::new(),
                takes_full,
                takes_minimal,
            }
        }

        fn fulls(&self) -> usize {
            self.sent.iter().filter(|b| holds_set(b)).count()
        }
    }

    fn holds_set(batch: &[u8]) -> bool {
        batch.windows(7).any(|w| w == b"peers4\0")
    }

    impl Netfilter for Picky {
        fn send(&mut self, batch: &[u8], _acks: &[u32]) -> Result<(), String> {
            self.sent.push(batch.to_vec());
            let takes = if holds_set(batch) {
                self.takes_full
            } else {
                self.takes_minimal
            };
            if takes {
                Ok(())
            } else {
                Err("nf_tables refused message 5: Operation not supported".to_string())
            }
        }
    }

    /// REVIEW28 B7-8: the minimal table is a default-drop input chain with loopback, established
    /// traffic, the link's upkeep, the S3 ports and - since X-DELTA-NODE-INIT-3 - the cluster port
    /// for each peer and the admin port for `admin_from`, and no peers set, no lookup: the least a
    /// kernel that refused the full ruleset has to refuse. (The first form of this test pinned
    /// the cluster and the admin port CLOSED; the property it still guards is the default drop and
    /// that nothing in the table needs a set.)
    #[test]
    fn b7_8_the_minimal_table_is_default_drop_with_the_s3_ports_and_nothing_with_a_set() {
        let p = plan(&node(on()));
        let (b, acks) = minimal_batch(&p, 100);
        let msgs = decode(&b);
        let nft = |m: u16| (10u16 << 8) | m;
        let types: Vec<u16> = msgs.iter().map(|(t, _)| *t).collect();
        assert_eq!(types.first(), Some(&0x10), "BATCH_BEGIN");
        assert_eq!(types.last(), Some(&0x11), "BATCH_END");
        assert_eq!(
            &types[1..5],
            &[nft(0), nft(2), nft(0), nft(3)],
            "the table made, deleted and made again, then the chain; no set"
        );
        assert!(
            !types.contains(&nft(9)) && !types.contains(&nft(12)),
            "no peers set, no elements: {types:?}"
        );
        assert_eq!(acks.len(), msgs.len() - 2);
        // the chain is the full ruleset's: input hook, policy drop
        let chain = attrs(&msgs[4].1);
        assert_eq!(
            chain.iter().find(|a| a.typ == 5).unwrap().payload,
            &0u32.to_be_bytes(),
            "policy drop"
        );
        let rules: Vec<&(u16, Vec<u8>)> = msgs.iter().filter(|(t, _)| *t == nft(6)).collect();
        // lo, established, icmp, icmpv6, dhcp, tcp 443, tcp 9000, the cluster port for two peers,
        // the admin port for two ranges
        assert_eq!(rules.len(), 11, "{} rules", rules.len());
        for (_, body) in &rules {
            let names = names_of_rule(body);
            assert!(!names.contains(&"lookup".to_string()), "{names:?}");
            assert_eq!(names.last().map(String::as_str), Some("immediate"));
        }
        let holds = |port: u16| {
            rules
                .iter()
                .any(|(_, b)| b.windows(2).any(|w| w == port.to_be_bytes()))
        };
        assert!(holds(443) && holds(9000), "the S3 ports are open");
        assert!(holds(7000), "the cluster port is open to the peers");
        assert!(holds(9100), "the admin port is open to admin_from");
        assert!(!holds_set(&b), "nothing names the peers set");
        // the full ruleset has the rules the minimal one leaves out
        let (full, _) = ruleset_batch(&p, 100);
        assert!(decode(&full).len() > msgs.len());
    }

    /// The verdict a rule ends in (`NF_ACCEPT` is 1, `NF_DROP` 0).
    fn verdict_of_rule(body: &[u8]) -> Option<u32> {
        let a = attrs(body);
        let exprs = a.iter().find(|x| x.typ == 4)?;
        let last = attrs(exprs.payload).into_iter().last()?;
        let element = attrs(last.payload);
        let immediate = attrs(element.iter().find(|x| x.typ == 2)?.payload);
        let data = attrs(immediate.iter().find(|x| x.typ == 2)?.payload);
        let verdict = attrs(data.iter().find(|x| x.typ == 2)?.payload);
        let code = verdict.iter().find(|x| x.typ == 1)?.payload;
        Some(u32::from_be_bytes(code.try_into().ok()?))
    }

    /// The rules of a batch, as their bodies.
    fn rule_bodies(b: &[u8]) -> Vec<Vec<u8>> {
        decode(b)
            .into_iter()
            .filter(|(t, _)| *t == ((10u16 << 8) | 6))
            .map(|(_, body)| body)
            .collect()
    }

    /// X-DELTA-NODE-INIT-3: the minimal table closed the cluster port and the admin port, and the
    /// kernel that refuses the full ruleset is the one every node of the block shares - so the
    /// fallback isolated every node from its peers (no vote, no append, no piece reached anybody)
    /// and from the operator. The minimal table of a plan names each peer in a rule of its own
    /// (`ip saddr <peer> tcp dport <cluster port> accept`, no set) and each admin range as the full
    /// ruleset does (mask, network, accept); it admits nobody else to either port, and no rule
    /// of it looks anything up.
    #[test]
    fn x_delta_node_init_3_the_minimal_table_admits_the_peers_and_the_admin_ranges_and_no_one_else()
    {
        let p = plan(&node(on()));
        let (b, _) = minimal_batch(&p, 100);
        let rules = rule_bodies(&b);
        let on_port = |port: u16| -> Vec<&Vec<u8>> {
            rules
                .iter()
                .filter(|r| {
                    attrs(r)
                        .iter()
                        .find(|a| a.typ == 4)
                        .is_some_and(|e| e.payload.windows(2).any(|w| w == port.to_be_bytes()))
                })
                .collect()
        };
        // the cluster port: one rule per peer, the peer's address in it, accept, no lookup
        let cluster = on_port(7000);
        assert_eq!(cluster.len(), 2, "one rule per peer: {}", cluster.len());
        for (rule, peer) in cluster.iter().zip([[203, 0, 113, 11], [203, 0, 113, 12]]) {
            assert!(
                rule.windows(4).any(|w| w == peer),
                "the rule names the peer {peer:?}"
            );
            assert_eq!(verdict_of_rule(rule), Some(NF_ACCEPT));
            assert!(!names_of_rule(rule).contains(&"lookup".to_string()));
        }
        // a peer is named by its own address, so a third address is admitted by nothing
        assert!(!cluster
            .iter()
            .any(|r| r.windows(4).any(|w| w == [203, 0, 113, 13])));
        // the admin port: the full ruleset's rules for the two ranges (/24 and /32)
        let admin = on_port(9100);
        assert_eq!(admin.len(), 2, "one rule per range: {}", admin.len());
        let masks: Vec<[u8; 4]> = vec![[0xff, 0xff, 0xff, 0x00], [0xff; 4]];
        let nets: Vec<[u8; 4]> = vec![[198, 51, 100, 0], [192, 0, 2, 7]];
        for ((rule, mask), net) in admin.iter().zip(masks).zip(nets) {
            assert!(rule.windows(4).any(|w| w == mask), "the mask {mask:?}");
            assert!(rule.windows(4).any(|w| w == net), "the network {net:?}");
            assert_eq!(verdict_of_rule(rule), Some(NF_ACCEPT));
        }
        // the same plan's full ruleset opens the same ports with the same allow-lists: the minimal
        // table has the full ruleset's admin rules, byte for byte
        let (full, _) = ruleset_batch(&p, 100);
        let full_admin: Vec<Vec<u8>> = rule_bodies(&full)
            .into_iter()
            .filter(|r| r.windows(2).any(|w| w == 9100u16.to_be_bytes()))
            .collect();
        assert_eq!(
            full_admin,
            admin.iter().map(|r| (*r).clone()).collect::<Vec<_>>(),
            "the same two rules"
        );
        // a plan with no peers and no range opens neither (a release node whose node.toml names
        // none; the peers come from s3d later)
        let bare = plan_for(
            &node(FwCfg {
                enabled: true,
                admin_from: vec![],
                peers: vec![],
            }),
            true,
        );
        let (none, _) = minimal_batch(&bare, 100);
        let held = rule_bodies(&none);
        assert!(
            !held.iter().any(|r| r
                .windows(2)
                .any(|w| w == 7000u16.to_be_bytes() || w == 9100u16.to_be_bytes())),
            "no peer and no range: neither port is open"
        );
    }

    /// X-DELTA-NODE-INIT-3, through `boot_for` and `tick`, the functions init calls: behind the
    /// minimal table the node's peers reach the cluster port - the ones node.toml names from the
    /// start, and the ones s3d names after it started behind the table (the table is put in again at
    /// once, not at the next retry of the full ruleset) - and a kernel that takes the full ruleset
    /// at last replaces it as before.
    #[test]
    fn x_delta_node_init_3_behind_the_minimal_table_the_peers_s3d_names_reach_the_cluster_port() {
        let mut nf = Picky::new(false, true);
        let n = node(on());
        let mut fw = Firewall::boot_for(Some(&n), &mut nf, azlin_proto::units::Secs::new(0), true);
        for t in [5u64, 10, 15, 20] {
            fw.tick(None, &mut nf, t);
        }
        assert!(fw.minimal);
        let first = rule_bodies(nf.sent.last().unwrap());
        let names =
            |rules: &[Vec<u8>], ip: [u8; 4]| rules.iter().any(|r| r.windows(4).any(|w| w == ip));
        assert!(
            names(&first, [203, 0, 113, 11]),
            "node.toml's peers are in from the start"
        );
        assert!(!names(&first, [203, 0, 113, 14]));
        let sent = nf.sent.len();
        // s3d names another set of peers: the minimal table is sent again with them, at once
        fw.tick(
            Some(vec![ip("203.0.113.11"), ip("203.0.113.14")]),
            &mut nf,
            21,
        );
        assert_eq!(
            nf.sent.len(),
            sent + 1,
            "one more batch, and not the full ruleset"
        );
        let again = nf.sent.last().unwrap();
        assert!(
            !holds_set(again),
            "the minimal table again, not the full ruleset"
        );
        let rules = rule_bodies(again);
        assert!(
            names(&rules, [203, 0, 113, 14]),
            "the new peer reaches the cluster port"
        );
        assert!(
            !names(&rules, [203, 0, 113, 12]),
            "the peer s3d no longer names is out"
        );
        // the same peers again: nothing is sent
        fw.tick(
            Some(vec![ip("203.0.113.11"), ip("203.0.113.14")]),
            &mut nf,
            22,
        );
        assert_eq!(nf.sent.len(), sent + 1);
        // the kernel takes the full ruleset at the next retry with the peers it holds now
        nf.takes_full = true;
        fw.tick(None, &mut nf, 20 + RETRY_SECS.get());
        assert!(fw.applied && !fw.minimal);
        let full = nf.sent.last().unwrap();
        assert!(holds_set(full));
        assert!(
            full.windows(4).any(|w| w == [203, 0, 113, 14]),
            "the set holds the new peer"
        );
    }

    /// X-DELTA-NODE-INIT-3: a minimal table the kernel refuses when the peers change leaves the one
    /// that is in (a batch is one transaction), says so, and is put in again at the next retry of
    /// the full ruleset.
    #[test]
    fn x_delta_node_init_3_a_refused_refresh_of_the_minimal_table_is_tried_again_at_the_next_retry()
    {
        let mut nf = Picky::new(false, true);
        let mut fw = Firewall::boot_for(
            Some(&node(on())),
            &mut nf,
            azlin_proto::units::Secs::new(0),
            true,
        );
        for t in [5u64, 10, 15, 20] {
            fw.tick(None, &mut nf, t);
        }
        assert!(fw.minimal);
        nf.takes_minimal = false;
        let new = vec![ip("203.0.113.15")];
        fw.tick(Some(new.clone()), &mut nf, 21);
        assert!(fw.minimal, "the table in the kernel stays");
        assert_ne!(fw.minimal_peers, new, "and still names the earlier peers");
        nf.takes_minimal = true;
        let before = nf.sent.len();
        fw.tick(None, &mut nf, 20 + RETRY_SECS.get());
        // the full ruleset is tried again (refused), and the minimal table follows with the peers
        assert_eq!(nf.sent.len(), before + 2, "one full try, one minimal table");
        assert_eq!(fw.minimal_peers, new);
        assert!(rule_bodies(nf.sent.last().unwrap())
            .iter()
            .any(|r| r.windows(4).any(|w| w == [203, 0, 113, 15])));
    }

    /// REVIEW28 B7-8 (the policy, through `boot_for` and `tick`, the functions init calls): a release
    /// build whose kernel refuses the ruleset does not start s3d at the first refusal - it tries
    /// every 5 s, five times - and then puts the minimal table in and starts s3d behind it, with the
    /// words `firewall-minimal` in the status; the full ruleset is tried again every minute, and
    /// when it works the minimal table is replaced and s3d's start no longer depends on anything.
    #[test]
    fn b7_8_a_release_build_waits_for_the_ruleset_then_starts_behind_the_minimal_table() {
        let mut nf = Picky::new(false, true);
        let n = node(on());
        let mut fw = Firewall::boot_for(Some(&n), &mut nf, azlin_proto::units::Secs::new(0), true);
        assert_eq!(nf.sent.len(), 1);
        let Start::Wait(why) = fw.start_verdict() else {
            panic!("a refused first apply is a wait: {:?}", fw.start_verdict());
        };
        assert!(why.contains("try 1 of 5"), "{why}");
        // not again before the boot's retry interval
        fw.tick(None, &mut nf, BOOT_RETRY.get() - 1);
        assert_eq!(nf.sent.len(), 1);
        for (i, t) in [5u64, 10, 15].into_iter().enumerate() {
            fw.tick(None, &mut nf, t);
            assert_eq!(nf.fulls(), i + 2, "try {} at {t} s", i + 2);
            assert!(
                matches!(fw.start_verdict(), Start::Wait(_)),
                "still waiting at {t} s"
            );
        }
        assert!(!fw.minimal);
        // the fifth refusal puts the minimal table in
        fw.tick(None, &mut nf, 20);
        assert_eq!(nf.fulls(), 5);
        assert_eq!(nf.sent.len(), 6, "five full batches, then the minimal one");
        assert!(
            !holds_set(nf.sent.last().unwrap()),
            "the last is the minimal table"
        );
        assert!(fw.minimal && !fw.applied);
        assert_eq!(fw.start_verdict(), Start::GoMinimal);
        let status = fw.status();
        assert_eq!(
            status.state,
            FirewallState::Failed,
            "the full ruleset is not in: the alert pages"
        );
        assert!(
            status
                .warnings
                .iter()
                .any(|w| w.starts_with("firewall-minimal")),
            "{:?}",
            status.warnings
        );
        // the full ruleset is tried again every minute, not every 5 s; the minimal table stays
        fw.tick(None, &mut nf, 20 + RETRY_SECS.get() - 1);
        assert_eq!(nf.sent.len(), 6);
        fw.tick(None, &mut nf, 20 + RETRY_SECS.get());
        assert_eq!(nf.fulls(), 6);
        assert_eq!(
            nf.sent.len(),
            7,
            "one more full try, no second minimal table"
        );
        assert_eq!(fw.start_verdict(), Start::GoMinimal);
        // the kernel takes the ruleset at last: it replaces the minimal table
        nf.takes_full = true;
        fw.tick(None, &mut nf, 20 + 2 * RETRY_SECS.get());
        assert!(fw.applied && !fw.minimal);
        assert_eq!(fw.start_verdict(), Start::Go);
        assert_eq!(fw.status().state, FirewallState::On);
        assert!(!fw
            .status()
            .warnings
            .iter()
            .any(|w| w.starts_with("firewall-minimal")));
    }

    /// A kernel that takes no table at all: after the five refusals the minimal table is refused
    /// too and s3d waits, with the reason (the alert pages); the minimal table is tried again with
    /// every retry of the full ruleset (X-DELTA-NODE-INIT-19: it was tried once, and one transient
    /// refusal left the node unfiltered until the full ruleset applied), and said when it is news.
    #[test]
    fn without_a_firewall_s3d_does_not_start_and_logship_says_so() {
        let mut nf = Picky::new(false, false);
        let mut fw = Firewall::boot_for(
            Some(&node(on())),
            &mut nf,
            azlin_proto::units::Secs::new(0),
            true,
        );
        for t in [5u64, 10, 15, 20] {
            fw.tick(None, &mut nf, t);
        }
        assert_eq!(nf.sent.len(), 6, "five full batches and one minimal");
        assert!(fw.minimal_refusal.is_some() && !fw.minimal);
        let Start::Wait(why) = fw.start_verdict() else {
            panic!("s3d starts, and no table is in the kernel");
        };
        assert!(why.contains("refused"), "{why}");
        // the status, which the log shipper sends, says it too
        assert!(fw.status().warnings.iter().any(|w| w == UNFILTERED_WARNING));
        assert_eq!(fw.status().state, FirewallState::Failed);
        fw.tick(None, &mut nf, 20 + RETRY_SECS.get());
        fw.tick(None, &mut nf, 20 + 2 * RETRY_SECS.get());
        assert_eq!(
            nf.sent.len(),
            10,
            "the full ruleset and the minimal table again, at each retry"
        );
        assert_eq!(nf.fulls(), 7);
    }

    /// X-DELTA-NODE-INIT-19 (b): a kernel that refuses the minimal table once (a netlink acknowledgement
    /// that did not come in 5 s) and takes it later: the retry at the next attempt puts it in, the
    /// start verdict is the minimal table's, and the status says so - with the key of that state,
    /// and the key of the other state while nothing is in force.
    #[test]
    fn x_delta_node_init_19_a_minimal_table_refused_once_is_put_in_at_the_next_retry() {
        let mut nf = Picky::new(false, false);
        let mut fw = Firewall::boot_for(
            Some(&node(on())),
            &mut nf,
            azlin_proto::units::Secs::new(0),
            true,
        );
        for t in [5u64, 10, 15, 20] {
            fw.tick(None, &mut nf, t);
        }
        let status = fw.status();
        assert_eq!(status.state, FirewallState::Failed);
        assert!(!status.minimal, "nothing is in force");
        assert!(
            status.warnings.iter().any(|w| w == UNFILTERED_WARNING)
                && !status
                    .warnings
                    .iter()
                    .any(|w| w.starts_with("firewall-minimal")),
            "{:?}",
            status.warnings
        );
        assert!(UNFILTERED_WARNING.starts_with("firewall-unfiltered"));
        // the kernel takes the minimal table now
        nf.takes_minimal = true;
        fw.tick(None, &mut nf, 20 + RETRY_SECS.get());
        assert!(fw.minimal && fw.minimal_refusal.is_none());
        assert_eq!(fw.start_verdict(), Start::GoMinimal);
        let status = fw.status();
        assert!(status.minimal && status.state == FirewallState::Failed);
        assert!(
            status.warnings.iter().any(|w| w == MINIMAL_WARNING)
                && !status
                    .warnings
                    .iter()
                    .any(|w| w.starts_with("firewall-unfiltered")),
            "{:?}",
            status.warnings
        );
    }

    /// X-DELTA-NODE-INIT-19 (b): a change of node.toml's `[firewall]` while only the minimal table is
    /// in the kernel makes the firewall again; it kept `ever_applied` and nothing else, so the new
    /// one started its tries over, its status lost the minimal warning and the typed flag while the
    /// kernel still held the minimal table. It keeps the table, its peers and the count; a made-again
    /// firewall whose ruleset applied, or one that is off, keeps none of it.
    #[test]
    fn x_delta_node_init_19_a_firewall_made_again_behind_the_minimal_table_keeps_it() {
        let mut nf = Picky::new(false, true);
        let mut fw = Firewall::boot_for(
            Some(&node(on())),
            &mut nf,
            azlin_proto::units::Secs::new(0),
            true,
        );
        for t in [5u64, 10, 15, 20] {
            fw.tick(None, &mut nf, t);
        }
        fw.tick(Some(vec![ip("203.0.113.13")]), &mut nf, 21);
        assert!(fw.minimal && fw.tries >= MINIMAL_AFTER);
        // node.toml changes: the made-again firewall's ruleset is refused too
        let mut again = Firewall::boot_for(
            Some(&node(on())),
            &mut nf,
            azlin_proto::units::Secs::new(30),
            true,
        );
        assert!(
            !again.minimal && again.tries == 1,
            "without history it starts over"
        );
        again.keep_history(&fw);
        assert!(again.minimal);
        assert_eq!(again.minimal_peers, fw.minimal_peers);
        assert_eq!(again.tries, fw.tries);
        assert!(again.status().minimal);
        assert!(again.status().warnings.iter().any(|w| w == MINIMAL_WARNING));
        assert_eq!(again.start_verdict(), Start::GoMinimal);
        // the ruleset applied: the minimal table is gone from the kernel, and from the history
        let mut ok = Picky::new(true, true);
        let mut applied = Firewall::boot_for(
            Some(&node(on())),
            &mut ok,
            azlin_proto::units::Secs::new(40),
            true,
        );
        applied.keep_history(&fw);
        assert!(applied.applied && !applied.minimal && applied.tries == 0);
        // a firewall that is off (a dev build's choice; a release build keeps it on) keeps nothing of
        // a table that is being removed
        let off_cfg = FwCfg {
            enabled: false,
            ..FwCfg::default()
        };
        let mut off = Firewall::boot_for(
            Some(&node(off_cfg)),
            &mut ok,
            azlin_proto::units::Secs::new(50),
            false,
        );
        off.keep_history(&fw);
        assert!(!off.minimal && off.tries == 0 && !off.status().minimal);
    }

    /// Nothing waits that should not: a dev build, a firewall that is off, and a ruleset that was in
    /// the kernel once - whose later failed update (the peers) leaves the table that is there, and
    /// is never answered with the minimal table.
    #[test]
    fn b7_8_a_dev_build_a_firewall_that_is_off_and_a_ruleset_that_worked_do_not_wait() {
        // a dev build starts at once, whatever the kernel says
        let mut nf = Picky::new(false, false);
        let fw = Firewall::boot_for(
            Some(&node(on())),
            &mut nf,
            azlin_proto::units::Secs::new(0),
            false,
        );
        assert!(fw.enabled && !fw.applied);
        assert_eq!(fw.start_verdict(), Start::Go);
        // a firewall that is off (a dev build's choice)
        let mut off = fw.clone();
        off.enabled = false;
        off.release = true;
        assert_eq!(off.start_verdict(), Start::Go);
        // a release build whose ruleset worked, and whose peers update then fails every time
        let mut kernel = Picky::new(true, true);
        let mut fw = Firewall::boot_for(
            Some(&node(on())),
            &mut kernel,
            azlin_proto::units::Secs::new(0),
            true,
        );
        assert_eq!(fw.start_verdict(), Start::Go);
        kernel.takes_full = false;
        kernel.takes_minimal = true;
        for i in 1..=20u64 {
            let peers = vec![ip("203.0.113.11"), Ipv4Addr::new(10, 42, 0, i as u8)];
            fw.tick(Some(peers), &mut kernel, i * 100);
        }
        assert!(!fw.applied, "the update failed");
        assert!(
            !fw.minimal && fw.minimal_refusal.is_none(),
            "the minimal table is for a boot that never worked"
        );
        assert_eq!(fw.start_verdict(), Start::Go);
        assert!(
            kernel.sent.iter().filter(|b| !holds_set(b)).count() == 0,
            "no batch without the set was sent"
        );
    }

    /// A change of node.toml's `[firewall]` makes the firewall again; the new one keeps what the old
    /// one knew, so a ruleset the kernel then refuses never puts the minimal table in place of the
    /// table that worked.
    #[test]
    fn b7_8_a_firewall_made_again_keeps_the_history_of_the_one_that_worked() {
        let mut ok = Picky::new(true, true);
        let worked = Firewall::boot_for(
            Some(&node(on())),
            &mut ok,
            azlin_proto::units::Secs::new(0),
            true,
        );
        assert!(worked.ever_applied);
        let mut refusing = Picky::new(false, true);
        let mut again = Firewall::boot_for(
            Some(&node(on())),
            &mut refusing,
            azlin_proto::units::Secs::new(10),
            true,
        );
        assert!(
            matches!(again.start_verdict(), Start::Wait(_)),
            "without history it would wait"
        );
        again.keep_history(&worked);
        assert_eq!(again.start_verdict(), Start::Go);
        for t in [100u64, 200, 300, 400, 500, 600] {
            again.tick(None, &mut refusing, t);
        }
        assert!(!again.minimal, "the table that worked stays");
        assert!(
            refusing.sent.iter().all(|b| holds_set(b)),
            "only full rulesets were sent"
        );
    }

    /// K10 (BuildKind, OD6): what boot applies is the release plan exactly in a build without
    /// `dev`, whatever node.toml says and wherever the image was built (no control URL guess):
    /// the firewall stays on and the admin port opens to nobody without `admin_from`.
    #[test]
    fn k10_a_release_image_keeps_the_firewall_whatever_its_build_env() {
        let mut nf = Fake {
            fail: None,
            sent: vec![],
        };
        let off = FwCfg {
            enabled: false,
            admin_from: vec![],
            peers: vec![],
        };
        let fw = Firewall::boot(Some(&node(off)), &mut nf, 1);
        let release = !cfg!(feature = "dev");
        assert_eq!(fw.enabled, release, "a release build keeps the firewall on");
        assert_eq!(fw.plan.is_some(), release);
        if let Some(p) = &fw.plan {
            assert!(!p.admin_anyone);
            assert!(admin_rules(p).is_empty(), "{:?}", admin_rules(p));
        }
    }

    /// Off is a dev build's choice alone (a release build keeps it on); the default is on.
    #[cfg(feature = "dev")]
    #[test]
    fn with_the_firewall_off_nothing_filters_and_a_left_over_table_is_removed() {
        let off = || FwCfg {
            enabled: false,
            ..FwCfg::default()
        };
        let mut nf = Fake {
            fail: None,
            sent: vec![],
        };
        let fw = Firewall::boot(Some(&node(off())), &mut nf, 1);
        assert!(!fw.enabled && !fw.applied && fw.error.is_none());
        assert_eq!(fw.status().state, FirewallState::Off);
        assert_eq!(
            nf.sent.len(),
            1,
            "the removal of a table a previous boot left (kexec keeps none, a test kernel might)"
        );
        let nft = |m: u16| (10u16 << 8) | m;
        assert!(decode(&nf.sent[0]).iter().any(|(t, _)| *t == nft(2)));
        // a kernel without nf_tables and the firewall off: nothing to say
        let mut none = Fake {
            fail: Some("Protocol not supported".into()),
            sent: vec![],
        };
        let fw = Firewall::boot(Some(&node(off())), &mut none, 1);
        assert!(fw.error.is_none(), "off is off, whatever the kernel has");
        let fw = Firewall::boot(None, &mut none, 1);
        assert_eq!(fw.status().state, FirewallState::Off, "no node.toml");
        let _ = nl::align(1);
    }

    /// REVIEW28 B7-8, B7-TS5: the ruleset has never run on a kernel, not even in a VM (the dev stack
    /// turns the firewall off for every local node). The tests above decode our own bytes with
    /// our own constants. This one asks a real kernel: in a network namespace of the test's own
    /// thread (nothing else on the machine is filtered) the whole ruleset batch, the same batch
    /// again (it replaces the table), the minimal table and the ruleset over it, a peers update and
    /// the removal are all acknowledged. It needs root (a network namespace) and a kernel with
    /// nf_tables; without them it says so and passes, unless `AZLIN_REQUIRE_NETNS` is set - the run
    /// that has root and the kernel (a VM, `sudo`) sets it, and then a skip is a failure
    /// (X-DELTA-NODE-INIT-18). Whether the kernel has nf_tables at all is asked with a batch that
    /// carries none of our expressions (a table made and removed): only that refusal is a skip, and
    /// every refusal of OUR batches after it is a failure - nf_tables answers EOPNOTSUPP to an
    /// unknown meta or conntrack key or payload base, which is what a wrong constant produces, and
    /// the refusal was sorted by its words into "the kernel lacks nf_tables" and skipped. Run it on
    /// the Linux PC (`sudo AZLIN_REQUIRE_NETNS=1 cargo test -p azinit --features dev
    /// the_ruleset_is_accepted_by_a_real_kernel`).
    #[test]
    #[allow(deprecated)]
    fn the_ruleset_is_accepted_by_a_real_kernel() {
        const TEST: &str = "the_ruleset_is_accepted_by_a_real_kernel";
        const REQUIRE: &str = "AZLIN_REQUIRE_NETNS";
        if !rustix::process::geteuid().is_root() {
            crate::util::skipped(TEST, REQUIRE, "it needs root for a network namespace");
            return;
        }
        // rustix marks the safe `unshare` deprecated because FILES is unsafe; NEWNET is not
        if let Err(e) = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWNET) {
            crate::util::skipped(TEST, REQUIRE, &format!("no network namespace here ({e})"));
            return;
        }
        let mut kernel = Kernel;
        // nf_tables is there, or this is the image's problem (CONFIG_NF_TABLES), not a wrong batch
        let (probe, acks) = remove_batch(1);
        if let Err(e) = kernel.send(&probe, &acks) {
            crate::util::skipped(TEST, REQUIRE, &format!("the kernel has no nf_tables: {e}"));
            return;
        }
        let p = plan(&node(on()));
        let (b, acks) = ruleset_batch(&p, 100);
        kernel.send(&b, &acks).unwrap_or_else(|e| {
            panic!("the kernel has nf_tables and refused the ruleset - a wrong batch: {e}")
        });
        // the table is there: with the nft tool at hand it lists the input chain with policy drop,
        // the peers set and the rules that let an answer in and the invalid drop
        match std::process::Command::new("nft")
            .args(["list", "table", "inet", TABLE])
            .output()
        {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                for want in [
                    CHAIN,
                    CHAIN_OUT,
                    "policy drop",
                    PEERS_SET,
                    "established",
                    "invalid",
                    "skuid 1001",
                ] {
                    assert!(text.contains(want), "the table the kernel holds lacks {want}: {text}");
                }
            }
            other => crate::util::skipped(
                TEST,
                "AZLIN_REQUIRE_NFT",
                &format!("the nft tool does not list the table ({other:?}): the batch is checked by its acknowledgements alone"),
            ),
        }
        // the batch replaces the table: again, with other sequence numbers
        let (b, acks) = ruleset_batch(&p, 1000);
        kernel
            .send(&b, &acks)
            .expect("the kernel refused the ruleset the second time");
        // the minimal table (REVIEW28 B7-8: what s3d starts behind when the ruleset is refused five
        // times) replaces the ruleset, and the ruleset replaces it back
        let (b, acks) = minimal_batch(&p, 1500);
        kernel
            .send(&b, &acks)
            .expect("the kernel refused the minimal table");
        let (b, acks) = ruleset_batch(&p, 1700);
        kernel
            .send(&b, &acks)
            .expect("the kernel refused the ruleset over the minimal table");
        let (b, acks) = peers_batch(&[ip("203.0.113.13"), ip("10.42.0.12")], 2000);
        kernel
            .send(&b, &acks)
            .expect("the kernel refused the peers update");
        let (b, acks) = peers_batch(&[], 3000);
        kernel
            .send(&b, &acks)
            .expect("the kernel refused to flush the peers");
        let (b, acks) = remove_batch(4000);
        kernel
            .send(&b, &acks)
            .expect("the kernel refused to remove the table");
    }
}
