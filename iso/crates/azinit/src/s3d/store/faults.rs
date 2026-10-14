//! Faults the chaos tests inject into the store. Per disk they model what dying disks do: errors on
//! some sectors or at a rate, latency with a long tail, a disk that gets slower and then dies, a
//! cache flush that lies, torn, misdirected and bit-flipped writes, a disk that fills up or
//! vanishes mid-write, climbing SMART counters and a fake identity for admission. For the whole
//! node there are named crash points on the write path, power cuts and parity corruption in the
//! ingest path. They are set through `POST /admin/fault`, which exists only when test hooks are
//! on. The hooks are always compiled in, so the tests run the code paths production runs; with
//! nothing set, every hook costs one atomic load.
//!
//! A disk's writer and readers do their file I/O through [`Faults::write_at`], [`Faults::sync`]
//! and [`Faults::read_fault`], so the faults act on raw offsets and bytes and do not depend on the
//! needle format. Rate-based faults draw from a generator seeded by the fault, so the same seed
//! and the same sequence of I/Os give the same faults.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

/// The longest wait a latency fault adds to one I/O. The disk threads sleep for it, so an
/// unbounded value would hang a disk for good instead of making it slow.
pub const MAX_DELAY_MS: u64 = 120_000;

/// The SMART attributes the admission and monitoring rules read: 5 reallocated sectors, 187
/// reported uncorrectable, 188 command timeouts, 197 pending sectors, 198 offline uncorrectable
/// and 199 interface CRC errors. The fake source can make each of them climb alone.
pub const WATCHED_SMART_ATTRS: [u8; 6] = [5, 187, 188, 197, 198, 199];

/// The places on the write path where a test can make the node crash, in the order a shard passes
/// them: before its bytes are appended, after the append, after the batch's fdatasync, after its
/// receipt is signed, before the object's commit, after the commit.
pub const CRASH_POINTS: [&str; 6] = [
    "before_append",
    "after_append",
    "after_fsync",
    "after_receipt",
    "before_commit",
    "after_commit",
];

/// A power cut tears at this granularity: a disk writes whole sectors or none.
const SECTOR: u64 = 512;

// The same numbers on Linux and macOS, the two systems nodes run on.
const EIO: i32 = 5;
const ENODEV: i32 = 19;

/// The faults of one disk, as `/admin/fault` takes them and `/admin/status` shows them. Every
/// field is off by default, so a request names only what it wants.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskFault {
    /// Every write fails ([`Faults::write_error`]).
    pub fail_writes: bool,
    /// Every read fails ([`Faults::read_error`]).
    pub fail_reads: bool,
    /// Every write fails with "no space left on device".
    pub enospc: bool,
    /// Each needle read and each write batch waits this long first (a fixed latency; `latency`
    /// adds a distribution on top).
    pub slow_io_ms: Option<u64>,
    /// Flip one bit in the next N reads from this disk ([`Faults::take_bitflip`]).
    pub bitflip_reads: u64,
    /// Pulled while running: every read and write fails with `NotFound`. Also set when the disk
    /// vanishes mid-write.
    pub removed: bool,
    /// Reads that touch bad byte ranges, or a share of all reads, fail with EIO.
    pub read_eio: Option<EioRule>,
    /// The same for writes: nothing of a failed write lands.
    pub write_eio: Option<EioRule>,
    /// The wait before each I/O, drawn from a distribution.
    pub latency: Option<Latency>,
    /// The disk gets slower with every I/O and then dies: every I/O fails with EIO from then on.
    pub slow_then_dead: Option<SlowThenDead>,
    /// fdatasync answers success without syncing. Everything written since the last real sync
    /// is lost at the next power cut ([`Faults::power_cut`]).
    pub lying_fsync: bool,
    /// One write lands only in part.
    pub torn_write: Option<TornWrite>,
    /// Writes land at another offset than asked, and the disk says they worked.
    pub misdirected: Option<Misdirect>,
    /// Flip one bit in the next N writes on their way to the platter: the bytes on disk differ
    /// from the ones the checksum was computed over.
    pub bitflip_writes: u64,
    /// The disk fills after this many more bytes: every write past it fails with ENOSPC.
    pub enospc_after_bytes: Option<u64>,
    /// The disk vanishes (ENODEV) in the middle of the write after this many: half of that write
    /// lands, then every I/O fails as with `removed`.
    pub vanish_after_writes: Option<u64>,
    /// SMART readings that replace the disk's own, with counters that climb.
    pub smart: Option<FakeSmart>,
    /// What admission reads from the disk (model, zones, TRIM), for disks a test wants refused.
    pub identify: Option<FakeIdentify>,
    /// Seeds the generator behind the rate-based faults: the same seed and the same I/Os give
    /// the same faults.
    pub seed: u64,
}

/// Which I/Os of a disk fail with EIO: those touching a range, plus a random share.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EioRule {
    /// Byte ranges `[start, end)` of a volume file that fail, like bad sectors. They stay bad
    /// while the fault is set.
    pub ranges: Vec<(u64, u64)>,
    /// Only the volume file with this name (`v00000001.dat`); none: every file of the disk.
    pub volume: Option<String>,
    /// Besides the ranges, this many I/Os per million fail at random.
    pub per_million: u32,
}

/// The wait before each I/O: `base_ms`, plus up to `jitter_ms` uniformly, plus `spike_ms` for
/// `spike_per_million` of the I/Os (the long tail a disk with weak areas shows).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Latency {
    pub base_ms: u64,
    pub jitter_ms: u64,
    pub spike_per_million: u32,
    pub spike_ms: u64,
}

/// A gradual failure: the n-th I/O waits `start_ms + step_ms * (n / every)`; after `dead_after`
/// I/Os the disk is dead.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlowThenDead {
    pub start_ms: u64,
    pub step_ms: u64,
    pub every: u64,
    pub dead_after: u64,
}

/// The write after `after_writes` writes lands only in part: `keep_bytes` of it (a random prefix
/// when none) and then the write fails with EIO, or the node crashes right there (`crash`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TornWrite {
    pub after_writes: u64,
    pub keep_bytes: Option<u64>,
    pub crash: bool,
}

/// Every `every`-th write lands `shift_bytes` away from where it was asked to go.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Misdirect {
    pub every: u64,
    pub shift_bytes: i64,
}

/// A SMART source for a disk that has none, or whose counters a test wants to climb. Attribute
/// values are raw values by attribute id; an attribute named in neither map is not reported.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FakeSmart {
    /// The disk's own verdict (SMART RETURN STATUS).
    pub healthy: bool,
    pub temp_c: i64,
    pub power_on_hours: i64,
    /// The raw values at the first reading.
    pub start: BTreeMap<u8, i64>,
    /// Added to an attribute at every reading after the first.
    pub step: BTreeMap<u8, i64>,
}

/// One reading of the fake SMART source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SmartReading {
    pub healthy: bool,
    pub temp_c: Option<i64>,
    pub power_on_hours: Option<i64>,
    /// Raw values by attribute id.
    pub attrs: BTreeMap<u8, i64>,
}

impl SmartReading {
    pub fn attr(&self, id: u8) -> Option<i64> {
        self.attrs.get(&id).copied()
    }

    /// The reading as the node's hardware report carries it (every watched attribute).
    pub fn to_summary(&self) -> azlin_proto::inventory::SmartSummary {
        let raw = |id: u8| self.attr(id).and_then(|v| u64::try_from(v).ok());
        azlin_proto::inventory::SmartSummary {
            readable: true,
            passed: Some(self.healthy),
            reallocated: raw(5),
            pending: raw(197),
            uncorrectable: raw(187),
            offline_uncorrectable: raw(198),
            command_timeouts: raw(188),
            crc_errors: raw(199),
            temp_c: self.temp_c,
            power_on_hours: self.power_on_hours.and_then(|v| u64::try_from(v).ok()),
        }
    }

    /// The fields the hourly `disk_health` row reports today.
    pub fn to_basic(&self) -> crate::s3d::repair::Smart {
        crate::s3d::repair::Smart {
            healthy: self.healthy,
            reallocated: self.attr(5),
            pending: self.attr(197),
            temp_c: self.temp_c,
            power_on_hours: self.power_on_hours,
            io_errors: self.attr(199),
        }
    }
}

/// What a disk tells admission about itself (ATA IDENTIFY and sysfs).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FakeIdentify {
    pub model: String,
    pub serial: String,
    /// `/sys/block/<d>/queue/zoned`: `none`, `host-aware` or `host-managed`.
    pub zoned: String,
    pub rotational: bool,
    /// IDENTIFY word 169: on a rotational disk almost always drive-managed SMR.
    pub trim: bool,
}

/// An armed crash point: the node dies the `after + 1`-th time the write path reaches `point`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrashArm {
    /// One of [`CRASH_POINTS`].
    pub point: String,
    /// Passes to let through before the crash.
    pub after: u64,
}

/// How [`Faults::power_cut`] cuts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PowerCut {
    /// Keep a random sector-aligned part of each unsynced tail, with its last sector scrambled,
    /// instead of cutting at the last real sync.
    pub torn_tail: bool,
    /// Seeds the torn tails.
    pub seed: u64,
}

/// What a power cut did to one file.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Cut {
    pub path: PathBuf,
    /// The file's length at its last real sync.
    pub synced: u64,
    /// Its length before the cut.
    pub was: u64,
    /// Its length after the cut.
    pub now: u64,
    /// The cut failed: the file was not changed (or only in part).
    pub error: Option<String>,
}

/// One disk's faults and the counters they need.
#[derive(Debug, Clone, Default)]
struct Live {
    /// What `/admin/fault` set; the counts in it go down as faults are used up.
    fault: DiskFault,
    /// The state of the generator behind the rate-based faults, seeded from `fault.seed`.
    rng: u64,
    /// Writes through [`Faults::write_at`] since the fault was set: torn, misdirected and
    /// vanishing writes count with it.
    writes: u64,
    /// I/Os whose delay was asked for since the fault was set (once per write batch and once
    /// per read): the clock of `slow_then_dead`.
    ios: u64,
    /// Bytes written since the fault was set, for `enospc_after_bytes`.
    bytes: u64,
    /// The disk died (`slow_then_dead` ran out, or a crash in a test): every I/O fails with EIO.
    dead: bool,
    /// Readings of the fake SMART source so far: its counters climb with each.
    smart_reads: i64,
}

/// What one write does on a faulty disk.
#[derive(Debug)]
enum WritePlan {
    Normal,
    Fail(io::Error),
    Torn { keep: usize, crash: bool },
    Misdirect { to: u64 },
    Flip { bit: u64 },
    Vanish { keep: usize },
}

/// splitmix64: small, fast and good enough to spread faults; seeded, so runs repeat.
fn next_random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Live {
    fn new(fault: DiskFault) -> Live {
        Live {
            rng: fault.seed,
            fault,
            ..Default::default()
        }
    }

    fn next(&mut self) -> u64 {
        next_random(&mut self.rng)
    }

    fn roll(&mut self, per_million: u32) -> bool {
        per_million > 0 && self.next() % 1_000_000 < u64::from(per_million)
    }

    /// The wait before the next I/O; none for a dead disk (its I/O fails instead).
    fn delay(&mut self) -> Option<Duration> {
        if self.dead || self.fault.removed {
            return None;
        }
        self.ios = self.ios.saturating_add(1);
        let mut ms = self.fault.slow_io_ms.unwrap_or(0);
        if let Some(l) = self.fault.latency.clone() {
            ms = ms.saturating_add(l.base_ms);
            if l.jitter_ms > 0 {
                ms = ms.saturating_add(self.next() % l.jitter_ms.saturating_add(1));
            }
            if self.roll(l.spike_per_million) {
                ms = ms.saturating_add(l.spike_ms);
            }
        }
        if let Some(s) = self.fault.slow_then_dead.clone() {
            if self.ios > s.dead_after {
                self.dead = true;
                return None;
            }
            let steps = self.ios / s.every.max(1);
            ms = ms
                .saturating_add(s.start_ms)
                .saturating_add(s.step_ms.saturating_mul(steps));
        }
        (ms > 0).then(|| Duration::from_millis(ms.min(MAX_DELAY_MS)))
    }

    fn plan_write(&mut self, path: &Path, offset: u64, len: usize) -> WritePlan {
        if self.fault.removed {
            return WritePlan::Fail(removed_error());
        }
        if self.dead {
            return WritePlan::Fail(eio());
        }
        self.writes = self.writes.saturating_add(1);
        let n = self.writes;
        let len64 = len as u64;
        if let Some(budget) = self.fault.enospc_after_bytes {
            if self.bytes.saturating_add(len64) > budget {
                return WritePlan::Fail(enospc());
            }
        }
        if let Some(rule) = self.fault.write_eio.clone() {
            if rule.hits(path, offset, len64) || self.roll(rule.per_million) {
                return WritePlan::Fail(eio());
            }
        }
        self.bytes = self.bytes.saturating_add(len64);
        if let Some(after) = self.fault.vanish_after_writes {
            if n > after {
                self.fault.removed = true;
                return WritePlan::Vanish { keep: len / 2 };
            }
        }
        if let Some(t) = self.fault.torn_write.clone() {
            if n == t.after_writes.saturating_add(1) {
                let keep = match t.keep_bytes {
                    Some(k) => usize::try_from(k).unwrap_or(usize::MAX).min(len),
                    None => usize::try_from(self.next() % len64.max(1)).unwrap_or(0),
                };
                return WritePlan::Torn {
                    keep,
                    crash: t.crash,
                };
            }
        }
        if let Some(m) = self.fault.misdirected.clone() {
            if m.every > 0 && n % m.every == 0 {
                return WritePlan::Misdirect {
                    to: offset.saturating_add_signed(m.shift_bytes),
                };
            }
        }
        if self.fault.bitflip_writes > 0 && len > 0 {
            self.fault.bitflip_writes -= 1;
            let bit = self.next() % len64.saturating_mul(8);
            return WritePlan::Flip { bit };
        }
        WritePlan::Normal
    }
}

impl EioRule {
    /// Whether an I/O of `len` bytes at `offset` of the file at `path` touches a bad range.
    fn hits(&self, path: &Path, offset: u64, len: u64) -> bool {
        if let Some(v) = &self.volume {
            let name = path.file_name().and_then(|n| n.to_str());
            if name != Some(v.as_str()) {
                return false;
            }
        }
        let end = offset.saturating_add(len.max(1));
        self.ranges.iter().any(|(a, b)| offset < *b && *a < end)
    }
}

fn eio() -> io::Error {
    io::Error::from_raw_os_error(EIO)
}

fn removed_error() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "disk removed (fault)")
}

fn enospc() -> io::Error {
    io::Error::new(
        io::ErrorKind::StorageFull,
        "no space left on device (fault)",
    )
}

fn power_off_error() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "the power is cut (fault)")
}

/// Writes all of `buf` at `offset` of `file`, whatever its cursor.
#[cfg(unix)]
pub fn write_all_at(file: &File, offset: u64, buf: &[u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.write_all_at(buf, offset)
}

/// Writes all of `buf` at `offset` of `file` (moves the cursor).
#[cfg(not(unix))]
pub fn write_all_at(file: &File, offset: u64, buf: &[u8]) -> io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = file;
    f.seek(SeekFrom::Start(offset))?;
    f.write_all(buf)
}

#[derive(Default)]
pub struct Faults {
    /// The faults per disk label, with the counters they need.
    disks: RwLock<HashMap<String, Live>>,
    /// Every piece write of the node is refused, as with read-only disks; the disks themselves
    /// stay healthy ([`Faults::refused_write`]). Set by `/admin/fault`, used by the chaos
    /// scenario `node-refuses-writes`.
    pub refuse_writes: AtomicBool,
    /// Something is set: a disk fault, a crash point, tracking or a power cut. The hooks look
    /// further only then, so a node without faults pays one atomic load per I/O. It is cleared
    /// only by [`Faults::clear`].
    any: AtomicBool,
    /// Writes since the last real sync are recorded on every disk, not only on lying ones, so a
    /// power cut can take the writes that were never synced ([`Faults::set_track_unsynced`]).
    track: AtomicBool,
    /// Per file written since its last real sync: the file's length at that sync, which is what
    /// survives a power cut. Volume files are append-only, so that length is all a cut needs.
    unsynced: Mutex<HashMap<PathBuf, u64>>,
    /// The armed crash point, if any ([`Faults::crash_point`]).
    crash_at: Mutex<Option<CrashArm>>,
    /// A crash ends the process, as a node under test should. Off, a crash fails the I/O and
    /// kills the disk instead, so a unit test sees what was on disk at that moment.
    /// `/admin/fault` turns it on when it arms anything that crashes.
    pub abort_on_crash: AtomicBool,
    /// The power is gone: every I/O fails. Set by [`Faults::power_cut`] before it cuts, so no
    /// write lands after the cut.
    powered_off: AtomicBool,
    /// The next status loop reports SMART now instead of at the hourly mark, so a test sees the
    /// fake counters climb in seconds ([`Faults::take_smart_report`]).
    pub smart_report_due: AtomicBool,
    /// The ingest path corrupts one parity shard of this many more chunks before hashing it, as
    /// a buggy writer would: the shard is self-consistent and only the chunk's BLAKE3 after a
    /// decode shows the error ([`Faults::take_corrupt_parity`]).
    pub corrupt_parity: AtomicU64,
}

impl Faults {
    pub fn set(&self, disk: &str, f: DiskFault) {
        self.disks
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(disk.to_string(), Live::new(f));
        self.any.store(true, Ordering::SeqCst);
    }

    /// A healthy node again: every disk fault, crash point, tracking and power cut is gone.
    pub fn clear(&self) {
        self.disks
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.unsynced
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        *self.crash_at.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.refuse_writes.store(false, Ordering::Relaxed);
        self.track.store(false, Ordering::SeqCst);
        self.powered_off.store(false, Ordering::SeqCst);
        self.abort_on_crash.store(false, Ordering::SeqCst);
        self.smart_report_due.store(false, Ordering::Relaxed);
        self.corrupt_parity.store(0, Ordering::Relaxed);
        self.any.store(false, Ordering::SeqCst);
    }

    pub fn snapshot(&self) -> HashMap<String, DiskFault> {
        self.disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(k, l)| (k.clone(), l.fault.clone()))
            .collect()
    }

    /// The faults with their counters, for `/admin/status`.
    pub fn status(&self) -> serde_json::Value {
        let mut disks = serde_json::Map::new();
        for (label, l) in self.disks.read().unwrap_or_else(|p| p.into_inner()).iter() {
            disks.insert(
                label.clone(),
                json!({"fault": l.fault, "writes": l.writes, "ios": l.ios, "bytes": l.bytes, "dead": l.dead}),
            );
        }
        let crash_at = self
            .crash_at
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let unsynced = self
            .unsynced
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len();
        json!({
            "disks": disks,
            "crash_at": crash_at,
            "track_unsynced": self.track.load(Ordering::Relaxed),
            "unsynced_files": unsynced,
            "refuse_writes": self.refuse_writes.load(Ordering::Relaxed),
            "corrupt_parity": self.corrupt_parity.load(Ordering::Relaxed),
            "abort_on_crash": self.abort_on_crash.load(Ordering::Relaxed),
        })
    }

    /// Runs `f` on a disk's live faults; none when the disk has none.
    fn with_disk<T>(&self, disk: &str, f: impl FnOnce(&mut Live) -> T) -> Option<T> {
        if !self.any.load(Ordering::Relaxed) {
            return None;
        }
        let mut disks = self.disks.write().unwrap_or_else(|p| p.into_inner());
        disks.get_mut(disk).map(f)
    }

    /// The wait before the next I/O on `disk`: once per write batch and once per read.
    pub fn io_delay(&self, disk: &str) -> Option<Duration> {
        self.with_disk(disk, Live::delay).flatten()
    }

    /// The error of a piece write while the node refuses every write; none otherwise.
    pub fn refused_write(&self) -> Option<io::Error> {
        self.refuse_writes
            .load(Ordering::Relaxed)
            .then(|| io::Error::other("every write refused (fault)"))
    }

    /// The error every write on `disk` gets right now: removed, dead, full or failing.
    pub fn write_error(&self, disk: &str) -> Option<io::Error> {
        if self.powered_off.load(Ordering::SeqCst) {
            return Some(power_off_error());
        }
        self.with_disk(disk, |l| {
            if l.fault.removed {
                Some(removed_error())
            } else if l.dead {
                Some(eio())
            } else if l.fault.enospc {
                Some(enospc())
            } else if l.fault.fail_writes {
                Some(io::Error::other("write error (fault)"))
            } else {
                None
            }
        })
        .flatten()
    }

    /// The error every read on `disk` gets right now: removed, dead or failing.
    pub fn read_error(&self, disk: &str) -> Option<io::Error> {
        if self.powered_off.load(Ordering::SeqCst) {
            return Some(power_off_error());
        }
        self.with_disk(disk, |l| {
            if l.fault.removed {
                Some(removed_error())
            } else if l.dead {
                Some(eio())
            } else if l.fault.fail_reads {
                Some(io::Error::other("read error (fault)"))
            } else {
                None
            }
        })
        .flatten()
    }

    /// The error a read of `len` bytes at `offset` of the file at `path` on `disk` gets: EIO on
    /// a bad range or by rate, or the disk's own state.
    pub fn read_fault(&self, disk: &str, path: &Path, offset: u64, len: u64) -> Option<io::Error> {
        if !self.any.load(Ordering::Relaxed) {
            return None;
        }
        if self.powered_off.load(Ordering::SeqCst) {
            return Some(power_off_error());
        }
        self.with_disk(disk, |l| {
            if l.fault.removed {
                return Some(removed_error());
            }
            if l.dead {
                return Some(eio());
            }
            let rule = l.fault.read_eio.clone()?;
            (rule.hits(path, offset, len) || l.roll(rule.per_million)).then(eio)
        })
        .flatten()
    }

    /// Whether to corrupt this read; decrements the counter.
    pub fn take_bitflip(&self, disk: &str) -> bool {
        self.with_disk(disk, |l| {
            if l.fault.bitflip_reads > 0 {
                l.fault.bitflip_reads -= 1;
                true
            } else {
                false
            }
        })
        .unwrap_or(false)
    }

    /// Writes `buf` at `offset` of `file` (the file at `path` on `disk`) the way the faulty disk
    /// would: whole, not at all, in part, somewhere else, or with a bit flipped.
    pub fn write_at(
        &self,
        disk: &str,
        path: &Path,
        file: &File,
        offset: u64,
        buf: &[u8],
    ) -> io::Result<()> {
        if !self.any.load(Ordering::Relaxed) {
            return write_all_at(file, offset, buf);
        }
        if self.powered_off.load(Ordering::SeqCst) {
            return Err(power_off_error());
        }
        let (plan, lying) = self
            .with_disk(disk, |l| {
                (l.plan_write(path, offset, buf.len()), l.fault.lying_fsync)
            })
            .unwrap_or((WritePlan::Normal, false));
        let tracked = lying || self.track.load(Ordering::Relaxed);
        if tracked && !matches!(plan, WritePlan::Fail(_)) {
            let at = match &plan {
                WritePlan::Misdirect { to } => (*to).min(offset),
                _ => offset,
            };
            self.unsynced
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry(path.to_path_buf())
                .and_modify(|v| *v = (*v).min(at))
                .or_insert(at);
        }
        match plan {
            WritePlan::Normal => write_all_at(file, offset, buf),
            WritePlan::Fail(e) => Err(e),
            WritePlan::Misdirect { to } => write_all_at(file, to, buf),
            WritePlan::Flip { bit } => {
                let mut copy = buf.to_vec();
                let byte = usize::try_from(bit / 8).unwrap_or(usize::MAX);
                if let Some(b) = copy.get_mut(byte) {
                    *b ^= 1u8 << (bit % 8);
                }
                write_all_at(file, offset, &copy)
            }
            WritePlan::Torn { keep, crash } => {
                write_all_at(file, offset, buf.get(..keep).unwrap_or(buf))?;
                if crash {
                    return Err(
                        self.crash(Some(disk), &format!("torn write on {disk} at {offset}"))
                    );
                }
                Err(eio())
            }
            WritePlan::Vanish { keep } => {
                write_all_at(file, offset, buf.get(..keep).unwrap_or(buf))?;
                Err(io::Error::from_raw_os_error(ENODEV))
            }
        }
    }

    /// fdatasync through the fault layer: a lying disk answers success without syncing.
    pub fn sync(&self, disk: &str, path: &Path, file: &File) -> io::Result<()> {
        if self.any.load(Ordering::Relaxed) {
            if self.powered_off.load(Ordering::SeqCst) {
                return Err(power_off_error());
            }
            let state = self.with_disk(disk, |l| {
                if l.fault.removed {
                    Err(removed_error())
                } else if l.dead {
                    Err(eio())
                } else {
                    Ok(l.fault.lying_fsync)
                }
            });
            if let Some(lying) = state {
                if lying? {
                    return Ok(());
                }
            }
        }
        super::volume::fdatasync(file)?;
        if self.any.load(Ordering::Relaxed) {
            // a real sync made every write to this file durable
            self.unsynced
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(path);
        }
        Ok(())
    }

    /// Records writes since the last real sync on every disk, so [`Faults::power_cut`] can take
    /// what no sync covered. Lying disks are always recorded.
    pub fn set_track_unsynced(&self, on: bool) {
        self.track.store(on, Ordering::SeqCst);
        if on {
            self.any.store(true, Ordering::SeqCst);
        }
    }

    /// Cuts the power: every file loses what was written after its last real sync (with
    /// `torn_tail`, a random sector-aligned part of that tail survives with its last sector
    /// scrambled), and every I/O fails from then on. The caller ends the process right after,
    /// as `/admin/fault` does; a unit test inspects the files instead.
    pub fn power_cut(&self, how: &PowerCut) -> Vec<Cut> {
        self.powered_off.store(true, Ordering::SeqCst);
        self.any.store(true, Ordering::SeqCst);
        let mut files: Vec<(PathBuf, u64)> = self
            .unsynced
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
            .collect();
        // sorted, so the torn tails of one seed are the same on every run
        files.sort();
        let mut rng = how.seed;
        files
            .into_iter()
            .map(|(path, synced)| cut_file(&path, synced, how.torn_tail, &mut rng))
            .collect()
    }

    /// Makes the write path crash at `arm.point` (one of [`CRASH_POINTS`]).
    pub fn arm_crash(&self, arm: CrashArm) -> Result<(), String> {
        if !CRASH_POINTS.contains(&arm.point.as_str()) {
            return Err(format!(
                "unknown crash point {:?}; known: {}",
                arm.point,
                CRASH_POINTS.join(", ")
            ));
        }
        *self.crash_at.lock().unwrap_or_else(|p| p.into_inner()) = Some(arm);
        self.any.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// The write path passes the named point: when it is armed and its count is used up, the
    /// node crashes there (in a unit test: this returns the crash as an error).
    pub fn crash_point(&self, point: &str) -> io::Result<()> {
        if !self.any.load(Ordering::Relaxed) {
            return Ok(());
        }
        let fire = {
            let mut arm = self.crash_at.lock().unwrap_or_else(|p| p.into_inner());
            let fire = match arm.as_mut() {
                Some(a) if a.point == point && a.after > 0 => {
                    a.after -= 1;
                    false
                }
                Some(a) => a.point == point,
                None => false,
            };
            if fire {
                *arm = None;
            }
            fire
        };
        if fire {
            Err(self.crash(None, &format!("crash point {point}")))
        } else {
            Ok(())
        }
    }

    /// Ends the process the way a crash or a power loss would: no destructors, no flushing, no
    /// goodbye to the peers. Only reachable through `/admin/fault`, which exists only with test
    /// hooks. With `abort_on_crash` off (unit tests) the disk dies instead and the I/O fails.
    fn crash(&self, disk: Option<&str>, why: &str) -> io::Error {
        if self.abort_on_crash.load(Ordering::SeqCst) {
            // stderr, not the log: the log ring dies with the process, while a node's stderr
            // goes to its log file, where the chaos harness reads why the node died
            eprintln!("simulated crash: {why}");
            std::process::abort();
        }
        if let Some(d) = disk {
            self.with_disk(d, |l| l.dead = true);
        }
        io::Error::other(format!("simulated crash: {why}"))
    }

    /// The fake SMART reading of `disk`, if a test set one; each call is one reading.
    pub fn smart(&self, disk: &str) -> Option<SmartReading> {
        self.with_disk(disk, |l| {
            let fake = l.fault.smart.clone()?;
            let reads = l.smart_reads;
            l.smart_reads = l.smart_reads.saturating_add(1);
            let ids: BTreeSet<u8> = fake.start.keys().chain(fake.step.keys()).copied().collect();
            let attrs = ids
                .into_iter()
                .map(|id| {
                    let base = fake.start.get(&id).copied().unwrap_or(0);
                    let step = fake.step.get(&id).copied().unwrap_or(0);
                    (id, base.saturating_add(step.saturating_mul(reads)))
                })
                .collect();
            Some(SmartReading {
                healthy: fake.healthy,
                temp_c: Some(fake.temp_c),
                power_on_hours: Some(fake.power_on_hours),
                attrs,
            })
        })
        .flatten()
    }

    /// The fake identity of `disk`, if a test set one.
    pub fn identify(&self, disk: &str) -> Option<FakeIdentify> {
        self.with_disk(disk, |l| l.fault.identify.clone()).flatten()
    }

    /// Whether a test asked for a SMART report now; asking clears it.
    pub fn take_smart_report(&self) -> bool {
        self.smart_report_due.swap(false, Ordering::Relaxed)
    }

    /// Whether the ingest path corrupts a parity shard of the chunk it is coding now; uses one
    /// of the `corrupt_parity` count.
    pub fn take_corrupt_parity(&self) -> bool {
        self.corrupt_parity
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok()
    }
}

/// Cuts one file back to what survives a power cut.
fn cut_file(path: &Path, synced: u64, torn: bool, rng: &mut u64) -> Cut {
    let mut cut = Cut {
        path: path.to_path_buf(),
        synced,
        ..Default::default()
    };
    let mut apply = || -> io::Result<()> {
        let f = OpenOptions::new().read(true).write(true).open(path)?;
        let was = f.metadata()?.len();
        cut.was = was;
        let durable = synced.min(was);
        let mut keep = durable;
        if torn && was > durable {
            let extra = next_random(rng) % (was - durable).saturating_add(1);
            keep = (durable.saturating_add(extra) / SECTOR * SECTOR).max(durable);
        }
        f.set_len(keep)?;
        if torn && keep > durable {
            let n = (keep - durable).min(SECTOR);
            let garbage: Vec<u8> = (0..n).map(|_| next_random(rng) as u8).collect();
            write_all_at(&f, keep - n, &garbage)?;
        }
        cut.now = keep;
        Ok(())
    };
    let applied = apply();
    if let Err(e) = applied {
        cut.error = Some(e.to_string());
    }
    cut
}

#[cfg(test)]
#[path = "faults_tests.rs"]
mod tests;
