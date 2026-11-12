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
use crate::units::UnixSecs;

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
    /// Which of those three counters the disk has ever reported (bit 1: SMART 5, bit 2: 197, bit 4:
    /// 198), carried from sample to sample by [`keep`], so that a counter that stops reporting is
    /// still a finding after the week the history holds (REVIEW28 P2-6). A mask per counter: a SAS
    /// drive may never report 198.
    #[serde(default)]
    pub smart_seen: u8,
    /// Failed reads of the disk since it was first seen (the store's count: what reached the
    /// node as an I/O error): a running total across restarts ([`advance`]).
    #[serde(default)]
    pub io_errors: u64,
    /// The store's raw count the total was advanced from (it restarts at 0 with every start).
    #[serde(default)]
    pub io_errors_raw: u64,
    /// Needles the scrubs found bad on it, and the ones the disk would not hand over in any of a
    /// scrub's looks (a shard the scrub unlists, so its group rebuilds it): a running total in which
    /// each counts once, when it is found (X-DELTA-NODE3-1). A latent sector error that stays is one
    /// of them, and with this counter it is also rebuilt: one to four in a week make the disk suspect
    /// (a lower weight in the next map), five and more drain it.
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
    /// Growth of [`Sample::scrub_bad`] (bad or unreadable needles the scrubs found) within a week
    /// past which a disk drains.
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

/// What one finding of the rules is about. The bound across a server's disks compares them:
/// the same symptom on most disks at once is the server's (a controller, a cable, the kernel),
/// not each disk's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Symptom {
    WriteFailed,
    Vanished,
    ReadTimeouts,
    Reallocated,
    Pending,
    OfflineUncorrectable,
    IoErrors,
    ScrubBad,
    SlowReads,
    SmartFailed,
    /// No reading of the disk for a day, or none yet.
    NoReading,
    /// A note the bound across the server added (held advice, a server-wide cause).
    Server,
}

/// One finding of the rules about a disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub level: Level,
    pub symptom: Symptom,
    /// One sentence, for the assessment's reasons.
    pub reason: String,
}

impl Finding {
    fn new(level: Level, symptom: Symptom, reason: String) -> Finding {
        Finding {
            level,
            symptom,
            reason,
        }
    }
}

/// How long a SMART counter the disk reported before may stay unreported before it is a finding:
/// one failed read is no sign, a day of them is.
pub const SILENT_COUNTER_SECS: crate::units::Secs = crate::units::Secs::hours(24);

/// The verdict over `history` (oldest first) and the faults seen `now`.
pub fn assess(history: &[Sample], faults: &Faults, limits: &Limits, now: UnixSecs) -> Assessment {
    verdict(
        findings(history, faults, limits, now),
        history.last(),
        limits,
    )
}

/// What the rules find about one disk at `now`: its `history` (oldest first) and the faults
/// seen now. No sample, or a newest one older than [`SILENT_COUNTER_SECS`], is no reading of
/// the disk: suspect, never "healthy" (TESTREVIEW27 monitor_tests.rs:40: a disk whose looks all
/// failed was Ok and judged as of its last sample, days ago).
pub fn findings(
    history: &[Sample],
    faults: &Faults,
    limits: &Limits,
    now: UnixSecs,
) -> Vec<Finding> {
    let now = now.get();
    let mut found: Vec<Finding> = Vec::new();
    if faults.write_failed {
        found.push(Finding::new(
            Level::OutNow,
            Symptom::WriteFailed,
            "writes to it failed".to_string(),
        ));
    }
    if faults.vanished {
        found.push(Finding::new(
            Level::OutNow,
            Symptom::Vanished,
            "the disk vanished".to_string(),
        ));
    }
    if faults.read_timeouts >= limits.read_timeouts_out {
        found.push(Finding::new(
            Level::OutNow,
            Symptom::ReadTimeouts,
            format!(
                "{} reads timed out within the last hour",
                faults.read_timeouts
            ),
        ));
    }
    let Some(n) = history.last() else {
        found.push(Finding::new(
            Level::Suspect,
            Symptom::NoReading,
            "the disk has not been read yet".to_string(),
        ));
        return found;
    };
    // TR27-T5: the newest sample is the node's own look and carries the time of the look, so "the newest
    // sample is old" could not happen where the monitor runs, and a disk whose SMART reads fail was Ok again
    // after the week the history holds. What is missing is the READING: the age that counts is the one of
    // the newest sample that holds a SMART value, for a disk that ever gave one (a virtual machine's disk, a
    // directory in process mode, has nothing to lose). It ends when a reading comes back, never by age.
    let read = |s: &Sample| {
        s.reallocated.is_some()
            || s.pending.is_some()
            || s.offline_uncorrectable.is_some()
            || s.temp_c.is_some()
            || s.power_on_hours.is_some()
    };
    let looked_ago = now.saturating_sub(n.at);
    let expected = n.smart_seen != 0 || history.iter().any(read);
    // since the newest reading; none within the kept history: since the history begins, which is a
    // floor ("at least")
    let (unread_ago, at_least) = if expected {
        match history.iter().rev().find(|s| read(s)) {
            Some(r) => (now.saturating_sub(r.at), false),
            None => (now.saturating_sub(history.first().unwrap_or(n).at), true),
        }
    } else {
        (0, false)
    };
    let silent_for = looked_ago.max(unread_ago);
    if silent_for >= SILENT_COUNTER_SECS.to_i64() {
        found.push(Finding::new(
            Level::Suspect,
            Symptom::NoReading,
            format!(
                "no reading of the disk for {}{} h",
                if at_least && unread_ago >= looked_ago {
                    "at least "
                } else {
                    ""
                },
                silent_for / 3600
            ),
        ));
    }
    let since = n.at.saturating_sub(WEEK);
    let week: Vec<&Sample> = history.iter().filter(|s| s.at >= since).collect();
    let counters: [(&str, Symptom, fn(&Sample) -> Option<u64>, u64, u8); 5] = [
        (
            "SMART 5 (reallocated sectors)",
            Symptom::Reallocated,
            |s| s.reallocated,
            limits.reallocated_week,
            SEEN_REALLOCATED,
        ),
        (
            "SMART 197 (pending sectors)",
            Symptom::Pending,
            |s| s.pending,
            limits.pending_week,
            SEEN_PENDING,
        ),
        (
            "SMART 198 (offline uncorrectable sectors)",
            Symptom::OfflineUncorrectable,
            |s| s.offline_uncorrectable,
            limits.offline_uncorrectable_week,
            SEEN_OFFLINE_UNCORRECTABLE,
        ),
        (
            "I/O errors",
            Symptom::IoErrors,
            |s| Some(s.io_errors),
            limits.io_errors_week,
            0,
        ),
        (
            "bad or unreadable needles found by the scrub",
            Symptom::ScrubBad,
            |s| Some(s.scrub_bad),
            limits.scrub_bad_week,
            0,
        ),
    ];
    for (name, symptom, get, limit, seen) in counters {
        // K5: a counter the disk reported within the week and has not for a day is no "nothing
        // grew": its SMART reads may be failing, which is a disk to look at
        if let Some(last_known) = week.iter().rev().find(|s| get(s).is_some()) {
            if get(n).is_none()
                && n.at.saturating_sub(last_known.at) >= SILENT_COUNTER_SECS.to_i64()
            {
                found.push(Finding::new(
                    Level::Suspect,
                    symptom,
                    format!(
                        "{name} stopped reporting {} h ago (it did within the week)",
                        n.at.saturating_sub(last_known.at) / 3600
                    ),
                ));
                continue;
            }
        }
        // REVIEW28 P2-6: a counter the disk reported once and has not for longer than the week this
        // history holds: the block above cannot see it any more, and the disk would be Ok again
        if seen != 0
            && n.smart_seen & seen != 0
            && get(n).is_none()
            && week.iter().all(|s| get(s).is_none())
        {
            found.push(Finding::new(
                Level::Suspect,
                symptom,
                format!("{name} stopped reporting (it did before)"),
            ));
            continue;
        }
        let Some(grew) = growth(&week, get) else {
            continue;
        };
        if grew > limit {
            found.push(Finding::new(
                Level::Drain,
                symptom,
                format!("{name} grew by {grew} within a week (the limit is {limit})"),
            ));
        } else if grew > 0 {
            found.push(Finding::new(
                Level::Suspect,
                symptom,
                format!("{name} grew by {grew} within a week"),
            ));
        }
    }
    let run = slow_run(history, limits);
    let slow =
        format!("its reads have been much slower than its siblings' for {run} samples in a row");
    if run >= limits.latency_drain_run {
        found.push(Finding::new(Level::Drain, Symptom::SlowReads, slow));
    } else if run >= limits.latency_suspect_run {
        found.push(Finding::new(Level::Suspect, Symptom::SlowReads, slow));
    }
    if n.smart_failed {
        found.push(Finding::new(
            Level::Drain,
            Symptom::SmartFailed,
            "the disk reports its SMART health failed or predicts its own failure".to_string(),
        ));
    }
    found
}

/// The assessment from a disk's findings: the worst level, the reasons worst first, the
/// weight, and the heat from its `newest` sample.
pub fn verdict(mut found: Vec<Finding>, newest: Option<&Sample>, limits: &Limits) -> Assessment {
    // worst first; the order within a level stays as found
    found.sort_by_key(|f| std::cmp::Reverse(f.level));
    let level = found.first().map(|f| f.level).unwrap_or(Level::Ok);
    let age = inventory::age_weight_milli(newest.and_then(|n| n.power_on_hours).unwrap_or(0));
    let weight_milli = if level >= Level::Suspect {
        age.min(limits.suspect_weight_milli)
    } else {
        age
    };
    Assessment {
        level,
        reasons: found.into_iter().map(|f| f.reason).collect(),
        weight_milli,
        hot: newest
            .and_then(|n| n.temp_c)
            .is_some_and(|t| t > limits.hot_c),
    }
}

/// One data disk of a server, as the bound across the server's disks sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerDisk {
    /// What the rules found about the disk alone; the bound changes them in place.
    pub findings: Vec<Finding>,
    /// The disk was advised to drain at the last look: it keeps its place under the cap.
    pub advised_before: bool,
    /// The signed map has it draining already (the operator acted on an advice).
    pub draining: bool,
}

/// A symptom most of a server's disks show at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerWide {
    pub symptom: Symptom,
    /// The disks that show it, of all the server's data disks.
    pub disks: usize,
    pub of: usize,
}

/// What the bound across a server's disks did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bounded {
    /// Symptoms that are the server's, not the disks': no disk drains for them; they page.
    pub server_wide: Vec<ServerWide>,
    /// The disks (indexes) whose drain advice waits for room under the cap.
    pub held: Vec<usize>,
}

/// How many of a server's disks must show one symptom at once for it to be the server's, not
/// theirs: more than half of the disks, and at least this many.
pub const SERVER_WIDE_MIN: usize = 3;

impl Symptom {
    /// The symptom in words, for the reasons and the page.
    pub fn describe(self) -> &'static str {
        match self {
            Symptom::WriteFailed => "failed writes",
            Symptom::Vanished => "a vanished disk",
            Symptom::ReadTimeouts => "read timeouts",
            Symptom::Reallocated => "growing SMART 5 (reallocated sectors)",
            Symptom::Pending => "growing SMART 197 (pending sectors)",
            Symptom::OfflineUncorrectable => "growing SMART 198 (offline uncorrectable sectors)",
            Symptom::IoErrors => "growing I/O errors",
            Symptom::ScrubBad => "bad needles found by the scrub",
            Symptom::SlowReads => "reads much slower than the siblings'",
            Symptom::SmartFailed => "a failed SMART verdict",
            Symptom::NoReading => "no reading of the disk",
            Symptom::Server => "the server's own finding",
        }
    }
}

/// Bounds the drain advice across one server's data disks, in two steps.
///
/// A symptom that more than half of the disks (and at least [`SERVER_WIDE_MIN`]) show at the
/// same look is the server's: a controller, a backplane, a cable, the kernel or its driver, not
/// many disks failing together. Its findings are taken off every disk (with a note saying why)
/// and it is returned, so the node pages instead of draining.
///
/// Then at most `parity` disks (the shards a group can lose at once: 2 for 4+2) may drain or
/// be out together: disks out already (an out-now finding) and those the map drains count
/// first. The rest of the disks advised to drain wait, as suspect with the reason, until a
/// drain is done. A disk advised before keeps its place, then the disk with the most drain
/// findings goes first, then the lower bay; so the advice is stable from look to look.
pub fn bound_server(disks: &mut [ServerDisk], parity: usize) -> Bounded {
    use std::collections::{BTreeMap, BTreeSet};
    let of = disks.len();
    let mut out = Bounded::default();
    let advice = |f: &Finding| matches!(f.level, Level::Suspect | Level::Drain);
    let mut shown: BTreeMap<Symptom, usize> = BTreeMap::new();
    for d in disks.iter() {
        let symptoms: BTreeSet<Symptom> = d
            .findings
            .iter()
            .filter(|f| advice(f) && f.symptom != Symptom::Server)
            .map(|f| f.symptom)
            .collect();
        for s in symptoms {
            *shown.entry(s).or_default() += 1;
        }
    }
    for (symptom, n) in shown {
        if n < SERVER_WIDE_MIN || n.saturating_mul(2) <= of {
            continue;
        }
        out.server_wide.push(ServerWide {
            symptom,
            disks: n,
            of,
        });
        let note = format!(
            "{} on {n} of {of} disks of this server at once: the server's cause (a controller, \
             a cable, the kernel), not this disk's; paged instead of drained",
            symptom.describe()
        );
        for d in disks.iter_mut() {
            let before = d.findings.len();
            d.findings.retain(|f| !(f.symptom == symptom && advice(f)));
            if d.findings.len() != before {
                d.findings
                    .push(Finding::new(Level::Ok, Symptom::Server, note.clone()));
            }
        }
    }
    let worst = |d: &ServerDisk| d.findings.iter().map(|f| f.level).max();
    let busy = disks
        .iter()
        .filter(|d| d.draining || worst(d) == Some(Level::OutNow))
        .count();
    let drains = |d: &ServerDisk| {
        d.findings
            .iter()
            .filter(|f| f.level == Level::Drain)
            .count()
    };
    let mut want: Vec<usize> = (0..of)
        .filter(|i| {
            disks
                .get(*i)
                .is_some_and(|d| !d.draining && worst(d) == Some(Level::Drain))
        })
        .collect();
    want.sort_by_key(|i| {
        let d = disks.get(*i);
        (
            !d.is_some_and(|d| d.advised_before),
            std::cmp::Reverse(d.map_or(0, drains)),
            *i,
        )
    });
    let mut room = parity.saturating_sub(busy);
    for i in want {
        if room > 0 {
            room -= 1;
            continue;
        }
        let Some(d) = disks.get_mut(i) else {
            continue;
        };
        for f in d.findings.iter_mut().filter(|f| f.level == Level::Drain) {
            f.level = Level::Suspect;
        }
        d.findings.push(Finding::new(
            Level::Suspect,
            Symptom::Server,
            format!(
                "its drain waits: at most {parity} disks of this server may drain or be out \
                 at once, and that many do"
            ),
        ));
        out.held.push(i);
    }
    out.held.sort_unstable();
    out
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

/// The bits of [`Sample::smart_seen`].
const SEEN_REALLOCATED: u8 = 1;
const SEEN_PENDING: u8 = 2;
const SEEN_OFFLINE_UNCORRECTABLE: u8 = 4;

/// The bits of [`Sample::smart_seen`] the SMART counters `s` reports set.
fn smart_mask(s: &Sample) -> u8 {
    let bit = |has: bool, bit: u8| if has { bit } else { 0 };
    bit(s.reallocated.is_some(), SEEN_REALLOCATED)
        | bit(s.pending.is_some(), SEEN_PENDING)
        | bit(
            s.offline_uncorrectable.is_some(),
            SEEN_OFFLINE_UNCORRECTABLE,
        )
}

/// Adds `sample` to `history` (oldest first), dropping samples older than a week and an hour
/// before it, and the oldest past [`MAX_SAMPLES`]. The sample carries which SMART counters the disk
/// ever reported, the history's newest sample's and its own ([`Sample::smart_seen`]).
pub fn keep(history: &mut Vec<Sample>, mut sample: Sample) {
    sample.smart_seen = history.last().map_or(0, |p| p.smart_seen) | smart_mask(&sample);
    let oldest = sample.at.saturating_sub(WEEK + 3600);
    history.push(sample);
    history.retain(|s| s.at >= oldest);
    if history.len() > MAX_SAMPLES {
        let extra = history.len() - MAX_SAMPLES;
        history.drain(..extra);
    }
}
