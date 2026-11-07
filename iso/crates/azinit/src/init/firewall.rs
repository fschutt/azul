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
//! relate to); the S3 port(s) and the iroh UDP port from anyone; the cluster port from the block's
//! peers only (the set `peers4`, which s3d keeps current from Turso through [`PEERS_FILE`]); the
//! admin port from `admin_from` (IPv4 ranges: an operator on IPv6 alone does not reach it).
//! Output is not filtered. The listeners bind 0.0.0.0 behind it (OD6).
//!
//! Like everything in PID 1, a failure to apply (a kernel without nf_tables, a refused rule) never
//! stops the boot. It is logged, written to [`super::netx`]'s status file (s3d turns it into an
//! event that reaches Turso, and the watcher pages on it) and retried every [`RETRY_SECS`]. The
//! cluster port stays mutual TLS with pinned keys either way, and the admin port TLS with its
//! token either way.

use std::net::Ipv4Addr;

use azlin_proto::admin_doc::{FirewallState, FirewallStatus};
use azlin_proto::netops::{AdminFrom, Build, Refusal};
use azlin_proto::node_toml::NodeToml;

/// The nf_tables table (family inet: IPv4 and IPv6 in one).
pub const TABLE: &str = "azlin";
/// Its input chain.
pub const CHAIN: &str = "input";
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

/// What the ruleset opens, from node.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// TCP ports open to everyone: S3 (and the first-boot plain port).
    pub tcp_any: Vec<u16>,
    /// UDP ports open to everyone: iroh.
    pub udp_any: Vec<u16>,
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
    /// What node.toml said that the plan could not take (a bad CIDR, a peer that is no IPv4).
    pub warnings: Vec<String>,
}

/// The plan from node.toml's ports, `[tls] plain_port`, `[iroh] port` and `[firewall]`, as a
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
    Plan {
        tcp_any,
        udp_any,
        cluster_port: node.ports.cluster,
        admin_port: node.ports.admin,
        admin_anyone: policy.admin_anyone && admin_from.is_empty(),
        admin_from,
        peers,
        warnings,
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
const NF_DROP: u32 = 0;
const NF_ACCEPT: u32 = 1;
const REG_VERDICT: u32 = 0;
const REG_1: u32 = 1;
const CMP_EQ: u32 = 0;
const CMP_NEQ: u32 = 1;
const META_IIF: u32 = 4;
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
    [
        Expr::Payload {
            base: PAYLOAD_TRANSPORT,
            offset: 2,
            len: 2,
        },
        Expr::Cmp(CMP_EQ, port.to_be_bytes().to_vec()),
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

/// The input chain's rules, in order (each ends in its verdict).
fn rules(p: &Plan) -> Vec<Vec<Expr>> {
    let accept = || Expr::Verdict(NF_ACCEPT);
    let mut out: Vec<Vec<Expr>> = vec![
        // iif lo accept (the loopback is always ifindex 1)
        vec![
            Expr::Meta(META_IIF),
            Expr::Cmp(CMP_EQ, 1u32.to_ne_bytes().to_vec()),
            accept(),
        ],
        // ct state established,related accept
        vec![
            Expr::Ct(CT_STATE),
            Expr::Bitwise {
                mask: CT_ESTABLISHED_RELATED.to_ne_bytes().to_vec(),
                xor: vec![0; 4],
            },
            Expr::Cmp(CMP_NEQ, vec![0; 4]),
            accept(),
        ],
        // ct state invalid drop
        vec![
            Expr::Ct(CT_STATE),
            Expr::Bitwise {
                mask: CT_INVALID.to_ne_bytes().to_vec(),
                xor: vec![0; 4],
            },
            Expr::Cmp(CMP_NEQ, vec![0; 4]),
            Expr::Verdict(NF_DROP),
        ],
    ];
    for proto in [IPPROTO_ICMP, IPPROTO_ICMPV6] {
        out.push([l4(proto).to_vec(), vec![accept()]].concat());
    }
    // DHCP replies: udp sport 67 dport 68
    out.push(
        [
            l4(IPPROTO_UDP).to_vec(),
            vec![
                Expr::Payload {
                    base: PAYLOAD_TRANSPORT,
                    offset: 0,
                    len: 2,
                },
                Expr::Cmp(CMP_EQ, 67u16.to_be_bytes().to_vec()),
            ],
            dport(68).to_vec(),
            vec![accept()],
        ]
        .concat(),
    );
    for port in &p.tcp_any {
        out.push(
            [
                l4(IPPROTO_TCP).to_vec(),
                dport(*port).to_vec(),
                vec![accept()],
            ]
            .concat(),
        );
    }
    for port in &p.udp_any {
        out.push(
            [
                l4(IPPROTO_UDP).to_vec(),
                dport(*port).to_vec(),
                vec![accept()],
            ]
            .concat(),
        );
    }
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
    // the admin port: from admin_from; from anyone only when a dev build's node.toml names none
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

/// The batch that replaces the table with `plan`'s ruleset: one transaction, so the node is never
/// half filtered. Sequence numbers start at `seq`; the second value lists those to acknowledge.
pub fn ruleset_batch(plan: &Plan, seq: u32) -> (Vec<u8>, Vec<u32>) {
    use super::nl::{F_APPEND, F_CREATE};
    batch(seq, |msgs, s| {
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
        msgs.push(
            nft(MSG_NEWCHAIN, F_CREATE, s)
                .str(CHAIN_TABLE, TABLE)
                .str(CHAIN_NAME, CHAIN)
                .begin(CHAIN_HOOK)
                .be32(HOOK_HOOKNUM, NF_INET_LOCAL_IN)
                .be32(HOOK_PRIORITY, 0)
                .end()
                .be32(CHAIN_POLICY, NF_DROP)
                .str(CHAIN_TYPE, "filter")
                .finish(),
        );
        for r in rules(plan) {
            let mut m = nft(MSG_NEWRULE, F_CREATE | F_APPEND, s)
                .str(RULE_TABLE, TABLE)
                .str(RULE_CHAIN, CHAIN)
                .begin(RULE_EXPRESSIONS);
            for e in &r {
                m = expr(m, e);
            }
            msgs.push(m.end().finish());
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
    /// The peers file's (length, modified) when last read.
    pub peers_seen: Option<(u64, i64)>,
    /// The next batch's first netlink sequence number: each batch its own range.
    seq: u32,
}

impl Firewall {
    /// The firewall of `node` at boot: applied when enabled (a left-over table removed when not).
    /// Never fails: what went wrong is in [`Firewall::error`].
    pub fn boot(node: Option<&NodeToml>, nf: &mut dyn Netfilter, now: u64) -> Firewall {
        // a release build keeps the firewall on whatever node.toml says (OD6)
        let release = !crate::s3d::dev_build();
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

    /// The first sequence number of the next batch: each batch has its own range (a ruleset is
    /// fewer than 64 messages).
    fn next_seq(&mut self) -> u32 {
        let s = self.seq;
        self.seq = self.seq.wrapping_add(512);
        s
    }

    /// Applies the whole ruleset with the current peers.
    fn apply(&mut self, nf: &mut dyn Netfilter, now: u64) {
        let Some(mut p) = self.plan.clone() else {
            return;
        };
        p.peers = self.peers.clone();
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
            }
            Err(e) => {
                let msg = format!(
                    "firewall: not applied ({e}); the node serves without it, the cluster port \
                     behind mutual TLS and the admin port behind its token; tried again in \
                     {RETRY_SECS} s",
                    RETRY_SECS = RETRY_SECS.get()
                );
                if self.error.as_deref() != Some(e.as_str()) {
                    crate::initwarn!("{msg}");
                    super::status::note_error(&msg);
                }
                self.applied = false;
                self.error = Some(e);
            }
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
            let due = self
                .tried_at
                .is_none_or(|t| now.saturating_sub(t) >= RETRY_SECS.get());
            if due {
                self.apply(nf, now);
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
            warnings: plan.map(|p| p.warnings.clone()).unwrap_or_default(),
            // init's NetExtras sets it when it writes the status file
            failed_since: None,
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "dev")]
    use super::super::nl;
    use super::super::nl::{attrs, messages};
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
        }
    }

    fn on() -> FwCfg {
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
        fw.tick(None, &mut nf, 10 + RETRY_SECS.get() - 1);
        assert_eq!(nf.sent.len(), 1, "not again before the retry interval");
        nf.fail = None;
        fw.tick(None, &mut nf, 10 + RETRY_SECS.get());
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

    /// REVIEW28 B7-8: the ruleset has never run on a kernel, not even in a VM (the dev stack
    /// turns the firewall off for every local node). The tests above decode our own bytes with
    /// our own constants. This one asks a real kernel: in a network namespace of the test's own
    /// thread (nothing else on the machine is filtered) the whole ruleset batch, the same batch
    /// again (it replaces the table), a peers update and the removal are all acknowledged. It
    /// needs root (a network namespace) and a kernel with nf_tables; without them it says so
    /// and passes. Run it on the Linux PC (`sudo cargo test -p azinit --features dev
    /// the_ruleset_is_accepted_by_a_real_kernel`).
    #[test]
    #[allow(deprecated)]
    fn the_ruleset_is_accepted_by_a_real_kernel() {
        if !rustix::process::geteuid().is_root() {
            eprintln!("the_ruleset_is_accepted_by_a_real_kernel: skipped, it needs root for a network namespace");
            return;
        }
        // rustix marks the safe `unshare` deprecated because FILES is unsafe; NEWNET is not
        if let Err(e) = rustix::thread::unshare(rustix::thread::UnshareFlags::NEWNET) {
            eprintln!("the_ruleset_is_accepted_by_a_real_kernel: skipped, no network namespace here ({e})");
            return;
        }
        let p = plan(&node(on()));
        let mut kernel = Kernel;
        let (b, acks) = ruleset_batch(&p, 1);
        if let Err(e) = kernel.send(&b, &acks) {
            // a kernel without nf_tables is the image's problem (CONFIG_NF_TABLES), not a wrong batch
            assert!(
                e.contains("CONFIG_NF_TABLES") || e.contains("not supported"),
                "the kernel refused the ruleset: {e}"
            );
            eprintln!("the_ruleset_is_accepted_by_a_real_kernel: skipped, {e}");
            return;
        }
        // the table is there: with the nft tool at hand it lists the input chain with policy drop
        if let Ok(out) = std::process::Command::new("nft")
            .args(["list", "table", "inet", TABLE])
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                assert!(
                    text.contains(CHAIN) && text.contains("policy drop"),
                    "the table the kernel holds: {text}"
                );
            }
        }
        // the batch replaces the table: again, with other sequence numbers
        let (b, acks) = ruleset_batch(&p, 1000);
        kernel
            .send(&b, &acks)
            .expect("the kernel refused the ruleset the second time");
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
