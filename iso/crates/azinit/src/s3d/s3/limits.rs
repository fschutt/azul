//! How much one node serves at once, so one client, one key or one drive cannot take all of it:
//! open connections per node and per client address, requests in flight per access key and per
//! bucket, requests and bytes per second per bucket, and body-carrying requests (PUT,
//! UploadPart) and GET streams per node, sized to its memory, of which one bucket holds a share
//! each. Each slot is a guard that frees itself when dropped, however its request ends. A body
//! that moves slower than a floor is cut ([`Pace`]).

use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Open S3 connections per node.
pub const MAX_CONNECTIONS: usize = 4096;
/// Open S3 connections per client address (an IPv6 client counts by its /64).
pub const MAX_CONNECTIONS_PER_ADDR: usize = 256;
/// Requests in flight per access key (AzDrive runs 4-8 transfers at once).
pub const MAX_REQUESTS_PER_KEY: usize = 64;
/// Requests in flight per bucket, whatever the keys: a drive has a key per device and a new one
/// at every refresh, so the per-key cap alone holds no drive back.
pub const MAX_REQUESTS_PER_BUCKET: usize = 256;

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

/// One request in flight on a key (and on its bucket, once [`KeySlot::and`] joined that one). A
/// clone shares the slot (request extensions are `Clone`); the last one dropped frees it.
#[derive(Clone)]
pub struct KeySlot(#[allow(dead_code)] Vec<Arc<KeySlotInner>>);

impl KeySlot {
    /// This slot and `other`, held and freed together: the request's key and its bucket.
    pub fn and(mut self, other: KeySlot) -> KeySlot {
        self.0.extend(other.0);
        self
    }
}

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
        Some(KeySlot(vec![Arc::new(KeySlotInner {
            limits: self,
            key: key.to_string(),
        })]))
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

/// The node's requests per bucket.
pub static BUCKET_REQUESTS: KeyLimits = KeyLimits::new(MAX_REQUESTS_PER_BUCKET);

/// What one bucket may ask of one node per second, from `node_config`
/// (`bucket_requests_per_sec`, `bucket_bytes_per_sec`; `0` turns one off). The defaults hold a
/// drive to what a fast home connection does and leave the rest of the node to the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    /// Requests per second; `0`: no limit.
    pub requests: u64,
    /// Body bytes per second, sent and received; `0`: no limit.
    pub bytes: u64,
}

/// Requests per second per bucket when `node_config` names none.
pub const DEFAULT_REQUESTS_PER_SEC: u64 = 1000;
/// Body bytes per second per bucket when `node_config` names none (128 MiB/s, about 1 Gbit/s).
pub const DEFAULT_BYTES_PER_SEC: u64 = 128 << 20;
/// A bucket that was quiet may ask this many seconds' worth at once.
pub const BURST_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(4);

impl Rates {
    /// The rates of the `node_config` values `bucket_requests_per_sec` and
    /// `bucket_bytes_per_sec`; one missing or unreadable keeps its default.
    pub fn parse(requests: Option<&str>, bytes: Option<&str>) -> Rates {
        let read = |v: Option<&str>, default: u64| {
            v.and_then(|v| v.trim().parse().ok()).unwrap_or(default)
        };
        Rates {
            requests: read(requests, DEFAULT_REQUESTS_PER_SEC),
            bytes: read(bytes, DEFAULT_BYTES_PER_SEC),
        }
    }

    /// What a quiet bucket may ask at once at `rate`.
    fn burst(rate: u64) -> f64 {
        rate.saturating_mul(BURST_SECS.get()) as f64
    }
}

/// A budget refilled at `rate` a second for `elapsed` seconds, up to its burst; a limit that is
/// off (`0`) holds nothing back, and turned on again starts from a full burst.
fn refill(budget: f64, rate: u64, elapsed: f64) -> f64 {
    if rate == 0 {
        f64::INFINITY
    } else {
        (budget + elapsed * rate as f64).min(Rates::burst(rate))
    }
}

/// The seconds until `missing` refills at `rate` a second, at least one.
fn wait_secs(missing: f64, rate: u64) -> u64 {
    let secs = (missing / rate.max(1) as f64).ceil();
    if secs.is_finite() && secs >= 1.0 {
        secs as u64
    } else {
        1
    }
}

/// Buckets tracked before the quiet ones are forgotten (a forgotten one is back at its burst,
/// which a quiet one has anyway).
const MAX_TRACKED: usize = 4096;

/// A bucket that asked nothing for this long has its burst back.
const QUIET_SECS: f64 = 60.0;

/// Each bucket's budget of requests and bytes, refilled at its [`Rates`] up to [`BURST_SECS`]
/// worth. A request passes while its bucket has a request left; one that carries a body passes
/// while the bucket's bytes are not in debt. Bodies are charged as they go, in and out
/// ([`metered`]), so a transfer that runs is never cut short, and the next one waits until the
/// debt is paid off.
pub struct BucketRates {
    by: Mutex<HashMap<String, Budget>>,
}

/// One bucket's budget.
struct Budget {
    requests: f64,
    bytes: f64,
    /// When it was last refilled, in seconds of [`mono_now`].
    at: f64,
}

impl BucketRates {
    pub fn new() -> BucketRates {
        BucketRates {
            by: Mutex::new(HashMap::new()),
        }
    }

    /// Admits one request on `bucket` at `now` (seconds of a monotonic clock), one that
    /// `carries` a body only while the bucket's bytes are not in debt. `Err`: the seconds until
    /// it would pass.
    pub fn admit(&self, bucket: &str, rates: Rates, now: f64, carries: bool) -> Result<(), u64> {
        let mut by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        if by.len() >= MAX_TRACKED && !by.contains_key(bucket) {
            by.retain(|_, b| b.bytes < 0.0 || now - b.at < QUIET_SECS);
        }
        // a new bucket starts with a full burst
        let b = by.entry(bucket.to_string()).or_insert(Budget {
            requests: f64::INFINITY,
            bytes: f64::INFINITY,
            at: now,
        });
        let elapsed = (now - b.at).max(0.0);
        b.at = b.at.max(now);
        b.requests = refill(b.requests, rates.requests, elapsed);
        b.bytes = refill(b.bytes, rates.bytes, elapsed);
        if b.requests < 1.0 {
            return Err(wait_secs(1.0 - b.requests, rates.requests));
        }
        if carries && b.bytes < 0.0 {
            return Err(wait_secs(-b.bytes, rates.bytes));
        }
        b.requests -= 1.0;
        Ok(())
    }

    /// Charges `n` body bytes to `bucket`, received or sent.
    pub fn charge(&self, bucket: &str, n: u64) {
        let mut by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(b) = by.get_mut(bucket) {
            b.bytes -= n as f64;
        }
    }
}

impl Default for BucketRates {
    fn default() -> Self {
        BucketRates::new()
    }
}

/// Seconds since this process first asked: the clock of [`BucketRates`], which a step of the
/// wall clock cannot fill or drain.
pub fn mono_now() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
}

/// The node's budgets per bucket.
pub fn rates() -> &'static BucketRates {
    static RATES: std::sync::OnceLock<BucketRates> = std::sync::OnceLock::new();
    RATES.get_or_init(BucketRates::new)
}

/// Charges a body to its bucket as it goes, in or out (none for the operator's credential).
pub struct Meter {
    /// The bucket charged.
    bucket: String,
}

impl Meter {
    pub fn new(bucket: &str) -> Meter {
        Meter {
            bucket: bucket.to_string(),
        }
    }

    /// `n` more bytes went in or out.
    pub fn sent(&self, n: usize) {
        rates().charge(&self.bucket, n as u64);
    }
}

/// `body` with each piece charged to `meter`'s bucket as it passes (`None`: not charged).
pub fn metered<S, E>(
    body: S,
    meter: Option<Meter>,
) -> impl futures::Stream<Item = Result<bytes::Bytes, E>> + Unpin
where
    S: futures::Stream<Item = Result<bytes::Bytes, E>> + Unpin,
{
    use futures::StreamExt;
    body.inspect(move |piece| {
        if let (Some(m), Ok(b)) = (&meter, piece) {
            m.sent(b.len());
        }
    })
}

/// What one body-carrying request may hold: its 4 MiB buffer, two 4 MiB chunks in flight with their
/// encoded pieces, and room for the rest of the node (raft, the SQLite caches, reads).
pub const WRITE_SLOT_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(64 << 20);

/// How many PUT / UploadPart bodies a node with `mem_total` bytes takes at once: one per
/// [`WRITE_SLOT_BYTES`], at least 8, at most 256.
pub fn write_slots(mem_total: u64) -> usize {
    let n = mem_total / WRITE_SLOT_BYTES.get();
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

/// How many of a node's `total` write slots one bucket holds at once: a quarter, at least 4 (and
/// never more than there are), so one drive's uploads leave the rest of the node to the others.
pub fn bucket_write_slots(total: usize) -> usize {
    (total / 4).max(4).min(total)
}

/// The node's body-carrying requests: a node-wide count, and each bucket's share of it
/// ([`bucket_write_slots`]). A bucket's requests queue on its own share first, in order, so at
/// most its share of them wait for (or hold) the node's slots.
pub struct WriteSlots {
    /// The node's slots.
    node: Arc<tokio::sync::Semaphore>,
    /// How many there are.
    total: usize,
    /// One bucket's share.
    per_bucket: usize,
    /// Each bucket's share; a bucket none of whose share is taken may be dropped.
    by_bucket: Mutex<HashMap<String, Arc<tokio::sync::Semaphore>>>,
}

/// One body-carrying request's slot: its bucket's and the node's, freed together.
pub struct WriteSlot {
    /// The node's slot.
    _node: tokio::sync::OwnedSemaphorePermit,
    /// The bucket's.
    _bucket: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl WriteSlots {
    pub fn new(total: usize) -> WriteSlots {
        WriteSlots {
            node: Arc::new(tokio::sync::Semaphore::new(total)),
            total,
            per_bucket: bucket_write_slots(total),
            by_bucket: Mutex::new(HashMap::new()),
        }
    }

    /// How many slots the node has.
    pub fn total(&self) -> usize {
        self.total
    }

    /// How many of them nobody holds now.
    pub fn free(&self) -> usize {
        self.node.available_permits()
    }

    /// A slot for a body for `bucket`, waiting in order behind the bucket's own requests, then
    /// behind the node's. The caller bounds the wait.
    pub async fn acquire(&self, bucket: &str) -> Option<WriteSlot> {
        let share = {
            let mut by = self.by_bucket.lock().unwrap_or_else(|p| p.into_inner());
            if by.len() >= MAX_TRACKED && !by.contains_key(bucket) {
                // a share nobody holds or waits for is a fresh one
                by.retain(|_, s| Arc::strong_count(s) > 1);
            }
            by.entry(bucket.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(self.per_bucket)))
                .clone()
        };
        let mine = share.acquire_owned().await.ok()?;
        let node = self.node.clone().acquire_owned().await.ok()?;
        Some(WriteSlot {
            _node: node,
            _bucket: Some(mine),
        })
    }
}

/// The node's GET bodies streaming at once (REVIEW27 R24): as many as it admits uploads
/// ([`write_slots`]), which the memory budget reserves for reads as well (`memory::budget`'s
/// `reads`); a GET holds one until its body is sent or cut off. Without it every stalled reader
/// held its chunks, and a few dozen of them on a few keys ran a small server out of memory.
/// Shared by bucket as the uploads are (REVIEW28 B6-1): one bucket holds at most
/// [`bucket_write_slots`] of them, so four drives' worth of crawling readers no longer take the
/// whole pool from every other drive.
pub fn reads() -> &'static WriteSlots {
    static READS: std::sync::OnceLock<WriteSlots> = std::sync::OnceLock::new();
    READS.get_or_init(|| {
        let n = READ_SLOTS
            .get()
            .copied()
            .unwrap_or_else(|| write_slots(mem_total()));
        WriteSlots::new(n.max(1))
    })
}

/// node.toml's `[dev] read_slots`, set once at the start before the first GET.
static READ_SLOTS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();

/// Sets [`reads`]' bound (a dev node's `[dev] read_slots`): the chaos scenario of stalled
/// readers fills it with a few (TESTREVIEW27 limits.rs:501). Only before the first GET.
pub fn set_read_slots(n: usize) {
    let _ = READ_SLOTS.set(n);
}

/// A GET stream's slot for `bucket` out of `slots` ([`reads`] for a GET's body), waiting at most
/// `wait` for it (its bucket's share first, then the node's): none when either stays full that
/// long (the GET is told SlowDown). The slot goes back when the body holding it ends, is cut off
/// or is dropped.
pub async fn read_slot(
    slots: &WriteSlots,
    bucket: &str,
    wait: std::time::Duration,
) -> Option<WriteSlot> {
    match tokio::time::timeout(wait, slots.acquire(bucket)).await {
        Ok(Some(slot)) => Some(slot),
        _ => None,
    }
}

/// The slowest a client may read a GET while the node's read streams are short (REVIEW28 B6-1).
pub const READ_FLOOR: azlin_proto::units::Throughput =
    azlin_proto::units::Throughput::kib_per_sec(64);

/// The slowest a client may send a PUT or an UploadPart body: 64 kbit/s. A slot is scarcer than
/// a stream, so this one holds always, not only under pressure.
pub const BODY_FLOOR: azlin_proto::units::Throughput =
    azlin_proto::units::Throughput::kib_per_sec(8);

/// How long a body is watched before its rate is judged against a floor; the first window is the
/// grace a slow start has.
pub const FLOOR_WINDOW: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60);

/// A body's rate against a floor, judged once per window (REVIEW28 B6-1). The idle limits cut a
/// body that stops; they let one through that sends a frame a minute, 1 KB/s, for a day, and four
/// such readers held every slot a node has. The next window starts when one is judged.
#[derive(Debug, Clone)]
pub struct Pace {
    window: azlin_proto::units::Secs,
    floor: azlin_proto::units::Throughput,
    since: tokio::time::Instant,
    bytes: u64,
}

impl Pace {
    pub fn new(
        window: azlin_proto::units::Secs,
        floor: azlin_proto::units::Throughput,
        now: tokio::time::Instant,
    ) -> Pace {
        Pace {
            window,
            floor,
            since: now,
            bytes: 0,
        }
    }

    /// `n` more bytes passed at `now`. False when a window has ended with fewer bytes than the
    /// floor allows for its length; the next window starts either way.
    pub fn took(&mut self, n: usize, now: tokio::time::Instant) -> bool {
        self.bytes = self
            .bytes
            .saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
        let elapsed = now.saturating_duration_since(self.since);
        if elapsed < self.window.to_duration() {
            return true;
        }
        let ok = self.bytes >= self.floor.get().saturating_mul(elapsed.as_secs());
        self.since = now;
        self.bytes = 0;
        ok
    }
}

/// The node's body-carrying requests: [`write_slots`] of its memory.
pub fn writes() -> &'static WriteSlots {
    static WRITES: std::sync::OnceLock<WriteSlots> = std::sync::OnceLock::new();
    WRITES.get_or_init(|| WriteSlots::new(write_slots(mem_total())))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TESTREVIEW27 (limits.rs:501, R24): the node's GET bound through the wait a GET makes
    /// (`read_slot`, what the front's `read_slot` calls): with the bound full, a GET waits its
    /// time and gets none (SlowDown), and the slot of a stalled body comes back when the body is
    /// dropped, after which the next GET gets one at once. The node's bound is its write slots, at
    /// least one.
    #[tokio::test(start_paused = true)]
    async fn r24_gets_past_the_node_read_bound_get_slowdown_and_permits_return() {
        use std::time::Duration;
        let bound = Arc::new(WriteSlots::new(2));
        let wait = Duration::from_secs(10);
        let a = read_slot(&bound, "d-a", wait).await.expect("first");
        let stalled_body = read_slot(&bound, "d-a", wait).await.expect("second");
        let started = tokio::time::Instant::now();
        assert!(
            read_slot(&bound, "d-a", wait).await.is_none(),
            "past the bound"
        );
        assert!(started.elapsed() >= wait, "it waited its time first");
        // the stalled reader is cut off: its body, and its slot, go
        drop(stalled_body);
        let started = tokio::time::Instant::now();
        let c = read_slot(&bound, "d-a", wait)
            .await
            .expect("the slot came back");
        assert!(started.elapsed() < Duration::from_secs(1));
        // a GET waiting when one ends gets it
        let waiting = tokio::spawn({
            let bound = bound.clone();
            async move { read_slot(&bound, "d-a", wait).await.is_some() }
        });
        tokio::time::sleep(Duration::from_secs(3)).await;
        drop(a);
        assert!(waiting.await.unwrap(), "a waiting GET took the freed slot");
        drop(c);
        assert!(
            write_slots(mem_total()) >= 1,
            "the node's bound takes at least one"
        );
    }

    /// REVIEW28 B6-1: the node's read streams were one flat pool, so one drive's crawling readers
    /// (four keys of one address, 256 permits) took all of them and every other drive's GET was
    /// told SlowDown for as long as they crawled. A bucket holds its share of the node's read
    /// streams, as it holds its share of the uploads (M23), and another still gets one.
    #[tokio::test(start_paused = true)]
    async fn one_bucket_holds_at_most_its_share_of_the_node_s_read_streams() {
        use std::time::Duration;
        let reads = WriteSlots::new(8);
        let wait = Duration::from_secs(10);
        let mut held = Vec::new();
        for _ in 0..bucket_write_slots(8) {
            held.push(read_slot(&reads, "d-a", wait).await.expect("its share"));
        }
        let started = tokio::time::Instant::now();
        assert!(
            read_slot(&reads, "d-a", wait).await.is_none(),
            "a fifth stream of one drive is refused"
        );
        assert!(started.elapsed() >= wait, "after waiting its time");
        let other =
            tokio::time::timeout(Duration::from_millis(50), read_slot(&reads, "d-b", wait)).await;
        assert!(
            matches!(other, Ok(Some(_))),
            "another drive's still gets one"
        );
        drop(held.pop());
        assert!(
            read_slot(&reads, "d-a", wait).await.is_some(),
            "a finished stream frees its drive's share"
        );
        assert_eq!(reads.total(), 8);
    }

    /// REVIEW28 B6-1: the floor is judged once per window and the first window is the grace. 1 KiB
    /// every 59 s against 8 KiB/s is not judged at 59 s and is cut at the second piece (118 s);
    /// 480 KiB every 30 s is never cut; a window that moved exactly the floor is not cut.
    #[tokio::test(start_paused = true)]
    async fn a_body_that_crawls_is_cut_at_the_end_of_its_window_and_one_that_flows_is_not() {
        use std::time::Duration;
        let now = tokio::time::Instant::now;
        let mut crawl = Pace::new(FLOOR_WINDOW, BODY_FLOOR, now());
        tokio::time::advance(Duration::from_secs(59)).await;
        assert!(crawl.took(1024, now()), "inside the first window");
        tokio::time::advance(Duration::from_secs(59)).await;
        assert!(!crawl.took(1024, now()), "118 s and 2 KiB: under 8 KiB/s");
        let mut flow = Pace::new(FLOOR_WINDOW, BODY_FLOOR, now());
        for n in 0..20 {
            tokio::time::advance(Duration::from_secs(30)).await;
            assert!(flow.took(480 * 1024, now()), "piece {n}");
        }
        let mut exact = Pace::new(FLOOR_WINDOW, BODY_FLOOR, now());
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(exact.took(60 * 8 * 1024, now()), "exactly the floor");
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(!exact.took(60 * 8 * 1024 - 1, now()), "one byte under it");
    }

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

    /// A drive has a key per device and a new one at every refresh: the per-key cap alone let one
    /// drive hold any number of requests in flight (ENTERPRISE27 M23). Its bucket has a cap too,
    /// held by the same slot as the key's.
    #[test]
    fn a_bucket_has_at_most_its_in_flight_requests_whatever_its_keys() {
        static KEYS: KeyLimits = KeyLimits::new(64);
        static BUCKETS: KeyLimits = KeyLimits::new(2);
        let mut held = Vec::new();
        for i in 0..2 {
            let key = KEYS.try_enter(&format!("AZTkey{i}")).expect("a fresh key");
            let bucket = BUCKETS.try_enter("d-a").expect("the bucket's share");
            held.push(key.and(bucket));
        }
        assert_eq!(BUCKETS.in_flight("d-a"), 2, "the joined slots hold it");
        assert!(
            BUCKETS.try_enter("d-a").is_none(),
            "a third key of the same drive"
        );
        assert!(BUCKETS.try_enter("d-b").is_some(), "another drive");
        let shared = held.remove(0).clone();
        assert_eq!(BUCKETS.in_flight("d-a"), 2, "a clone still holds both");
        assert_eq!(KEYS.in_flight("AZTkey0"), 1);
        drop(shared);
        assert_eq!(BUCKETS.in_flight("d-a"), 1);
        assert_eq!(KEYS.in_flight("AZTkey0"), 0, "the key's goes with it");
    }

    #[test]
    fn the_rates_come_from_node_config_and_zero_turns_one_off() {
        let defaults = Rates {
            requests: DEFAULT_REQUESTS_PER_SEC,
            bytes: DEFAULT_BYTES_PER_SEC,
        };
        assert_eq!(Rates::parse(None, None), defaults);
        assert_eq!(
            Rates::parse(Some("50"), Some("0")),
            Rates {
                requests: 50,
                bytes: 0
            }
        );
        assert_eq!(
            Rates::parse(Some(" 7 "), Some("lots")),
            Rates {
                requests: 7,
                bytes: DEFAULT_BYTES_PER_SEC
            },
            "an unreadable value keeps its default"
        );
    }

    /// One drive's requests per second are its own: past its burst it waits, told how long,
    /// and another drive on the node is not held back (M23).
    #[test]
    fn a_bucket_past_its_request_rate_waits_and_another_bucket_does_not() {
        let r = BucketRates::new();
        let rates = Rates {
            requests: 10,
            bytes: 0,
        };
        for i in 0..10 * BURST_SECS.get() {
            assert_eq!(r.admit("d-a", rates, 100.0, false), Ok(()), "{i}");
        }
        assert_eq!(r.admit("d-a", rates, 100.0, false), Err(1), "past it");
        assert_eq!(r.admit("d-b", rates, 100.0, false), Ok(()), "another");
        // a quarter of a second refills two and a half
        assert_eq!(r.admit("d-a", rates, 100.25, false), Ok(()));
        assert_eq!(r.admit("d-a", rates, 100.25, false), Ok(()));
        assert_eq!(r.admit("d-a", rates, 100.25, false), Err(1));
        let off = Rates {
            requests: 0,
            bytes: 0,
        };
        for _ in 0..10_000 {
            r.charge("d-c", 1 << 30);
            assert_eq!(r.admit("d-c", off, 100.0, true), Ok(()), "off");
        }
        // turned on again, it starts from a full burst
        assert_eq!(r.admit("d-c", rates, 100.0, true), Ok(()), "on again");
    }

    /// A drive's bytes per second: a transfer that runs is never cut short, the next body waits
    /// until the debt it left is paid off, and requests without a body go on (M23).
    #[test]
    fn a_bucket_in_debt_for_its_bytes_waits_with_a_body_but_still_lists() {
        let r = BucketRates::new();
        let rates = Rates {
            requests: 1000,
            bytes: 1000,
        };
        assert_eq!(r.admit("d-a", rates, 10.0, true), Ok(()), "it runs");
        r.charge("d-a", 10_000);
        assert_eq!(
            r.admit("d-a", rates, 10.0, true),
            Err(6),
            "a burst of 4000, 6000 bytes of debt at 1000 a second"
        );
        assert_eq!(r.admit("d-a", rates, 10.0, false), Ok(()), "a listing");
        assert_eq!(r.admit("d-b", rates, 10.0, true), Ok(()), "another");
        assert_eq!(r.admit("d-a", rates, 16.0, true), Ok(()), "paid off");
        r.charge("d-a", 3000);
        assert_eq!(r.admit("d-a", rates, 16.0, true), Err(3));
        assert_eq!(r.admit("d-a", rates, 19.0, true), Ok(()));
    }

    /// A body is charged piece by piece as it passes, in either direction.
    #[tokio::test]
    async fn a_metered_body_charges_its_bucket_as_it_passes() {
        use futures::StreamExt;
        let bucket = "d-metered";
        let limit = Rates {
            requests: 1000,
            bytes: 1000,
        };
        let now = mono_now();
        assert_eq!(rates().admit(bucket, limit, now, true), Ok(()));
        let pieces = vec![
            Ok::<_, std::io::Error>(bytes::Bytes::from(vec![0u8; 3000])),
            Ok(bytes::Bytes::from(vec![0u8; 3000])),
        ];
        let mut body = metered(futures::stream::iter(pieces), Some(Meter::new(bucket)));
        while body.next().await.is_some() {}
        assert!(
            rates().admit(bucket, limit, now, true).is_err(),
            "6000 bytes passed a burst of 4000"
        );
        let mut free = metered(
            futures::stream::iter(vec![Ok::<_, std::io::Error>(bytes::Bytes::new())]),
            None,
        );
        while free.next().await.is_some() {}
    }

    /// The node's write slots were one queue: one drive's uploads could hold every one of them
    /// and the others' waited 30 s and were told to slow down (M23). A bucket holds its share.
    #[tokio::test]
    async fn one_bucket_holds_at_most_its_share_of_the_write_slots_and_another_still_gets_one() {
        assert_eq!(bucket_write_slots(8), 4);
        assert_eq!(bucket_write_slots(12), 4);
        assert_eq!(bucket_write_slots(256), 64);
        assert_eq!(bucket_write_slots(3), 3, "never more than the node has");
        let w = WriteSlots::new(8);
        let mut a = Vec::new();
        for _ in 0..4 {
            a.push(w.acquire("d-a").await.expect("its share"));
        }
        let short = std::time::Duration::from_millis(50);
        assert!(
            tokio::time::timeout(short, w.acquire("d-a")).await.is_err(),
            "a fifth upload of one drive waits"
        );
        let b = tokio::time::timeout(short, w.acquire("d-b")).await;
        assert!(matches!(b, Ok(Some(_))), "another drive's does not");
        drop(a.pop());
        let again = tokio::time::timeout(short, w.acquire("d-a")).await;
        assert!(
            matches!(again, Ok(Some(_))),
            "a finished one frees its share"
        );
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
