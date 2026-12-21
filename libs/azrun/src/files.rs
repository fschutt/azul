//! The files that the app of a site keeps, for the proxy: when a network has more than one server, the proxy of each keeps the persistent
//! folders of a site the same on all of them, and only the runner may write there.
//!
//! - `GET /v1/files?site=HOST&folder=NAME`: every plain file of the folder, a line `BYTES MODIFIED PATH` each (nanoseconds since 1970).
//! - `GET /v1/file?site=HOST&folder=NAME&path=PATH`: the bytes of a file, with `X-Modified`.
//! - `PUT /v1/file?site=HOST&folder=NAME&path=PATH&modified=NANOSECONDS`: the file in the body. It is written beside and renamed, so the
//!   app sees the old file or the new one.
//! - `DELETE /v1/file?...`: takes a file away.
//!
//! While a folder is over its quota (the runner puts the mark `.azrun-full` there, [`crate::quota`]) no file is taken that is larger than the
//! one it replaces. The mark itself belongs to its server and is never named.
//!
//! A path is written with percent escapes. A folder that is `exclusive` (a database file) is never handed out or written: two copies of a
//! database that is in use are two databases. Links are passed by.

use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, UNIX_EPOCH},
};

use crate::{
    http::{self, Framing, ReadError, Request},
    mounts, quota,
    runner::{ApiError, Runner},
};

/// The most files of a folder that are named.
pub const MOST_FILES: usize = 200_000;
/// The largest file that is taken.
pub const MOST_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// The longest path of a file.
pub const MOST_PATH: usize = 1024;
/// How the name of a file that is being written starts; such a file is never named.
static PART: &str = ".azrun-part-";

/// A persistent folder of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    pub quota_mb: u64,
    pub exclusive: bool,
}

/// `text` with every byte that is not plain in an address written as a percent escape; `/` stays.
#[must_use]
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether the runner of each server keeps a file of this name for itself.
fn is_own(name: &str) -> bool {
    name.starts_with(PART) || name == quota::FULL_MARKER
}

/// The parts of a path inside a folder; `None` for one that could leave it, and for the runner's own files.
fn parts_of(path: &str) -> Option<Vec<&str>> {
    if path.len() > MOST_PATH {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let fine = parts.iter().all(|part| !part.is_empty() && *part != "." && *part != ".." && !part.contains(['\\', '\0', '\n', '\r']));
    (fine && !parts.last().is_some_and(|name| is_own(name))).then_some(parts)
}

/// When a file was changed last, in nanoseconds since 1970.
#[must_use]
pub fn modified(meta: &fs::Metadata) -> u64 {
    u64::try_from(meta.mtime()).unwrap_or(0).saturating_mul(1_000_000_000).saturating_add(u64::try_from(meta.mtime_nsec()).unwrap_or(0))
}

/// The plain files of a folder, a line each.
///
/// # Errors
///
/// A sentence for a folder with more files than are named.
pub fn list(folder: &Path) -> Result<String, String> {
    let mut text = String::new();
    let mut count = 0usize;
    let mut pending = vec![(folder.to_path_buf(), String::new())];
    while let Some((at, name)) = pending.pop() {
        let Ok(entries) = fs::read_dir(&at) else { continue };
        for entry in entries.flatten() {
            let Ok(leaf) = entry.file_name().into_string() else { continue };
            let relative = if name.is_empty() { leaf } else { format!("{name}/{leaf}") };
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                pending.push((entry.path(), relative));
            } else if kind.is_file() && parts_of(&relative).is_some() {
                let Ok(meta) = entry.metadata() else { continue };
                count += 1;
                if count > MOST_FILES {
                    return Err(format!("the folder holds more than {MOST_FILES} files, the most that are kept the same on two servers"));
                }
                text.push_str(&format!("{} {} {}\n", meta.len(), modified(&meta), encode(&relative)));
            }
        }
    }
    Ok(text)
}

/// The file `path` of the folder, opened; `None` when there is no plain file of that name inside it.
fn open(folder: &Path, path: &str) -> Option<File> {
    parts_of(path)?;
    let real = fs::canonicalize(folder.join(path)).ok()?;
    if !real.starts_with(fs::canonicalize(folder).ok()?) {
        return None;
    }
    let looked_at = fs::symlink_metadata(&real).ok().filter(fs::Metadata::is_file)?;
    let file = File::open(&real).ok()?;
    let opened = file.metadata().ok()?;
    // The file that was looked at is the one that is open: a link that is put in place between the two steps changes nothing.
    (opened.is_file() && (opened.dev(), opened.ino()) == (looked_at.dev(), looked_at.ino())).then_some(file)
}

/// The place of a file that is written: its folders are made, and none of them is a link.
fn place(folder: &Path, path: &str, make: bool) -> Result<PathBuf, ApiError> {
    let parts = parts_of(path).ok_or_else(|| ApiError::new(400, "the path is no plain path inside the folder"))?;
    let mut at = folder.to_path_buf();
    for part in &parts[..parts.len() - 1] {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(ApiError::new(409, format!("{part} is no folder here"))),
            Err(_) if make => mounts::make_private_dir(&at).map_err(|error| ApiError::new(500, error.to_string()))?,
            Err(_) => return Err(ApiError::new(404, "there is no such file")),
        }
    }
    at.push(parts[parts.len() - 1]);
    Ok(at)
}

/// Writes `length` bytes of `reader` as the file `path` of the folder, dated `modified`.
///
/// # Errors
///
/// 400 for a path that is none, 409 where a folder or a link is in the way, 413 for one file over the cap or the quota, 500 for a write that fails, 507 while
/// the folder is over its quota.
pub fn put<R: Read>(folder: &Folder, path: &str, modified: u64, length: u64, reader: &mut R, number: u64) -> Result<(), ApiError> {
    if length > MOST_BYTES || length > folder.quota_mb.saturating_mul(1024 * 1024) {
        return Err(ApiError::new(413, "the file is over the quota of the folder"));
    }
    let target = place(&folder.path, path, true)?;
    let before = fs::symlink_metadata(&target).ok();
    if before.as_ref().is_some_and(|meta| !meta.is_file()) {
        return Err(ApiError::new(409, "a folder or a link of that name is here"));
    }
    if folder.path.join(quota::FULL_MARKER).exists() && length > before.map_or(0, |meta| meta.len()) {
        return Err(ApiError::new(507, "the folder is over its quota"));
    }
    let inside = |path: &Path| fs::canonicalize(path).ok().zip(fs::canonicalize(&folder.path).ok()).is_some_and(|(real, root)| real.starts_with(root));
    let part = folder.path.join(format!("{PART}{}-{number}", std::process::id()));
    let failed = |error: std::io::Error| ApiError::new(500, format!("the file cannot be written: {error}"));
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o640).open(&part).map_err(failed)?;
        http::copy_fixed(reader, length, &mut file).map_err(|error| match error {
            ReadError::Io(error) => failed(error),
            _ => ApiError::new(400, "the file did not come whole"),
        })?;
        file.set_modified(UNIX_EPOCH + Duration::from_nanos(modified)).map_err(failed)?;
        drop(file);
        if !target.parent().is_some_and(inside) {
            return Err(ApiError::new(409, "the folder of the file leads out of the folder of the app"));
        }
        fs::rename(&part, &target).map_err(failed)
    })();
    // The name holds the number of the process, so a part that is here already is of this call or of nobody.
    if written.is_err() {
        let _ = fs::remove_file(&part);
    }
    written
}

/// Takes the file `path` of the folder away, and the folders that are empty after it. A file that is not there is fine.
///
/// # Errors
///
/// 400 for a path that is none, 409 for a folder or a link, 500 for a file that stays.
pub fn remove(folder: &Folder, path: &str) -> Result<(), ApiError> {
    let target = match place(&folder.path, path, false) {
        Ok(target) => target,
        Err(error) if error.status == 404 => return Ok(()),
        Err(error) => return Err(error),
    };
    match fs::symlink_metadata(&target) {
        Err(_) => return Ok(()),
        Ok(meta) if !meta.is_file() => return Err(ApiError::new(409, "a folder or a link of that name is here")),
        Ok(_) => fs::remove_file(&target).map_err(|error| ApiError::new(500, format!("the file stays: {error}")))?,
    }
    let mut at = target.parent();
    while let Some(parent) = at.filter(|parent| *parent != folder.path && parent.starts_with(&folder.path)) {
        if fs::remove_dir(parent).is_err() {
            break;
        }
        at = parent.parent();
    }
    Ok(())
}

/// Whether the call is one of this file.
#[must_use]
pub fn is_call(path: &str) -> bool {
    matches!(path, "/v1/files" | "/v1/file")
}

/// Answers a call of this file. Returns whether the body was read to its end.
pub fn handle<R: BufRead>(runner: &Runner, request: &Request, reader: &mut R, writer: &mut dyn Write, numbers: &AtomicU64) -> bool {
    match answer(runner, request, reader, writer, numbers) {
        Ok(()) => true,
        Err(error) => {
            let text = serde_json::json!({ "error": error.text }).to_string();
            let _ = http::write_answer(writer, error.status, &[("Content-Type", "application/json".to_string())], text.as_bytes());
            false
        }
    }
}

fn answer<R: BufRead>(runner: &Runner, request: &Request, reader: &mut R, writer: &mut dyn Write, numbers: &AtomicU64) -> Result<(), ApiError> {
    let asked = |key: &str| request.query_value(key).and_then(http::percent_decode).ok_or_else(|| ApiError::new(400, format!("the call needs {key}=")));
    let folder = runner.folder(&asked("site")?, &asked("folder")?)?;
    if folder.exclusive {
        return Err(ApiError::new(409, "the folder holds a database that one server uses: its files are not handed out"));
    }
    let gone = |_| ApiError::new(500, "the caller went away");
    if request.path() == "/v1/files" {
        let text = list(&folder.path).map_err(|why| ApiError::new(507, why))?;
        return http::write_answer(writer, 200, &[("Content-Type", "text/plain; charset=utf-8".to_string())], text.as_bytes()).map_err(gone);
    }
    let path = asked("path")?;
    match request.method.as_str() {
        "GET" => {
            let mut file = open(&folder.path, &path).ok_or_else(|| ApiError::new(404, "there is no such file"))?;
            let meta = file.metadata().map_err(|error| ApiError::new(500, error.to_string()))?;
            let headers = [("Content-Type", "application/octet-stream".to_string()), ("Content-Length", meta.len().to_string()), ("X-Modified", modified(&meta).to_string())];
            http::write_head(writer, 200, &headers).map_err(gone)?;
            // A file that shrinks while it is read ends the connection early, and the caller sees that it is not whole.
            http::copy_fixed(&mut file, meta.len(), writer).map_err(|_| ApiError::new(500, "the file changed"))
        }
        "PUT" => {
            let modified = asked("modified")?.parse::<u64>().map_err(|_| ApiError::new(400, "modified is a number of nanoseconds"))?;
            let Ok(Framing::Fixed(length)) = http::framing(&request.headers) else { return Err(ApiError::new(411, "the file has its length in Content-Length")) };
            put(&folder, &path, modified, length, reader, numbers.fetch_add(1, Ordering::Relaxed))?;
            http::write_answer(writer, 200, &[], b"{\"ok\":true}").map_err(gone)
        }
        "DELETE" => {
            remove(&folder, &path)?;
            http::write_answer(writer, 200, &[], b"{\"ok\":true}").map_err(gone)
        }
        _ => Err(ApiError::new(405, "/v1/file is called with GET, PUT or DELETE")),
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
