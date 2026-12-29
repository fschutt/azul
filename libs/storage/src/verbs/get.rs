//! `get`: an object of a drive into a local file, or into memory, whole or one range of it.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::Serialize;

use super::{check_key, Control, OpsError, OpsErrorKind, GET_BYTES_MAX, PIECE};
use crate::{
    beneath::Dir,
    durable::{self, Expect, Mode, Publish},
    key, ByteRange, Drive,
};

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
fn destination(local: &Path, key: &str) -> Result<PathBuf, OpsError> {
    if !local.is_dir() {
        return Ok(local.to_path_buf());
    }
    key::local_file_name(key)
        .map(|name| local.join(name))
        .ok_or_else(|| OpsError::usage(format!("\"{key}\" gives no name for a file here. Name the file, not only the folder")))
}

/// The folder of `target` (made when missing; links followed: it is the user's own) and the file's
/// name in it.
fn folder_and_name(target: &Path) -> Result<(Dir, String), OpsError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| OpsError::from(e).with_path(parent))?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| OpsError::usage(format!("{} has a name that cannot be a file name", target.display())))?;
    let dir = Dir::open_following(parent).map_err(|e| OpsError::from(e).with_path(parent))?;
    Ok((dir, name.to_string()))
}

/// The bytes of one range of an object, read in pieces of [`PIECE`] as the file is written. The
/// first failure of the drive is kept here, because the writer only sees an I/O error.
struct Pieces<'a> {
    drive: &'a dyn Drive,
    key: &'a str,
    at: u64,
    end: u64,
    piece: Vec<u8>,
    used: usize,
    failed: Option<OpsError>,
}

impl Read for Pieces<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.used == self.piece.len() {
            if self.at >= self.end {
                return Ok(0);
            }
            let last = (self.at + PIECE).min(self.end) - 1;
            let want = last - self.at + 1;
            match self.drive.get_range(self.key, ByteRange::new(self.at, Some(last))) {
                Ok(bytes) if bytes.len() as u64 == want => {
                    self.piece = bytes;
                    self.used = 0;
                    self.at = last + 1;
                }
                Ok(bytes) => {
                    self.failed = Some(OpsError::new(
                        OpsErrorKind::Integrity,
                        format!(
                            "asked for {want} bytes of \"{}\" and the drive sent {}",
                            self.key,
                            bytes.len()
                        ),
                    ));
                    return Err(io::Error::other("the drive sent the wrong number of bytes"));
                }
                Err(error) => {
                    self.failed = Some(OpsError::from(error));
                    return Err(io::Error::other("the drive failed"));
                }
            }
        }
        let n = out.len().min(self.piece.len() - self.used);
        out[..n].copy_from_slice(&self.piece[self.used..self.used + n]);
        self.used += n;
        Ok(n)
    }
}

/// Gets `key` into `local` through a temporary file next to it, synced and renamed in
/// ([`crate::durable::publish`]). A failed or stopped get leaves no temporary file and the local
/// file as it was. When `local` is a folder the file is named as the key is.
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
    let target = destination(local, key)?;
    if target.exists() && !options.overwrite {
        return Err(OpsError::new(
            OpsErrorKind::Conflict,
            format!("{} exists; pass overwrite to replace it", target.display()),
        ));
    }
    control.stopped()?;
    control.set_total(end - start);
    let (folder, name) = folder_and_name(&target)?;
    let expect = if options.overwrite { Expect::Any } else { Expect::Absent };
    let mut pieces = Pieces { drive, key, at: start, end, piece: Vec::new(), used: 0, failed: None };
    let landed = durable::publish(&folder, &name, &mut pieces, Publish::new(expect, Mode::Shared, control));
    if let Some(failed) = pieces.failed.take() {
        return Err(failed);
    }
    let landed = landed.map_err(|e| OpsError::from(e.into_drive(key)).with_path(&target))?;
    Ok(GetReport {
        path: key.to_string(),
        local: target.display().to_string(),
        bytes: landed.len,
        etag: info.etag,
    })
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
