//! `get`: an object of a drive into a local file, or into memory, whole or one range of it.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{check_key, Control, OpsError, OpsErrorKind, GET_BYTES_MAX, PIECE};
use crate::{key, ByteRange, Drive};

/// How a get treats the local side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GetOptions {
    /// Replace the local file when it exists. Off: an existing file is a `Conflict`.
    pub overwrite: bool,
    /// Only this range of the object (inclusive, as in HTTP). `None`: the whole object.
    pub range: Option<ByteRange>,
}

/// What a get did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GetReport {
    /// The key read.
    pub path: String,
    /// The local file written.
    pub local: String,
    /// The bytes written.
    pub bytes: u64,
    /// The version tag the object had when it was looked at, when the drive says one.
    pub etag: Option<String>,
}

fn range_of(range: Option<ByteRange>, size: u64) -> Result<(u64, u64), OpsError> {
    // The half-open span [start, end) the range names inside an object of `size` bytes.
    let Some(range) = range else { return Ok((0, size)) };
    if range.start > size || (range.start == size && size > 0) {
        return Err(OpsError::usage(format!(
            "the range starts at byte {}, and the object has {size} bytes",
            range.start
        )));
    }
    let end = match range.end {
        Some(last) => last.saturating_add(1).min(size),
        None => size,
    };
    if end < range.start {
        return Err(OpsError::usage("the range ends before it starts"));
    }
    Ok((range.start, end))
}

/// Where the file goes: `local` itself, or inside it when it is a folder.
fn destination(local: &Path, key: &str) -> PathBuf {
    if local.is_dir() {
        local.join(key::last_segment(key))
    } else {
        local.to_path_buf()
    }
}

/// A name beside `target` for the part that is being written.
fn part_name(target: &Path) -> PathBuf {
    let mut name = target.file_name().map(std::ffi::OsString::from).unwrap_or_default();
    name.push(format!(".part-{}", std::process::id()));
    target.with_file_name(name)
}

/// Gets `key` into `local`, in pieces of 8 MiB, into a part file that is renamed when whole. A
/// failed or stopped get leaves the part file removed and the local file as it was. When `local`
/// is a folder the file is named as the key is.
///
/// # Errors
///
/// `NotFound` for a missing object, `Conflict` for an existing local file without `overwrite`,
/// `Usage` for a range outside the object, `Cancelled`, and whatever the drive or the disk says.
pub fn get_file(
    drive: &dyn Drive,
    key: &str,
    local: &Path,
    options: &GetOptions,
    control: &Control<'_>,
) -> Result<GetReport, OpsError> {
    check_key(key)?;
    if key.ends_with('/') {
        return Err(OpsError::usage(format!("\"{key}\" is a folder; get reads one file")));
    }
    let info = drive.head(key)?;
    let (start, end) = range_of(options.range, info.size)?;
    let target = destination(local, key);
    if target.exists() && !options.overwrite {
        return Err(OpsError::new(
            OpsErrorKind::Conflict,
            format!("{} exists; pass overwrite to replace it", target.display()),
        ));
    }
    control.stopped()?;
    control.set_total(end - start);
    let part = part_name(&target);
    let written = match write_pieces(drive, key, &part, start, end, control) {
        Ok(written) => written,
        Err(error) => {
            // The part file is ours alone; it is not a result.
            let _ = fs::remove_file(&part);
            return Err(error);
        }
    };
    if let Err(error) = fs::rename(&part, &target) {
        let _ = fs::remove_file(&part);
        return Err(OpsError::from(error).with_path(&target));
    }
    Ok(GetReport {
        path: key.to_string(),
        local: target.display().to_string(),
        bytes: written,
        etag: info.etag,
    })
}

fn write_pieces(
    drive: &dyn Drive,
    key: &str,
    part: &Path,
    start: u64,
    end: u64,
    control: &Control<'_>,
) -> Result<u64, OpsError> {
    let mut file = fs::File::create(part).map_err(|e| OpsError::from(e).with_path(part))?;
    let mut at = start;
    while at < end {
        control.stopped()?;
        let last = (at + PIECE).min(end) - 1;
        let bytes = drive.get_range(key, ByteRange::new(at, Some(last)))?;
        let want = last - at + 1;
        if bytes.len() as u64 != want {
            return Err(OpsError::new(
                OpsErrorKind::Integrity,
                format!(
                    "asked for {want} bytes of \"{key}\" at {at} and the drive sent {}",
                    bytes.len()
                ),
            ));
        }
        file.write_all(&bytes).map_err(|e| OpsError::from(e).with_path(part))?;
        at += want;
        crate::ctl::Ctl::bytes(control, at - start);
    }
    file.flush().map_err(|e| OpsError::from(e).with_path(part))?;
    file.sync_all().map_err(|e| OpsError::from(e).with_path(part))?;
    Ok(end - start)
}

/// Gets `key`, or one range of it, into memory.
///
/// # Errors
///
/// As [`get_file`], and `Limit` for an object or a range over [`GET_BYTES_MAX`]: the message says
/// to use [`get_file`].
pub fn get_bytes(
    drive: &dyn Drive,
    key: &str,
    range: Option<ByteRange>,
) -> Result<Vec<u8>, OpsError> {
    check_key(key)?;
    if key.ends_with('/') {
        return Err(OpsError::usage(format!("\"{key}\" is a folder; get reads one file")));
    }
    let info = drive.head(key)?;
    let (start, end) = range_of(range, info.size)?;
    if end - start > GET_BYTES_MAX {
        return Err(OpsError::limit(format!(
            "{} bytes is over the {GET_BYTES_MAX} bytes one call holds in memory; get a file or a smaller range",
            end - start
        )));
    }
    if start == end {
        return Ok(Vec::new());
    }
    let bytes = drive.get_range(key, ByteRange::new(start, Some(end - 1)))?;
    if bytes.len() as u64 != end - start {
        return Err(OpsError::new(
            OpsErrorKind::Integrity,
            format!("asked for {} bytes of \"{key}\" and the drive sent {}", end - start, bytes.len()),
        ));
    }
    Ok(bytes)
}
