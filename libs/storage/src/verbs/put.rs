//! `put`: a local file, or bytes in memory, into a drive under a key.

use std::{fs, path::Path};

use serde::Serialize;

use super::{check_key, Control, OpsError, OpsErrorKind};
use crate::{Drive, DriveError, Precondition};

/// How a put treats what is already there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PutOptions {
    /// Write only when nothing is at the key. A drive with conditional writes holds this
    /// atomically. A drive without them is asked first, and a writer that comes between the two
    /// steps wins.
    pub create_only: bool,
    /// Write only when the object still has this version tag (`ObjectInfo::etag`).
    pub if_match: Option<String>,
}

/// What a put did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PutReport {
    /// The key written.
    pub path: String,
    /// The bytes sent.
    pub bytes: u64,
    /// The version tag of the new object, when the drive said it.
    pub etag: Option<String>,
}

fn condition_of(options: &PutOptions) -> Result<Option<Precondition>, OpsError> {
    match (options.create_only, &options.if_match) {
        (true, Some(_)) => Err(OpsError::usage("create_only and if_match cannot be used together")),
        (true, None) => Ok(Some(Precondition::Absent)),
        (false, Some(tag)) => Ok(Some(Precondition::Matches(tag.clone()))),
        (false, None) => Ok(None),
    }
}

/// With `create_only` on a drive that has no conditional writes: look first.
fn refuse_existing(drive: &dyn Drive, key: &str) -> Result<(), OpsError> {
    match drive.head(key) {
        Ok(_) => Err(OpsError::new(OpsErrorKind::Conflict, format!("\"{key}\" exists and is not replaced"))),
        Err(DriveError::NotFound { .. }) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// Puts the file at `local` under `key`. The file's size is the call's total for `control`.
///
/// # Errors
///
/// `Usage` for a key a drive refuses or a path that is not a file, `NotFound` when the file is
/// missing, `Conflict` when the options say not to replace, `Cancelled` when `control` stopped it,
/// and whatever the drive answers.
pub fn put_file(
    drive: &dyn Drive,
    local: &Path,
    key: &str,
    options: &PutOptions,
    control: &Control<'_>,
) -> Result<PutReport, OpsError> {
    if key.is_empty() || key.ends_with('/') {
        return Err(OpsError::usage(format!("\"{key}\" is a folder; a file needs a name")));
    }
    check_key(key)?;
    let meta = fs::metadata(local).map_err(|e| OpsError::from(e).with_path(local))?;
    if !meta.is_file() {
        return Err(OpsError::usage(format!(
            "{} is not a file; a folder is copied with sync or backup",
            local.display()
        )));
    }
    control.stopped()?;
    control.set_total(meta.len());
    let condition = condition_of(options)?;
    let mut etag = None;
    let bytes = match condition {
        Some(condition) if drive.conditional_writes() => {
            etag = drive.put_file_if(key, local, &condition, control)?;
            meta.len()
        }
        Some(Precondition::Absent) => {
            refuse_existing(drive, key)?;
            drive.put_file(key, local, control)?
        }
        Some(Precondition::Matches(_)) => {
            return Err(OpsError::new(
                OpsErrorKind::Unsupported,
                "this drive cannot write only if the object is unchanged",
            ));
        }
        None => drive.put_file(key, local, control)?,
    };
    Ok(PutReport { path: key.to_string(), bytes, etag })
}

/// Puts `data` under `key`. For small objects; a file goes through [`put_file`].
///
/// # Errors
///
/// As [`put_file`], and `Limit` when `data` is over [`super::GET_BYTES_MAX`].
pub fn put_bytes(
    drive: &dyn Drive,
    key: &str,
    data: &[u8],
    options: &PutOptions,
) -> Result<PutReport, OpsError> {
    if key.is_empty() || key.ends_with('/') {
        return Err(OpsError::usage(format!("\"{key}\" is a folder; a file needs a name")));
    }
    check_key(key)?;
    if data.len() as u64 > super::GET_BYTES_MAX {
        return Err(OpsError::limit(format!(
            "{} bytes is over the {} bytes one call holds in memory; put a file instead",
            data.len(),
            super::GET_BYTES_MAX
        )));
    }
    let mut etag = None;
    match condition_of(options)? {
        Some(condition) if drive.conditional_writes() => {
            etag = drive.put_if(key, data, &condition)?;
        }
        Some(Precondition::Absent) => {
            refuse_existing(drive, key)?;
            drive.put(key, data)?;
        }
        Some(Precondition::Matches(_)) => {
            return Err(OpsError::new(
                OpsErrorKind::Unsupported,
                "this drive cannot write only if the object is unchanged",
            ));
        }
        None => drive.put(key, data)?,
    }
    Ok(PutReport { path: key.to_string(), bytes: data.len() as u64, etag })
}
