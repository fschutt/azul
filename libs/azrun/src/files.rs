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
//! The mark says which folder this is ([`crate::notes::Notes::mark`]). A folder with another mark is another folder: a disk that is not mounted,
//! or a home that was made anew. A path is written with percent escapes.
//!
//! The app may change the folder while a call works in it. So a call opens the folder and goes on from there, name by name, and never through a
//! link ([`azul_storage::beneath::theirs`]). Links are passed by in the list, too.

use std::{
    fmt::Display,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, Read, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use azul_storage::beneath::{
    theirs::{self, Refused, Step},
    Kind, Stat,
};

use crate::{
    http::{self, Framing, ReadError, Request},
    mounts,
    notes::Notes,
    runner::{ApiError, Runner},
    users::{PutOn, SiteUser},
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
/// How the name of a file that is being written starts; such a file is never named.
static PART: &str = ".azrun-part-";

/// A folder of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    /// Where its old files go.
    pub old: PathBuf,
    /// What the runner writes down about it.
    pub notes: Notes,
    /// The bytes that stay free on its disk ([`KEEP_FREE`]).
    pub keep_free: u64,
    /// Whose folder it is. All work in it is done as this user.
    pub user: SiteUser,
}

impl Folder {
    /// Makes the folder and the one for its old files, and gives both to the site.
    fn made(&self) -> Result<(), ApiError> {
        [&self.path, &self.old].into_iter().try_for_each(|path| self.user.folder(path)).map_err(|why| ApiError::new(500, why))
    }

    fn as_its_user(&self) -> Result<PutOn, ApiError> {
        self.user.put_on().map_err(|error| ApiError::new(500, error.to_string()))
    }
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

/// The parts of a path inside a folder; `None` for one that could leave it, and for a file that is being written.
fn parts_of(path: &str) -> Option<Vec<&str>> {
    if path.len() > MOST_PATH {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let fine = parts.iter().all(|part| !part.is_empty() && *part != "." && *part != ".." && !part.contains(['\\', '\0', '\n', '\r']));
    (fine && !parts.last().is_some_and(|name| name.starts_with(PART))).then_some(parts)
}

/// The mark and the plain files of a folder, a line each.
///
/// # Errors
///
/// A sentence for a folder with more files than are named, or with a part that cannot be read.
pub fn list(folder: &Folder) -> Result<String, String> {
    let wrong = |at: &Path, error: &dyn Display| format!("{}: {error}", at.display());
    let too_many = || format!("the folder holds more than {MOST_FILES} files, the most that every server can have");
    // The notes are the ones of the runner.
    let mut text = format!("mark {}\n", folder.notes.mark(&folder.path).map_err(|error| wrong(&folder.path, &error))?);
    let _as = folder.user.put_on().map_err(|error| wrong(&folder.path, &error))?;
    let top = mounts::of_app(&folder.path).map_err(|refused| wrong(&folder.path, &refused))?;
    let mut count = 0usize;
    let mut walk = top.walk(2 * MOST_FILES).map_err(|refused| wrong(&folder.path, &refused))?;
    while let Some(step) = walk.step() {
        let entry = match step {
            Step::Entry(entry) => entry,
            Step::Unreadable(at, error) => return Err(wrong(&folder.path.join(at), &error)),
            Step::TooDeep(at) => return Err(wrong(&folder.path.join(at), &"the folder lies too deep in the others")),
            Step::TooMany => return Err(too_many()),
        };
        let Some(path) = entry.path.to_str().filter(|path| entry.stat.kind == Kind::File && parts_of(path).is_some()) else { continue };
        count += 1;
        if count > MOST_FILES {
            return Err(too_many());
        }
        text.push_str(&format!("{} {} {}\n", entry.stat.size, entry.stat.mtime_ns, encode(path)));
    }
    Ok(text)
}

/// The plain file `path` in the folder `base` of an app, opened, with what the open file says of itself. `None` when there is none, and when a part
/// of the path is a link.
pub(crate) fn open(base: &Path, path: &str) -> Option<(File, Stat)> {
    let mut parts = parts_of(path)?;
    let name = parts.pop()?;
    mounts::of_app(base).and_then(|top| top.below(parts)?.read(name)).ok()
}

/// Whether the folders of a path are made when they are missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Folders {
    Made,
    AsTheyAre,
}

/// The place of a file that is written or taken away: its folder, opened, and its name in it.
fn place<'a>(folder: &Folder, path: &'a str, folders: Folders) -> Result<(theirs::Folder, &'a str), ApiError> {
    let mut parts = parts_of(path).ok_or_else(|| ApiError::new(400, "the path is no plain path inside the folder"))?;
    let name = parts.pop().unwrap_or_default();
    let opened = mounts::of_app(&folder.path).and_then(|top| match folders {
        Folders::Made => top.below_made(parts, mounts::PRIVATE),
        Folders::AsTheyAre => top.below(parts),
    });
    opened.map(|at| (at, name)).map_err(|refused| match refused {
        Refused::Missing => ApiError::new(404, "there is no such file"),
        Refused::Another => ApiError::new(409, "a part of the path is no folder here"),
        Refused::Changed | Refused::Taken | Refused::NoName | Refused::Git | Refused::HeldOpen | Refused::NotPossible | Refused::Io(_) => ApiError::new(500, refused.to_string()),
    })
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

    /// Whether the file `name` in the folder `at` is what the caller believes.
    fn holds(self, at: &theirs::Folder, name: &str) -> Result<bool, ApiError> {
        match at.look(name) {
            Err(Refused::Missing) => Ok(self == Was::None),
            Err(refused) => Err(ApiError::new(500, refused.to_string())),
            Ok(stat) if stat.kind != Kind::File => Err(ApiError::new(409, "a folder or a link of that name is here")),
            Ok(stat) => Ok(self == Was::File(stat.size, stat.mtime_ns)),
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

/// Moves the file `name` in the folder `at` to the old ones, which are at most `most` bytes with it. `path` is its path from the folder of the app.
fn put_away(folder: &Folder, at: &theirs::Folder, name: &str, path: &str, most: u64) -> io::Result<()> {
    let bytes = at.look(name)?.size;
    let mut old = Old::open(folder)?;
    old.shrink(most.saturating_sub(bytes))?;
    let into = folder.old.join(old.day.to_string()).join(path);
    let into = into.parent().unwrap_or(&folder.old);
    mounts::make_private_dir(into)?;
    let into = theirs::Folder::open(into)?;
    let mut free = name.to_string();
    let mut number = 1u32;
    while into.look(&free).is_ok() {
        free = format!("{name}.{number}");
        number += 1;
    }
    match at.rename(name, &into, &free) {
        // The folder of the app is a disk of its own.
        Err(Refused::Io(error)) if error.kind() == io::ErrorKind::CrossesDevices => {
            let (mut from, _) = at.read(name)?;
            if let Err(error) = into.new_file(&free, 0o640).map_err(io::Error::from).and_then(|mut to| io::copy(&mut from, &mut to)) {
                // drop: the first error is the one to tell; half a file goes with the day it lies in
                let _ = into.remove_file(&free);
                return Err(error);
            }
            at.remove_file(name)?;
        }
        // The app can put a folder or a link in the place of the file at any moment. That is none of the old files, so it goes back.
        Ok(()) if into.look(&free)?.kind != Kind::File => {
            into.rename(&free, at, name)?;
            return Err(Refused::Another.into());
        }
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
    folder.made()?;
    let _as = folder.as_its_user()?;
    let (at, name) = place(folder, path, Folders::Made)?;
    if !was.holds(&at, name)? {
        return Err(ApiError::new(409, CHANGED));
    }
    let before = if let Was::File(bytes, _) = was { bytes } else { 0 };
    if folder.notes.is_full() && length > before {
        return Err(ApiError::new(507, "the folder is over its quota"));
    }
    if !has_room(folder, length).map_err(|error| ApiError::new(500, error.to_string()))? {
        return Err(ApiError::new(507, format!("the disk of this server is nearly full: {} MiB have to stay free", folder.keep_free >> 20)));
    }
    let part = format!("{PART}{}-{number}", std::process::id());
    let failed = |error: io::Error| ApiError::new(500, format!("the file cannot be written: {error}"));
    let refused = |refused: Refused| failed(refused.into());
    let written = (|| {
        let mut file = at.new_file(&part, 0o640).map_err(refused)?;
        http::copy_fixed(reader, length, &mut file).map_err(|error| match error {
            ReadError::Io(error) => failed(error),
            _ => ApiError::new(400, "the file did not come whole"),
        })?;
        file.set_modified(UNIX_EPOCH + Duration::from_nanos(date)).map_err(failed)?;
        file.sync_data().map_err(failed)?;
        drop(file);
        // The app may have written it while the bytes came.
        if !was.holds(&at, name)? {
            return Err(ApiError::new(409, CHANGED));
        }
        if was != Was::None {
            put_away(folder, &at, name, path, quota_mb.saturating_mul(1024 * 1024)).map_err(failed)?;
        }
        at.rename(&part, &at, name).map_err(refused)
    })();
    // The name holds the number of the process, so a part that is here already is of this call or of nobody.
    if written.is_err() {
        // drop: the first error is the one to tell, and a part is never named or served
        let _ = at.remove_file(&part);
    }
    written
}

/// Takes the file `path` of the folder away, and the folders that are empty after it. A file that is not there is fine.
///
/// # Errors
///
/// 400 for a path that is none, 409 for a folder or a link, or a file that is not the one the caller believes, 500 for a file that stays.
pub fn remove(folder: &Folder, path: &str, was: Was, quota_mb: u64) -> Result<(), ApiError> {
    if !folder.path.exists() {
        return Ok(());
    }
    folder.made()?;
    let _as = folder.as_its_user()?;
    let (at, name) = match place(folder, path, Folders::AsTheyAre) {
        Ok(place) => place,
        Err(error) if error.status == 404 => return Ok(()),
        Err(error) => return Err(error),
    };
    if Was::None.holds(&at, name)? {
        return Ok(());
    }
    if !was.holds(&at, name)? {
        return Err(ApiError::new(409, CHANGED));
    }
    put_away(folder, &at, name, path, quota_mb.saturating_mul(1024 * 1024)).map_err(|error| ApiError::new(500, format!("the file stays: {error}")))?;
    let mut above = path;
    while let Some((folders, _)) = above.rsplit_once('/') {
        // A folder with something in it stays, and so do the ones above it.
        if !place(folder, folders, Folders::AsTheyAre).is_ok_and(|(at, name)| at.remove_folder(name).is_ok()) {
            break;
        }
        above = folders;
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
        folder.made()?;
        let text = list(folder).map_err(|why| ApiError::new(507, why))?;
        return http::write_answer(writer, 200, &[("Content-Type", "text/plain; charset=utf-8".to_string())], text.as_bytes()).map_err(gone);
    }
    let path = asked("path")?;
    let was = || asked("was").and_then(|text| Was::parse(&text).ok_or_else(|| ApiError::new(400, "was is BYTES-MODIFIED or none")));
    let done = |writer: &mut dyn Write| http::write_answer(writer, 200, &[("Content-Type", "application/json".to_string())], b"{\"ok\":true}").map_err(gone);
    let number = |key: &str| asked(key)?.parse::<u64>().map_err(|_| ApiError::new(400, format!("{key} is a number")));
    match request.method.as_str() {
        "GET" => {
            let opened = folder.as_its_user().map(|_as| open(&folder.path, &path))?;
            let (mut file, stat) = opened.ok_or_else(|| ApiError::new(404, "there is no such file"))?;
            let headers = [("Content-Type", "application/octet-stream".to_string()), ("Content-Length", stat.size.to_string()), ("X-Modified", stat.mtime_ns.to_string())];
            http::write_head(writer, 200, &headers).map_err(gone)?;
            // A file that shrinks while it is read ends the connection early, and the caller sees that it is not whole.
            http::copy_fixed(&mut file, stat.size, writer).map_err(|_| ApiError::new(500, "the file changed"))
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
