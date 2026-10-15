//! The node's side of a data disk's life.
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

use std::path::PathBuf;

use azlin_proto::disklife::burnin::Progress;
use azlin_proto::disklife::health::DiskHealth;
use azlin_proto::disklife::monitor::{Level, Sample};
use azlin_proto::disklife::{Lifecycle, SignedRow};
use azlin_proto::hrana::Stmt;
use azlin_proto::inventory::InvDisk;
use azlin_proto::placement::{ClusterMap, DiskState};
use serde::Deserialize;

use super::burnin::RunRecord;

/// One data disk of this node, as a burn-in and the monitoring need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDisk {
    /// The data directory's label (`azlin-data3`).
    pub label: String,
    /// The data directory, the disk's file system.
    pub dir: PathBuf,
    /// The kernel's name of the whole disk (`sdc`); the label in process mode.
    pub dev: String,
    /// The serial: in signed records (sealed in Turso), never in plain rows.
    pub serial: String,
    pub tag: String,
    /// The inventory's view of it (model, size, rotation, zones): admission reads it.
    pub inv: InvDisk,
    /// The bay ([`slot_of`]).
    pub slot: String,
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
}

/// Which disk a request names: its label, its tag, its serial or its kernel name.
pub fn pick<'a>(disks: &'a [DataDisk], name: &str) -> Option<&'a DataDisk> {
    let _ = (disks, name);
    None
}

/// The operator confirmed the wipe of this disk: `wipe` set and `confirm` its serial or tag (not
/// its label, which another disk takes after a swap).
pub fn confirmed(req: &BurnInRequest, d: &DataDisk) -> bool {
    let _ = (req, d);
    false
}

/// `/sys/block/<dev>/stat`: reads completed and the milliseconds spent reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlockStat {
    pub reads: u64,
    pub read_ms: u64,
}

impl BlockStat {
    pub fn parse(text: &str) -> Option<BlockStat> {
        let _ = text;
        None
    }
}

/// The mean time of a read between two looks; None without reads, or when the counters went
/// back (a disk plugged in again).
pub fn read_ms(prev: BlockStat, now: BlockStat) -> Option<u32> {
    let _ = (prev, now);
    None
}

/// A kernel counter file (`ioerr_cnt` is hex, `0x1a`).
pub fn parse_counter(text: &str) -> Option<u64> {
    let _ = text;
    None
}

/// The bay of a disk: the enclosure's name of its slot (an `enclosure_device:<name>` entry in
/// its sysfs device directory), else its SCSI address; empty when neither is known.
pub fn slot_of(entries: &[String], scsi_address: Option<&str>) -> String {
    let _ = (entries, scsi_address);
    String::new()
}

/// The map's id and state of the disk `tag` of this server.
pub fn map_disk(map: Option<&ClusterMap>, node_id: u64, tag: &str) -> Option<(u32, DiskState)> {
    let _ = (map, node_id, tag);
    None
}

/// The sample of one look at a disk: the reading's counters, the running I/O error total
/// advanced by the kernel's per-boot count, the scrub's total, the read times.
pub fn sample(
    at: i64,
    health: Option<&DiskHealth>,
    prev: Option<&Sample>,
    io_raw: Option<u64>,
    scrub_bad: u64,
    read_ms: Option<u32>,
    siblings_read_ms: Option<u32>,
) -> Sample {
    let _ = (health, prev, io_raw, scrub_bad, read_ms, siblings_read_ms);
    Sample {
        at,
        ..Sample::default()
    }
}

/// What the node said about a disk last, to turn changes into events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub lifecycle: Lifecycle,
    pub level: Level,
    pub hot: bool,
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
    let _ = (label, tag, slot, old, new, reasons);
    Vec::new()
}

/// The `disk_states` upsert of a signed row.
pub fn disk_state_stmt(r: &SignedRow) -> Stmt {
    let _ = r;
    Stmt::new("", vec![])
}

/// The `burnin_records` insert of a waiting record, its body sealed to the operator's inventory
/// key; a record Turso has already is left alone.
pub fn burnin_record_stmt(r: &RunRecord, body_sealed: &str) -> Stmt {
    let _ = (r, body_sealed);
    Stmt::new("", vec![])
}

/// A run's progress as the admin endpoint and `azctl disk status` show it.
pub fn progress_json(p: &Progress) -> serde_json::Value {
    let _ = p;
    serde_json::Value::Null
}

#[cfg(test)]
#[path = "disklife_tests.rs"]
mod tests;
