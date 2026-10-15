//! `azctl disk life`, `disk burnin` and `disk burnin-abort`: the data disks as their nodes see
//! them.
//!
//! Each node writes a signed row per data disk to Turso's `disk_states` (`s3d::disklife`). `disk
//! life` verifies every row against its node's key, joins the serials from the operator's sealed
//! inventory (the rows carry only tags), and says what each disk needs: a burn-in, a lower weight,
//! a drain, the step out of the map, or "safe to remove: Slot 03, serial ZL2ABC12". `disk burnin`
//! asks a node to burn a disk in; the run overwrites the disk's free space, so the operator types
//! the disk's serial to confirm it.

use std::collections::BTreeMap;

use azlin_proto::disklife::{DiskRow, SignedRow};
use serde::Serialize;

/// A row older than this is stale: its node stopped looking at its disks (or reporting them).
pub const STALE_SECS: i64 = 30 * 60;

/// The SMART counters `disk life` shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SmartBrief {
    pub passed: Option<bool>,
    pub reallocated: Option<u64>,
    pub pending: Option<u64>,
    pub uncorrectable: Option<u64>,
    pub offline_uncorrectable: Option<u64>,
    pub temp_c: Option<i64>,
    pub power_on_hours: Option<u64>,
    /// The newest self-test in the disk's log, in words (`long passed at 31000 h`).
    pub last_self_test: Option<String>,
}

/// A burn-in as `disk life` shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BurnInBrief {
    pub run_id: String,
    pub phase: String,
    /// The whole run's progress, permille.
    pub permille: u32,
    /// The time left, estimated from the time so far.
    pub eta_secs: Option<i64>,
    pub result: Option<String>,
    pub reason: String,
    pub write_mbps: Option<u32>,
    pub read_mbps: Option<u32>,
}

/// One data disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LifeRow {
    pub node: String,
    pub node_id: u64,
    pub label: String,
    pub slot: String,
    pub tag: String,
    /// From the operator's sealed inventory; empty without the inventory key.
    pub serial: String,
    pub model: String,
    pub map_disk: Option<u32>,
    pub map_state: Option<String>,
    pub lifecycle: String,
    pub burnin: Option<BurnInBrief>,
    pub smart: Option<SmartBrief>,
    /// The monitoring rules' level, reasons and the weight they would give the disk.
    pub level: Option<String>,
    pub reasons: Vec<String>,
    pub weight_milli: Option<u32>,
    pub hot: bool,
    /// What a drain must still move.
    pub live_bytes: Option<u64>,
    /// "safe to remove: Slot 03, serial ZL2ABC12", once it is.
    pub safe_to_remove: Option<String>,
    /// What the operator does next, as commands.
    pub advice: Vec<String>,
    pub updated_at: i64,
    pub stale: bool,
    /// The row's signature did not verify: shown with the reason, never acted on.
    pub unverified: Option<String>,
}

/// `disk life`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LifeDoc {
    pub disks: Vec<LifeRow>,
    /// Every disk to pull now, as `<node>: safe to remove: <slot>, serial <serial>`.
    pub safe_to_remove: Vec<String>,
}

impl LifeDoc {
    pub fn from_rows(disks: Vec<LifeRow>) -> LifeDoc {
        LifeDoc {
            disks,
            safe_to_remove: Vec::new(),
        }
    }
}

/// One verified row as `disk life` shows it. `serials` maps tags to serials.
pub fn life_row(node: &str, r: &DiskRow, serials: &BTreeMap<String, String>, now: i64) -> LifeRow {
    let _ = (node, r, serials, now);
    LifeRow::default()
}

/// What the operator does next with the disk, as commands.
pub fn advice(node: &str, r: &DiskRow) -> Vec<String> {
    let _ = (node, r);
    Vec::new()
}

/// `disk life` as text.
pub fn life_text(d: &LifeDoc) -> String {
    let _ = d;
    String::new()
}

/// The row a request names: label, tag, kernel name or serial.
pub fn pick_row<'a>(
    rows: &'a [DiskRow],
    serials: &BTreeMap<String, String>,
    name: &str,
) -> Option<&'a DiskRow> {
    let _ = (rows, serials, name);
    None
}

/// The typed confirmation names the disk: exactly its serial, or its tag.
pub fn typed_ok(typed: &str, serial: &str, tag: &str) -> bool {
    let _ = (typed, serial, tag);
    false
}

/// `disk_states` rows (as Turso returns them) verified against their nodes' keys (`keys`: node
/// id -> (name, sign_pubkey)): the node's name and the row, or why it does not count.
pub fn verified_rows(
    raw: &[BTreeMap<String, String>],
    keys: &BTreeMap<i64, (String, String)>,
) -> Vec<(String, Result<DiskRow, String>)> {
    let _ = (raw, keys, SignedRow::verify);
    Vec::new()
}
