//! How much one node serves at once, so one client or one key cannot take all of it: open
//! connections per node and per client address, requests in flight per access key, and
//! body-carrying requests (PUT, UploadPart) per node, sized to its memory. Each slot is a guard
//! that frees itself when dropped, however its request ends.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Open S3 connections per node.
pub const MAX_CONNECTIONS: usize = 4096;
/// Open S3 connections per client address (an IPv6 client counts by its /64).
pub const MAX_CONNECTIONS_PER_ADDR: usize = 256;
/// Requests in flight per access key (AzDrive runs 4-8 transfers at once).
pub const MAX_REQUESTS_PER_KEY: usize = 64;

/// Who one S3 connection counts against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Peer {
    /// A TCP client: its address, an IPv6 one by its /64 ([`client_of`]).
    Addr(IpAddr),
    /// An S3-over-iroh client: its endpoint id, the public key the QUIC handshake proved.
    Endpoint([u8; 32]),
}

/// Open connections, counted per client, TCP and iroh alike.
pub struct ConnLimits {
    /// The most open connections of the node.
    total: usize,
    /// The most open connections of one client ([`Peer`]).
    per_addr: usize,
    /// Open connections now. Changed only under the `by_addr` lock, so it never passes `total`.
    open: AtomicUsize,
    /// Open connections per client. A client with none has no entry, so the map stays small.
    by_addr: Mutex<BTreeMap<Peer, usize>>,
}

/// One open connection; dropping it closes the count.
pub struct ConnSlot<'a> {
    /// The limits the slot gives itself back to.
    limits: &'a ConnLimits,
    /// The client it counts against.
    addr: Peer,
}

impl ConnLimits {
    pub const fn new(total: usize, per_addr: usize) -> ConnLimits {
        ConnLimits {
            total,
            per_addr,
            open: AtomicUsize::new(0),
            by_addr: Mutex::new(BTreeMap::new()),
        }
    }

    /// A slot for a connection from `addr`, unless the node or that client is at its cap.
    pub fn try_open(&self, addr: IpAddr) -> Option<ConnSlot<'_>> {
        self.try_open_as(Peer::Addr(client_of(addr)))
    }

    /// A slot for an S3-over-iroh connection from the endpoint `id` (its authenticated public
    /// key), counted with the TCP ones.
    pub fn try_open_peer(&self, id: [u8; 32]) -> Option<ConnSlot<'_>> {
        self.try_open_as(Peer::Endpoint(id))
    }

    fn try_open_as(&self, addr: Peer) -> Option<ConnSlot<'_>> {
        let mut by = self.by_addr.lock().unwrap_or_else(|p| p.into_inner());
        // both counts change under the lock, so the node's total cannot overshoot
        if self.open.load(Ordering::Relaxed) >= self.total {
            return None;
        }
        let n = by.entry(addr).or_insert(0);
        if *n >= self.per_addr {
            return None;
        }
        *n += 1;
        self.open.fetch_add(1, Ordering::Relaxed);
        Some(ConnSlot { limits: self, addr })
    }

    /// Open connections now.
    pub fn open(&self) -> usize {
        self.open.load(Ordering::Relaxed)
    }
}

impl Drop for ConnSlot<'_> {
    fn drop(&mut self) {
        let mut by = self
            .limits
            .by_addr
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        self.limits.open.fetch_sub(1, Ordering::Relaxed);
        if let Some(n) = by.get_mut(&self.addr) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                by.remove(&self.addr);
            }
        }
    }
}

/// Who a connection counts against: an IPv4 address, or an IPv6 client's /64 (one host has a whole
/// /64 to pick addresses from). IPv4-mapped IPv6 addresses count as their IPv4 address.
pub fn client_of(addr: IpAddr) -> IpAddr {
    match addr.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => {
            let [a, b, c, d, ..] = v6.segments();
            IpAddr::V6(std::net::Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
    }
}

/// Requests in flight per access key.
pub struct KeyLimits {
    /// The most requests in flight on one key.
    per_key: usize,
    /// Requests in flight per key. A key with none has no entry.
    by_key: Mutex<BTreeMap<String, usize>>,
}

struct KeySlotInner {
    /// The limits the slot gives itself back to.
    limits: &'static KeyLimits,
    /// The access key it counts against.
    key: String,
}

/// One request in flight on a key. A clone shares the slot (request extensions are `Clone`); the
/// last one dropped frees it.
#[derive(Clone)]
pub struct KeySlot(#[allow(dead_code)] Arc<KeySlotInner>);

impl KeyLimits {
    pub const fn new(per_key: usize) -> KeyLimits {
        KeyLimits {
            per_key,
            by_key: Mutex::new(BTreeMap::new()),
        }
    }

    /// A slot for one more request on `key`, unless it has its cap in flight.
    pub fn try_enter(&'static self, key: &str) -> Option<KeySlot> {
        let mut by = self.by_key.lock().unwrap_or_else(|p| p.into_inner());
        let n = by.entry(key.to_string()).or_insert(0);
        if *n >= self.per_key {
            return None;
        }
        *n += 1;
        Some(KeySlot(Arc::new(KeySlotInner {
            limits: self,
            key: key.to_string(),
        })))
    }

    /// Requests in flight on `key` now.
    pub fn in_flight(&self, key: &str) -> usize {
        let by = self.by_key.lock().unwrap_or_else(|p| p.into_inner());
        by.get(key).copied().unwrap_or(0)
    }
}

impl Drop for KeySlotInner {
    fn drop(&mut self) {
        let mut by = self.limits.by_key.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(n) = by.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                by.remove(&self.key);
            }
        }
    }
}

/// Counts a refused connection and logs the count at most once a minute (a flood must not flood
/// the log). The warning becomes a `node_events` row in Turso, so it names no client: how many
/// were refused is what an operator acts on.
pub fn refused_connection() {
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    static REFUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    REFUSED.fetch_add(1, Ordering::Relaxed);
    let t = crate::util::now();
    let last = LAST.load(Ordering::Relaxed);
    if t - last >= 60
        && LAST
            .compare_exchange(last, t, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    {
        let n = REFUSED.swap(0, Ordering::Relaxed);
        log::warn!(target: "azlin::conn_limit", "{n} S3 connection(s) refused since the last report: {} open on the node, at most {MAX_CONNECTIONS} (at most {MAX_CONNECTIONS_PER_ADDR} per address)", CONNECTIONS.open());
    }
}

/// The node's connections (every S3 listener shares them).
pub static CONNECTIONS: ConnLimits = ConnLimits::new(MAX_CONNECTIONS, MAX_CONNECTIONS_PER_ADDR);

/// The node's requests per key.
pub static REQUESTS: KeyLimits = KeyLimits::new(MAX_REQUESTS_PER_KEY);

/// What one body-carrying request may hold: its 4 MiB buffer, two 4 MiB chunks in flight with their
/// encoded pieces, and room for the rest of the node (raft, the SQLite caches, reads).
pub const WRITE_SLOT_BYTES: u64 = 64 << 20;

/// How many PUT / UploadPart bodies a node with `mem_total` bytes takes at once: one per
/// [`WRITE_SLOT_BYTES`], at least 8, at most 256.
pub fn write_slots(mem_total: u64) -> usize {
    let n = mem_total / WRITE_SLOT_BYTES;
    usize::try_from(n).unwrap_or(usize::MAX).clamp(8, 256)
}

/// The machine's memory (`MemTotal` of /proc/meminfo); 8 GiB where it cannot be read (macOS dev
/// nodes).
pub fn mem_total() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| parse_mem_total(&s))
        .unwrap_or(8 << 30)
}

/// `MemTotal:  16314204 kB` in bytes.
pub fn parse_mem_total(meminfo: &str) -> Option<u64> {
    parse_meminfo(meminfo, "MemTotal")
}

/// One `/proc/meminfo` field (`MemTotal`, `MemAvailable`; the kernel writes them in kB) in bytes.
pub fn parse_meminfo(meminfo: &str, field: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find(|l| l.strip_prefix(field).is_some_and(|r| r.starts_with(':')))?;
    let kb: u64 = line
        .get(field.len() + 1..)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    kb.checked_mul(1024)
}

/// The node's body-carrying requests: [`write_slots`] of its memory.
pub fn writes() -> &'static Arc<tokio::sync::Semaphore> {
    static WRITES: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    WRITES.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(write_slots(mem_total()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The iroh path is the same public S3 endpoint as TCP: one peer (its endpoint id) has the
    /// per-client cap, and both paths count against one node total.
    #[test]
    fn an_iroh_peer_has_the_per_client_cap_inside_the_node_s_total() {
        let l = ConnLimits::new(3, 2);
        let (a, b) = ([1u8; 32], [2u8; 32]);
        let a1 = l.try_open_peer(a).expect("first");
        let _a2 = l.try_open_peer(a).expect("second");
        assert!(l.try_open_peer(a).is_none(), "a third from one peer");
        let _b1 = l.try_open_peer(b).expect("another peer");
        assert!(
            l.try_open("203.0.113.9".parse().unwrap()).is_none(),
            "the node's total counts both paths"
        );
        drop(a1);
        assert_eq!(l.open(), 2);
        assert!(
            l.try_open_peer(a).is_some(),
            "a closed connection frees its slot"
        );
    }

    /// The warning goes to `node_events` in Turso, which keeps no client address: a count of
    /// refusals is the operational signal, and it needs no address.
    #[test]
    fn the_connection_limit_warning_counts_refusals_and_names_no_address() {
        crate::util::logging::init("", log::LevelFilter::Info, false);
        refused_connection();
        let ev: Vec<_> = crate::util::logging::take_events()
            .into_iter()
            .filter(|e| e.kind == "conn_limit")
            .collect();
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert!(!ev[0].message.contains("93.184"), "{}", ev[0].message);
        assert!(
            ev[0].message.contains("1 S3 connection(s) refused"),
            "{}",
            ev[0].message
        );
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn the_connections_of_one_client_address_and_of_the_node_are_capped() {
        let limits = ConnLimits::new(3, 2);
        let a1 = limits.try_open(ip("10.0.0.1"));
        let a2 = limits.try_open(ip("10.0.0.1"));
        assert!(a1.is_some() && a2.is_some());
        assert!(limits.try_open(ip("10.0.0.1")).is_none(), "per address");
        let b = limits.try_open(ip("10.0.0.2"));
        assert!(b.is_some());
        assert!(limits.try_open(ip("10.0.0.3")).is_none(), "per node");
        drop(a1);
        assert!(
            limits.try_open(ip("10.0.0.1")).is_some(),
            "a closed one frees its slot"
        );
        assert_eq!(limits.open(), 2, "the probe above was dropped at once");
    }

    #[test]
    fn an_ipv6_client_counts_by_its_64_and_a_mapped_ipv4_as_itself() {
        let limits = ConnLimits::new(100, 1);
        let x = limits.try_open(ip("2001:db8:1:2::1"));
        assert!(x.is_some());
        assert!(
            limits.try_open(ip("2001:db8:1:2:ffff::9")).is_none(),
            "same /64"
        );
        assert!(
            limits.try_open(ip("2001:db8:1:3::1")).is_some(),
            "another /64"
        );
        let y = limits.try_open(ip("192.0.2.7"));
        assert!(y.is_some());
        assert!(
            limits.try_open(ip("::ffff:192.0.2.7")).is_none(),
            "the same IPv4 client"
        );
    }

    #[test]
    fn a_key_has_at_most_its_in_flight_requests_and_a_finished_one_frees_its_slot() {
        static LIMITS: KeyLimits = KeyLimits::new(2);
        let a = LIMITS.try_enter("AZTkey1");
        let b = LIMITS.try_enter("AZTkey1");
        assert!(a.is_some() && b.is_some());
        assert!(LIMITS.try_enter("AZTkey1").is_none());
        assert!(LIMITS.try_enter("AZTkey2").is_some(), "another key");
        let shared = a.clone();
        drop(a);
        assert_eq!(
            LIMITS.in_flight("AZTkey1"),
            2,
            "a clone still holds the slot"
        );
        drop(shared);
        assert_eq!(LIMITS.in_flight("AZTkey1"), 1);
        assert!(LIMITS.try_enter("AZTkey1").is_some());
    }

    #[test]
    fn the_write_slots_follow_the_memory() {
        assert_eq!(write_slots(768 << 20), 12, "a 768 MB dev VM");
        assert_eq!(write_slots(64 << 30), 256, "64 GiB, capped");
        assert_eq!(write_slots(0), 8, "never fewer than 8");
        let info = "MemTotal:       16314204 kB\nMemFree:  1 kB\n";
        assert_eq!(parse_mem_total(info), Some(16_314_204 * 1024));
        assert_eq!(parse_mem_total("nothing"), None);
    }
}
