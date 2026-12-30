//! The node's side of a data disk's life: the burn-in it starts on the operator's request, the
//! monitoring that looks at every data disk every 10 minutes, the rows and events that reach
//! Turso, and the steps that make a disk safe to pull.
//!
//! - `POST /admin/disks/burnin` ([`start_burnin`]) checks a disk the way only the node can (the
//!   map's state for it, the live data on it, admission by init's SMART reading, the operator's
//!   confirmation naming the disk), wipes what the stores left on it and starts the run
//!   (`s3d::burnin`).
//! - [`run`] resumes burn-ins a restart cut off, samples every disk (SMART from init, the kernel's
//!   I/O errors, read times against the sibling disks), applies the rules of
//!   `azlin_proto::disklife::monitor`, turns every change into an event, writes the signed
//!   `disk_states` row, uploads the burn-in records that wait on the disks, rechecks the shard
//!   store's burn-in gate, and unmounts a disk that is out and empty so it can be pulled.
//!
//! The node never changes the signed map: a suspect disk's lower weight and a drain are advice
//! that `azctl map plan` and the liveness overlay act on.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::admin_doc::BurnInAnswer;
use azlin_proto::args;
use azlin_proto::disklife::burnin::{may_start, Progress, StartFacts};
use azlin_proto::disklife::health::{admit_on_node, DiskHealth};
use azlin_proto::disklife::monitor::{
    self, bound_server, findings, verdict, Assessment, Faults, Finding, Level, Limits, Sample,
    ServerDisk, Symptom,
};
use azlin_proto::disklife::{lifecycle, DiskRow, LifeFacts, Lifecycle, SignedRow};
use azlin_proto::hrana::Stmt;
use azlin_proto::inventory::{BurnInResult, InvDisk};
use azlin_proto::outcome::Read;
use azlin_proto::placement::{ClusterMap, DiskState};
use serde::{Deserialize, Serialize};

use super::burnin::{self, BurnInDisk, RunRecord};
use super::health::HealthFiles;
use super::map::MayDelete;
use super::store::shard::reader::ReadStats;
use super::Node;
use crate::util::{now, safe_fs};
use azlin_proto::units::{Millis, Secs, UnixSecs};

/// How often every disk is looked at on the image, and in process mode.
pub const LOOK_SECS: azlin_proto::units::Secs = azlin_proto::cadence::DISK_LOOK;
const LOOK_SECS_PROCESS: u64 = 60;
/// A disk's row is written when it changes, and at least this often (at a look: a healthy row
/// is at most `ROW_SECS + LOOK_SECS` old; azctl's stale line is past that).
pub const ROW_SECS: azlin_proto::units::Secs = azlin_proto::cadence::DISK_ROW;
/// The history and totals of a disk, kept on the disk itself.
const HISTORY_FILE: &str = "disklife.json";
const HISTORY_MAX_BYTES: u64 = 1 << 20;

/// One data disk of this node, as a burn-in and the monitoring need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDisk {
    /// The data directory's label (`azlin-data3`).
    pub label: String,
    /// The data directory, the disk's file system.
    pub dir: PathBuf,
    /// The kernel's name of the whole disk (`sdc`); the label in process mode.
    pub dev: String,
    /// The serial, or the number of its file system when it reports none
    /// ([`super::inventory::ToldBy::number`]): in signed records (sealed in Turso), never in plain rows.
    pub serial: String,
    pub tag: String,
    /// The inventory's view of it (model, size, rotation, zones): admission reads it.
    pub inv: InvDisk,
    /// The bay ([`slot_of`]).
    pub slot: String,
}

impl DataDisk {
    pub fn burnin_disk(&self) -> BurnInDisk {
        BurnInDisk {
            label: self.label.clone(),
            dir: self.dir.clone(),
            serial: self.serial.clone(),
            tag: self.tag.clone(),
            model: self.inv.model.clone(),
            capacity_bytes: self.inv.size_bytes,
        }
    }
}

/// `POST /admin/disks/burnin`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BurnInRequest {
    /// The disk: its label, tag, serial or kernel name.
    pub disk: String,
    /// The serial or the tag again, typed by the operator: the confirmation that this disk's
    /// contents may go.
    #[serde(default)]
    pub confirm: String,
    /// The operator confirmed the wipe.
    #[serde(default)]
    pub wipe: bool,
    /// The disk is blank (no file system yet): have init format it as the next data disk, then
    /// burn it in ([`format_plan`]).
    #[serde(default)]
    pub format: bool,
}

/// What a burn-in with `format` does to a blank disk: `(kernel name, data label, tag)`. `blank`
/// are init's blank disks with their serials (none when the disk reports none), `used` the data
/// labels taken. The disk must be one of them, named by kernel name, tag or serial and confirmed
/// by its serial or tag, and its
/// model must pass admission's model rules (a local VM's virtual disks are taken as they are).
/// Its SMART reading comes once it is a data disk, at the burn-in's own admission.
pub fn format_plan(
    blank: &[(InvDisk, Option<String>)],
    req: &BurnInRequest,
    used: &[String],
    virtual_disks: bool,
) -> Result<(String, String, String), (u16, String)> {
    let n = req.disk.trim();
    let serial_is = |s: &Option<String>, v: &str| s.as_deref().is_some_and(|s| s.trim() == v);
    let Some((d, serial)) = blank
        .iter()
        .find(|(d, s)| !n.is_empty() && (d.dev == n || d.tag == n || serial_is(s, n)))
    else {
        return Err((404, format!("no blank disk {n:?} on this node")));
    };
    let c = req.confirm.trim();
    if !req.wipe || c.is_empty() || !(serial_is(serial, c) || c == d.tag) {
        return Err((
            409,
            format!(
                "formatting {} overwrites it: confirm with its serial or its tag {}",
                d.dev, d.tag
            ),
        ));
    }
    if !virtual_disks {
        if let azlin_proto::inventory::Verdict::Refuse { why } =
            azlin_proto::inventory::admit_model(d)
        {
            return Err((409, format!("the disk is refused: {why}")));
        }
    }
    let label = super::health::next_data_label(used)
        .ok_or((409, "every data label is taken".to_string()))?;
    Ok((d.dev.clone(), label, d.tag.clone()))
}

/// How long s3d waits for init to format and mount a blank disk.
const FORMAT_WAIT: Duration = Duration::from_secs(900);

/// `POST /admin/disks/burnin` with `format` for a blank disk: init is asked to format it as the
/// next data disk, and once it is mounted the burn-in starts on it as on any new data disk. The
/// answer comes at once; the outcome is a `burnin` event.
async fn start_format(
    node: &Arc<Node>,
    req: &BurnInRequest,
) -> Result<BurnInAnswer, (u16, String)> {
    let keys = node.store_keys.clone();
    let blank = blocking(move || {
        super::inventory::blank_disks()
            .iter()
            .map(|dev| {
                let role = azlin_proto::inventory::DiskRole::Blank;
                let (disk, told_by) = super::inventory::empty_disk(&keys, dev, role);
                (disk, told_by.serial().map(String::from))
            })
            .collect::<Vec<_>>()
    })
    .await
    .ok_or((500, "the blank disks could not be listed".to_string()))?;
    // the labels of the disks s3d has open AND those init finds on the node: a disk whose format
    // was cut off carries one and mounts as nothing (REVIEW28 B7-15)
    let open: Vec<String> = node.store.disks().iter().map(|d| d.label.clone()).collect();
    let used = super::health::labels_in_use(
        &open,
        blocking(super::inventory::labels_answer)
            .await
            .flatten()
            .as_ref(),
    );
    let (dev, label, tag) = format_plan(
        &blank,
        req,
        &used,
        super::platform::Platform::current().is_vm(),
    )?;
    let answer = super::health::format_answer_path(&dev);
    match std::fs::remove_file(&answer) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err((500, format!("{}: {e}", answer.display()))),
    }
    super::disks::request_format(&dev, &label).map_err(|e| (500, e))?;
    super::status::status_event(
        azlin_proto::events::EventKind::Burnin,
        format!("{dev} (disk {tag}): formatting as {label} for its burn-in; the operator confirmed the wipe"),
    );
    let n = node.clone();
    let (d2, l2, t2) = (dev.clone(), label.clone(), tag.clone());
    tokio::spawn(async move { after_format(n, d2, l2, t2).await });
    Ok(BurnInAnswer::Formatting {
        formatting: dev,
        label,
        tag,
    })
}

/// Waits for init's answer to a format, then picks the new disk up and starts its burn-in.
async fn after_format(node: Arc<Node>, dev: String, label: String, tag: String) {
    let answer = super::health::format_answer_path(&dev);
    let deadline = std::time::Instant::now() + FORMAT_WAIT;
    let outcome = loop {
        match crate::util::safe_fs::read_regular(&answer, 64 * 1024) {
            Ok(b) => {
                break serde_json::from_slice::<super::health::FormatAnswer>(&b)
                    .map_err(|e| format!("{}: {e}", answer.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => break Err(format!("{}: {e}", answer.display())),
        }
        if std::time::Instant::now() > deadline {
            break Err(format!(
                "init did not answer within {} s",
                FORMAT_WAIT.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    };
    let failed = |why: String| {
        crate::event!(
            log::Level::Error,
            "burnin",
            "{dev} (disk {tag}): the format as {label} failed: {why}; no burn-in started"
        );
    };
    match outcome {
        Ok(a) if a.ok => {}
        Ok(a) => return failed(a.error.unwrap_or_else(|| "no reason given".into())),
        Err(e) => return failed(e),
    }
    if let Err(e) = super::disks::rescan(&node).await {
        crate::event!(
            log::Level::Error,
            "burnin",
            "{dev} (disk {tag}): formatted as {label}, but the rescan that would pick it up did not run: {e}; no burn-in started"
        );
        return;
    }
    // Looked up again: a disk that reports no serial number is told by the file system that it got just
    // now, so its tag is another one than the operator confirmed. That it is the same disk is
    // known by its name, which holds until the next start.
    let n = node.clone();
    let made = blocking(move || data_disks(&n))
        .await
        .and_then(|disks| disks.into_iter().find(|d| d.label == label && d.dev == dev));
    let Some(disk) = made else {
        return failed("formatted, but it is not among the data disks".to_string());
    };
    let req = BurnInRequest {
        disk: disk.label,
        confirm: disk.tag,
        wipe: true,
        format: false,
    };
    if let Err((_, why)) = burnin_data_disk(&node, &req).await {
        failed(format!("formatted, but the burn-in did not start: {why}"));
    }
}

/// Which disk a request names: its label, its tag, its serial or its kernel name.
pub fn pick<'a>(disks: &'a [DataDisk], name: &str) -> Option<&'a DataDisk> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    disks
        .iter()
        .find(|d| d.label == n || d.tag == n || d.serial.trim() == n || d.dev == n)
}

/// The operator confirmed the wipe of this disk: `wipe` set and `confirm` its serial or tag (not
/// its label, which another disk takes after a swap).
pub fn confirmed(req: &BurnInRequest, d: &DataDisk) -> bool {
    let c = req.confirm.trim();
    req.wipe && !c.is_empty() && (c == d.serial.trim() || c == d.tag)
}

/// `/sys/block/<dev>/stat`: reads completed and the milliseconds spent reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlockStat {
    pub reads: u64,
    pub read_ms: u64,
}

impl BlockStat {
    /// Fields 1 (reads completed) and 4 (milliseconds spent reading) of the kernel's line.
    pub fn parse(text: &str) -> Option<BlockStat> {
        let mut f = text.split_whitespace();
        let reads = f.next()?.parse().ok()?;
        let _merged = f.next()?;
        let _sectors = f.next()?;
        let read_ms = f.next()?.parse().ok()?;
        Some(BlockStat { reads, read_ms })
    }
}

/// Reads that timed out within the hour before `now` on one disk, from the store's running count
/// as each look saw it (`seen`: `(at, count)`, oldest first). The count of the last look before
/// the hour is the baseline; without a look that old, the first one's (what timed out before the
/// node's first look is left out rather than guessed). A count that went down started again.
pub fn timeouts_within_hour(seen: &[(i64, u64)], now: i64) -> u64 {
    let start = now.saturating_sub(HOUR_SECS);
    let from = seen.iter().rposition(|(at, _)| *at <= start).unwrap_or(0);
    let Some((_, base)) = seen.get(from) else {
        return 0;
    };
    // a count that went down started again (a disk taken back opens a new reader)
    let (total, _) = seen
        .iter()
        .skip(from + 1)
        .fold((0u64, *base), |(total, last), (_, n)| {
            (monitor::advance(total, last, *n), *n)
        });
    total
}

/// The read timeouts' window.
const HOUR_SECS: i64 = 3600;

/// Keeps the looks of the last hour, and the last one before it as its baseline.
fn keep_hour(seen: &mut Vec<(i64, u64)>, now: i64) {
    let start = now.saturating_sub(HOUR_SECS);
    let before = seen.iter().filter(|(at, _)| *at <= start).count();
    if before > 1 {
        seen.drain(..before - 1);
    }
}

/// A process-mode disk's statistics: no `/sys/block` stands behind a directory, so the store's
/// own count of its reads and the milliseconds they took stand in for the kernel's.
pub fn store_stat(r: &ReadStats) -> BlockStat {
    BlockStat {
        reads: r.preads,
        read_ms: r.read_ms.get(),
    }
}

/// The mean time of a read between two looks; None without reads, or when the counters went
/// back (a disk plugged in again).
pub fn read_ms(prev: BlockStat, now: BlockStat) -> Option<u32> {
    let reads = now.reads.checked_sub(prev.reads).filter(|r| *r > 0)?;
    let ms = now.read_ms.checked_sub(prev.read_ms)?;
    u32::try_from(ms / reads).ok()
}

/// The bay of a disk: the enclosure's name of its slot (an `enclosure_device:<name>` entry in
/// its sysfs device directory), else its SCSI address; empty when neither is known.
pub fn slot_of(entries: &[String], scsi_address: Option<&str>) -> String {
    if let Some(name) = entries
        .iter()
        .find_map(|e| e.strip_prefix("enclosure_device:"))
    {
        return name.to_string();
    }
    scsi_address
        .map(|a| format!("SCSI {a}"))
        .unwrap_or_default()
}

/// The map's id and state of the disk `tag` of this server.
pub fn map_disk(map: Option<&ClusterMap>, node_id: u64, tag: &str) -> Option<(u32, DiskState)> {
    map?.disks
        .iter()
        .find(|k| k.tag == tag && u64::from(k.server) == node_id)
        .map(|k| (k.id, k.state))
}

/// The sample of one look at a disk: the reading's counters, the running I/O error total
/// advanced by the store's count of failed reads, the scrub's total, the read times.
pub fn sample(
    at: i64,
    health: Option<&DiskHealth>,
    prev: Option<&Sample>,
    io_raw: Option<u64>,
    scrub_bad: u64,
    read_ms: Option<u32>,
    siblings_read_ms: Option<u32>,
) -> Sample {
    // a reading init took a day or more ago is no reading now: its counters stop counting, so
    // a disk whose SMART reads stopped is a finding (monitor's silent counter), never "as it
    // was" (TESTREVIEW27 monitor_tests.rs:40)
    let h = health.filter(|h| {
        h.smart.readable && at.saturating_sub(h.at) < monitor::SILENT_COUNTER_SECS.to_i64()
    });
    let (total, last_raw) = prev
        .map(|p| (p.io_errors, p.io_errors_raw))
        .unwrap_or((0, 0));
    let (io_errors, io_errors_raw) = match io_raw {
        Some(raw) => (monitor::advance(total, last_raw, raw), raw),
        None => (total, last_raw),
    };
    Sample {
        at,
        reallocated: h.and_then(|h| h.smart.reallocated),
        pending: h.and_then(|h| h.smart.pending),
        offline_uncorrectable: h.and_then(|h| h.smart.offline_uncorrectable),
        // which counters the disk ever reported: `monitor::keep` carries it from the history
        smart_seen: 0,
        io_errors,
        io_errors_raw,
        scrub_bad,
        read_ms,
        siblings_read_ms,
        temp_c: h.and_then(|h| h.smart.temp_c),
        power_on_hours: h.and_then(|h| h.smart.power_on_hours),
        smart_failed: h.is_some_and(|h| h.smart.passed == Some(false) || h.predicts_failure),
    }
}

/// What the node said about a disk last, to turn changes into events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub lifecycle: Lifecycle,
    pub level: Level,
    pub hot: bool,
}

/// What admission's verdict on a disk the map does not hold (`in_map` false) says: a refusal
/// (drive-managed SMR, a failed self-test, a predicted failure) is the operator's, a warning the
/// watcher pages as disk-attention, once per reason (`said` keeps the last one). CHAOSSTORE28
/// smr-disk-refused: `server confirm` refused the disk, and the node that holds it said nothing.
pub fn admission_event(
    label: &str,
    tag: &str,
    in_map: bool,
    verdict: azlin_proto::inventory::Verdict,
    said: &mut Option<String>,
) -> Option<(log::Level, String)> {
    let refused = match verdict {
        azlin_proto::inventory::Verdict::Refuse { why } if !in_map => Some(why),
        _ => None,
    };
    if refused == *said {
        return None;
    }
    said.clone_from(&refused);
    refused.map(|why| {
        (
            log::Level::Warn,
            format!("{label} (disk {tag}): admission refuses it, so it cannot join the map: {why}"),
        )
    })
}

/// The events of a change: what needs the operator (a suspect disk, heat, "safe to remove") is a
/// warning, a disk that should drain or go out an error, the rest information.
pub fn transitions(
    label: &str,
    tag: &str,
    slot: &str,
    old: Option<&Seen>,
    new: &Seen,
    reasons: &[String],
) -> Vec<(log::Level, String)> {
    let name = if slot.is_empty() {
        format!("{label}, disk {tag}")
    } else {
        format!("{label} in {slot}, disk {tag}")
    };
    let why = if reasons.is_empty() {
        "no reason given".to_string()
    } else {
        reasons.join("; ")
    };
    let mut out = Vec::new();
    let Some(o) = old else {
        out.push((
            log::Level::Info,
            format!("{name}: {}", new.lifecycle.as_str()),
        ));
        return out;
    };
    let mut level_said = false;
    if o.lifecycle != new.lifecycle {
        out.push(match new.lifecycle {
            Lifecycle::SafeToRemove => {
                (
                    log::Level::Warn,
                    format!(
                    "{name}: safe to remove ({}): it is out of the map and nothing on it is needed",
                    if slot.is_empty() { "the bay is unknown" } else { slot }
                ),
                )
            }
            Lifecycle::DrainAdvised => {
                level_said = true;
                (log::Level::Error, format!("{name}: should drain: {why}"))
            }
            // the map has it in, yet it refuses every shard
            Lifecycle::Untested
                if matches!(
                    o.lifecycle,
                    Lifecycle::Serving | Lifecycle::Suspect | Lifecycle::DrainAdvised
                ) =>
            {
                (
                    log::Level::Error,
                    format!(
                        "{name}: takes no shards: its burn-in marker is gone or not this node's \
                         (`azctl disk burnin` it again, or take it out of the map)"
                    ),
                )
            }
            Lifecycle::Suspect => {
                level_said = true;
                (
                    log::Level::Warn,
                    format!("{name}: suspect, the next map should lower its weight: {why}"),
                )
            }
            Lifecycle::BurnInFailed => (
                log::Level::Warn,
                format!("{name}: its burn-in failed; it takes no shards"),
            ),
            l => (
                log::Level::Info,
                format!("{name}: {} (was {})", l.as_str(), o.lifecycle.as_str()),
            ),
        });
    }
    if o.level != new.level && !level_said {
        out.push(match new.level {
            Level::Suspect if new.level > o.level => {
                (log::Level::Warn, format!("{name}: suspect: {why}"))
            }
            Level::Drain if new.level > o.level => {
                (log::Level::Error, format!("{name}: should drain: {why}"))
            }
            Level::OutNow => (log::Level::Error, format!("{name}: out now: {why}")),
            l => (
                log::Level::Info,
                format!("{name}: its health is {} again", l.as_str()),
            ),
        });
    }
    if new.hot && !o.hot {
        out.push((
            log::Level::Warn,
            format!("{name}: hotter than 55 C (a fan or a hot rack?)"),
        ));
    }
    out
}

/// The `disk_states` upsert of a signed row.
pub fn disk_state_stmt(r: &SignedRow) -> Stmt {
    Stmt::new(
        "insert into disk_states (node_id, disk_tag, lifecycle, updated_at, body, sig) values (?, ?, ?, ?, ?, ?) on conflict(node_id, disk_tag) do update set lifecycle = excluded.lifecycle, updated_at = excluded.updated_at, body = excluded.body, sig = excluded.sig",
        args![
            r.node_id,
            r.tag.as_str(),
            r.lifecycle.as_str(),
            r.updated_at,
            r.body.as_str(),
            r.sig.as_str()
        ],
    )
}

/// The `burnin_records` insert of a waiting record, its body sealed to the operator's inventory
/// key; a record Turso has already is left alone.
pub fn burnin_record_stmt(r: &RunRecord, body_sealed: &str) -> Stmt {
    let rec = &r.record;
    let result = match rec.result {
        BurnInResult::Passed => "passed",
        BurnInResult::Failed => "failed",
        BurnInResult::Aborted => "aborted",
    };
    Stmt::new(
        "insert into burnin_records (run_id, node_id, disk_tag, result, started_at, finished_at, body_sealed, sig) values (?, ?, ?, ?, ?, ?, ?, ?) on conflict(run_id) do nothing",
        args![
            rec.run_id.as_str(),
            rec.node_id,
            rec.tag.as_str(),
            result,
            rec.started_at,
            rec.finished_at,
            body_sealed,
            r.sig.as_str()
        ],
    )
}

/// A run's progress as the admin endpoint and `azctl disk status` show it.
pub fn progress_view(p: &Progress) -> azlin_proto::admin_doc::BurnInView {
    let permille = p.total_permille();
    let elapsed = p.updated_at.saturating_sub(p.started_at).max(0);
    let eta = (permille > 0 && permille < 1000 && p.result.is_none())
        .then(|| elapsed.saturating_mul(i64::from(1000 - permille)) / i64::from(permille));
    azlin_proto::admin_doc::BurnInView {
        run_id: p.run_id.clone(),
        label: p.label.clone(),
        tag: p.tag.clone(),
        phase: p.phase,
        phase_permille: p.phase_permille,
        permille,
        started_at: UnixSecs::new(p.started_at),
        updated_at: UnixSecs::new(p.updated_at),
        eta_secs: eta.and_then(Secs::from_i64),
        target: p.target,
        written: p.written,
        verified: p.verified,
        mismatches: p.mismatches,
        read_errors: p.read_errors,
        write_errors: p.write_errors,
        slow_reads: p.slow_reads,
        max_read_ms: Millis::new(p.max_read_ms),
        write_mbps: p.write_mbps,
        read_mbps: p.read_mbps,
        short_test: p.short_test,
        long_test: p.long_test,
        result: p.result,
        reason: p.reason.clone(),
    }
}

// ---- the node ----------------------------------------------------------------------------------

/// What the node keeps about one disk between looks.
#[derive(Debug, Default)]
struct Watch {
    /// A week of samples, oldest first (also on the disk, [`HISTORY_FILE`]).
    history: Vec<Sample>,
    /// The kernel's block counters at the last look.
    stat: Option<BlockStat>,
    /// What the last look said, for the events.
    seen: Option<Seen>,
    /// The row of the last look.
    row: Option<DiskRow>,
    /// The row Turso holds (the last one written) and when it was written: a change is judged
    /// against it, so a write that failed is tried again at the next look, not an hour later.
    written: Option<DiskRow>,
    row_written_at: i64,
    /// Needles the deep scrub found bad (`note_scrub_bad`), a running total.
    scrub_bad: u64,
    /// The disk was asked to be unmounted for pulling.
    unmount_asked: bool,
    /// The v1 store was told to write nothing there while a burn-in runs.
    v1_paused: bool,
    /// The marker that says whether an evacuation holds the disk could not be looked at when the burn-in
    /// ended, and the node said so ([`v1_back_after_burnin`]): said once, until a look settles it.
    v1_unlooked: bool,
    /// The shard store's last refusal of the disk, to say each change once.
    gate: Option<String>,
    /// Admission's last refusal of the disk while the map does not hold it ([`admission_event`]).
    refused: Option<String>,
    /// The history was read from the disk.
    loaded: bool,
    /// The store's count of timed-out reads as each look of the last hour saw it.
    timeouts: Vec<(i64, u64)>,
    /// When the node last said the disk has no SMART reading (TR27-T5): a disk that stays unread is told
    /// again every [`NO_READING_AGAIN`], so the `disk-attention` page, an event class that closes a day
    /// after its last event, follows the condition and not the age of its first report.
    unread_said: Option<i64>,
}

impl Watch {
    /// Whether the node says now that the disk has no SMART reading: `unread` is this look's finding.
    /// Told when it begins - `told_now` when the look already said something of the disk (the change of
    /// its level is the first telling) - and again every [`NO_READING_AGAIN`] while it lasts; a reading
    /// that returns forgets it.
    fn unread_due(&mut self, unread: bool, told_now: bool, t: i64) -> bool {
        if !unread {
            self.unread_said = None;
            return false;
        }
        if told_now {
            self.unread_said = Some(t);
            return false;
        }
        let due = self
            .unread_said
            .is_none_or(|said| t.saturating_sub(said) >= NO_READING_AGAIN.to_i64());
        if due {
            self.unread_said = Some(t);
        }
        due
    }
}

/// A disk without a SMART reading is told again this often while it lasts ([`Watch::unread_said`]): twice
/// inside the day the `disk-attention` page (an event) stays open after an event.
pub const NO_READING_AGAIN: Secs = Secs::hours(12);

/// What one look at one disk brings: its reading, the store's counts, the faults seen now.
struct Look<'a> {
    t: UnixSecs,
    health: Option<&'a DiskHealth>,
    io_raw: Option<u64>,
    timeouts_raw: Option<u64>,
    stat: Option<BlockStat>,
    vanished: bool,
    write_failed: bool,
    /// This disk's mean read time since the last look, and the siblings' median.
    own: Option<u32>,
    siblings: Option<u32>,
}

/// What one look says of one disk before the admission and the v1 store come into it: what [`say`] takes.
struct Told<'a> {
    /// The disk's map id and state, when the map holds it.
    map: Option<(u32, DiskState)>,
    /// A burn-in runs on it now.
    running: bool,
    /// Its last burn-in failed.
    burnin_failed: bool,
    /// Its burn-in marker is there and the node's own.
    marker_ok: bool,
    /// The live bytes on it.
    live: u64,
    /// What the rules found about the disk alone (after the bound across the server's disks).
    found: Vec<Finding>,
    /// The newest sample, for the verdict's weight and heat.
    newest: Option<&'a Sample>,
}

/// What [`say`] made of a look: the verdict, the lifecycle it moves to, and what it saw (the node's record of it).
struct Said {
    a: Assessment,
    life: Lifecycle,
    seen: Seen,
}

/// What one look says of one disk: the verdict of its findings, the lifecycle it moves to, the events of the change
/// ([`transitions`], pushed to `events`), and - TR27-T5 - the repeat of "this disk has no SMART reading", which the node
/// tells again every [`NO_READING_AGAIN`] while it lasts, because the page that follows an event closes a day after the
/// last one and the condition does not end by age. The finding is read before the verdict consumes the findings, and the
/// level change counts as the first telling. `e` is the disk's record: its `seen` is NOT replaced here ([`look`] does it
/// after the admission and the v1 store, as before). `look` and the TR27-T5 test both call it, so a change that drops or
/// reorders the telling turns that test red (X-DELTA-NODE6-7: the test kept a copy of these lines of its own).
fn say(
    e: &mut Watch,
    d: &DataDisk,
    told: Told<'_>,
    t: i64,
    events: &mut Vec<(log::Level, String)>,
) -> Said {
    // TR27-T5: the finding that the disk has no SMART reading, before the verdict consumes it
    let unread = told
        .found
        .iter()
        .find(|f| f.symptom == Symptom::NoReading)
        .map(|f| f.reason.clone());
    let a = verdict(told.found, told.newest, &Limits::default());
    let facts = LifeFacts {
        map_state: told.map.map(|m| m.1),
        burnin_running: told.running,
        burnin_failed: told.burnin_failed,
        marker_ok: told.marker_ok,
        level: Some(a.level),
        live: Some(told.live),
    };
    let life = lifecycle(&facts);
    let seen = Seen {
        lifecycle: life,
        level: a.level,
        hot: a.hot,
    };
    events.extend(transitions(
        &d.label,
        &d.tag,
        &d.slot,
        e.seen.as_ref(),
        &seen,
        &a.reasons,
    ));
    // a disk whose SMART cannot be read is told again while it lasts: the page that follows an
    // event closes a day after the last one, and the condition does not end by age (TR27-T5)
    let told_now = events.iter().any(|(l, _)| *l <= log::Level::Warn);
    if e.unread_due(unread.is_some(), told_now, t) {
        if let Some(why) = &unread {
            events.push((
                log::Level::Warn,
                format!("{} (disk {}): {why}", d.label, d.tag),
            ));
        }
    }
    Said { a, life, seen }
}

/// What [`DiskLife::judge`] found about a disk at a look.
struct Judged {
    found: Vec<Finding>,
    newest: Option<Sample>,
    advised_before: bool,
}

/// What a disk keeps about itself in [`HISTORY_FILE`].
#[derive(Debug, Default, Serialize, Deserialize)]
struct HistoryFile {
    v: u32,
    history: Vec<Sample>,
    scrub_bad: u64,
    /// The read timeouts' looks of the last hour (`(at, the store's running count)`): kept, so a
    /// restart does not start the hour over (DURABLE27 round 2: a node restarted more often than
    /// hourly never counted a timing-out disk's hour). The count starts over with the store,
    /// which [`timeouts_within_hour`] takes as a new count.
    #[serde(default)]
    timeouts: Vec<(i64, u64)>,
}

/// The node's lifecycle state of its data disks.
#[derive(Default)]
pub struct DiskLife {
    /// By label.
    watch: Mutex<BTreeMap<String, Watch>>,
    /// The symptoms last paged as the server's own (most disks at once), and when: a change is
    /// paged at once, the same ones again a day later while they last.
    server_wide: Mutex<(Vec<Symptom>, i64)>,
}

impl DiskLife {
    /// The sample, the history and the findings of one look at the disk `label`: what `look` does per
    /// disk before the rules' bound across the server's disks. `file` is the history read from the disk at
    /// its first look. The one place a look becomes a verdict, so a test drives days of looks through it.
    fn judge(&self, label: &str, file: HistoryFile, look: Look<'_>) -> Judged {
        let t = look.t.get();
        let mut w = self.watch.lock().unwrap_or_else(|p| p.into_inner());
        let e = w.entry(label.to_string()).or_default();
        if !e.loaded {
            e.loaded = true;
            if e.history.is_empty() {
                e.history = file.history;
            }
            if e.timeouts.is_empty() {
                e.timeouts = file.timeouts;
            }
            e.scrub_bad = e.scrub_bad.max(file.scrub_bad);
        }
        let s = sample(
            t,
            look.health,
            e.history.last(),
            look.io_raw,
            e.scrub_bad,
            look.own,
            look.siblings,
        );
        monitor::keep(&mut e.history, s);
        if look.stat.is_some() {
            e.stat = look.stat;
        }
        if let Some(n) = look.timeouts_raw {
            e.timeouts.push((t, n));
            keep_hour(&mut e.timeouts, t);
        }
        let found = findings(
            &e.history,
            &Faults {
                write_failed: look.write_failed,
                vanished: look.vanished,
                read_timeouts: timeouts_within_hour(&e.timeouts, t),
            },
            &Limits::default(),
            look.t,
        );
        let advised_before = e
            .row
            .as_ref()
            .and_then(|r| r.assessment.as_ref())
            .is_some_and(|a| a.level >= Level::Drain);
        Judged {
            found,
            newest: e.history.last().cloned(),
            advised_before,
        }
    }

    /// The deep scrub found `n` bad needles on the disk `label` (one of the five drain
    /// counters).
    pub fn note_scrub_bad(&self, label: &str, n: u64) {
        let mut w = self.watch.lock().unwrap_or_else(|p| p.into_inner());
        let e = w.entry(label.to_string()).or_default();
        e.scrub_bad = e.scrub_bad.saturating_add(n);
    }

    /// The running total of bad or unreadable needles told for the disk `label` ([`DiskLife::note_scrub_bad`]):
    /// what the next look's sample carries to the drain rule.
    #[cfg(test)]
    pub(crate) fn scrub_bad_of(&self, label: &str) -> u64 {
        self.watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(label)
            .map_or(0, |w| w.scrub_bad)
    }

    /// The map disks of this node the monitoring rules say to drain (or take out now) and the
    /// map still has In: the PG engine and the writers act on them as draining.
    pub fn drain_advised(&self) -> std::collections::BTreeSet<u32> {
        self.rows()
            .iter()
            .filter(|r| {
                r.assessment
                    .as_ref()
                    .is_some_and(|a| a.level >= Level::Drain)
            })
            .filter(|r| r.map_state == Some(DiskState::In))
            .filter_map(|r| r.map_disk)
            .collect()
    }

    /// The rows of the last look.
    pub fn rows(&self) -> Vec<DiskRow> {
        self.watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .filter_map(|w| w.row.clone())
            .collect()
    }
}

/// Whether this node runs outside the image (its "disks" are directories). The same test as the
/// hardware report's, so both name the disks alike.
fn process_mode() -> bool {
    super::platform::Platform::current().is_process()
}

/// The bay of the disk `dev`, from sysfs.
fn slot_for(dev: &str) -> String {
    let base = format!("/sys/block/{dev}/device");
    let entries: Vec<String> = std::fs::read_dir(&base)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let address = std::fs::read_link(&base)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
    slot_of(&entries, address.as_deref())
}

/// The node's data disks with their identities (sysfs reads: call off the async threads).
pub fn data_disks(node: &Node) -> Vec<DataDisk> {
    let process = process_mode();
    node.store
        .disks()
        .iter()
        .filter_map(|d| {
            let (inv, told_by) =
                super::inventory::data_disk(&node.store_keys, &d.dir, &d.label, process)?;
            let slot = if process {
                String::new()
            } else {
                slot_for(&inv.dev)
            };
            Some(DataDisk {
                label: d.label.clone(),
                dir: d.dir.clone(),
                dev: inv.dev.clone(),
                serial: told_by.number(),
                tag: inv.tag.clone(),
                inv,
                slot,
            })
        })
        .collect()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    match tokio::task::spawn_blocking(f).await {
        Ok(v) => Some(v),
        Err(e) => {
            log::error!(target: "azlin::disk", "a disk task panicked: {e}");
            None
        }
    }
}

/// The map's id and state of `tag` in the map this node holds.
fn in_map(node: &Node, tag: &str) -> Option<(u32, DiskState)> {
    let current = node.control.map().and_then(|m| m.current());
    map_disk(current.as_ref().map(|c| &c.map), node.node_id, tag)
}

/// Bytes of live data on the disk: v1 pieces, plus the shards the shard store holds there when it
/// has the disk open. A disk the map does not place (out, or not listed) holds no shard the
/// cluster counts on. An index that cannot be read, and a failed disk's, count as not empty, and
/// so does a disk with shard volumes while the node holds no map yet to say whether they count
/// (a fresh start, a map cache that was refused). A disk that holds the metadata group's files
/// or their mirror is never empty: it is never offered for pulling while meta.db and raft.db are
/// open on it (R01).
async fn live_bytes(side: &DiskSide<'_>, d: &DataDisk, map: Option<(u32, DiskState)>) -> u64 {
    let meta = holds_meta_at(side.meta_paths, &d.dir);
    stored_bytes(side, d, map)
        .await
        .saturating_add(u64::from(meta))
}

/// What the disks' counting and a burn-in's wipe take from the node: its shard store, its
/// metadata paths, whether it holds a map, its v1 store and the disks' watch. The node passes its
/// own ([`DiskSide::of`]); a test its own (DURABLE27 round 2: they were tested only through the
/// helpers they call).
pub(crate) struct DiskSide<'a> {
    pub shards: Option<&'a super::store::shard::ShardStore>,
    pub meta_paths: &'a super::placed::MetaPaths,
    /// The node holds a map (a current one): without one, shard volumes count as live.
    pub has_map: bool,
    pub store: &'a super::store::Store,
    pub life: &'a DiskLife,
}

impl<'a> DiskSide<'a> {
    pub(crate) fn of(node: &'a Node) -> DiskSide<'a> {
        DiskSide {
            shards: node.shards.get().map(|s| &*s.store),
            meta_paths: &node.meta_paths,
            has_map: node.control.map().and_then(|m| m.current()).is_some(),
            store: &node.store,
            life: &node.disklife,
        }
    }
}

/// [`live_bytes`] without the metadata group's files: what a burn-in's wipe would take. A burn-in
/// never touches them (the wipe removes the shard store, the pattern files leave the node's own
/// files their reserve), so the first data disk of a server without a metadata SSD, which holds
/// the group from the node's first start, is burned in as every other disk before the map.
async fn stored_bytes(side: &DiskSide<'_>, d: &DataDisk, map: Option<(u32, DiskState)>) -> u64 {
    let dir = d.dir.clone();
    // K5: bytes that cannot be counted are some, never none (a disk with data is not wiped as
    // an empty one)
    let v1 = blocking(move || -> std::io::Result<u64> {
        Ok(super::store::dir_bytes(&dir.join("volumes"))?
            .saturating_add(super::store::dir_bytes(&dir.join("cold"))?))
    })
    .await
    .map_or(1, |r| {
        r.unwrap_or_else(|e| {
            log::warn!(target: "azlin::disk", "{}: the volumes cannot be counted ({e})", d.label);
            1
        })
    });
    let v2 = match (side.shards, map) {
        // a failed disk's index is not read; what it holds is rebuilt from the other disks
        (Some(store), Some((id, _))) if store.is_failed(id) => 1,
        (Some(store), Some((id, _))) if store.has_disk(id) => {
            store.live_bytes(id).await.unwrap_or_else(|e| {
                log::warn!(target: "azlin::disk", "{}: the live shards cannot be counted ({e})", d.label);
                1
            })
        }
        (_, None) if !side.has_map => uncounted_volumes(d).await,
        // the map serves or drains this disk and the store has not got it open (the node is
        // starting, its index is rebuilding, it was detached): it holds shards that cannot be
        // counted, which are some, never none (REVIEW28 B3-4: a draining disk read as empty was
        // `Drained`, and AzCtl advised `disk state out`). An Out disk stays 0: its shards are
        // rebuilt elsewhere and "safe to remove" needs it.
        (_, Some((_, DiskState::In | DiskState::Draining))) => 1,
        _ => 0,
    };
    v1.saturating_add(v2)
}

/// Whether the disk at `dir` holds the metadata group's files (raft.db, meta.db, the snapshots)
/// or the Raft log's mirror, by the node's metadata paths `paths`: they lie on it, or a `meta/`
/// or `meta-mirror/` directory is there (left by another configuration of the node, it may still
/// be the only copy).
///
/// A directory that cannot be looked at (its stat fails) is not "none": the disk may hold the only copy of
/// the group's files, and a disk that cannot be counted is never empty and never offered for pulling
/// (X-DELTA-INTEGRITY3-12: `is_dir()` read the failure as "no `meta/` here").
fn holds_meta_at(paths: &super::placed::MetaPaths, dir: &Path) -> bool {
    paths.dir.starts_with(dir)
        || paths.mirror.as_ref().is_some_and(|m| m.starts_with(dir))
        // collapse-ok: a stat that fails is read as "holds", the safe side for a disk offered for pulling
        || ["meta", "meta-mirror"]
            .iter()
            .any(|sub| crate::util::present::dir(&dir.join(sub)).unwrap_or(true))
}

/// The files a burn-in's wipe takes from the disk at `dir`: its shard directory (volumes, index,
/// map id), nothing else. The metadata group's files beside it stay.
fn remove_shard_dir(dir: &Path) -> Result<(), String> {
    let shards = super::store::shard::volume::shard_dir(dir);
    match std::fs::remove_dir_all(&shards) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{}: {e}", shards.display())),
    }
}

/// 1 when the disk's shard directory holds volumes (or cannot be listed), else 0: shards the
/// store does not count right now, which a wipe must not take.
async fn uncounted_volumes(d: &DataDisk) -> u64 {
    let shards = super::store::shard::volume::shard_dir(&d.dir);
    blocking(move || super::store::shard::volume::volume_numbers(&shards))
        .await
        .map_or(1, |v| match v {
            Ok(numbers) => u64::from(!numbers.is_empty()),
            Err(_) => 1,
        })
}

/// `POST /admin/disks/burnin`: the checks, the wipe, the start. Errors are (HTTP status, why).
pub async fn start_burnin(node: &Arc<Node>, body: &[u8]) -> Result<BurnInAnswer, (u16, String)> {
    let req: BurnInRequest = azlin_proto::admin_doc::parse_object(body)
        .map_err(|e| (400, format!("the request: {e}")))?;
    may_empty(&node.maps.may_delete())?;
    match burnin_data_disk(node, &req).await {
        Err((404, _)) if req.format => start_format(node, &req).await,
        other => other,
    }
}

/// Whether a disk may be emptied now. A burn-in overwrites the whole disk, and while two maps are in
/// dispute nothing is deleted, not even on the operator's word: the dispute is settled first.
fn may_empty(may: &MayDelete) -> Result<(), (u16, String)> {
    match may {
        MayDelete::Yes => Ok(()),
        MayDelete::No(dispute) => Err((
            409,
            super::store::shard::order_refused("the burn-in", dispute),
        )),
    }
}

/// The health reading a burn-in's admission judges the disk with (K5-9): none while init has not
/// read it yet; a reading that does not read refuses the start (503). Read as "no reading", a
/// broken file skipped the SMR, TRIM, self-test and predicted-failure refusals.
pub(crate) fn admission_reading(
    label: &str,
    read: Read<DiskHealth>,
) -> Result<Option<DiskHealth>, (u16, String)> {
    match read {
        Read::Found(h) => Ok(Some(h)),
        Read::Absent => Ok(None),
        Read::Failed(e) => Err((
            503,
            format!("{label}: the disk's health reading does not read ({e}); burn-in refused until it does"),
        )),
    }
}

/// The burn-in of the data disk `req` names (not a blank one).
async fn burnin_data_disk(
    node: &Arc<Node>,
    req: &BurnInRequest,
) -> Result<BurnInAnswer, (u16, String)> {
    let n = node.clone();
    let disks = blocking(move || data_disks(&n))
        .await
        .ok_or((500, "the disks could not be listed".to_string()))?;
    let d = pick(&disks, &req.disk)
        .ok_or((404, format!("no data disk {:?} on this node", req.disk)))?
        .clone();
    let map = in_map(node, &d.tag);
    let health = admission_reading(&d.label, HealthFiles::detect().read(&d.dir))?;
    let facts = StartFacts {
        map_state: map.map(|m| m.1),
        live: stored_bytes(&DiskSide::of(node), &d, map).await,
        confirmed: confirmed(req, &d),
        running: node.burnins.running(&d.label),
        admission: admit_on_node(
            &d.inv,
            health.as_ref(),
            super::platform::Platform::current().is_vm(),
        ),
    };
    if let Err(why) = may_start(&facts) {
        // a burn-in asked for a disk that holds data, or one not confirmed, is the operator's
        // near miss: it is reported, not only answered
        crate::event!(
            log::Level::Warn,
            "burnin",
            "{}: burn-in refused: {why}",
            d.label
        );
        return Err((409, why.to_string()));
    }
    // asked again: the disk was looked at in between, and a format can have waited for minutes
    may_empty(&node.maps.may_delete())?;
    let n = node.clone();
    let d2 = d.clone();
    blocking(move || wipe(&DiskSide::of(&n), &d2, map))
        .await
        .ok_or((500, "the wipe did not run".to_string()))?
        .map_err(|e| (500, e))?;
    let run_id = node.burnins.start(d.burnin_disk()).map_err(|e| (409, e))?;
    super::status::status_event(
        azlin_proto::events::EventKind::Burnin,
        format!(
            "{} (disk {}): burn-in {run_id} requested; the operator confirmed the wipe",
            d.label, d.tag
        ),
    );
    Ok(BurnInAnswer::Started {
        run_id,
        label: d.label,
        tag: d.tag,
        slot: d.slot,
    })
}

/// What the stores left on a disk that is about to be burned in: the shard store closes it and
/// its (empty) shard directory goes (volumes, index, map id); the v1 store writes nothing there
/// while the run goes on.
fn wipe(side: &DiskSide<'_>, d: &DataDisk, map: Option<(u32, DiskState)>) -> Result<(), String> {
    if let (Some(store), Some((id, _))) = (side.shards, map) {
        store.close(id);
    }
    remove_shard_dir(&d.dir)?;
    if let Some(v1) = side.store.disk(&d.label) {
        v1.evacuating.store(true, Ordering::Relaxed);
        side.life
            .watch
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(d.label.clone())
            .or_default()
            .v1_paused = true;
    }
    Ok(())
}

/// What the end of a burn-in does to the v1 store's pause of the disk at `dir` (the pause [`wipe`] sets):
/// the disk is taken back when no evacuation of the operator's holds it - its EVACUATING marker is gone -
/// and left out while the marker stays. A marker whose stat fails is not a marker that is gone (a failed
/// stat read as "none" returned a disk to the v1 store that an evacuation was emptying,
/// X-DELTA-INTEGRITY3-12): that is the error, the disk stays out, and the caller asks again at its next look.
fn v1_back_after_burnin(v1: &super::store::Disk, dir: &Path) -> std::io::Result<()> {
    if !crate::util::present::present(&dir.join(super::store::EVACUATING_MARKER))? {
        v1.evacuating.store(false, Ordering::Relaxed);
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct AbortRequest {
    disk: String,
}

/// `POST /admin/disks/burnin-abort`.
pub async fn abort_burnin(
    node: &Arc<Node>,
    body: &[u8],
) -> Result<azlin_proto::admin_doc::BurnInAborting, (u16, String)> {
    let req: AbortRequest = azlin_proto::admin_doc::parse_object(body)
        .map_err(|e| (400, format!("the request: {e}")))?;
    let n = node.clone();
    let disks = blocking(move || data_disks(&n))
        .await
        .ok_or((500, "the disks could not be listed".to_string()))?;
    let d = pick(&disks, &req.disk).ok_or((404, format!("no data disk {:?}", req.disk)))?;
    if !node.burnins.abort(&d.label) {
        return Err((409, format!("no burn-in runs on {}", d.label)));
    }
    Ok(azlin_proto::admin_doc::BurnInAborting {
        aborting: d.label.clone(),
    })
}

/// `GET /admin/disks/life`: the rows of the last look and every burn-in.
pub fn status(node: &Node) -> azlin_proto::admin_doc::DiskLifeDoc {
    azlin_proto::admin_doc::DiskLifeDoc {
        disks: node.disklife.rows(),
        burnins: node.burnins.all().iter().map(progress_view).collect(),
    }
}

/// Resumes cut-off burn-ins, then looks at every disk on a fixed beat.
pub async fn run(node: Arc<Node>) {
    tokio::time::sleep(Duration::from_secs(15)).await;
    let n = node.clone();
    if let Some(disks) = blocking(move || data_disks(&n)).await {
        for d in disks {
            let b = node.burnins.clone();
            let label = d.label.clone();
            if let Some(Some(id)) = blocking(move || b.resume(d.burnin_disk())).await {
                log::info!(target: "azlin::burnin", "{label}: burn-in {id} resumed");
            }
        }
    }
    let every = if process_mode() {
        LOOK_SECS_PROCESS
    } else {
        LOOK_SECS.get()
    };
    loop {
        let looked_at = Placing::of(&node);
        let advised = node.disklife.drain_advised();
        let n = node.clone();
        let listed = blocking(move || data_disks(&n)).await;
        if let Some(disks) = &listed {
            look(&node, disks).await;
        }
        // new drain advice acts at once: the PG engine takes it on its next pass, which waited
        // up to 30 s (TESTROUND29 repair-budget: a failed disk's groups waited 65 s for the
        // advice that takes it out of their placement, and nothing was rebuilt meanwhile)
        if node.disklife.drain_advised() != advised {
            node.pg.kick.notify_one();
        }
        note_look(&node.startup, listed.is_some());
        if let Some(disks) = &listed {
            upload_records(&node, disks).await;
        }
        // a burn-in that ended sends its record now; a test that changed a disk's readings asks
        // for the next look now (`/admin/fault` smart_report_now); so does another map, or a disk
        // that failed or came back, since this look ([`Placing`]); otherwise the beat holds
        let mut waited = 0;
        while waited < every
            && !node.store.faults.take_disk_sample()
            && !Placing::of(&node).changed_since(&looked_at)
        {
            tokio::select! {
                _ = node.burnins.ended.notified() => break,
                _ = tokio::time::sleep(Duration::from_secs(1)) => waited += 1,
            }
        }
    }
}

/// What a look's verdicts follow from besides the disks' readings: the map this node holds and the
/// disks its shard store serves. A change of either ends the beat, so the next look comes at once
/// (TESTROUND29): a map that lets in a disk this node never burned in is paged
/// (`disk_attention`) within seconds, not at the next beat (it had such a disk In for 6 s between
/// two beats, and no look saw it); a disk taken back loses the drain advice its failed writes
/// earned within seconds (it kept it until the next beat and took no new shard).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Placing {
    epoch: Option<u64>,
    serving: Vec<u32>,
}

impl Placing {
    fn of(node: &Node) -> Placing {
        let mut serving = node
            .shards
            .get()
            .map(|s| s.store.serving_ids())
            .unwrap_or_default();
        serving.sort_unstable();
        Placing {
            epoch: node
                .control
                .map()
                .and_then(|m| m.current())
                .map(|c| c.map.epoch),
            serving,
        }
    }

    /// Whether the node took another map, or a disk failed or came back, since `looked`. A map
    /// gone (none held now) is no new one.
    fn changed_since(&self, looked: &Placing) -> bool {
        (self.epoch.is_some() && self.epoch != looked.epoch) || self.serving != looked.serving
    }
}

/// Tells the start how a look went: the drain advice waits for the first one that listed the disks
/// (K4-8). A look that could not list them is no look: the advice the group holds for this server
/// stays.
fn note_look(startup: &super::startup::Startup, listed: bool) {
    if listed {
        startup.disks_seen();
    }
}

/// What one look reads from a disk (blocking).
struct Raw {
    health: Option<DiskHealth>,
    io_raw: Option<u64>,
    /// The store's running count of the disk's reads that timed out.
    timeouts_raw: Option<u64>,
    stat: Option<BlockStat>,
    vanished: bool,
    marker: Option<String>,
}

/// Whether a disk looks gone from the answer of the stat of its data directory (process mode) or of its sysfs
/// entry: not there is gone; a stat that fails with the disk's own error (EIO, ESTALE, ENOTDIR: it does not
/// answer) is gone for this look - an OutNow finding, which pages and advises a drain: the safe side, nothing is
/// deleted or created; a shortage of the server's own (EMFILE, ENFILE, ENOMEM, a signal) says nothing about the
/// disk and is no verdict (X-DELTA-NODE5-9), where `is_dir()` / `exists()` read it as "vanished" (ARCH30-3).
fn gone(looked: std::io::Result<bool>) -> bool {
    match looked {
        Ok(there) => !there,
        Err(e) => !crate::util::ioclass::IoClass::of(&e).is_shortage(),
    }
}

fn read_raw(
    node_id: u64,
    sign_pubkey: &str,
    d: &DataDisk,
    process: bool,
    store_reads: Option<ReadStats>,
) -> Raw {
    let health = match HealthFiles::detect().read(&d.dir) {
        Read::Found(h) => Some(h),
        Read::Absent => None,
        // the monitor goes on with what else it reads; the reason is in the log
        Read::Failed(e) => {
            log::warn!(target: "azlin::disk", "{}: {e}", d.label);
            None
        }
    };
    let sysfs = |f: &str| std::fs::read_to_string(format!("/sys/block/{}/{f}", d.dev)).ok();
    let (stat, vanished) = if process {
        (
            store_reads.as_ref().map(store_stat),
            gone(crate::util::present::dir(&d.dir)),
        )
    } else {
        (
            sysfs("stat").and_then(|t| BlockStat::parse(&t)),
            gone(crate::util::present::present(Path::new(&format!(
                "/sys/block/{}",
                d.dev
            )))),
        )
    };
    Raw {
        health,
        // the reads the store asked of the disk that failed; the kernel's ioerr_cnt also counts
        // every command the disk refused, the health reader's own pass-through among them
        io_raw: store_reads.map(|r| r.io_errors),
        timeouts_raw: store_reads.map(|r| r.timeouts),
        stat,
        vanished,
        marker: burnin::marker_refusal(&d.dir, node_id, &d.tag, sign_pubkey),
    }
}

fn load_history(dir: &Path) -> HistoryFile {
    let path = dir.join(HISTORY_FILE);
    match safe_fs::read_regular(&path, HISTORY_MAX_BYTES) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
            log::warn!(target: "azlin::disk", "{}: {e}; the history starts over", path.display());
            HistoryFile::default()
        }),
        Err(_) => HistoryFile::default(),
    }
}

fn save_history(dir: &Path, f: &HistoryFile) {
    let path = dir.join(HISTORY_FILE);
    let res = serde_json::to_vec(f)
        .map_err(std::io::Error::other)
        .and_then(|b| crate::util::durable::DurableFile::new(&path).replace(&b));
    if let Err(e) = res {
        log::warn!(target: "azlin::disk", "{}: {e}", path.display());
    }
}

/// One disk at a look, between its own findings and the verdict the bound across the server's
/// disks leaves it.
struct Looked {
    raw: Raw,
    map: Option<(u32, DiskState)>,
    live: u64,
    /// The live shards on it, when the shard store has it open and serving.
    shards: Option<u64>,
    running: bool,
    last_run: Option<Progress>,
    /// The shard store's refusal of the disk (its burn-in marker), None when it takes shards.
    gate: Option<String>,
    /// What the rules found about the disk alone; the bound changes them.
    found: Vec<Finding>,
    /// The newest sample, for the verdict's weight and heat.
    newest: Option<Sample>,
    /// The last look advised it to drain: it keeps its place under the cap.
    advised_before: bool,
}

/// How often a server-wide symptom that lasts is paged again: the alert is an event a day long.
const SERVER_WIDE_AGAIN_SECS: i64 = 86_400;

/// Bounds the drain advice across this server's disks of the map (in or draining): no more
/// disks drain or are out at once than a group can lose, and a symptom most of them show at
/// once is the server's, which drains no disk and is paged (`disks_server_wide`).
fn bound_advice(node: &Node, looked: &mut [Looked], now: i64) {
    let placed: Vec<usize> = (0..looked.len())
        .filter(|i| {
            looked
                .get(*i)
                .is_some_and(|l| matches!(l.map, Some((_, DiskState::In | DiskState::Draining))))
        })
        .collect();
    let mut server: Vec<ServerDisk> = placed
        .iter()
        .filter_map(|i| looked.get(*i))
        .map(|l| ServerDisk {
            findings: l.found.clone(),
            advised_before: l.advised_before,
            draining: matches!(l.map, Some((_, DiskState::Draining))),
        })
        .collect();
    let parity = azlin_proto::placement::SHARDS - azlin_proto::placement::DATA_SHARDS;
    let bounded = bound_server(&mut server, parity);
    for (i, sd) in placed.iter().zip(server) {
        if let Some(l) = looked.get_mut(*i) {
            l.found = sd.findings;
        }
    }
    for h in &bounded.held {
        if let Some(l) = placed.get(*h).and_then(|i| looked.get(*i)) {
            log::info!(target: "azlin::disk", "map disk {:?}: its drain advice waits for room under the cap of {parity} disks at once", l.map.map(|m| m.0));
        }
    }
    let symptoms: Vec<Symptom> = bounded.server_wide.iter().map(|w| w.symptom).collect();
    let mut said = node
        .disklife
        .server_wide
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let again = now.saturating_sub(said.1) >= SERVER_WIDE_AGAIN_SECS;
    if !symptoms.is_empty() && (symptoms != said.0 || again) {
        let what: Vec<String> = bounded
            .server_wide
            .iter()
            .map(|w| format!("{} on {} of {} disks", w.symptom.describe(), w.disks, w.of))
            .collect();
        crate::event!(
            log::Level::Error,
            "disks_server_wide",
            "{} at once: a controller, a cable or the kernel, not the disks; no disk is advised to \
             drain for it",
            what.join("; ")
        );
        *said = (symptoms, now);
    } else if symptoms.is_empty() && !said.0.is_empty() {
        super::status::status_event(
            azlin_proto::events::EventKind::Disk,
            "the symptom most disks showed at once is gone".to_string(),
        );
        *said = (Vec::new(), 0);
    }
}

/// One look at every disk: samples, verdicts, events, rows, the gate, the unmount of a disk to
/// pull.
async fn look(node: &Arc<Node>, disks: &[DataDisk]) {
    let process = process_mode();
    let sign_pubkey = node.store_keys.sign_pubkey();
    // a disk's history is read from it once, at its first look
    let unloaded: Vec<bool> = {
        let w = node
            .disklife
            .watch
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        disks
            .iter()
            .map(|d| !w.get(&d.label).is_some_and(|x| x.loaded))
            .collect()
    };
    // each shard disk's reads, by label: its failed reads are process mode's I/O error counter,
    // its reads and their time process mode's block statistics
    let store_reads: std::collections::HashMap<String, ReadStats> = node
        .shards
        .get()
        .map(|svc| {
            svc.store
                .stats()
                .into_iter()
                .map(|s| (s.label, s.read))
                .collect()
        })
        .unwrap_or_default();
    let (node_id, pk, list) = (node.node_id, sign_pubkey, disks.to_vec());
    let Some(raws) = blocking(move || {
        list.iter()
            .zip(unloaded)
            .map(|(d, load)| {
                let file = if load {
                    load_history(&d.dir)
                } else {
                    HistoryFile::default()
                };
                let reads = store_reads.get(&d.label).copied();
                (read_raw(node_id, &pk, d, process, reads), file)
            })
            .collect::<Vec<_>>()
    })
    .await
    else {
        return;
    };
    // the read times first: each disk is compared with the median of the others
    let times: Vec<Option<u32>> = {
        let w = node
            .disklife
            .watch
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        disks
            .iter()
            .zip(raws.iter())
            .map(
                |(d, (r, _))| match (w.get(&d.label).and_then(|x| x.stat), r.stat) {
                    (Some(prev), Some(now)) => read_ms(prev, now),
                    _ => None,
                },
            )
            .collect()
    };
    let shard_stats = node
        .shards
        .get()
        .map(|s| s.store.stats())
        .unwrap_or_default();
    let mut stmts = Vec::new();
    let t = now();
    // each disk on its own first, then the drain advice bounded across the server's disks
    let mut looked: Vec<Looked> = Vec::with_capacity(disks.len());
    for (i, (d, (raw, file))) in disks.iter().zip(raws).enumerate() {
        let own = times.get(i).copied().flatten();
        let others: Vec<u32> = times
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .filter_map(|(_, x)| *x)
            .collect();
        let siblings = azlin_proto::disklife::burnin::median(&others);
        let map = in_map(node, &d.tag);
        let live = live_bytes(&DiskSide::of(node), d, map).await;
        // the live shards themselves, for the row (a drain's progress, the Health page)
        let shards = match (node.shards.get(), map) {
            (Some(svc), Some((id, _))) if svc.store.has_disk(id) && !svc.store.is_failed(id) => {
                svc.store.live_shards(id).await.ok()
            }
            _ => None,
        };
        let running = node.burnins.running(&d.label);
        let last_run = node.burnins.progress(&d.label);
        let write_failed = node
            .store
            .disk(&d.label)
            .is_some_and(|v1| v1.failed.load(Ordering::Relaxed))
            || map.is_some_and(|(id, _)| shard_stats.iter().any(|s| s.disk == id && s.failed));
        // the gate of an open shard disk follows its marker
        let gate = match (node.shards.get(), map) {
            (Some(svc), Some((id, _))) if svc.store.has_disk(id) => svc.store.recheck_burnin(id),
            _ => raw.marker.clone(),
        };
        let Judged {
            found,
            newest,
            advised_before,
        } = node.disklife.judge(
            &d.label,
            file,
            Look {
                t: UnixSecs::new(t),
                health: raw.health.as_ref(),
                io_raw: raw.io_raw,
                timeouts_raw: raw.timeouts_raw,
                stat: raw.stat,
                vanished: raw.vanished,
                write_failed,
                own,
                siblings,
            },
        );
        looked.push(Looked {
            raw,
            map,
            live,
            shards,
            running,
            last_run,
            gate,
            found,
            newest,
            advised_before,
        });
    }
    bound_advice(node, &mut looked, t);
    for (d, l) in disks.iter().zip(looked) {
        let Looked {
            raw,
            map,
            live,
            shards,
            running,
            last_run,
            gate,
            found,
            newest,
            ..
        } = l;
        let mut events: Vec<(log::Level, String)> = Vec::new();
        let row = {
            let mut w = node
                .disklife
                .watch
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let e = w.entry(d.label.clone()).or_default();
            // what the findings come to, the change they make and the repeat of "no SMART reading": the one
            // function the TR27-T5 test enters too (X-DELTA-NODE6-7)
            let Said { a, life, seen } = say(
                e,
                d,
                Told {
                    map,
                    running,
                    burnin_failed: last_run
                        .as_ref()
                        .is_some_and(|p| p.result == Some(BurnInResult::Failed)),
                    marker_ok: raw.marker.is_none(),
                    live,
                    found,
                    newest: newest.as_ref(),
                },
                t,
                &mut events,
            );
            // the map lets in a disk this node never burned in: it takes no shards
            if map.is_some_and(|m| m.1 == DiskState::In) && gate != e.gate {
                if let Some(why) = &gate {
                    events.push((
                        log::Level::Error,
                        format!(
                            "{} (disk {}): the map lets it in, but it takes no shards: {why}",
                            d.label, d.tag
                        ),
                    ));
                }
            }
            e.gate = gate;
            let verdict = admit_on_node(
                &d.inv,
                raw.health.as_ref(),
                super::platform::Platform::current().is_vm(),
            );
            events.extend(admission_event(
                &d.label,
                &d.tag,
                map.is_some(),
                verdict,
                &mut e.refused,
            ));
            e.seen = Some(seen);
            // the v1 store gets the disk back once its burn-in ended
            if e.v1_paused && !running {
                match node
                    .store
                    .disk(&d.label)
                    .map(|v1| v1_back_after_burnin(&v1, &d.dir))
                {
                    // the marker cannot be looked at: the disk stays out and the next look asks again,
                    // said once
                    Some(Err(why)) => {
                        if !std::mem::replace(&mut e.v1_unlooked, true) {
                            events.push((
                                log::Level::Warn,
                                format!(
                                    "{} (disk {}): the v1 store does not get the disk back yet, its {} marker cannot be looked at: {why}",
                                    d.label,
                                    d.tag,
                                    super::store::EVACUATING_MARKER
                                ),
                            ));
                        }
                    }
                    _ => {
                        e.v1_paused = false;
                        e.v1_unlooked = false;
                    }
                }
            }
            let row = DiskRow {
                node_id: node.node_id,
                tag: d.tag.clone(),
                label: d.label.clone(),
                dev: d.dev.clone(),
                slot: d.slot.clone(),
                map_disk: map.map(|m| m.0),
                map_state: map.map(|m| m.1),
                lifecycle: life,
                burnin: last_run.clone(),
                health: raw.health.clone(),
                assessment: Some(a),
                live: shards,
                live_bytes: Some(azlin_proto::units::ByteSize::new(live)),
                updated_at: t,
            };
            let changed = e.written.as_ref().is_none_or(|old| {
                old.lifecycle != row.lifecycle
                    || old.assessment.as_ref().map(|x| x.level)
                        != row.assessment.as_ref().map(|x| x.level)
                    || old.map_state != row.map_state
                    || old
                        .burnin
                        .as_ref()
                        .map(|p| (p.phase, p.total_permille() / 10))
                        != row
                            .burnin
                            .as_ref()
                            .map(|p| (p.phase, p.total_permille() / 10))
            });
            let due = changed || t.saturating_sub(e.row_written_at) >= ROW_SECS.to_i64();
            e.row = Some(row.clone());
            let unmount =
                life == Lifecycle::SafeToRemove && !e.unmount_asked && !raw.vanished && live == 0;
            if unmount {
                e.unmount_asked = true;
            }
            let keep = HistoryFile {
                v: 1,
                history: e.history.clone(),
                scrub_bad: e.scrub_bad,
                timeouts: e.timeouts.clone(),
            };
            (row, due, unmount, keep)
        };
        let (row, due, unmount, keep) = row;
        for (level, msg) in events {
            if level == log::Level::Info {
                super::status::status_event(azlin_proto::events::EventKind::Disk, msg);
            } else {
                // the watcher raises disk-attention on these
                crate::event!(level, "disk_attention", "{msg}");
            }
        }
        let dir = d.dir.clone();
        if !raw.vanished {
            blocking(move || save_history(&dir, &keep)).await;
        }
        if unmount {
            prepare_pull(node, d, map);
        }
        if due {
            match row.sign(&node.store_keys) {
                Ok(r) => stmts.push((d.label.clone(), disk_state_stmt(&r))),
                Err(e) => log::warn!(target: "azlin::disk", "{}: the row: {e}", d.label),
            }
        }
    }
    let Some(c) = node.control.client() else {
        return;
    };
    if stmts.is_empty() {
        return;
    }
    let (labels, rows): (Vec<String>, Vec<Stmt>) = stmts.into_iter().unzip();
    match c.execute_many(&rows).await {
        Ok(_) => {
            let mut w = node
                .disklife
                .watch
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            for l in labels {
                if let Some(e) = w.get_mut(&l) {
                    e.written = e.row.clone();
                    e.row_written_at = t;
                }
            }
        }
        Err(e) => {
            log::warn!(target: "azlin::disk", "disk_states: {e}; written at the next look");
        }
    }
}

/// A disk out of the map with nothing on it needed: the stores let go of it and init unmounts
/// it, so it can be pulled without a dirty file system.
fn prepare_pull(node: &Node, d: &DataDisk, map: Option<(u32, DiskState)>) {
    if let (Some(svc), Some((id, _))) = (node.shards.get(), map) {
        svc.store.close(id);
    }
    node.store.remove_disk(&d.label);
    super::disks::request_umount(&d.label);
    super::status::status_event(
        azlin_proto::events::EventKind::Disk,
        format!(
            "{} (disk {}): unmounted for pulling{}",
            d.label,
            d.tag,
            if d.slot.is_empty() {
                String::new()
            } else {
                format!(" from {}", d.slot)
            }
        ),
    );
}

/// Sends the burn-in records that wait on the disks to Turso, sealed to the operator's inventory
/// key, and removes each one Turso has.
async fn upload_records(node: &Arc<Node>, disks: &[DataDisk]) {
    let Some(c) = node.control.client() else {
        return;
    };
    let snap = node.control.get();
    let pk = snap.config("inventory_pubkey").map(String::from);
    for d in disks {
        let dir = d.dir.clone();
        let Some(pending) = blocking(move || burnin::pending_records(&dir)).await else {
            continue;
        };
        for (path, rec) in pending {
            let Some(pk) = pk.as_deref() else {
                log::warn!(target: "azlin::burnin", "{}: burn-in record {} waits: the node knows no inventory key (node_config inventory_pubkey)", d.label, rec.record.run_id);
                break;
            };
            let sealed = match serde_json::to_vec(&rec.record)
                .map_err(|e| e.to_string())
                .and_then(|b| azlin_proto::keys::seal_to_b64(pk, &b).map_err(|e| e.to_string()))
            {
                Ok(s) => s,
                Err(e) => {
                    log::warn!(target: "azlin::burnin", "{}: sealing burn-in record {}: {e}", d.label, rec.record.run_id);
                    continue;
                }
            };
            match c.execute_many(&[burnin_record_stmt(&rec, &sealed)]).await {
                Ok(_) => {
                    if let Err(e) = std::fs::remove_file(&path) {
                        log::warn!(target: "azlin::burnin", "{}: {e}", path.display());
                    }
                    super::status::status_event(
                        azlin_proto::events::EventKind::Burnin,
                        format!(
                            "{}: burn-in record {} reached Turso",
                            d.label, rec.record.run_id
                        ),
                    );
                }
                Err(e) => {
                    log::warn!(target: "azlin::burnin", "burnin_records: {e}; sent again at the next look");
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "disklife_tests.rs"]
mod tests;
