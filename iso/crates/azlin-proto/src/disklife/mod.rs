//! The life of a data disk on its node: admission, burn-in, monitoring, draining and removal.
//!
//! A used disk passes through `New -> BurnIn -> In -> Draining -> Out` in the signed map. The
//! node does the work behind each step and says what it found:
//! - [`health`]: what the disk reports about itself (SMART on SATA, log pages on SAS), and the
//!   admission checks only the node can make (the self-test log, IDENTIFY's zoned and TRIM bits).
//! - [`parse`]: the parsers of those answers; a dying disk can send any bytes, so none panics.
//! - [`burnin`]: the burn-in's phases, its write pattern, its verdict, and the marker a passed
//!   run leaves on the disk. The node writes shards only to a disk that carries its own marker.
//! - [`monitor`]: the rules that turn a week of samples into "suspect" (a lower weight) or
//!   "drain", and the faults that take a disk out at once.
//! - [`DiskRow`]: the node's view of one disk in Turso's `disk_states`, signed with the node key,
//!   which `azctl disk status` and the AzCtl "Servers & disks" page show.

pub mod burnin;
pub mod cdb;
pub mod health;
pub mod monitor;
pub mod parse;

use serde::{Deserialize, Serialize};

use crate::keys::HasStoreKeys;
use crate::nodesig::{NodeReport, NodeSigned, Refused};
use crate::placement::DiskState;

use self::burnin::Progress;
use self::health::DiskHealth;
use self::monitor::{Assessment, Level};

/// A `disk_states` body may be at most this long; a reader refuses longer ones unparsed.
pub const MAX_ROW_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(64 * 1024);

/// Where a data disk stands in its life, as the node sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lifecycle {
    /// Known to the node, not burned in, nothing running: waits for `azctl disk burnin`.
    Untested,
    /// A burn-in runs on it.
    BurnIn,
    /// Its burn-in failed: it never takes shards (a new burn-in may try again).
    BurnInFailed,
    /// Burned in by this node, waiting for the map to let it in.
    Ready,
    /// In the map and healthy.
    Serving,
    /// In the map, but a counter grew: the next map should lower its weight.
    Suspect,
    /// In the map, and the rules say drain it: the node drains it at once (its PG engine and its
    /// writers treat it as draining); the operator's `disk state draining` makes that lasting.
    DrainAdvised,
    /// Draining in the map: its shards are being copied away.
    Draining,
    /// Draining in the map and nothing live is left on it: it can go out.
    Drained,
    /// Out in the map, but it still holds live shards and answers.
    Out,
    /// Out in the map, and nothing on it is needed any more: pull it.
    SafeToRemove,
}

impl Lifecycle {
    pub fn as_str(self) -> &'static str {
        match self {
            Lifecycle::Untested => "untested",
            Lifecycle::BurnIn => "burn-in",
            Lifecycle::BurnInFailed => "burn-in-failed",
            Lifecycle::Ready => "ready",
            Lifecycle::Serving => "serving",
            Lifecycle::Suspect => "suspect",
            Lifecycle::DrainAdvised => "drain-advised",
            Lifecycle::Draining => "draining",
            Lifecycle::Drained => "drained",
            Lifecycle::Out => "out",
            Lifecycle::SafeToRemove => "safe-to-remove",
        }
    }
}

/// What [`lifecycle`] decides from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LifeFacts {
    /// The disk's state in the map the node holds; None when the map does not list it.
    pub map_state: Option<DiskState>,
    /// A burn-in runs on it now.
    pub burnin_running: bool,
    /// The newest burn-in of this disk on this node failed (and no newer run passed).
    pub burnin_failed: bool,
    /// The disk carries a valid passed marker of this node.
    pub marker_ok: bool,
    /// The monitoring rules' level for it; None before the first sample.
    pub level: Option<Level>,
    /// Bytes of live shards and pieces the node's stores hold on it; None when they cannot be
    /// counted.
    pub live: Option<u64>,
}

/// Where a disk stands, from the map's state and what the node knows. The map decides between
/// the large steps (only `In` disks take shards); the node's facts say how far a step is.
pub fn lifecycle(f: &LifeFacts) -> Lifecycle {
    if f.burnin_running {
        return Lifecycle::BurnIn;
    }
    match f.map_state {
        Some(DiskState::In) if !f.marker_ok => Lifecycle::Untested,
        Some(DiskState::In) => match f.level {
            Some(Level::Suspect) => Lifecycle::Suspect,
            Some(Level::Drain | Level::OutNow) => Lifecycle::DrainAdvised,
            Some(Level::Ok) | None => Lifecycle::Serving,
        },
        Some(DiskState::Draining) if f.live == Some(0) => Lifecycle::Drained,
        Some(DiskState::Draining) => Lifecycle::Draining,
        Some(DiskState::Out) if f.live == Some(0) || f.level == Some(Level::OutNow) => {
            Lifecycle::SafeToRemove
        }
        Some(DiskState::Out) => Lifecycle::Out,
        Some(DiskState::New | DiskState::BurnIn) | None if f.burnin_failed => {
            Lifecycle::BurnInFailed
        }
        Some(DiskState::New | DiskState::BurnIn) | None if f.marker_ok => Lifecycle::Ready,
        Some(DiskState::New | DiskState::BurnIn) | None => Lifecycle::Untested,
    }
}

/// The node's view of one data disk: one `disk_states` row's body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskRow {
    pub node_id: u64,
    /// The disk's tag ([`crate::inventory::disk_tag`]): the map and the operator inventory name
    /// the disk by it; the serial never appears here.
    pub tag: String,
    /// The data directory's label (`azlin-data3`).
    pub label: String,
    /// The kernel's name of the whole disk (`sdc`); the directory in process mode.
    pub dev: String,
    /// The bay as the enclosure names it (`Slot 03`), else the SCSI address (`0:0:3:0`); empty
    /// when neither is known. "Safe to remove" names it, so the right disk is pulled.
    #[serde(default)]
    pub slot: String,
    /// The disk's id and state in the map the node holds; None while the map does not list it.
    #[serde(default)]
    pub map_disk: Option<u32>,
    #[serde(default)]
    pub map_state: Option<DiskState>,
    pub lifecycle: Lifecycle,
    /// The running or the last burn-in on this node.
    #[serde(default)]
    pub burnin: Option<Progress>,
    /// The newest health reading.
    #[serde(default)]
    pub health: Option<DiskHealth>,
    /// The monitoring rules' verdict over the last week.
    #[serde(default)]
    pub assessment: Option<Assessment>,
    /// Live shards on the disk, as the shard store counts them: the drain's progress counts down
    /// to 0. None when the store does not have the disk open and serving.
    #[serde(default)]
    pub live: Option<u64>,
    /// Their bytes.
    #[serde(default)]
    pub live_bytes: Option<crate::units::ByteSize>,
    pub updated_at: i64,
}

/// What a `disk_states` row's signature covers: the common layout of a node-signed row
/// ([`crate::nodesig::keyed_message`], the disk's tag the key).
pub fn row_msg(node_id: u64, tag: &str, updated_at: i64, body: &str) -> Vec<u8> {
    crate::nodesig::keyed_message(
        "disk_states",
        node_id,
        tag,
        crate::units::UnixSecs::new(updated_at),
        body,
    )
}

/// A `disk_states` row's signed payload ([`NodeReport`]; the message is [`row_msg`]).
struct DiskStateReport<'a> {
    node_id: u64,
    tag: &'a str,
    updated_at: i64,
    body: &'a str,
}

impl NodeReport for DiskStateReport<'_> {
    const TABLE: &'static str = "disk_states";

    fn node_id(&self) -> u64 {
        self.node_id
    }

    fn message(&self) -> Vec<u8> {
        row_msg(self.node_id, self.tag, self.updated_at, self.body)
    }
}

/// A signed `disk_states` row: the body as JSON and the node key's signature over [`row_msg`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedRow {
    pub node_id: u64,
    pub tag: String,
    pub lifecycle: String,
    pub updated_at: i64,
    pub body: String,
    pub sig: String,
}

impl DiskRow {
    /// The row signed with the node's key.
    pub fn sign(&self, by: &impl HasStoreKeys) -> Result<SignedRow, String> {
        let body = serde_json::to_string(self).map_err(|e| e.to_string())?;
        let sig = NodeSigned::sign(
            DiskStateReport {
                node_id: self.node_id,
                tag: &self.tag,
                updated_at: self.updated_at,
                body: &body,
            },
            by,
        )
        .sig()
        .to_string();
        Ok(SignedRow {
            node_id: self.node_id,
            tag: self.tag.clone(),
            lifecycle: self.lifecycle.as_str().to_string(),
            updated_at: self.updated_at,
            body,
            sig,
        })
    }
}

impl SignedRow {
    /// The row, after the size bound and the signature check against the node's key
    /// (`nodes.sign_pubkey`); a body that names another node or tag is refused.
    pub fn verify(&self, sign_pubkey: &str) -> Result<DiskRow, String> {
        if self.body.len() > MAX_ROW_BYTES.to_usize() {
            return Err(format!(
                "the row is longer than {MAX_ROW_BYTES} bytes",
                MAX_ROW_BYTES = MAX_ROW_BYTES.get()
            ));
        }
        NodeSigned::new(
            DiskStateReport {
                node_id: self.node_id,
                tag: &self.tag,
                updated_at: self.updated_at,
                body: &self.body,
            },
            self.sig.as_str(),
        )
        .verify(self.node_id, sign_pubkey)
        .map_err(|why| match why {
            Refused::BadSignature => {
                "the row's signature does not verify under the node's key".to_string()
            }
            Refused::NamesAnotherNode => "the row names another node".to_string(),
        })?;
        let row: DiskRow = serde_json::from_str(&self.body).map_err(|e| format!("the row: {e}"))?;
        if row.node_id != self.node_id || row.tag != self.tag {
            return Err("the row's body names another disk".to_string());
        }
        Ok(row)
    }
}

#[cfg(test)]
#[path = "tests/burnin_tests.rs"]
mod burnin_tests;
#[cfg(test)]
#[path = "tests/cdb_tests.rs"]
mod cdb_tests;
#[cfg(test)]
#[path = "tests/life_tests.rs"]
mod life_tests;
#[cfg(test)]
#[path = "tests/monitor_tests.rs"]
mod monitor_tests;
#[cfg(test)]
#[path = "tests/parse_tests.rs"]
mod parse_tests;
