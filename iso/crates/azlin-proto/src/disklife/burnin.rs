//! The burn-in: what runs before a disk takes customer data, what it must show, and the marker a
//! passed run leaves on the disk.
//!
//! A run goes through [`Phase`]s: a short self-test, a write pass that fills the disk's free
//! space with a [`fill`] pattern, a read pass that checks every sector against it and times
//! every read, a long self-test, and a compare of the SMART counters before and after. [`judge`]
//! turns what was measured into passed or failed with the reasons. The node then signs a
//! `BurnInRecord` (Turso's `burnin_records`, which the map's gate checks) and writes a [`Marker`]
//! onto the disk, without which the node refuses to store a shard there.
//!
//! The write pass goes through the disk's file system, so the disk keeps its label and needs no
//! mkfs afterwards; it covers everything but the file system's own metadata, and the long
//! self-test reads those sectors too.

use serde::{Deserialize, Serialize};

use crate::inventory::{BurnInRecord, BurnInResult, SmartSummary, Verdict};
use crate::keys::Seed;
use crate::placement::DiskState;

use super::health::TestOutcome;

/// The pattern's unit: every 4 KiB sector of the write pass starts with its own position and the
/// run's seed, so a disk that answers with another sector's bytes (a fake capacity that wraps
/// around, a misdirected write) fails the compare, not only one that answers garbage.
pub const PATTERN_SECTOR: usize = 4096;
/// A read slower than this marks a weak area.
pub const SLOW_READ_MS: u64 = 1000;
/// More slow reads than this fail the run ("more than a handful").
pub const MAX_SLOW_READS: u64 = 8;
/// The write pass must cover this much of the disk, in permille: the rest is the file system's
/// metadata and the reserve the node keeps free.
pub const MIN_COVERAGE_PERMILLE: u64 = 980;
/// A disk whose rate is below this percentage of the median of its siblings of the same model
/// fails: a much slower disk is suspect.
pub const MIN_SIBLING_PERCENT: u64 = 50;
/// The file a passed run leaves in the disk's root directory.
pub const MARKER_FILE: &str = "BURNIN.json";
/// A marker file may be at most this long.
pub const MARKER_MAX_BYTES: usize = 16 * 1024;

/// The steps of a run, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// The checks before anything is written, the SMART reading before.
    Prepare,
    ShortTest,
    Write,
    Read,
    LongTest,
    /// The SMART reading after, the verdict, the record and the marker.
    Compare,
    Done,
}

impl Phase {
    /// Every phase that does work, in order.
    pub const ALL: [Phase; 6] = [
        Phase::Prepare,
        Phase::ShortTest,
        Phase::Write,
        Phase::Read,
        Phase::LongTest,
        Phase::Compare,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Prepare => "prepare",
            Phase::ShortTest => "short-test",
            Phase::Write => "write",
            Phase::Read => "read",
            Phase::LongTest => "long-test",
            Phase::Compare => "compare",
            Phase::Done => "done",
        }
    }

    /// The phase's share of a whole run in permille, by its time on a 16 TB disk: the write
    /// pass, the read pass and the long self-test take about a day each. They sum to 1000.
    pub fn share_permille(self) -> u32 {
        let _ = self;
        0
    }

    pub fn next(self) -> Phase {
        match self {
            Phase::Prepare => Phase::ShortTest,
            Phase::ShortTest => Phase::Write,
            Phase::Write => Phase::Read,
            Phase::Read => Phase::LongTest,
            Phase::LongTest => Phase::Compare,
            Phase::Compare | Phase::Done => Phase::Done,
        }
    }
}

/// A run's state: what the node reports while it runs and keeps on the disk to resume it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// `br_<random>`: names the run in the record and the marker.
    pub run_id: String,
    pub tag: String,
    pub label: String,
    pub phase: Phase,
    /// How far the current phase is, in permille.
    pub phase_permille: u32,
    pub started_at: i64,
    pub updated_at: i64,
    /// The disk's size; the write pass's coverage is measured against it.
    pub disk_bytes: u64,
    /// What the write pass aims at: the free space less the reserve.
    pub target: u64,
    /// Bytes written and synced, and bytes read back and compared.
    pub written: u64,
    pub verified: u64,
    /// 4 KiB sectors that read back other bytes than were written.
    pub mismatches: u64,
    pub write_errors: u64,
    pub read_errors: u64,
    /// Reads slower than [`SLOW_READ_MS`], and the slowest one.
    pub slow_reads: u64,
    pub max_read_ms: u64,
    /// The passes' rates in MB/s (10^6 bytes), once each finished.
    #[serde(default)]
    pub write_mbps: Option<u32>,
    #[serde(default)]
    pub read_mbps: Option<u32>,
    /// The disk's power-on hours when a self-test was started: its own clock, how the log
    /// entry of that test is found.
    #[serde(default)]
    pub test_started_hours: Option<u32>,
    #[serde(default)]
    pub short_test: Option<TestOutcome>,
    #[serde(default)]
    pub long_test: Option<TestOutcome>,
    /// The self-tests cannot run here (a process-mode directory).
    #[serde(default)]
    pub tests_skipped: bool,
    #[serde(default)]
    pub smart_before: Option<SmartSummary>,
    #[serde(default)]
    pub smart_after: Option<SmartSummary>,
    /// How the run ended, once it did.
    #[serde(default)]
    pub result: Option<BurnInResult>,
    /// Why it failed or was aborted, in sentences.
    #[serde(default)]
    pub reason: String,
}

impl Progress {
    /// A new run's state, before anything was done.
    pub fn start(run_id: &str, tag: &str, label: &str, disk_bytes: u64, now: i64) -> Progress {
        Progress {
            run_id: run_id.to_string(),
            tag: tag.to_string(),
            label: label.to_string(),
            phase: Phase::Prepare,
            phase_permille: 0,
            started_at: now,
            updated_at: now,
            disk_bytes,
            target: 0,
            written: 0,
            verified: 0,
            mismatches: 0,
            write_errors: 0,
            read_errors: 0,
            slow_reads: 0,
            max_read_ms: 0,
            write_mbps: None,
            read_mbps: None,
            test_started_hours: None,
            short_test: None,
            long_test: None,
            tests_skipped: false,
            smart_before: None,
            smart_after: None,
            result: None,
            reason: String::new(),
        }
    }

    /// The whole run's progress in permille: the finished phases' shares, plus the current
    /// phase's share times its own progress. 1000 once done.
    pub fn total_permille(&self) -> u32 {
        0
    }
}

/// The pattern's seed for a run: the first 8 bytes of BLAKE3 over the run id.
pub fn seed_of(run_id: &str) -> u64 {
    let _ = run_id;
    0
}

/// Fills `buf` with the pattern of seed `seed` for the bytes that start at position `pos` of the
/// pass. Each 4 KiB sector holds its position (8 bytes, little endian), the seed (8 bytes), then
/// a pseudo-random stream drawn from both. A buffer that ends inside a sector gets that
/// sector's first bytes.
pub fn fill(seed: u64, pos: u64, buf: &mut [u8]) {
    let _ = (seed, pos, buf);
}

/// What a read-back compare found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Compare {
    /// Sectors whose bytes differ from the pattern.
    pub bad_sectors: u64,
    /// The first of them, as a position of the pass.
    pub first_bad: Option<u64>,
}

/// Compares `buf`, read back from position `pos` of the pass, with the pattern of `seed`.
pub fn compare(seed: u64, pos: u64, buf: &[u8]) -> Compare {
    let _ = (seed, pos, buf);
    Compare::default()
}

/// What [`judge`] decides from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub smart_before: SmartSummary,
    pub smart_after: SmartSummary,
    pub short_test: Option<TestOutcome>,
    pub long_test: Option<TestOutcome>,
    /// The self-tests cannot run here (a process-mode directory): they are not required.
    pub tests_skipped: bool,
    pub disk_bytes: u64,
    pub target: u64,
    pub written: u64,
    pub verified: u64,
    pub mismatches: u64,
    pub write_errors: u64,
    pub read_errors: u64,
    pub slow_reads: u64,
    pub write_mbps: Option<u32>,
    pub read_mbps: Option<u32>,
    /// The median rates of this server's other disks of the same model that finished their
    /// passes; None with fewer than two of them.
    pub siblings_write_mbps: Option<u32>,
    pub siblings_read_mbps: Option<u32>,
    /// A process-mode directory: the pass covers a bounded part of a shared disk, so coverage
    /// and SMART are not judged.
    pub process_mode: bool,
}

impl Facts {
    /// The facts of a finished run, with the siblings' medians.
    pub fn of(p: &Progress, siblings: (Option<u32>, Option<u32>), process_mode: bool) -> Facts {
        Facts {
            smart_before: p.smart_before.clone().unwrap_or_default(),
            smart_after: p.smart_after.clone().unwrap_or_default(),
            short_test: p.short_test,
            long_test: p.long_test,
            tests_skipped: p.tests_skipped,
            disk_bytes: p.disk_bytes,
            target: p.target,
            written: p.written,
            verified: p.verified,
            mismatches: p.mismatches,
            write_errors: p.write_errors,
            read_errors: p.read_errors,
            slow_reads: p.slow_reads,
            write_mbps: p.write_mbps,
            read_mbps: p.read_mbps,
            siblings_write_mbps: siblings.0,
            siblings_read_mbps: siblings.1,
            process_mode,
        }
    }
}

/// The verdict of a finished run: Ok when it passed, else every reason it failed, joined.
pub fn judge(f: &Facts) -> Result<(), String> {
    let _ = f;
    Ok(())
}

/// The median of some rates; None with fewer than two.
pub fn median(rates: &[u32]) -> Option<u32> {
    let _ = rates;
    None
}

/// What [`may_start`] decides from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFacts {
    /// The disk's state in the map the node holds; None when the map does not list it.
    pub map_state: Option<DiskState>,
    /// Live shards (store v2) and pieces (store v1) the node holds on it.
    pub live: u64,
    /// The operator confirmed that the disk's contents are wiped, naming this disk.
    pub confirmed: bool,
    /// A run goes on on this disk now.
    pub running: bool,
    /// The node's admission verdict for the disk.
    pub admission: Verdict,
}

/// Why a burn-in may not start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum StartRefusal {
    Running,
    NotConfirmed,
    /// The map gives the disk data (`in`, or `draining` while its shards move away).
    InUse {
        state: DiskState,
    },
    /// Live shards or pieces are on it: drain it first.
    NotEmpty {
        live: u64,
    },
    NotAdmitted {
        why: String,
    },
}

impl std::fmt::Display for StartRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartRefusal::Running => write!(f, "a burn-in runs on this disk already"),
            StartRefusal::NotConfirmed => write!(
                f,
                "the burn-in overwrites the disk's free space: confirm the wipe, naming the disk"
            ),
            StartRefusal::InUse { state } => write!(
                f,
                "the map has the disk {}: drain it and take it out first",
                state.as_str()
            ),
            StartRefusal::NotEmpty { live } => write!(
                f,
                "{live} live shards are still on the disk: drain it and wait until it is empty"
            ),
            StartRefusal::NotAdmitted { why } => write!(f, "the disk is refused: {why}"),
        }
    }
}

/// Whether a burn-in may start. It overwrites everything the stores do not hold, so it needs a
/// disk without live data that the map does not use (new, in burn-in, or drained and out) and
/// the operator's confirmation; a disk admission refuses never gets one.
pub fn may_start(f: &StartFacts) -> Result<(), StartRefusal> {
    let _ = f;
    Ok(())
}

/// The file a passed run leaves on the disk: the signed record. The node stores shards only on a
/// disk whose marker passes [`Marker::check`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// The file's format version (1).
    pub v: u32,
    pub record: BurnInRecord,
    /// The node key's signature over the record ([`BurnInRecord::msg`]), base64.
    pub sig: String,
}

impl Marker {
    /// The marker of `record`, signed with the node's key.
    pub fn new(record: BurnInRecord, seed: &Seed) -> Marker {
        let sig = record.sign(seed);
        Marker { v: 1, record, sig }
    }

    /// A marker read from its file; refuses one over [`MARKER_MAX_BYTES`] unparsed.
    pub fn parse(bytes: &[u8]) -> Result<Marker, String> {
        let _ = bytes;
        Err("not built".into())
    }

    /// Whether the marker lets this node store shards on the disk it lies on: a passed run of
    /// this node (`node_id`), for this disk (`tag`), signed with this node's key (`sign_pubkey`,
    /// base64).
    pub fn check(&self, node_id: u64, tag: &str, sign_pubkey: &str) -> Result<(), String> {
        let _ = (node_id, tag, sign_pubkey);
        Ok(())
    }
}
