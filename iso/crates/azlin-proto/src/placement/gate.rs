//! The burn-in gate: a disk takes shards only after our own node wrote and read it end to end.
//!
//! A disk may become `In` in a new epoch only with a passed burn-in record that the disk's own
//! server signed, for that exact serial (the operator's inventory says which serial the disk's
//! tag stands for). A used disk from anywhere else, a record of another disk, or a failed run
//! never lets a disk in. The node checks the same once more before it writes a shard (a local
//! marker of the passed run), so a map signed by mistake still cannot put data on an untested
//! disk.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::map::{ClusterMap, DiskId, DiskState};
use crate::inventory::{BurnInRecord, BurnInResult};

/// A burn-in record and the node's signature over it, as `azctl` read it (unsealed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    /// The record as the node wrote it.
    pub record: BurnInRecord,
    /// The node key's signature over [`BurnInRecord::msg`], base64.
    pub sig: String,
}

/// Why a disk may not become `In`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum GateRefusal {
    /// No burn-in record of this disk's server for its tag.
    NoRecord,
    /// The operator's inventory has no serial for the disk, so no record can be matched to it.
    UnknownSerial,
    /// The newest record for the tag names another serial.
    OtherSerial { record_serial: String },
    /// The newest record's run did not pass.
    NotPassed {
        result: BurnInResult,
        reason: String,
    },
    /// No record verifies under the server's key.
    BadSignature,
}

impl std::fmt::Display for GateRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GateRefusal::NoRecord => write!(
                f,
                "it has no burn-in record from its server: run the burn-in first"
            ),
            GateRefusal::UnknownSerial => write!(
                f,
                "the inventory has no serial for it, so no burn-in record can be matched"
            ),
            GateRefusal::OtherSerial { record_serial } => {
                write!(
                    f,
                    "its burn-in record is for another disk (serial {record_serial})"
                )
            }
            GateRefusal::NotPassed { result, reason } => {
                write!(f, "its burn-in did not pass ({result:?}: {reason})")
            }
            GateRefusal::BadSignature => {
                write!(f, "its burn-in record is not signed by its server")
            }
        }
    }
}

/// One disk the gate stops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopped {
    /// The disk that stays out.
    pub disk: DiskId,
    /// Why.
    pub refusal: GateRefusal,
}

/// The disks that are `In` in `new` but were not in `old` (every `In` disk when there is no
/// old map) and lack a passed burn-in record of their own server for their serial. `serials`
/// maps disk ids to serials (from the operator's inventory).
pub fn check(
    old: Option<&ClusterMap>,
    new: &ClusterMap,
    evidence: &[Evidence],
    serials: &BTreeMap<DiskId, String>,
) -> Vec<Stopped> {
    let mut out = Vec::new();
    for k in new.disks.iter().filter(|k| k.state == DiskState::In) {
        let was_in = old
            .and_then(|m| m.disk(k.id))
            .is_some_and(|o| o.state == DiskState::In);
        if was_in {
            continue;
        }
        let stop = |refusal| Stopped {
            disk: k.id,
            refusal,
        };
        let Some(server) = new.server(k.server) else {
            out.push(stop(GateRefusal::NoRecord));
            continue;
        };
        // the newest record of this server for this tag whose signature verifies
        let mut mine: Vec<&Evidence> = evidence
            .iter()
            .filter(|e| e.record.tag == k.tag && e.record.node_id == u64::from(k.server))
            .collect();
        if mine.is_empty() {
            out.push(stop(GateRefusal::NoRecord));
            continue;
        }
        mine.retain(|e| e.record.verifies(&server.sign_pubkey, &e.sig));
        mine.sort_by_key(|e| e.record.finished_at);
        let Some(newest) = mine.last() else {
            out.push(stop(GateRefusal::BadSignature));
            continue;
        };
        let Some(serial) = serials.get(&k.id) else {
            out.push(stop(GateRefusal::UnknownSerial));
            continue;
        };
        if newest.record.serial.trim() != serial.trim() {
            out.push(stop(GateRefusal::OtherSerial {
                record_serial: newest.record.serial.clone(),
            }));
            continue;
        }
        if newest.record.result != BurnInResult::Passed {
            out.push(stop(GateRefusal::NotPassed {
                result: newest.record.result,
                reason: newest.record.reason.clone(),
            }));
        }
    }
    out
}
