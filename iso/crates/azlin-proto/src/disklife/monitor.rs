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

use crate::inventory;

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
    /// Failed reads of the disk since it was first seen (the store's count: what reached the
    /// node as an I/O error): a running total across restarts ([`advance`]).
    #[serde(default)]
    pub io_errors: u64,
    /// The store's raw count the total was advanced from (it restarts at 0 with every start).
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
    let mut found: Vec<(Level, String)> = Vec::new();
    if faults.write_failed {
        found.push((Level::OutNow, "writes to it failed".to_string()));
    }
    if faults.vanished {
        found.push((Level::OutNow, "the disk vanished".to_string()));
    }
    if faults.read_timeouts >= limits.read_timeouts_out {
        found.push((
            Level::OutNow,
            format!(
                "{} reads timed out within the last hour",
                faults.read_timeouts
            ),
        ));
    }
    let newest = history.last();
    if let Some(n) = newest {
        let since = n.at.saturating_sub(WEEK);
        let week: Vec<&Sample> = history.iter().filter(|s| s.at >= since).collect();
        let counters: [(&str, fn(&Sample) -> Option<u64>, u64); 5] = [
            (
                "SMART 5 (reallocated sectors)",
                |s| s.reallocated,
                limits.reallocated_week,
            ),
            (
                "SMART 197 (pending sectors)",
                |s| s.pending,
                limits.pending_week,
            ),
            (
                "SMART 198 (offline uncorrectable sectors)",
                |s| s.offline_uncorrectable,
                limits.offline_uncorrectable_week,
            ),
            ("I/O errors", |s| Some(s.io_errors), limits.io_errors_week),
            (
                "bad needles found by the scrub",
                |s| Some(s.scrub_bad),
                limits.scrub_bad_week,
            ),
        ];
        for (name, get, limit) in counters {
            let Some(grew) = growth(&week, get) else {
                continue;
            };
            if grew > limit {
                found.push((
                    Level::Drain,
                    format!("{name} grew by {grew} within a week (the limit is {limit})"),
                ));
            } else if grew > 0 {
                found.push((
                    Level::Suspect,
                    format!("{name} grew by {grew} within a week"),
                ));
            }
        }
        let run = slow_run(history, limits);
        if run >= limits.latency_drain_run {
            found.push((
                Level::Drain,
                format!(
                    "its reads have been much slower than its siblings' for {run} samples in a row"
                ),
            ));
        } else if run >= limits.latency_suspect_run {
            found.push((
                Level::Suspect,
                format!(
                    "its reads have been much slower than its siblings' for {run} samples in a row"
                ),
            ));
        }
        if n.smart_failed {
            found.push((
                Level::Drain,
                "the disk reports its SMART health failed or predicts its own failure".to_string(),
            ));
        }
    }
    // worst first; the order within a level stays as found
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let level = found.first().map(|f| f.0).unwrap_or(Level::Ok);
    let age = inventory::age_weight_milli(newest.and_then(|n| n.power_on_hours).unwrap_or(0));
    let weight_milli = if level >= Level::Suspect {
        age.min(limits.suspect_weight_milli)
    } else {
        age
    };
    Assessment {
        level,
        reasons: found.into_iter().map(|f| f.1).collect(),
        weight_milli,
        hot: newest
            .and_then(|n| n.temp_c)
            .is_some_and(|t| t > limits.hot_c),
    }
}

/// How much a counter grew over `week` (oldest first): the newest value it reported less the
/// oldest one. A counter that started reporting within the week (after a failed read, or a
/// reading that appeared after the node started) counts from its first value; None when no
/// sample reported it.
fn growth(week: &[&Sample], get: fn(&Sample) -> Option<u64>) -> Option<u64> {
    let first = week.iter().find_map(|s| get(s))?;
    let last = week.iter().rev().find_map(|s| get(s))?;
    Some(last.saturating_sub(first))
}

/// The samples in a row, newest backwards, whose reads were outliers against the siblings.
fn slow_run(history: &[Sample], limits: &Limits) -> usize {
    history
        .iter()
        .rev()
        .take_while(|s| match (s.read_ms, s.siblings_read_ms) {
            (Some(own), Some(siblings)) => {
                own > limits.latency_floor_ms
                    && u64::from(own) > u64::from(siblings) * u64::from(limits.latency_factor)
            }
            _ => false,
        })
        .count()
}

/// A running total from a counter that restarts at 0 (the store's count of failed reads):
/// the total grows by what the counter grew, or by the counter's whole value when it went down.
pub fn advance(total: u64, last_raw: u64, raw: u64) -> u64 {
    let grew = if raw >= last_raw { raw - last_raw } else { raw };
    total.saturating_add(grew)
}

/// Adds `sample` to `history` (oldest first), dropping samples older than a week and an hour
/// before it, and the oldest past [`MAX_SAMPLES`].
pub fn keep(history: &mut Vec<Sample>, sample: Sample) {
    let oldest = sample.at.saturating_sub(WEEK + 3600);
    history.push(sample);
    history.retain(|s| s.at >= oldest);
    if history.len() > MAX_SAMPLES {
        let extra = history.len() - MAX_SAMPLES;
        history.drain(..extra);
    }
}
