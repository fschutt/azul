//! The change log: publish what a transaction wrote, replay what the other devices wrote (design
//! sections 7.3 and 14.6).
//!
//! Lane L0 wrote the types and the shells. A shell returns [`SyncError::NotBuilt`] until L4 fills it.
//!
//! lane L4: owns this file. It keeps the signatures and the names of the fields below. It adds the
//! merge by table class, the held files, the conflicts table, the checkpoint and the restore.

use std::collections::BTreeMap;

use azul_erp_core::db::{ErpDb, Touched};
use azul_erp_core::error::ErpError;

use crate::error::SyncError;
use crate::folder::ChangeFolder;
use crate::hlc::valid_device_id;

/// What a device knows of the log: who it is, how far its own files go, how far it has applied the
/// files of every device, and whether it is the one that posts legal documents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncState {
    /// The id of this device.
    pub device: String,
    /// The number of the last change file this device wrote; 0 before the first.
    pub seq: u64,
    /// The highest number applied of each device, by device id.
    pub applied: BTreeMap<String, u64>,
    /// Whether this device is the one that posts legal documents (design section 7.3, rule 4).
    pub posting_device: bool,
}

impl SyncState {
    /// The state of a device that has written and applied nothing.
    ///
    /// # Errors
    ///
    /// [`SyncError::Format`] when `device` is not a device id.
    pub fn new(device: &str) -> Result<SyncState, SyncError> {
        if !valid_device_id(device) {
            return Err(SyncError::Format(format!("`{device}` is not a device id: 1 to 64 letters, digits, - or _")));
        }
        Ok(SyncState { device: device.to_string(), seq: 0, applied: BTreeMap::new(), posting_device: false })
    }
}

/// What a replay did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReplayReport {
    /// How many change files were applied.
    pub applied: usize,
    /// The files that wait for a missing predecessor: the device and the number that is missing.
    pub held: Vec<(String, u64)>,
    /// How many rows went to the conflicts table instead of being applied.
    pub conflicts: usize,
}

/// Writes the rows `touched` of the transaction that just committed as the next change file of this
/// device, and advances `st.seq` once the folder has the file.
///
/// lane L4
///
/// # Errors
///
/// A [`SyncError`]: the folder failed, the file is over the cap, the database failed.
pub fn publish(db: &dyn ErpDb, touched: &Touched, st: &mut SyncState, f: &mut dyn ChangeFolder) -> Result<(), SyncError> {
    let _ = (db, touched, st, f);
    Err(ErpError::not_built("publish", "L4").into())
}

/// Applies the change files of the other devices that this device has not applied, in the order of
/// their clocks, and updates `st.applied`.
///
/// lane L4
///
/// # Errors
///
/// A [`SyncError`]: the folder failed, a file does not fit, the database failed.
pub fn replay(db: &dyn ErpDb, st: &mut SyncState, f: &dyn ChangeFolder) -> Result<ReplayReport, SyncError> {
    let _ = (db, st, f);
    Err(ErpError::not_built("replay", "L4").into())
}

#[cfg(test)]
#[path = "log_test.rs"]
mod log_test;
