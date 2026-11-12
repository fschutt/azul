//! Units as types (ARCH27 RF8, class K8): a count of bytes, chunks and parts, a span of seconds,
//! milliseconds or days, a point in Unix time on a named clock, and a transfer rate.
//!
//! Each value is made by a function that names its unit (`ByteSize::gib(5)` is 5 GiB,
//! `ByteSize::gb(5)` is 5 GB), its arithmetic saturates or is checked and never wraps, and it
//! leaves its type only through a named conversion. A cap counted in one unit and enforced in
//! another (bytes against parts, rows against bytes), seconds read as milliseconds, and two
//! clocks in one comparison were the class's bugs; these types make each one a compile error.
//!
//! The byte count is [`ByteSize`], not `Bytes`: `bytes::Bytes`, the buffer type, is used in 43
//! files of the node and azctl, among them every module whose sizes this types, and a buffer and
//! a count under one name would read alike.

use std::marker::PhantomData;
use std::time::Duration;

use serde::{Deserialize, Serialize};

// ---- sizes --------------------------------------------------------------------------------------

/// A count of bytes.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ByteSize(u64);

const KIB: u64 = 1 << 10;
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;
const PIB: u64 = 1 << 50;
const KB: u64 = 1_000;
const MB: u64 = 1_000_000;
const GB: u64 = 1_000_000_000;
const TB: u64 = 1_000_000_000_000;
const PB: u64 = 1_000_000_000_000_000;

impl ByteSize {
    pub const ZERO: ByteSize = ByteSize(0);
    pub const MAX: ByteSize = ByteSize(u64::MAX);

    /// `n` bytes.
    #[must_use]
    pub const fn new(n: u64) -> ByteSize {
        ByteSize(n)
    }
    /// `n` KiB (1024 bytes each); saturating.
    #[must_use]
    pub const fn kib(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(KIB))
    }
    /// `n` MiB (1024² bytes each); saturating.
    #[must_use]
    pub const fn mib(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(MIB))
    }
    /// `n` GiB (1024³ bytes each); saturating.
    #[must_use]
    pub const fn gib(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(GIB))
    }
    /// `n` TiB (1024⁴ bytes each); saturating.
    #[must_use]
    pub const fn tib(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(TIB))
    }
    /// `n` kB (1000 bytes each); saturating.
    #[must_use]
    pub const fn kb(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(KB))
    }
    /// `n` MB (10⁶ bytes each); saturating.
    #[must_use]
    pub const fn mb(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(MB))
    }
    /// `n` GB (10⁹ bytes each); saturating.
    #[must_use]
    pub const fn gb(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(GB))
    }
    /// `n` TB (10¹² bytes each); saturating.
    #[must_use]
    pub const fn tb(n: u64) -> ByteSize {
        ByteSize(n.saturating_mul(TB))
    }

    /// The number of bytes.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
    /// The length of a buffer.
    #[must_use]
    pub fn of_len(len: usize) -> ByteSize {
        ByteSize(u64::try_from(len).unwrap_or(u64::MAX))
    }
    /// As a buffer length; `usize::MAX` where it does not fit (a 32-bit target).
    #[must_use]
    pub const fn to_usize(self) -> usize {
        if self.0 > usize::MAX as u64 {
            usize::MAX
        } else {
            self.0 as usize
        }
    }
    /// As an SQL integer; `i64::MAX` past it.
    #[must_use]
    pub const fn to_i64(self) -> i64 {
        if self.0 > i64::MAX as u64 {
            i64::MAX
        } else {
            self.0 as i64
        }
    }
    /// An SQL integer as a size; none for a negative one.
    #[must_use]
    pub fn from_i64(n: i64) -> Option<ByteSize> {
        u64::try_from(n).ok().map(ByteSize)
    }

    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }
    #[must_use]
    pub const fn saturating_add(self, other: ByteSize) -> ByteSize {
        ByteSize(self.0.saturating_add(other.0))
    }
    #[must_use]
    pub const fn saturating_sub(self, other: ByteSize) -> ByteSize {
        ByteSize(self.0.saturating_sub(other.0))
    }
    #[must_use]
    pub const fn checked_add(self, other: ByteSize) -> Option<ByteSize> {
        match self.0.checked_add(other.0) {
            Some(n) => Some(ByteSize(n)),
            None => None,
        }
    }
    #[must_use]
    pub const fn checked_sub(self, other: ByteSize) -> Option<ByteSize> {
        match self.0.checked_sub(other.0) {
            Some(n) => Some(ByteSize(n)),
            None => None,
        }
    }
    /// `n` of this size; saturating.
    #[must_use]
    pub const fn saturating_mul(self, n: u64) -> ByteSize {
        ByteSize(self.0.saturating_mul(n))
    }
    #[must_use]
    pub const fn checked_mul(self, n: u64) -> Option<ByteSize> {
        match self.0.checked_mul(n) {
            Some(n) => Some(ByteSize(n)),
            None => None,
        }
    }
    #[must_use]
    pub const fn min(self, other: ByteSize) -> ByteSize {
        if self.0 <= other.0 {
            self
        } else {
            other
        }
    }
    #[must_use]
    pub const fn max(self, other: ByteSize) -> ByteSize {
        if self.0 >= other.0 {
            self
        } else {
            other
        }
    }

    /// How many pieces of `piece` bytes hold this size, the last one short: `ceil(self /
    /// piece)`. A piece of 0 bytes counts as 1 byte, so the answer is never a division by zero.
    #[must_use]
    pub const fn pieces(self, piece: ByteSize) -> u64 {
        let p = if piece.0 == 0 { 1 } else { piece.0 };
        self.0.div_ceil(p)
    }

    /// `self` rounded up to a multiple of `step` (0: as it is); saturating.
    #[must_use]
    pub const fn round_up_to(self, step: ByteSize) -> ByteSize {
        if step.0 == 0 {
            return self;
        }
        ByteSize(self.pieces(step).saturating_mul(step.0))
    }

    /// `5.0 GiB`, `512 B`: powers of 1024, one decimal.
    #[must_use]
    pub fn iec(self) -> String {
        human(
            self.0,
            1024,
            &["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"],
        )
    }

    /// `5.0 GB`, `512 B`: powers of 1000, one decimal.
    #[must_use]
    pub fn si(self) -> String {
        human(self.0, 1000, &["B", "kB", "MB", "GB", "TB", "PB", "EB"])
    }

    /// A size as an operator writes it: digits with at most one decimal point, an optional space
    /// and a unit, any case: `B` (or none), `KB` `MB` `GB` `TB` `PB` (powers of 1000), `KiB` `MiB`
    /// `GiB` `TiB` `PiB` (powers of 1024). A fraction of a byte is dropped. Exact integer
    /// arithmetic: no float, so `inf`, `NaN`, `1e3`, a sign or a size past `u64` are refused,
    /// never read as some other number (K8 PATTERN `parse_size`).
    ///
    /// # Errors
    ///
    /// Anything else, said in plain words.
    pub fn parse(text: &str) -> Result<ByteSize, String> {
        let t = text.trim();
        let end = t
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(t.len());
        let (num, unit) = t.split_at(end);
        let unit = unit.trim();
        let mult = match unit.to_ascii_uppercase().as_str() {
            "" | "B" => 1,
            "KB" => KB,
            "MB" => MB,
            "GB" => GB,
            "TB" => TB,
            "PB" => PB,
            "KIB" => KIB,
            "MIB" => MIB,
            "GIB" => GIB,
            "TIB" => TIB,
            "PIB" => PIB,
            _ => {
                return Err(format!(
                    "{text:?}: unknown size unit {unit:?} (B, KB, MB, GB, TB, PB or KiB, MiB, GiB, TiB, PiB)"
                ))
            }
        };
        let (whole, frac) = num.split_once('.').unwrap_or((num, ""));
        if whole.is_empty() && frac.is_empty() {
            return Err(format!("{text:?}: no number"));
        }
        if frac.contains('.') || frac.len() > 18 {
            return Err(format!("{text:?}: not a number"));
        }
        let too_big = || format!("{text:?} is more bytes than this program counts");
        let whole: u128 = if whole.is_empty() {
            0
        } else {
            whole.parse().map_err(|_| too_big())?
        };
        let mut n = whole.checked_mul(u128::from(mult)).ok_or_else(too_big)?;
        if !frac.is_empty() {
            let digits: u128 = frac
                .parse()
                .map_err(|_| format!("{text:?}: not a number"))?;
            let scale = 10u128.pow(u32::try_from(frac.len()).unwrap_or(18));
            n = n
                .checked_add(digits.saturating_mul(u128::from(mult)) / scale)
                .ok_or_else(too_big)?;
        }
        u64::try_from(n).map(ByteSize).map_err(|_| too_big())
    }
}

impl std::iter::Sum for ByteSize {
    /// Saturating: a sum past `u64` stays at its top.
    fn sum<I: Iterator<Item = ByteSize>>(iter: I) -> ByteSize {
        iter.fold(ByteSize::ZERO, ByteSize::saturating_add)
    }
}

fn human(n: u64, base: u64, units: &[&str]) -> String {
    let mut scaled = n;
    let mut i = 0usize;
    while scaled >= base && i + 1 < units.len() {
        scaled /= base;
        i += 1;
    }
    let unit = units.get(i).copied().unwrap_or("B");
    if i == 0 {
        return format!("{n} {unit}");
    }
    // one decimal, rounded down, in integers: n / base^i
    let div = base.saturating_pow(u32::try_from(i).unwrap_or(0));
    let tenths = (u128::from(n) * 10 / u128::from(div)) as u64;
    format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

/// A count of chunks (or of chunk ids): what a session, a sidecar or a GC page holds.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ChunkCount(u64);

impl ChunkCount {
    #[must_use]
    pub const fn new(n: u64) -> ChunkCount {
        ChunkCount(n)
    }
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
    /// The chunks `size` is cut into at `chunk` bytes each, the last one short; at least one
    /// (an empty object is one empty chunk).
    #[must_use]
    pub const fn of(size: ByteSize, chunk: ByteSize) -> ChunkCount {
        let n = size.pieces(chunk);
        ChunkCount(if n == 0 { 1 } else { n })
    }
    /// The most chunks an object of up to `size` bytes, sent in up to `parts` multipart parts,
    /// is cut into: each part ends in its own short chunk, so `ceil(size / chunk) + parts`.
    #[must_use]
    pub const fn most_in(size: ByteSize, chunk: ByteSize, parts: u32) -> ChunkCount {
        ChunkCount(size.pieces(chunk).saturating_add(parts as u64))
    }
    #[must_use]
    pub fn to_usize(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
    #[must_use]
    pub const fn saturating_add(self, other: ChunkCount) -> ChunkCount {
        ChunkCount(self.0.saturating_add(other.0))
    }
}

/// How an object is cut into multipart parts: every part `part` bytes, the last one shorter,
/// `parts` of them. The part size is picked from the object's size so the count never passes
/// the most parts an upload takes (S3: 10,000); a part size counted in bytes and a limit
/// enforced in parts was K8-4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartPlan {
    pub part: ByteSize,
    pub parts: u32,
    pub size: ByteSize,
}

impl PartPlan {
    /// The plan for `size` bytes: parts of `preferred` bytes when that keeps to `max_parts`,
    /// else the smallest multiple of `step` that does. None when even parts of `max_part` bytes
    /// cannot (`size` over `max_parts` × `max_part`). An empty object is one empty part.
    #[must_use]
    pub fn for_size(
        size: ByteSize,
        preferred: ByteSize,
        step: ByteSize,
        max_part: ByteSize,
        max_parts: u32,
    ) -> Option<PartPlan> {
        let max_parts = max_parts.max(1);
        let floor = ByteSize::new(size.pieces(ByteSize::new(u64::from(max_parts))));
        let part = preferred.max(floor.round_up_to(step)).max(ByteSize::new(1));
        let part = if part > max_part && floor <= max_part {
            max_part
        } else {
            part
        };
        if part > max_part {
            return None;
        }
        let parts = u32::try_from(size.pieces(part).max(1)).ok()?;
        (parts <= max_parts).then_some(PartPlan { part, parts, size })
    }

    /// The plan for an S3 multipart upload of `size` bytes: parts of `preferred` bytes when that
    /// keeps to [`crate::raft::MAX_PARTS`], else larger ones in whole MiB, never past
    /// [`crate::raft::MAX_PUT_SIZE`] (S3's largest part, 5 GiB). None past
    /// [`crate::raft::MAX_OBJECT_SIZE`].
    #[must_use]
    pub fn s3(size: ByteSize, preferred: ByteSize) -> Option<PartPlan> {
        if size > crate::raft::MAX_OBJECT_SIZE {
            return None;
        }
        let preferred = preferred.max(crate::raft::MIN_PART_SIZE);
        PartPlan::for_size(
            size,
            preferred,
            ByteSize::mib(1),
            crate::raft::MAX_PUT_SIZE,
            crate::raft::MAX_PARTS,
        )
    }

    /// Part `i`'s (from 0) first byte and length; none past the last part.
    #[must_use]
    pub fn range(&self, i: u32) -> Option<(ByteSize, ByteSize)> {
        if i >= self.parts {
            return None;
        }
        let start = self.part.saturating_mul(u64::from(i));
        let len = self.size.saturating_sub(start).min(self.part);
        Some((start, len))
    }
}

/// How fast bytes move: bytes per second, never 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Throughput(u64);

impl Throughput {
    /// `n` bytes per second (0 counts as 1).
    #[must_use]
    pub const fn bytes_per_sec(n: u64) -> Throughput {
        Throughput(if n == 0 { 1 } else { n })
    }
    /// `n` KiB/s.
    #[must_use]
    pub const fn kib_per_sec(n: u64) -> Throughput {
        Throughput::bytes_per_sec(n.saturating_mul(KIB))
    }
    /// `n` MB/s (10⁶ bytes per second).
    #[must_use]
    pub const fn mb_per_sec(n: u64) -> Throughput {
        Throughput::bytes_per_sec(n.saturating_mul(MB))
    }
    /// `n` Mbit/s (125,000 bytes per second): a link as its provider sells it.
    #[must_use]
    pub const fn mbit_per_sec(n: u64) -> Throughput {
        Throughput::bytes_per_sec(n.saturating_mul(125_000))
    }
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
    /// This rate shared by `n` transfers at once (0 counts as 1).
    #[must_use]
    pub const fn shared_by(self, n: u64) -> Throughput {
        let n = if n == 0 { 1 } else { n };
        Throughput::bytes_per_sec(self.0 / n)
    }
    /// The time `size` takes at this rate, rounded up to the second.
    #[must_use]
    pub const fn time_for(self, size: ByteSize) -> Secs {
        Secs(size.get().div_ceil(self.0))
    }
}

/// The time limit of a transfer of `size` bytes at no less than `rate`, plus `slack` for the
/// round trips around it (K8-3, K8-15): a limit counted from the size, never one fixed number
/// of seconds for a size that varies.
#[must_use]
pub const fn deadline_for(size: ByteSize, rate: Throughput, slack: Secs) -> Secs {
    rate.time_for(size).saturating_add(slack)
}

// ---- spans --------------------------------------------------------------------------------------

/// A span of whole seconds.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Secs(u64);

impl Secs {
    pub const ZERO: Secs = Secs(0);

    #[must_use]
    pub const fn new(n: u64) -> Secs {
        Secs(n)
    }
    #[must_use]
    pub const fn mins(n: u64) -> Secs {
        Secs(n.saturating_mul(60))
    }
    #[must_use]
    pub const fn hours(n: u64) -> Secs {
        Secs(n.saturating_mul(3600))
    }
    /// A signed count of seconds (an SQL column, a config value); none for a negative one.
    #[must_use]
    pub fn from_i64(n: i64) -> Option<Secs> {
        u64::try_from(n).ok().map(Secs)
    }
    /// A `Duration`'s whole seconds.
    #[must_use]
    pub const fn from_duration(d: Duration) -> Secs {
        Secs(d.as_secs())
    }
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
    /// As a signed count of seconds (unix arithmetic, SQL); `i64::MAX` past it.
    #[must_use]
    pub const fn to_i64(self) -> i64 {
        if self.0 > i64::MAX as u64 {
            i64::MAX
        } else {
            self.0 as i64
        }
    }
    #[must_use]
    pub const fn to_duration(self) -> Duration {
        Duration::from_secs(self.0)
    }
    #[must_use]
    pub const fn to_millis(self) -> Millis {
        Millis(self.0.saturating_mul(1000))
    }
    #[must_use]
    pub const fn saturating_add(self, other: Secs) -> Secs {
        Secs(self.0.saturating_add(other.0))
    }
    #[must_use]
    pub const fn saturating_sub(self, other: Secs) -> Secs {
        Secs(self.0.saturating_sub(other.0))
    }
    #[must_use]
    pub const fn saturating_mul(self, n: u64) -> Secs {
        Secs(self.0.saturating_mul(n))
    }
    #[must_use]
    pub const fn checked_mul(self, n: u64) -> Option<Secs> {
        match self.0.checked_mul(n) {
            Some(s) => Some(Secs(s)),
            None => None,
        }
    }
}

/// A span of whole milliseconds.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Millis(u64);

impl Millis {
    pub const ZERO: Millis = Millis(0);

    #[must_use]
    pub const fn new(n: u64) -> Millis {
        Millis(n)
    }
    /// A `Duration`'s whole milliseconds; `u64::MAX` past them.
    #[must_use]
    pub const fn from_duration(d: Duration) -> Millis {
        let ms = d.as_millis();
        Millis(if ms > u64::MAX as u128 {
            u64::MAX
        } else {
            ms as u64
        })
    }
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
    #[must_use]
    pub const fn to_duration(self) -> Duration {
        Duration::from_millis(self.0)
    }
    /// The whole seconds in it, the rest dropped.
    #[must_use]
    pub const fn whole_secs(self) -> Secs {
        Secs(self.0 / 1000)
    }
    #[must_use]
    pub const fn saturating_add(self, other: Millis) -> Millis {
        Millis(self.0.saturating_add(other.0))
    }
    #[must_use]
    pub const fn saturating_sub(self, other: Millis) -> Millis {
        Millis(self.0.saturating_sub(other.0))
    }
}

/// A count of days: a retention, a keep window, a grace. Operator input comes in as a signed
/// integer and is checked once into this ([`Days::from_i64`]); its seconds cannot overflow
/// (u32 days × 86,400 fits u64), where `days * 86_400` on a supplied i64 wrapped (K8-6 and the
/// K8 PATTERN).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Days(u32);

impl Days {
    /// The longest span this counts in days: 100 years. Anything longer is an input error, not a
    /// window (a window of `i64::MAX` days wrapped into the past and purged everything).
    pub const MAX: Days = Days(36_525);

    #[must_use]
    pub const fn new(n: u32) -> Days {
        Days(n)
    }
    /// A supplied count of days; none for a negative one or one over [`Days::MAX`].
    #[must_use]
    pub fn from_i64(n: i64) -> Option<Days> {
        u32::try_from(n)
            .ok()
            .filter(|d| *d <= Days::MAX.0)
            .map(Days)
    }
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
    /// The count of days as a signed number (day arithmetic, SQL).
    #[must_use]
    pub const fn to_i64(self) -> i64 {
        self.0 as i64
    }
    /// Its seconds (86,400 a day).
    #[must_use]
    pub const fn secs(self) -> Secs {
        Secs(self.0 as u64 * 86_400)
    }
}

// ---- points in time -----------------------------------------------------------------------------

/// Which clock stamped a time. A time read on one clock and judged against another is the
/// class's second bug (K8-5, K8-9): an operator's computer ten minutes ahead dropped every node
/// from the settled gate. [`UnixSecs`] carries its clock, and only two times of one clock
/// subtract.
pub trait Clock: Copy + Eq + Ord + std::hash::Hash + std::fmt::Debug + Default {}

/// Time a storage node stamped (its heartbeat's `reported_at`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeClock;
/// Time the operator's computer stamped (azctl, AzCtl).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OperatorClock;
/// Time a Cloudflare Worker stamped (the token server, the watcher).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorkerClock;
/// Time the control database stamped (`unixepoch()` in its own SQL): the one clock every
/// writer and reader of a row shares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DbClock;
/// A time whose clock the code does not name (yet).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnyClock;

impl Clock for NodeClock {}
impl Clock for OperatorClock {}
impl Clock for WorkerClock {}
impl Clock for DbClock {}
impl Clock for AnyClock {}

/// A point in time: seconds since 1970-01-01 UTC, stamped on clock `C`. Two clocks do not mix:
///
/// ```compile_fail,E0308
/// use azlin_proto::units::{NodeClock, OperatorClock, UnixSecs};
/// let reported = UnixSecs::<NodeClock>::new(1_000);
/// let now = UnixSecs::<OperatorClock>::new(1_600);
/// let _ = now.since(reported); // a node's stamp judged on the operator's clock (K8-5)
/// ```
///
/// The example above must fail for THAT reason (P1-TS2: a `compile_fail` without a code also
/// passes when a name it imports is renamed). This one imports the same names and compiles, so a
/// rename breaks it too, and a stamp crosses clocks only by naming the crossing:
///
/// ```
/// use azlin_proto::units::{DbClock, NodeClock, OperatorClock, Secs, UnixSecs};
/// let received = UnixSecs::<DbClock>::new(1_000);
/// let now = UnixSecs::<DbClock>::new(1_600);
/// assert_eq!(now.since(received), Some(Secs::new(600)));
/// let reported = UnixSecs::<NodeClock>::new(1_000);
/// let operator_now = UnixSecs::<OperatorClock>::new(1_600);
/// assert_eq!(operator_now.on::<NodeClock>().since(reported), Some(Secs::new(600)));
/// ```
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent, bound = "")]
pub struct UnixSecs<C: Clock = AnyClock> {
    secs: i64,
    #[serde(skip)]
    clock: PhantomData<C>,
}

impl<C: Clock> UnixSecs<C> {
    /// `unix` seconds after 1970-01-01 UTC on clock `C`.
    #[must_use]
    pub const fn new(unix: i64) -> UnixSecs<C> {
        UnixSecs {
            secs: unix,
            clock: PhantomData,
        }
    }
    #[must_use]
    pub const fn get(self) -> i64 {
        self.secs
    }
    /// `span` later; saturating.
    #[must_use]
    pub const fn plus(self, span: Secs) -> UnixSecs<C> {
        UnixSecs::new(self.secs.saturating_add(span.to_i64()))
    }
    /// `span` earlier; saturating.
    #[must_use]
    pub const fn minus(self, span: Secs) -> UnixSecs<C> {
        UnixSecs::new(self.secs.saturating_sub(span.to_i64()))
    }
    /// How long after `earlier` this is; none when `earlier` is later (a clock that stepped back,
    /// or a stamp from the future).
    #[must_use]
    pub fn since(self, earlier: UnixSecs<C>) -> Option<Secs> {
        u64::try_from(self.secs.checked_sub(earlier.secs)?)
            .ok()
            .map(Secs)
    }
    /// How far apart two times of one clock are, either way round.
    #[must_use]
    pub const fn distance(self, other: UnixSecs<C>) -> Secs {
        Secs(self.secs.abs_diff(other.secs))
    }
    /// The same instant, its clock named by the caller who knows it. Only for a value read where
    /// the clock is certain (a column only one clock writes).
    ///
    /// DISALLOWED (ARCH30-8): re-stamping a time with another clock on the caller's word is how a time
    /// entered with the wrong clock (EDGE2-1: azctl's cut stamped from the operator's clock while the
    /// registry says the Worker's; MONEY3-6). `iso/clippy.toml` lists `azlin_proto::units::UnixSecs::on`, so
    /// a new call is a `clippy::disallowed_methods` error in every `cargo clippy -D warnings` run; the uses
    /// that stand carry `#[expect(clippy::disallowed_methods, reason = "X-ARCH30-1: ..")]` (a stale one is
    /// an error too, `unfulfilled_lint_expectations`). Stamp a time on the clock that read it instead: a
    /// typed constructor at its source (`UnixSecs::<DbClock>::new` of the decoded column, the heartbeat's
    /// own stamp). No `compile_fail` doctest can show it: rustdoc runs rustc, not clippy, so the call
    /// compiles. The proof is the planted case of `ci-local.sh --lints --self-test` (a
    /// `UnixSecs::<WorkerClock>::new(x).on::<OperatorClock>()` fails with the lint named, passes under
    /// `#[expect]`, and a stale `#[expect]` fails), run against the real `iso/clippy.toml`.
    #[must_use]
    pub const fn on<D: Clock>(self) -> UnixSecs<D> {
        UnixSecs::new(self.secs)
    }
}

#[cfg(test)]
#[path = "tests/units_tests.rs"]
mod tests;
