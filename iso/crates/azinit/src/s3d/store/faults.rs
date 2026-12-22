//! Faults the chaos tests inject into the store. Per disk they model what dying disks do: errors on
//! some sectors or at a rate, latency with a long tail, a disk that gets slower and then dies, a
//! cache flush that lies, torn, misdirected and bit-flipped writes, a disk that fills up or
//! vanishes mid-write. (A disk's SMART counters and identity are faked through the fake health
//! file `s3d::health` reads in process mode.) For the whole
//! node there are named crash points on the write path, power cuts and parity corruption in the
//! ingest path. They are set through `POST /admin/fault`, which exists only when test hooks are
//! on. The hooks are always compiled in, so the tests run the code paths production runs; with
//! nothing set, every hook costs one atomic load.
//!
//! A disk's writer and readers do their file I/O through [`Faults::write_at`], [`Faults::sync`]
//! and [`Faults::read_fault`], so the faults act on raw offsets and bytes and do not depend on the
//! needle format. Rate-based faults draw from a generator seeded by the fault, so the same seed
//! and the same sequence of I/Os give the same faults.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use azlin_proto::units::{ByteSize, Millis};
use serde::Serialize;

/// The longest wait a latency fault adds to one I/O. The disk threads sleep for it, so an
/// unbounded value would hang a disk for good instead of making it slow.
pub const MAX_DELAY_MS: azlin_proto::units::Millis = azlin_proto::units::Millis::new(120_000);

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
const EMFILE: i32 = 24;

// The faults of one disk and its parts, a crash point and a power cut: the admin documents'
// types (`POST /admin/fault` takes them, `/admin/status` shows them), so the harness and the node
// share them and a field either side does not know is refused.
pub use azlin_proto::admin_doc::{
    CrashArm, CreateFault, DiskError, DiskFault, EioRule, Latency, Misdirect, PowerCut,
    SlowThenDead, TornWrite,
};

/// What a power cut did to one file.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Cut {
    pub path: PathBuf,
    /// The file's length at its last real sync.
    pub synced: azlin_proto::units::ByteSize,
    /// Its length before the cut.
    pub was: azlin_proto::units::ByteSize,
    /// Its length after the cut.
    pub now: azlin_proto::units::ByteSize,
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
    /// Volumes the writer tried to create since the fault was set, for `create_error`.
    creates: u64,
    /// The disk died (`slow_then_dead` ran out, or a crash in a test): every I/O fails with EIO.
    dead: bool,
    /// Reads and writes the fault failed since it was set: a chaos run with a rate of errors
    /// waits for the first before it judges what the fault did.
    failed_reads: u64,
    failed_writes: u64,
    /// I/Os the fault changed since it was set (failed, delayed, flipped, torn, misdirected,
    /// vanished, a sync it lied about): what a scenario proves its fault fired by (ARCH27 RF11).
    hits: u64,
    /// The hits by kind, so a scenario proves the kind it set (ARCH28 RF15 step 4): waits, waits
    /// that carried a latency spike, I/Os answered with an error, and flipped bits.
    delays: u64,
    spikes: u64,
    errors: u64,
    flips: u64,
}

/// Where a tracked write leaves a file's synced length when no sync covers it.
#[derive(Debug, Clone, Copy)]
enum Reach {
    /// It extends the file from `offset`: a cut takes the file back there.
    Append,
    /// It replaces bytes inside the file: a cut takes nothing ([`Faults::rewrite_at`]).
    InPlace,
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
        let mut ms = self.fault.slow_io_ms.map_or(0, Millis::get);
        let mut spiked = false;
        if let Some(l) = self.fault.latency.clone() {
            ms = ms.saturating_add(l.base_ms.get());
            if l.jitter_ms.get() > 0 {
                ms = ms.saturating_add(self.next() % l.jitter_ms.get().saturating_add(1));
            }
            if self.roll(l.spike_per_million) {
                ms = ms.saturating_add(l.spike_ms.get());
                spiked = l.spike_ms.get() > 0;
            }
        }
        if let Some(s) = self.fault.slow_then_dead.clone() {
            if self.ios > s.dead_after {
                self.dead = true;
                return None;
            }
            let steps = self.ios / s.every.max(1);
            ms = ms
                .saturating_add(s.start_ms.get())
                .saturating_add(s.step_ms.get().saturating_mul(steps));
        }
        let wait = (ms > 0).then(|| Duration::from_millis(ms.min(MAX_DELAY_MS.get())));
        if wait.is_some() {
            self.hits = self.hits.saturating_add(1);
            self.delays = self.delays.saturating_add(1);
            if spiked {
                self.spikes = self.spikes.saturating_add(1);
            }
        }
        wait
    }

    /// A read the fault answered with an error.
    fn read_failed(&mut self) {
        self.failed_reads = self.failed_reads.saturating_add(1);
        self.errors = self.errors.saturating_add(1);
        self.hits = self.hits.saturating_add(1);
    }

    /// A write the fault answered with an error.
    fn write_failed(&mut self) {
        self.failed_writes = self.failed_writes.saturating_add(1);
        self.errors = self.errors.saturating_add(1);
        self.hits = self.hits.saturating_add(1);
    }

    /// The error the creation of the next volume gets: `create_error`'s, once its `after_creates`
    /// creations went through. Every attempt counts, whether it fails or not.
    fn plan_create(&mut self) -> Option<io::Error> {
        let rule = self.fault.create_error.clone()?;
        let n = self.creates;
        self.creates = self.creates.saturating_add(1);
        if n < rule.after_creates {
            return None;
        }
        self.write_failed();
        Some(disk_error(rule.error))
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
            if self.bytes.saturating_add(len64) > budget.get() {
                return WritePlan::Fail(enospc());
            }
        }
        if let Some(rule) = self.fault.write_eio.clone() {
            if eio_hits(&rule, path, offset, len64) || self.roll(rule.per_million) {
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
                    Some(k) => k.to_usize().min(len),
                    None => usize::try_from(self.next() % len64.max(1)).unwrap_or(0),
                };
                return WritePlan::Torn {
                    keep,
                    crash: t.crash,
                };
            }
        }
        if let Some(m) = self.fault.misdirected.clone() {
            if m.every > 0 && n.is_multiple_of(m.every) {
                return WritePlan::Misdirect {
                    to: if m.backward {
                        offset.saturating_sub(m.shift_bytes.get())
                    } else {
                        offset.saturating_add(m.shift_bytes.get())
                    },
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

/// Whether an I/O of `len` bytes at `offset` of the file at `path` touches a bad range of `rule`.
fn eio_hits(rule: &EioRule, path: &Path, offset: u64, len: u64) -> bool {
    if let Some(v) = &rule.volume {
        let name = path.file_name().and_then(|n| n.to_str());
        if name != Some(v.as_str()) {
            return false;
        }
    }
    let end = offset.saturating_add(len.max(1));
    rule.ranges.iter().any(|(a, b)| offset < *b && *a < end)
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

/// The error a fault's [`DiskError`] stands for.
fn disk_error(e: DiskError) -> io::Error {
    match e {
        DiskError::Enospc => enospc(),
        DiskError::Eio => eio(),
    }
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

/// Fills `buf` from `offset` of `file`, whatever its cursor.
#[cfg(unix)]
pub fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(buf, offset)
}

/// Fills `buf` from `offset` of `file` (moves the cursor).
#[cfg(not(unix))]
pub fn read_exact_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = file;
    f.seek(SeekFrom::Start(offset))?;
    f.read_exact(buf)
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
    /// The most files the tracker still held as written and not synced at the moment an answer
    /// went out ([`Faults::answering`]).
    answered_unsynced: AtomicU64,
    /// The armed crash point, if any ([`Faults::crash_point`]).
    crash_at: Mutex<Option<CrashArm>>,
    /// A power cut that fires right after the next tracked write, before any sync covers it
    /// ([`Faults::arm_power_cut`]).
    cut_armed: Mutex<Option<PowerCut>>,
    /// A crash ends the process, as a node under test should. Off, a crash fails the I/O and
    /// kills the disk instead, so a unit test sees what was on disk at that moment.
    /// `/admin/fault` turns it on when it arms anything that crashes.
    pub abort_on_crash: AtomicBool,
    /// The power is gone: every I/O fails. Set by [`Faults::power_cut`] before it cuts, so no
    /// write lands after the cut.
    powered_off: AtomicBool,
    /// The next status loop reports SMART now instead of at the hourly mark, so a test sees the
    /// counters of a fake health file climb in seconds ([`Faults::take_smart_report`]).
    pub smart_report_due: AtomicBool,
    /// The disk monitor takes its next sample now instead of in 10 minutes, so a drain rule
    /// that needs growth between samples fires in seconds ([`Faults::take_disk_sample`]).
    pub disk_sample_due: AtomicBool,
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
        *self.cut_armed.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.refuse_writes.store(false, Ordering::Relaxed);
        self.track.store(false, Ordering::SeqCst);
        self.powered_off.store(false, Ordering::SeqCst);
        self.abort_on_crash.store(false, Ordering::SeqCst);
        self.smart_report_due.store(false, Ordering::Relaxed);
        self.disk_sample_due.store(false, Ordering::Relaxed);
        self.corrupt_parity.store(0, Ordering::Relaxed);
        self.answered_unsynced.store(0, Ordering::Relaxed);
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

    /// The faults with their counters, for `/admin/status` `fault_state`.
    pub fn status(&self) -> azlin_proto::admin_doc::FaultState {
        let disks = self
            .disks
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(label, l)| {
                let st = azlin_proto::admin_doc::DiskFaultState {
                    fault: l.fault.clone(),
                    writes: l.writes,
                    ios: l.ios,
                    bytes: ByteSize::new(l.bytes),
                    dead: l.dead,
                    failed_reads: l.failed_reads,
                    failed_writes: l.failed_writes,
                    hits: l.hits,
                    delays: l.delays,
                    spikes: l.spikes,
                    errors: l.errors,
                    flips: l.flips,
                };
                (label.clone(), st)
            })
            .collect();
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
        azlin_proto::admin_doc::FaultState {
            disks,
            crash_at,
            track_unsynced: self.track.load(Ordering::Relaxed),
            unsynced_files: unsynced as u64,
            refuse_writes: self.refuse_writes.load(Ordering::Relaxed),
            corrupt_parity: self.corrupt_parity.load(Ordering::Relaxed),
            abort_on_crash: self.abort_on_crash.load(Ordering::Relaxed),
            // the cluster client counts its own (status.rs adds it)
            blackholed_calls: 0,
        }
    }

    /// The reads and writes the faults of `disk` failed since they were set.
    pub fn failed_ios(&self, disk: &str) -> (u64, u64) {
        self.with_disk(disk, |l| (l.failed_reads, l.failed_writes))
            .unwrap_or((0, 0))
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
            let e = if l.fault.removed {
                Some(removed_error())
            } else if l.dead {
                Some(eio())
            } else if l.fault.enospc {
                Some(enospc())
            } else if l.fault.fd_shortage {
                Some(io::Error::from_raw_os_error(EMFILE))
            } else if l.fault.fail_writes {
                Some(io::Error::other("write error (fault)"))
            } else {
                None
            };
            if e.is_some() {
                l.write_failed();
            }
            e
        })
        .flatten()
    }

    /// The error the creation of a new volume on `disk` gets right now: the power gone, or the
    /// disk's `create_error` once its `after_creates` creations went through. A disk that is
    /// removed, dead or full fails the append before a volume is asked for
    /// ([`Faults::write_error`]), so this is the one fault of a creation alone: the rollover into
    /// a new volume on a file system that has no room for it.
    pub fn create_error(&self, disk: &str) -> Option<io::Error> {
        if self.powered_off.load(Ordering::SeqCst) {
            return Some(power_off_error());
        }
        self.with_disk(disk, Live::plan_create).flatten()
    }

    /// The error every read on `disk` gets right now: removed, dead or failing.
    pub fn read_error(&self, disk: &str) -> Option<io::Error> {
        if self.powered_off.load(Ordering::SeqCst) {
            return Some(power_off_error());
        }
        self.with_disk(disk, |l| {
            let e = if l.fault.removed {
                Some(removed_error())
            } else if l.dead {
                Some(eio())
            } else if l.fault.fd_shortage {
                Some(io::Error::from_raw_os_error(EMFILE))
            } else if l.fault.fail_reads {
                Some(io::Error::other("read error (fault)"))
            } else {
                None
            };
            if e.is_some() {
                l.read_failed();
            }
            e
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
            let failed = if l.fault.removed {
                Some(removed_error())
            } else if l.dead {
                Some(eio())
            } else {
                let rule = l.fault.read_eio.clone()?;
                (eio_hits(&rule, path, offset, len) || l.roll(rule.per_million)).then(eio)
            };
            if failed.is_some() {
                l.read_failed();
            }
            failed
        })
        .flatten()
    }

    /// Whether to corrupt this read; decrements the counter.
    pub fn take_bitflip(&self, disk: &str) -> bool {
        self.with_disk(disk, |l| {
            if l.fault.bitflip_reads > 0 {
                l.fault.bitflip_reads -= 1;
                l.hits = l.hits.saturating_add(1);
                l.flips = l.flips.saturating_add(1);
                true
            } else {
                false
            }
        })
        .unwrap_or(false)
    }

    /// Writes `buf` at `offset` of `file` (the file at `path` on `disk`) the way the faulty disk
    /// would: whole, not at all, in part, somewhere else, or with a bit flipped. An append: if no
    /// sync covers it, a power cut takes the file back to `offset`.
    pub fn write_at(
        &self,
        disk: &str,
        path: &Path,
        file: &File,
        offset: u64,
        buf: &[u8],
    ) -> io::Result<()> {
        self.write_reaching(Reach::Append, disk, path, file, offset, buf)
    }

    /// [`Faults::write_at`] for bytes that replace others inside the file (a void needle's
    /// header). The fault layer treats it as every other write (a dead disk fails it, an armed
    /// power cut fires at it, a torn or misdirected one acts on it) and records the file as not
    /// synced until a real sync, so the tracker shows an answer sent first. A power cut does not
    /// undo it: the tracker keeps no old bytes, and a cut back to `offset` would take the shards
    /// that follow, which were synced long ago.
    pub fn rewrite_at(
        &self,
        disk: &str,
        path: &Path,
        file: &File,
        offset: u64,
        buf: &[u8],
    ) -> io::Result<()> {
        self.write_reaching(Reach::InPlace, disk, path, file, offset, buf)
    }

    fn write_reaching(
        &self,
        reach: Reach,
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
                let plan = l.plan_write(path, offset, buf.len());
                match plan {
                    WritePlan::Normal => {}
                    WritePlan::Fail(_) => l.write_failed(),
                    // the caller is told an error after the part that landed
                    WritePlan::Torn { .. } | WritePlan::Vanish { .. } => {
                        l.hits = l.hits.saturating_add(1);
                        l.errors = l.errors.saturating_add(1);
                    }
                    WritePlan::Flip { .. } => {
                        l.hits = l.hits.saturating_add(1);
                        l.flips = l.flips.saturating_add(1);
                    }
                    WritePlan::Misdirect { .. } => l.hits = l.hits.saturating_add(1),
                }
                (plan, l.fault.lying_fsync)
            })
            .unwrap_or((WritePlan::Normal, false));
        let tracked = lying || self.track.load(Ordering::Relaxed);
        if tracked && !matches!(plan, WritePlan::Fail(_)) {
            let at = match (&plan, reach) {
                // nothing to cut back to: the file keeps its length, and is only recorded
                (_, Reach::InPlace) => u64::MAX,
                (WritePlan::Misdirect { to }, Reach::Append) => (*to).min(offset),
                (_, Reach::Append) => offset,
            };
            self.unsynced
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry(path.to_path_buf())
                .and_modify(|v| *v = (*v).min(at))
                .or_insert(at);
        }
        let written = match plan {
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
        };
        // an armed power cut goes right after a write landed, before its sync
        if written.is_ok() && tracked {
            if let Some(e) = self.cut_after_write() {
                return Err(e);
            }
        }
        written
    }

    /// fdatasync through the fault layer: a lying disk answers success without syncing, a disk
    /// with an `fsync_error` fails it (the writes before it stay unsynced), and a removed or
    /// dead one fails it as it fails every I/O.
    pub fn sync(&self, disk: &str, path: &Path, file: &File) -> io::Result<()> {
        if self.any.load(Ordering::Relaxed) {
            if self.powered_off.load(Ordering::SeqCst) {
                return Err(power_off_error());
            }
            let state = self.with_disk(disk, |l| {
                let r = if l.fault.removed {
                    Err(removed_error())
                } else if l.dead {
                    Err(eio())
                } else if let Some(e) = l.fault.fsync_error {
                    Err(disk_error(e))
                } else {
                    Ok(l.fault.lying_fsync)
                };
                if !matches!(r, Ok(false)) {
                    l.hits = l.hits.saturating_add(1);
                }
                if r.is_err() {
                    l.errors = l.errors.saturating_add(1);
                }
                r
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

    /// A disk's writer is about to answer a batch: every receipt and every delete it hands out
    /// rests on the batch's writes being synced. With tracking on, the files still recorded as
    /// unsynced are counted here and the most of them is kept ([`Faults::unsynced_at_answer`]), so
    /// a test sees an answer that went out first without racing the writer's thread for the
    /// tracker (X-DELTA-NODE-DATA-25).
    pub fn answering(&self) {
        if !self.any.load(Ordering::Relaxed) {
            return;
        }
        let held = self
            .unsynced
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len();
        self.answered_unsynced
            .fetch_max(u64::try_from(held).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// The most files that were unsynced when an answer went out, since the last
    /// [`Faults::clear`]: 0 when every answer came after its batch's syncs (and tracking was on).
    pub fn unsynced_at_answer(&self) -> u64 {
        self.answered_unsynced.load(Ordering::Relaxed)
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

    /// Arms a power cut for the next write: it fires right after that write, before any sync
    /// covers it, so the cut always takes a write no sync covered (tracking turns on with it).
    /// With `abort_on_crash` the process ends there, as a node under test should; otherwise
    /// the write fails and so does every I/O after it.
    pub fn arm_power_cut(&self, how: PowerCut) {
        *self.cut_armed.lock().unwrap_or_else(|p| p.into_inner()) = Some(how);
        self.track.store(true, Ordering::SeqCst);
        self.any.store(true, Ordering::SeqCst);
    }

    /// Fires an armed power cut after a write: what it cut goes to stderr (the node's log file
    /// in process mode, where the chaos harness reads it), then the process ends.
    fn cut_after_write(&self) -> Option<io::Error> {
        let how = self
            .cut_armed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()?;
        let cuts = self.power_cut(&how);
        if self.abort_on_crash.load(Ordering::SeqCst) {
            eprintln!(
                "simulated power cut: {}",
                serde_json::to_string(&cuts).unwrap_or_default()
            );
            std::process::abort();
        }
        Some(power_off_error())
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

    /// Whether a test asked for a SMART report now; asking clears it.
    pub fn take_smart_report(&self) -> bool {
        self.smart_report_due.swap(false, Ordering::Relaxed)
    }

    /// Whether a test asked the disk monitor to sample now; asking clears it.
    pub fn take_disk_sample(&self) -> bool {
        self.disk_sample_due.swap(false, Ordering::Relaxed)
    }

    /// Whether the ingest path corrupts a parity shard of the chunk it is coding now; uses one
    /// of the `corrupt_parity` count.
    pub fn take_corrupt_parity(&self) -> bool {
        self.corrupt_parity
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
            .is_ok()
    }
}

/// Cuts one file back to what survives a power cut.
fn cut_file(path: &Path, synced: u64, torn: bool, rng: &mut u64) -> Cut {
    let mut cut = Cut {
        path: path.to_path_buf(),
        synced: azlin_proto::units::ByteSize::new(synced),
        ..Default::default()
    };
    let mut apply = || -> io::Result<()> {
        let f = OpenOptions::new().read(true).write(true).open(path)?;
        let was = f.metadata()?.len();
        cut.was = azlin_proto::units::ByteSize::new(was);
        let durable = synced.min(was);
        // a file only rewritten in place has no length to go back to: the whole of it survives
        cut.synced = azlin_proto::units::ByteSize::new(durable);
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
        cut.now = azlin_proto::units::ByteSize::new(keep);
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
