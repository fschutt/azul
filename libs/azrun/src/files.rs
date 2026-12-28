//! The files of a folder that every server of a network has (`on_every_server`), for the proxy: only the runner may write there.
//!
//! - `GET /v1/files?site=HOST&folder=NAME`: the first line is `mark ID`, then a line `BYTES MODIFIED PATH` for each plain file (nanoseconds
//!   since 1970). A folder or a file that cannot be read is an error of the whole call: nobody may take it for one that is gone.
//! - `GET /v1/file?site=HOST&folder=NAME&path=PATH`: the bytes of a file, with `X-Modified`.
//! - `PUT /v1/file?...&modified=NANOSECONDS&quota=MIB&was=WAS`: the file in the body. It is written beside and renamed, so the app sees the
//!   old file or the new one.
//! - `DELETE /v1/file?...&quota=MIB&was=WAS`: takes a file away.
//!
//! `WAS` is what the caller believes to be there, `BYTES-MODIFIED` or `none`. When the file is another one by now, nothing changes (409): the
//! app has written it meanwhile. A file that is replaced or taken away is not deleted. It is moved to `old/SITE/FOLDER/DAY/PATH` in the home
//! of the runner, which no app sees, for [`KEPT_DAYS`] days. A plugin may write its log there with every visitor, so the old files of a
//! folder take no more room than the folder may have (its quota): the oldest go first. And nothing is written here that would leave less
//! than [`KEEP_FREE`] on the disk, for a full one stops every site of the server.
//!
//! The mark is a file with a number that is made once ([`MARK`]). A folder with another mark is another folder: a disk that is not mounted, or
//! a home that was made anew. A path is written with percent escapes. Links are passed by.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, Read, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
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
/// The days for which a file that was replaced or taken away is kept.
pub const KEPT_DAYS: u64 = 30;
/// The bytes that stay free on the disk whatever another server has.
pub const KEEP_FREE: u64 = 1 << 30;
/// The file beside the days of the old files: the day, and how many bytes they are. It is locked while they change.
static SIZE: &str = "size";
/// The file with the number of a folder.
pub static MARK: &str = ".azrun-folder";
/// How the name of a file that is being written starts; such a file is never named.
static PART: &str = ".azrun-part-";

/// A folder of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    /// Where its old files go.
    pub old: PathBuf,
    /// The bytes that stay free on its disk ([`KEEP_FREE`]).
    pub keep_free: u64,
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
    name.starts_with(PART) || name == quota::FULL_MARKER || name == MARK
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

/// The number of a folder. It is made when there is none.
fn mark(folder: &Path) -> io::Result<String> {
    let file = folder.join(MARK);
    match fs::read_to_string(&file) {
        Ok(text) if !text.trim().is_empty() && text.trim().bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-') => return Ok(text.trim().to_string()),
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let made = format!("{now:x}-{:x}-{:x}", std::process::id(), fs::metadata(folder)?.ino());
    fs::write(&file, format!("{made}\n"))?;
    Ok(made)
}

/// The mark and the plain files of a folder, a line each.
///
/// # Errors
///
/// A sentence for a folder with more files than are named, or with a part that cannot be read.
pub fn list(folder: &Path) -> Result<String, String> {
    let wrong = |at: &Path, error: &io::Error| format!("{}: {error}", at.display());
    let mut text = format!("mark {}\n", mark(folder).map_err(|error| wrong(folder, &error))?);
    let mut count = 0usize;
    let mut pending = vec![(folder.to_path_buf(), String::new())];
    while let Some((at, name)) = pending.pop() {
        let entries = match fs::read_dir(&at) {
            // It was there when its parent was read, and the app took it away since.
            Err(error) if error.kind() == io::ErrorKind::NotFound && !name.is_empty() => continue,
            entries => entries.map_err(|error| wrong(&at, &error))?,
        };
        for entry in entries {
            let entry = entry.map_err(|error| wrong(&at, &error))?;
            let Ok(leaf) = entry.file_name().into_string() else { continue };
            let relative = if name.is_empty() { leaf } else { format!("{name}/{leaf}") };
            let kind = entry.file_type().map_err(|error| wrong(&entry.path(), &error))?;
            if kind.is_dir() {
                pending.push((entry.path(), relative));
            } else if kind.is_file() && parts_of(&relative).is_some() {
                let meta = match entry.metadata() {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    meta => meta.map_err(|error| wrong(&entry.path(), &error))?,
                };
                count += 1;
                if count > MOST_FILES {
                    return Err(format!("the folder holds more than {MOST_FILES} files, the most that every server can have"));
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

/// The place of a file that is written or taken away: its folders are made for the first, and none of them is a link.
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

/// What the caller believes to be there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Was {
    None,
    File(u64, u64),
}

impl Was {
    fn parse(text: &str) -> Option<Was> {
        if text == "none" {
            return Some(Was::None);
        }
        let (bytes, modified) = text.split_once('-')?;
        Some(Was::File(bytes.parse().ok()?, modified.parse().ok()?))
    }

    /// Whether the file `target` is what the caller believes.
    fn holds(self, target: &Path) -> Result<bool, ApiError> {
        match fs::symlink_metadata(target) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(self == Was::None),
            Err(error) => Err(ApiError::new(500, error.to_string())),
            Ok(meta) if !meta.is_file() => Err(ApiError::new(409, "a folder or a link of that name is here")),
            Ok(meta) => Ok(self == Was::File(meta.len(), modified(&meta))),
        }
    }
}

static CHANGED: &str = "the file is another one here by now";

/// The old files of a folder. Whoever holds this is the only one who changes them.
struct Old<'a> {
    folder: &'a Folder,
    size: File,
    day: u64,
    bytes: u64,
}

impl<'a> Old<'a> {
    /// Waits for the others. Once a day the ones that are over go, and what is there is counted.
    fn open(folder: &'a Folder) -> io::Result<Old<'a>> {
        mounts::make_private_dir(&folder.old)?;
        let mut size = OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(folder.old.join(SIZE))?;
        size.lock()?;
        let mut text = String::new();
        size.read_to_string(&mut text)?;
        let day = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() / 86_400;
        let known = text.trim().split_once(' ').filter(|(of, _)| of.parse() == Ok(day)).and_then(|(_, bytes)| bytes.parse().ok());
        let mut old = Old { folder, size, day, bytes: known.unwrap_or(0) };
        if known.is_none() {
            for (of, path) in old.days()? {
                if of + KEPT_DAYS < day {
                    let _ = fs::remove_dir_all(path);
                }
            }
            old.bytes = old.files()?.iter().map(|file| file.2).sum();
        }
        Ok(old)
    }

    fn days(&self) -> io::Result<Vec<(u64, PathBuf)>> {
        let mut days = Vec::new();
        for entry in fs::read_dir(&self.folder.old)? {
            let entry = entry?;
            if let Some(day) = entry.file_name().to_str().and_then(|name| name.parse().ok()) {
                days.push((day, entry.path()));
            }
        }
        Ok(days)
    }

    /// The day, the moment it came here, the bytes and the path of each file.
    fn files(&self) -> io::Result<Vec<(u64, (i64, i64), u64, PathBuf)>> {
        let mut files = Vec::new();
        let mut pending = self.days()?;
        while let Some((day, at)) = pending.pop() {
            for entry in fs::read_dir(&at)? {
                let entry = entry?;
                let meta = entry.metadata()?;
                if meta.is_dir() {
                    pending.push((day, entry.path()));
                } else {
                    files.push((day, (meta.ctime(), meta.ctime_nsec()), meta.len(), entry.path()));
                }
            }
        }
        Ok(files)
    }

    /// Lets the oldest go until at most `most` bytes are left.
    fn shrink(&mut self, most: u64) -> io::Result<()> {
        if self.bytes <= most {
            return Ok(());
        }
        let mut files = self.files()?;
        files.sort();
        self.bytes = files.iter().map(|file| file.2).sum();
        // A tenth more, so that not every file has to look at all of them.
        let most = most - most / 10;
        for (_, _, bytes, path) in files {
            if self.bytes <= most {
                break;
            }
            fs::remove_file(&path)?;
            self.bytes -= bytes;
            let mut at = path.parent();
            while let Some(parent) = at.filter(|parent| *parent != self.folder.old && fs::remove_dir(parent).is_ok()) {
                at = parent.parent();
            }
        }
        self.note()
    }

    /// Writes down how many there are.
    fn note(&mut self) -> io::Result<()> {
        self.size.set_len(0)?;
        self.size.rewind()?;
        self.size.write_all(format!("{} {}\n", self.day, self.bytes).as_bytes())
    }
}

/// The bytes that are free on the disk of `folder`; `None` when the system does not say.
#[must_use]
pub fn free(folder: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(folder).ok()?;
    Some(disk.f_bavail.saturating_mul(disk.f_frsize))
}

/// Whether `bytes` more leave enough free on the disk. Old files give way when that is what it takes.
fn has_room(folder: &Folder, bytes: u64) -> io::Result<bool> {
    let needed = bytes.saturating_add(folder.keep_free);
    let Some(missing) = free(&folder.path).map(|free| needed.saturating_sub(free)).filter(|missing| *missing > 0) else { return Ok(true) };
    let mut old = Old::open(folder)?;
    if old.bytes < missing {
        return Ok(false);
    }
    let left = old.bytes - missing;
    old.shrink(left)?;
    Ok(free(&folder.path).is_none_or(|free| free >= needed))
}

/// Moves a file to the old ones, which are at most `most` bytes with it.
fn put_away(folder: &Folder, target: &Path, path: &str, most: u64) -> io::Result<()> {
    let bytes = fs::symlink_metadata(target)?.len();
    let mut old = Old::open(folder)?;
    old.shrink(most.saturating_sub(bytes))?;
    let to = folder.old.join(old.day.to_string()).join(path);
    if let Some(parent) = to.parent() {
        mounts::make_private_dir(parent)?;
    }
    let mut free = to.clone();
    let mut number = 1u32;
    while fs::symlink_metadata(&free).is_ok() {
        free = to.with_file_name(format!("{}.{number}", to.file_name().unwrap_or_default().to_string_lossy()));
        number += 1;
    }
    match fs::rename(target, &free) {
        // The folder of the app is a disk of its own.
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => fs::copy(target, &free).and_then(|_| fs::remove_file(target))?,
        done => done?,
    }
    old.bytes += bytes;
    // The file is away already, and its place has to be filled: a number that is not written is counted again.
    let _ = old.note();
    Ok(())
}

/// Writes `length` bytes of `reader` as the file `path` of the folder, dated `date`.
///
/// # Errors
///
/// 400 for a path that is none, 409 where a folder or a link is in the way or the file is not the one the caller believes, 413 for a file over the
/// cap or the quota, 500 for a write that fails, 507 while the folder is over its quota or the disk is nearly full.
#[allow(clippy::too_many_arguments)]
pub fn put<R: Read>(folder: &Folder, path: &str, was: Was, date: u64, quota_mb: u64, length: u64, reader: &mut R, number: u64) -> Result<(), ApiError> {
    if length > MOST_BYTES || length > quota_mb.saturating_mul(1024 * 1024) {
        return Err(ApiError::new(413, "the file is over the quota of the folder"));
    }
    mounts::make_private_dir(&folder.path).map_err(|error| ApiError::new(500, error.to_string()))?;
    let target = place(&folder.path, path, true)?;
    if !was.holds(&target)? {
        return Err(ApiError::new(409, CHANGED));
    }
    let before = if let Was::File(bytes, _) = was { bytes } else { 0 };
    if folder.path.join(quota::FULL_MARKER).exists() && length > before {
        return Err(ApiError::new(507, "the folder is over its quota"));
    }
    if !has_room(folder, length).map_err(|error| ApiError::new(500, error.to_string()))? {
        return Err(ApiError::new(507, format!("the disk of this server is nearly full: {} MiB have to stay free", folder.keep_free >> 20)));
    }
    let inside = |path: &Path| fs::canonicalize(path).ok().zip(fs::canonicalize(&folder.path).ok()).is_some_and(|(real, root)| real.starts_with(root));
    let part = folder.path.join(format!("{PART}{}-{number}", std::process::id()));
    let failed = |error: io::Error| ApiError::new(500, format!("the file cannot be written: {error}"));
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o640).open(&part).map_err(failed)?;
        http::copy_fixed(reader, length, &mut file).map_err(|error| match error {
            ReadError::Io(error) => failed(error),
            _ => ApiError::new(400, "the file did not come whole"),
        })?;
        file.set_modified(UNIX_EPOCH + Duration::from_nanos(date)).map_err(failed)?;
        file.sync_data().map_err(failed)?;
        drop(file);
        if !target.parent().is_some_and(inside) {
            return Err(ApiError::new(409, "the folder of the file leads out of the folder of the app"));
        }
        // The app may have written it while the bytes came.
        if !was.holds(&target)? {
            return Err(ApiError::new(409, CHANGED));
        }
        if was != Was::None {
            put_away(folder, &target, path, quota_mb.saturating_mul(1024 * 1024)).map_err(failed)?;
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
/// 400 for a path that is none, 409 for a folder or a link, or a file that is not the one the caller believes, 500 for a file that stays.
pub fn remove(folder: &Folder, path: &str, was: Was, quota_mb: u64) -> Result<(), ApiError> {
    let target = match place(&folder.path, path, false) {
        Ok(target) => target,
        Err(error) if error.status == 404 => return Ok(()),
        Err(error) => return Err(error),
    };
    if Was::None.holds(&target)? {
        return Ok(());
    }
    if !was.holds(&target)? {
        return Err(ApiError::new(409, CHANGED));
    }
    put_away(folder, &target, path, quota_mb.saturating_mul(1024 * 1024)).map_err(|error| ApiError::new(500, format!("the file stays: {error}")))?;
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
    let folder = asked(request, "site").and_then(|site| runner.folder(&site, &asked(request, "folder")?));
    match folder.and_then(|folder| answer_for(&folder, request, reader, writer, numbers)) {
        Ok(()) => true,
        Err(error) => {
            let text = serde_json::json!({ "error": error.text }).to_string();
            let _ = http::write_answer(writer, error.status, &[("Content-Type", "application/json".to_string())], text.as_bytes());
            false
        }
    }
}

fn asked(request: &Request, key: &str) -> Result<String, ApiError> {
    request.query_value(key).and_then(http::percent_decode).ok_or_else(|| ApiError::new(400, format!("the call needs {key}=")))
}

/// Answers a call for the folder that it names.
///
/// # Errors
///
/// As [`put`] and [`remove`], and 400 for a call that is none.
pub fn answer_for<R: BufRead>(folder: &Folder, request: &Request, reader: &mut R, writer: &mut dyn Write, numbers: &AtomicU64) -> Result<(), ApiError> {
    let asked = |key: &str| asked(request, key);
    let gone = |_| ApiError::new(500, "the caller went away");
    if request.path() == "/v1/files" {
        mounts::make_private_dir(&folder.path).map_err(|error| ApiError::new(500, error.to_string()))?;
        let text = list(&folder.path).map_err(|why| ApiError::new(507, why))?;
        return http::write_answer(writer, 200, &[("Content-Type", "text/plain; charset=utf-8".to_string())], text.as_bytes()).map_err(gone);
    }
    let path = asked("path")?;
    let was = || asked("was").and_then(|text| Was::parse(&text).ok_or_else(|| ApiError::new(400, "was is BYTES-MODIFIED or none")));
    let done = |writer: &mut dyn Write| http::write_answer(writer, 200, &[("Content-Type", "application/json".to_string())], b"{\"ok\":true}").map_err(gone);
    let number = |key: &str| asked(key)?.parse::<u64>().map_err(|_| ApiError::new(400, format!("{key} is a number")));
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
            let (date, quota_mb) = (number("modified")?, number("quota")?);
            let Ok(Framing::Fixed(length)) = http::framing(&request.headers) else { return Err(ApiError::new(411, "the file has its length in Content-Length")) };
            put(folder, &path, was()?, date, quota_mb, length, reader, numbers.fetch_add(1, Ordering::Relaxed))?;
            done(writer)
        }
        "DELETE" => {
            remove(folder, &path, was()?, number("quota")?)?;
            done(writer)
        }
        _ => Err(ApiError::new(405, "/v1/file is called with GET, PUT or DELETE")),
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
