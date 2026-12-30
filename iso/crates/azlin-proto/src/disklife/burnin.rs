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
use crate::keys::HasStoreKeys;
use crate::placement::DiskState;

use super::health::TestOutcome;

/// The pattern's unit: every 4 KiB sector of the write pass starts with its own position and the
/// run's seed, so a disk that answers with another sector's bytes (a fake capacity that wraps
/// around, a misdirected write) fails the compare, not only one that answers garbage.
pub const PATTERN_SECTOR: usize = 4096;
/// A read slower than this marks a weak area.
pub const SLOW_READ_MS: crate::units::Millis = crate::units::Millis::new(1000);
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
pub const MARKER_MAX_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(16 * 1024);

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
        match self {
            Phase::Prepare | Phase::ShortTest => 5,
            Phase::Write | Phase::Read => 330,
            Phase::LongTest => 320,
            Phase::Compare => 10,
            Phase::Done => 0,
        }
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
        if self.phase == Phase::Done {
            return 1000;
        }
        let done: u32 = Phase::ALL
            .iter()
            .filter(|p| **p < self.phase)
            .map(|p| p.share_permille())
            .sum();
        let current = self.phase.share_permille() * self.phase_permille.min(1000) / 1000;
        (done + current).min(1000)
    }
}

/// The pattern's seed for a run: the first 8 bytes of BLAKE3 over the run id.
pub fn seed_of(run_id: &str) -> u64 {
    let [a, b, c, d, e, f, g, h, ..] = *blake3::hash(run_id.as_bytes()).as_bytes();
    u64::from_le_bytes([a, b, c, d, e, f, g, h])
}

/// The odd constant of splitmix64 (the golden ratio in 64 bits).
const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// splitmix64: a fast stream that differs completely for neighbouring states.
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(GOLDEN);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The words of the sector at position `at`: its position, the seed, then the stream.
struct SectorWords {
    seed: u64,
    at: u64,
    state: u64,
    i: usize,
}

impl SectorWords {
    fn new(seed: u64, at: u64) -> SectorWords {
        SectorWords {
            seed,
            at,
            state: seed ^ at.wrapping_mul(GOLDEN),
            i: 0,
        }
    }
}

impl Iterator for SectorWords {
    type Item = [u8; 8];

    fn next(&mut self) -> Option<[u8; 8]> {
        let w = match self.i {
            0 => self.at,
            1 => self.seed,
            _ => splitmix(&mut self.state),
        };
        self.i += 1;
        Some(w.to_le_bytes())
    }
}

/// Fills `buf` with the pattern of seed `seed` for the bytes that start at position `pos` of the
/// pass. Each 4 KiB sector holds its position (8 bytes, little endian), the seed (8 bytes), then
/// a pseudo-random stream drawn from both. A buffer that ends inside a sector gets that
/// sector's first bytes.
pub fn fill(seed: u64, pos: u64, buf: &mut [u8]) {
    for (n, sector) in buf.chunks_mut(PATTERN_SECTOR).enumerate() {
        let at = pos.wrapping_add((n as u64).wrapping_mul(PATTERN_SECTOR as u64));
        for (chunk, word) in sector.chunks_mut(8).zip(SectorWords::new(seed, at)) {
            for (d, s) in chunk.iter_mut().zip(word.iter()) {
                *d = *s;
            }
        }
    }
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
    let mut out = Compare::default();
    for (n, sector) in buf.chunks(PATTERN_SECTOR).enumerate() {
        let at = pos.wrapping_add((n as u64).wrapping_mul(PATTERN_SECTOR as u64));
        let same = sector
            .chunks(8)
            .zip(SectorWords::new(seed, at))
            .all(|(chunk, word)| chunk.iter().zip(word.iter()).all(|(a, b)| a == b));
        if !same {
            out.bad_sectors += 1;
            out.first_bad.get_or_insert(at);
        }
    }
    out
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
    /// and the speed against the siblings are not judged (SMART is, from the directory's fake
    /// reading when it has one).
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
    let mut why: Vec<String> = Vec::new();
    if f.write_errors > 0 {
        why.push(format!("{} writes failed", f.write_errors));
    }
    if f.read_errors > 0 {
        why.push(format!("{} reads failed", f.read_errors));
    }
    if f.mismatches > 0 {
        why.push(format!(
            "{} sectors read back other bytes than were written",
            f.mismatches
        ));
    }
    if f.verified < f.written {
        why.push(format!(
            "the read pass verified only {} of the {} bytes written",
            f.verified, f.written
        ));
    }
    if !f.process_mode {
        let covered = permille(f.written, f.disk_bytes);
        if covered < MIN_COVERAGE_PERMILLE {
            why.push(format!(
                "the write pass covered only {}.{} % of the disk",
                covered / 10,
                covered % 10
            ));
        }
    }
    if f.slow_reads > MAX_SLOW_READS {
        why.push(format!(
            "{} reads were slower than 1 s (weak areas)",
            f.slow_reads
        ));
    }
    if !f.tests_skipped {
        for (name, outcome) in [("short", f.short_test), ("long", f.long_test)] {
            match outcome {
                Some(TestOutcome::Passed) => {}
                Some(o) => why.push(format!("the {name} self-test ended {o:?}")),
                None => why.push(format!("the {name} self-test did not run")),
            }
        }
    }
    // a process-mode directory without a fake reading has two empty summaries and no growth;
    // one with a fake reading is judged like a disk, so the gate can be shown to refuse
    smart_growth(&f.smart_before, &f.smart_after, &mut why);
    // directories of one host disk (or a VM's images on it) differ in speed by the host's
    // scheduling, not by their media: only real disks are compared with their siblings
    let compared = if f.process_mode {
        Vec::new()
    } else {
        vec![
            ("writes", f.write_mbps, f.siblings_write_mbps),
            ("reads", f.read_mbps, f.siblings_read_mbps),
        ]
    };
    for (pass, rate, siblings) in compared {
        if let (Some(r), Some(m)) = (rate, siblings) {
            if u64::from(r) * 100 < u64::from(m) * MIN_SIBLING_PERCENT {
                why.push(format!(
                    "{pass} ran at {r} MB/s against a median of {m} MB/s on its siblings (a much slower disk is suspect)"
                ));
            }
        }
    }
    if why.is_empty() {
        Ok(())
    } else {
        Err(why.join("; "))
    }
}

/// `part` of `whole` in permille (0 for an empty whole).
fn permille(part: u64, whole: u64) -> u64 {
    if whole == 0 {
        return 0;
    }
    u64::try_from(u128::from(part) * 1000 / u128::from(whole)).unwrap_or(u64::MAX)
}

/// The SMART checks of a run: unreadable after, a failed verdict, any growth of the counters
/// that predict failures.
fn smart_growth(before: &SmartSummary, after: &SmartSummary, why: &mut Vec<String>) {
    if before.readable && !after.readable {
        why.push("SMART could not be read after the run".to_string());
        return;
    }
    if after.passed == Some(false) {
        why.push("SMART's overall health verdict failed".to_string());
    }
    for (name, b, a) in [
        (
            "SMART 5 (reallocated sectors)",
            before.reallocated,
            after.reallocated,
        ),
        ("SMART 197 (pending sectors)", before.pending, after.pending),
        (
            "SMART 187 (reported uncorrectable errors)",
            before.uncorrectable,
            after.uncorrectable,
        ),
        (
            "SMART 198 (offline uncorrectable sectors)",
            before.offline_uncorrectable,
            after.offline_uncorrectable,
        ),
    ] {
        if let Some(a) = a {
            let b = b.unwrap_or(0);
            if a > b {
                why.push(format!("{name} grew from {b} to {a}"));
            }
        }
    }
}

/// The median of some rates; None with fewer than two.
pub fn median(rates: &[u32]) -> Option<u32> {
    if rates.len() < 2 {
        return None;
    }
    let mut v = rates.to_vec();
    v.sort_unstable();
    let mid = v.len() / 2;
    if v.len() % 2 == 1 {
        v.get(mid).copied()
    } else {
        let (a, b) = (v.get(mid - 1)?, v.get(mid)?);
        u32::try_from((u64::from(*a) + u64::from(*b)) / 2).ok()
    }
}

/// What [`may_start`] decides from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFacts {
    /// The disk's state in the map the node holds; None when the map does not list it.
    pub map_state: Option<DiskState>,
    /// Bytes of live shards (store v2) and pieces (store v1) the node holds on it.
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
    /// Live shards or pieces are on it (`live` bytes): drain it first.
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
                "{live} bytes of live data are still on the disk: drain it and wait until it is empty"
            ),
            StartRefusal::NotAdmitted { why } => write!(f, "the disk is refused: {why}"),
        }
    }
}

/// Whether a burn-in may start. It overwrites everything the stores do not hold, so it needs a
/// disk without live data that the map does not use (new, in burn-in, or drained and out) and
/// the operator's confirmation; a disk admission refuses never gets one.
pub fn may_start(f: &StartFacts) -> Result<(), StartRefusal> {
    if f.running {
        return Err(StartRefusal::Running);
    }
    if !f.confirmed {
        return Err(StartRefusal::NotConfirmed);
    }
    if let Some(state @ (DiskState::In | DiskState::Draining)) = f.map_state {
        return Err(StartRefusal::InUse { state });
    }
    if f.live > 0 {
        return Err(StartRefusal::NotEmpty { live: f.live });
    }
    if let Verdict::Refuse { why } = &f.admission {
        return Err(StartRefusal::NotAdmitted { why: why.clone() });
    }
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
    pub fn new(record: BurnInRecord, by: &impl HasStoreKeys) -> Marker {
        let sig = record.sign(by);
        Marker { v: 1, record, sig }
    }

    /// A marker read from its file; refuses one over [`MARKER_MAX_BYTES`] unparsed.
    pub fn parse(bytes: &[u8]) -> Result<Marker, String> {
        if bytes.len() > MARKER_MAX_BYTES.to_usize() {
            return Err(format!(
                "the marker is longer than {MARKER_MAX_BYTES} bytes",
                MARKER_MAX_BYTES = MARKER_MAX_BYTES.get()
            ));
        }
        let m: Marker = serde_json::from_slice(bytes).map_err(|e| format!("the marker: {e}"))?;
        if m.v != 1 {
            return Err(format!("the marker has format version {}", m.v));
        }
        Ok(m)
    }

    /// Whether the marker lets this node store shards on the disk it lies on: a passed run of
    /// this node (`node_id`), for this disk (`tag`), signed with this node's key (`sign_pubkey`,
    /// base64).
    pub fn check(&self, node_id: u64, tag: &str, sign_pubkey: &str) -> Result<(), String> {
        let r = &self.record;
        if r.result != BurnInResult::Passed {
            return Err(format!("its burn-in run {} did not pass", r.run_id));
        }
        if r.node_id != node_id {
            return Err(format!(
                "its burn-in ran on node {}, not on this one",
                r.node_id
            ));
        }
        if r.tag.trim() != tag.trim() {
            return Err("its burn-in record is for another disk".to_string());
        }
        if !r.verifies(sign_pubkey, &self.sig) {
            return Err("its burn-in record is not signed by this node".to_string());
        }
        Ok(())
    }
}
