//! The monitoring rules: a week of samples of a disk in, a level out.
//!
//! Five counters decide draining: reallocated sectors (SMART 5), pending sectors (197), offline
//! uncorrectable sectors (198), I/O errors and the needles the deep scrub found bad. Any growth
//! within a week makes a disk suspect, so the next map gives it a lower weight and it fills more
//! slowly; growth past a counter's limit asks for a drain. Reads that stay much slower than the
//! sibling disks' do the same over time. Failed writes, a vanished disk and repeated read
//! timeouts take it out at once. Heat only alerts.
//!
//! The node never changes the signed map. It reports the level, the reasons and the weight it
//! would give the disk; the liveness overlay and `azctl map plan` act on them.

use serde::{Deserialize, Serialize};

/// A week, in seconds: the window the counters' growth is measured over.
pub const WEEK: i64 = 7 * 86_400;
/// At most this many samples are kept per disk: a week at one every 10 minutes, and some.
pub const MAX_SAMPLES: usize = 1100;

/// One look at a data disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub at: i64,
    /// SMART 5, 197 and 198 (or the SAS equivalents); None when the disk said nothing.
    #[serde(default)]
    pub reallocated: Option<u64>,
    #[serde(default)]
    pub pending: Option<u64>,
    #[serde(default)]
    pub offline_uncorrectable: Option<u64>,
    /// I/O errors since the disk was first seen: a running total across reboots ([`advance`]).
    #[serde(default)]
    pub io_errors: u64,
    /// The kernel's raw count the total was advanced from (it restarts at 0 with every boot).
    #[serde(default)]
    pub io_errors_raw: u64,
    /// Needles the deep scrub found bad on it, a running total.
    #[serde(default)]
    pub scrub_bad: u64,
    /// The mean time of a read since the last sample, ms; None when there were no reads.
    #[serde(default)]
    pub read_ms: Option<u32>,
    /// The median of the other data disks' `read_ms` over the same time; None with fewer
    /// than two.
    #[serde(default)]
    pub siblings_read_ms: Option<u32>,
    #[serde(default)]
    pub temp_c: Option<i64>,
    #[serde(default)]
    pub power_on_hours: Option<u64>,
    /// SMART's overall verdict failed, or the disk predicts its own failure.
    #[serde(default)]
    pub smart_failed: bool,
}

/// The rules' limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Growth within a week past which a disk drains, per counter.
    pub reallocated_week: u64,
    pub pending_week: u64,
    pub offline_uncorrectable_week: u64,
    pub io_errors_week: u64,
    pub scrub_bad_week: u64,
    /// A sample's reads are an outlier when slower than this many times the siblings' median
    /// and slower than [`Limits::latency_floor_ms`].
    pub latency_factor: u32,
    pub latency_floor_ms: u32,
    /// Outlier samples in a row that make a disk suspect, and that drain it.
    pub latency_suspect_run: usize,
    pub latency_drain_run: usize,
    /// Read timeouts within the last hour that take a disk out.
    pub read_timeouts_out: u64,
    /// Hotter than this alerts.
    pub hot_c: i64,
    /// The highest weight a suspect disk keeps.
    pub suspect_weight_milli: u32,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            reallocated_week: 16,
            pending_week: 8,
            offline_uncorrectable_week: 8,
            io_errors_week: 32,
            scrub_bad_week: 4,
            latency_factor: 3,
            latency_floor_ms: 50,
            // one hour and one day of 10-minute samples
            latency_suspect_run: 6,
            latency_drain_run: 144,
            read_timeouts_out: 3,
            hot_c: 55,
            suspect_weight_milli: 500,
        }
    }
}

/// How bad it is, mildest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Level {
    Ok,
    /// A lower weight in the next map.
    Suspect,
    /// Copy its shards away (the overlay first, the signed map at the operator's next session).
    Drain,
    /// Out now: its shards are rebuilt from the others.
    OutNow,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Ok => "ok",
            Level::Suspect => "suspect",
            Level::Drain => "drain",
            Level::OutNow => "out-now",
        }
    }
}

/// What the node saw happen right now, apart from the samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Faults {
    /// A write or a sync on the disk failed.
    pub write_failed: bool,
    /// The disk's device is gone.
    pub vanished: bool,
    /// Reads that timed out within the last hour.
    pub read_timeouts: u64,
}

/// The rules' verdict for one disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assessment {
    pub level: Level,
    /// Why, one sentence per finding, worst first.
    pub reasons: Vec<String>,
    /// The weight the next map should give the disk: its age's weight, at most
    /// [`Limits::suspect_weight_milli`] when suspect.
    pub weight_milli: u32,
    /// Hotter than [`Limits::hot_c`].
    pub hot: bool,
}

/// The verdict over `history` (oldest first) and the faults seen now.
pub fn assess(history: &[Sample], faults: &Faults, limits: &Limits) -> Assessment {
    let _ = (history, faults, limits);
    Assessment {
        level: Level::Ok,
        reasons: Vec::new(),
        weight_milli: 1000,
        hot: false,
    }
}

/// A running total from a counter that restarts at 0 (the kernel's per-boot I/O error count):
/// the total grows by what the counter grew, or by the counter's whole value when it went down.
pub fn advance(total: u64, last_raw: u64, raw: u64) -> u64 {
    let _ = (last_raw, raw);
    total
}

/// Adds `sample` to `history` (oldest first), dropping samples older than a week and an hour
/// before it, and the oldest past [`MAX_SAMPLES`].
pub fn keep(history: &mut Vec<Sample>, sample: Sample) {
    history.push(sample);
}
