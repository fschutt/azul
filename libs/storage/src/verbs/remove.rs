//! `remove`: one object, or a folder and everything under it.

use serde::Serialize;

use super::{check_key, Control, OpsError, OpsErrorKind};
use crate::{ctl::Ctl, ops, BatchDelete, Drive, DriveError};

/// The most keys one batch deletes at a time: S3's own limit.
const BATCH: usize = 1000;

/// One key that could not be removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    /// The key.
    pub path: String,
    /// What the drive said.
    pub message: String,
}

/// What a remove did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RemoveReport {
    /// The objects removed.
    pub removed: u64,
    /// The keys that were left, with the reason. Empty when everything went.
    pub failed: Vec<Failure>,
}

/// Removes `key`. An object is removed once and a missing one is `NotFound`. A key that ends with
/// `/` is a folder: it needs `recursive`, and every object under it is removed in batches, with
/// `control` told after each one (the total is the count of objects found). A key that failed is
/// reported in `failed` and the rest goes on; the call itself fails only when it cannot list.
///
/// # Errors
///
/// `Usage` for a folder without `recursive`, `NotFound`, `Cancelled`, `Denied`, and whatever the
/// drive answers to the listing.
pub fn remove(
    drive: &dyn Drive,
    key: &str,
    recursive: bool,
    control: &Control<'_>,
) -> Result<RemoveReport, OpsError> {
    if key.is_empty() {
        return Err(OpsError::usage("the root is not removed; name a file or a folder"));
    }
    check_key(key)?;
    control.stopped()?;
    if !key.ends_with('/') {
        match drive.head(key) {
            Ok(_) => {}
            Err(DriveError::NotFound { .. }) => {
                return Err(OpsError::new(OpsErrorKind::NotFound, format!("\"{key}\" does not exist")));
            }
            Err(error) => return Err(error.into()),
        }
        drive.delete(key)?;
        return Ok(RemoveReport { removed: 1, failed: Vec::new() });
    }
    if !recursive {
        return Err(OpsError::usage(format!(
            "\"{key}\" is a folder; removing it removes everything under it, so say so (recursive)"
        )));
    }
    let objects = ops::list_all(drive, key)?;
    control.set_total(objects.len() as u64);
    let mut removed = 0u64;
    let mut failed = Vec::new();
    for batch in objects.chunks(BATCH) {
        control.stopped()?;
        let items: Vec<BatchDelete<'_>> = batch.iter().map(|o| BatchDelete::new(&o.key)).collect();
        for (info, result) in batch.iter().zip(drive.delete_many(&items)) {
            match result {
                // An encrypted drive lists its folders as entries of their own; they are no objects.
                Ok(()) => removed += u64::from(!info.key.ends_with('/')),
                Err(error) => failed.push(Failure { path: info.key.clone(), message: error.to_string() }),
            }
        }
        control.bytes(removed + failed.len() as u64);
    }
    if failed.is_empty() {
        // The folder itself, and the empty folders below it.
        match drive.delete_folder(key) {
            Ok(()) | Err(DriveError::NotFound { .. }) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(RemoveReport { removed, failed })
}
