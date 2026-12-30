//! A place AzCI copies from and to: a database, a folder on disk or on an Azlin Drive, or
//! a web address, which can only be read. Tools are copied this way today. What a run takes
//! in and gives out can be later.

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use azlin_run_program::{End, Env, Program, Ran, Run, Time};

use crate::{
    https,
    step_place::{self, Whose},
    tools::Database,
};

/// `azdrive get` ends with this when the drive has no such file.
const NOT_ON_DRIVE: i32 = 66;
/// `azdrive put` ends with this when the drive is full.
const DRIVE_FULL: i32 = 11;
/// The most bytes one request to a web store asks for.
pub const LARGEST_PART: u64 = 1 << 20;
/// A longer answer is refused.
pub const LARGEST_ANSWER: u64 = 16 << 20;
/// How often a web store that says "too many requests" is asked, and the longest wait.
const TRIES: u32 = 5;
const LONGEST_WAIT: u64 = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    Disk(PathBuf),
    /// A folder of the Azlin Drive that `azdrive` is logged in to. `program`: how
    /// `azdrive` is started.
    Drive { program: Vec<String>, folder: String },
}

pub enum Location {
    Database(Database),
    Folder(Folder),
    /// A folder's layout behind a web address. It can only be read.
    Web(String),
}

impl Location {
    /// `drive:<folder>` is on the Azlin Drive. `libsql://...` is a database server,
    /// `https://...` a web store. A path that is a file, or is named like a database, is a
    /// database. Any other path is a folder.
    pub fn parse(text: &str, token: Option<String>) -> Location {
        if let Some(folder) = text.strip_prefix("drive:") {
            return Location::Folder(Folder::of_drive(folder));
        }
        if text.starts_with("https://") || text.starts_with("http://") {
            return Location::Web(text.trim_end_matches('/').to_string());
        }
        if text.contains("://") {
            return Location::Database(Database::at(text, token));
        }
        let path = PathBuf::from(text);
        let like_a_database = [".db", ".sqlite", ".sqlite3"]
            .iter()
            .any(|end| text.ends_with(end));
        if path.is_file() || (like_a_database && !path.is_dir()) {
            Location::Database(Database::File(path))
        } else {
            Location::Folder(Folder::Disk(path))
        }
    }

    /// As it can be typed again, from any folder.
    pub fn name(&self) -> String {
        let whole = |path: &Path| {
            std::path::absolute(path)
                .unwrap_or_else(|_| path.to_path_buf())
                .display()
                .to_string()
        };
        match self {
            Location::Database(Database::File(file)) => whole(file),
            Location::Database(Database::Server { url, .. }) => url.clone(),
            Location::Folder(Folder::Disk(folder)) => whole(folder),
            Location::Folder(Folder::Drive { folder, .. }) => format!("drive:{folder}"),
            Location::Web(url) => url.clone(),
        }
    }

    /// The name of this place is a web address, which no log line holds.
    pub fn names_an_address(&self) -> bool {
        matches!(self, Location::Web(_) | Location::Database(Database::Server { .. }))
    }

    pub fn same_as(&self, other: &Location) -> bool {
        match (self, other) {
            (Location::Database(a), Location::Database(b)) => a.same_as(b),
            _ => self.name() == other.name(),
        }
    }
}

struct Answer {
    status: u16,
    /// Seconds, from `Retry-After`.
    wait: Option<u64>,
    /// The `ETag` of the answer, as the store wrote it.
    etag: Option<String>,
    body: Vec<u8>,
}

/// What a message may say of a store: not its address. The text with the address, and then
/// the name of the host, replaced by "the tool store".
pub(crate) fn hidden(text: &str, address: &str) -> String {
    let mut out = text.replace(address, "the tool store");
    if let Some(host) = host_of(address) {
        out = out.replace(host, "the tool store");
        if let Some((name, _port)) = host.rsplit_once(':').filter(|(name, _)| !name.is_empty()) {
            out = out.replace(name, "the tool store");
        }
    }
    out
}

/// `host:port` of an address.
fn host_of(address: &str) -> Option<&str> {
    let rest = address.split_once("://")?.1;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some(&rest[..end]).filter(|host| !host.is_empty())
}

/// How a message names one file of a store: the last part of its address.
fn file_of(address: &str) -> &str {
    address.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("a file")
}

/// An address of a tool store with a control character, a space, a quote or a backslash, or with a user name or a password in
/// it, is refused.
fn checked(address: &str) -> Result<(), String> {
    if address.chars().any(|c| c.is_control() || c == ' ' || c == '"' || c == '\\') {
        return Err("an address of a tool store may hold no space, quote, backslash or control character".to_string());
    }
    if host_of(address).is_some_and(|host| host.contains('@')) {
        return Err("an address of a tool store holds no user name or password".to_string());
    }
    Ok(())
}

/// One GET. `part`: the first and the last byte wanted. `held`: the ETag of a copy that is kept, sent as `If-None-Match`.
fn request(url: &str, part: Option<(u64, u64)>, held: Option<&str>) -> Result<Answer, String> {
    checked(url)?;
    let name = file_of(url);
    let mut headers: Vec<(&str, String)> = part.map(|(first, last)| ("Range", format!("bytes={first}-{last}"))).into_iter().collect();
    if let Some(tag) = held {
        headers.push(("If-None-Match", tag.to_string()));
    }
    let call = https::Call { method: "GET", url, headers: &headers, body: None, seconds: 120, most: LARGEST_ANSWER, redirects: 0 };
    let reply = https::send(&call).map_err(|said| format!("the tool store ({name}): {}", hidden(said.trim(), url)))?;
    let etag = reply.header("etag").map(str::to_string);
    Ok(Answer { status: reply.status, wait: reply.retry_after, etag, body: reply.body })
}

/// The answer to a GET that gave what was asked (or, with a `held` tag, said that the copy is current). A store that says it is asked too
/// often is waited for.
fn ask(url: &str, part: Option<(u64, u64)>, held: Option<&str>) -> Result<Answer, String> {
    // http:// only to this machine
    if !crate::loopback::reachable(url) {
        return Err("the address of a web store starts with https://".to_string());
    }
    let wanted = if part.is_some() { 206 } else { 200 };
    let mut tries = 1;
    loop {
        let answer = request(url, part, held)?;
        if answer.status == wanted || (held.is_some() && answer.status == 304) {
            return Ok(answer);
        }
        if answer.status != 429 || tries >= TRIES {
            return Err(format!("the tool store ({}) answered HTTP {}", file_of(url), answer.status));
        }
        let wait = answer.wait.unwrap_or(60).min(LONGEST_WAIT);
        eprintln!("AzCI: the tool store asks to wait {wait} s");
        thread::sleep(Duration::from_secs(wait));
        tries += 1;
    }
}

/// What is at `url` (asked in the program, with no other program), or the part of it from byte `first` to byte `last`. A store that says
/// it is asked too often is waited for. No message holds the address.
pub fn fetch(url: &str, part: Option<(u64, u64)>) -> Result<Vec<u8>, String> {
    Ok(ask(url, part, None)?.body)
}

/// The first line of a kept copy.
const KEPT: &str = "azci-kept-copy 1";

/// The copy in `keep`, when it is of `url`: the ETag and the bytes. The file is the line [`KEPT`], the address, the tag and then the bytes,
/// so a copy and its tag are one file that is replaced as a whole.
fn kept_copy(keep: &Path, url: &str) -> Option<(String, Vec<u8>)> {
    let file = fs::read(keep).ok()?;
    let mut lines = file.splitn(4, |byte| *byte == b'\n');
    let head = lines.next()?;
    let address = lines.next()?;
    let tag = lines.next()?;
    let body = lines.next()?;
    if head != KEPT.as_bytes() || address != url.as_bytes() || tag.is_empty() {
        return None;
    }
    Some((String::from_utf8(tag.to_vec()).ok()?, body.to_vec()))
}

/// Keeps `body` and its `tag` as the copy of `url` in `keep`: written beside it and renamed.
fn keep_copy(keep: &Path, url: &str, tag: &str, body: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = keep.parent() {
        crate::private::make_folder(parent)?;
    }
    let mut file = format!("{KEPT}\n{url}\n{tag}\n").into_bytes();
    file.extend_from_slice(body);
    crate::fsio::write_whole(keep, file).map_err(std::io::Error::other)
}

/// [`fetch`] of a whole file that the store changes now and then. The answer is kept in the file `keep` with the `ETag` of the store, and the
/// next call asks with `If-None-Match`: a store that says the copy is current sends no bytes, and the kept bytes are the answer. A store
/// that sends no `ETag` is asked for the whole file every time. A copy that cannot be written costs the next call a whole answer.
pub fn fetch_kept(url: &str, keep: &Path) -> Result<Vec<u8>, String> {
    let kept = kept_copy(keep, url);
    let answer = ask(url, None, kept.as_ref().map(|(tag, _)| tag.as_str()))?;
    if answer.status == 304 {
        if let Some((_, body)) = kept {
            return Ok(body);
        }
        return Err(format!("the tool store ({}) answered HTTP 304 to a request that held no copy", file_of(url)));
    }
    match answer.etag.as_deref().filter(|tag| !tag.is_empty() && !tag.contains(['\n', '\r'])) {
        Some(tag) => {
            let _ = keep_copy(keep, url, tag, &answer.body);
        }
        None => {
            let _ = fs::remove_file(keep);
        }
    }
    Ok(answer.body)
}

/// The largest files are tools of some hundred MB. One that takes longer than this does not arrive.
const FILE_WITHIN: Duration = Duration::from_secs(2 * 60 * 60);

fn azdrive(program: &[String], args: &[&str]) -> Result<Ran, String> {
    let (first, rest) = program.split_first().ok_or("there is no azdrive program")?;
    let env = Env::WholeOfThePerson { because: "AZDRIVE_SECRET_FILE and others say which login and which key it takes" };
    let words = rest.iter().map(String::as_str).chain(args.iter().copied());
    let run = Run::new(Program::named(first), words, env, Time::AtMost(FILE_WITHIN));
    run.run().map_err(|e| format!("{e} (a drive: folder needs azdrive, logged in with `azdrive login`)"))
}

/// Why it failed: what it said, or that it was stopped.
fn complaint(ran: &Ran) -> String {
    match ran.end {
        End::Code(_) => format!("azdrive: {}", ran.err.text().trim()),
        end => format!("azdrive {end}: {}", ran.err.text().trim()),
    }
}

fn on_drive(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// Why a file did not get into a place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PutError {
    /// There is no room: a file less may help.
    Full(String),
    Other(String),
}

impl std::fmt::Display for PutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (PutError::Full(why) | PutError::Other(why)) = self;
        f.write_str(why)
    }
}

impl Folder {
    /// The folder `folder` of the Azlin Drive: `azdrive` is the program of `AZCI_AZDRIVE`, else `azdrive` of the PATH.
    pub fn of_drive(folder: &str) -> Folder {
        let program = std::env::var("AZCI_AZDRIVE")
            .ok()
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "azdrive".to_string());
        Folder::Drive { program: vec![program], folder: folder.trim_matches('/').to_string() }
    }

    /// A storage location: `drive:<folder>` is on the Azlin Drive, a whole path is a folder of this machine. `None` for anything else.
    pub fn of_location(text: &str) -> Option<Folder> {
        match text.strip_prefix("drive:") {
            Some(folder) => Some(Folder::of_drive(folder)),
            None => Path::new(text).is_absolute().then(|| Folder::Disk(PathBuf::from(text))),
        }
    }

    /// As it can be typed again.
    pub fn name(&self) -> String {
        match self {
            Folder::Disk(folder) => folder.display().to_string(),
            Folder::Drive { folder, .. } => format!("drive:{folder}"),
        }
    }

    /// The file `name` of the folder as a file on this machine; `None` when the folder
    /// has none. A drive's file is downloaded into `scratch`.
    pub fn get(&self, name: &str, scratch: &Path) -> Result<Option<PathBuf>, String> {
        match self {
            Folder::Disk(root) => Ok(Some(root.join(name)).filter(|file| file.is_file())),
            Folder::Drive { program, folder } => {
                fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
                let here = scratch.join(name.replace('/', "-"));
                let to = here.display().to_string();
                let remote = on_drive(folder, name);
                let out = azdrive(program, &["get", &remote, &to, "--raw", "--force"])?;
                match out.end {
                    End::Code(0) => Ok(Some(here)),
                    End::Code(NOT_ON_DRIVE) => Ok(None),
                    _ => Err(complaint(&out)),
                }
            }
        }
    }

    /// [`Self::get`] for a file that never changes: one downloaded before is used again.
    pub fn get_once(&self, name: &str, scratch: &Path) -> Result<Option<PathBuf>, String> {
        let before = scratch.join(name.replace('/', "-"));
        match self {
            Folder::Drive { .. } if before.is_file() => Ok(Some(before)),
            _ => self.get(name, scratch),
        }
    }

    /// [`put`](Folder::put) for what is not public (logs, artifacts): on a drive the file is sealed on this machine to the public key that
    /// `azdrive` was logged in with, and without that key it is not sent.
    pub fn put_sealed(&self, name: &str, file: &Path, whose: Whose) -> Result<(), PutError> {
        match self {
            // the names are those of a job, and the folder can be a checkout with links in it
            Folder::Disk(root) => {
                let made = fs::create_dir_all(root).map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", root.display())));
                made.and_then(|()| step_place::copy_below_io(root, name, file, whose)).map_err(|e| {
                    if matches!(e.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded) { PutError::Full(e.to_string()) } else { PutError::Other(e.to_string()) }
                })
            }
            Folder::Drive { program, folder } => {
                let from = file.display().to_string();
                let out = azdrive(program, &["put", &from, &on_drive(folder, name)]).map_err(PutError::Other)?;
                match out.end {
                    End::Code(0) => Ok(()),
                    // the same code says that the drive does not take a file of this size: a file less would not help then
                    End::Code(DRIVE_FULL) if complaint(&out).contains("is full") || complaint(&out).contains("storage-full") => Err(PutError::Full(complaint(&out))),
                    _ => Err(PutError::Other(complaint(&out))),
                }
            }
        }
    }

    /// [`get`](Folder::get) for a file of [`put_sealed`](Folder::put_sealed): `azdrive` opens it with the secret key it is told of
    /// (`AZDRIVE_SECRET_FILE`). A file that was kept as it is comes as it is.
    pub fn get_sealed(&self, name: &str, scratch: &Path) -> Result<Option<PathBuf>, String> {
        let Folder::Drive { program, folder } = self else { return self.get(name, scratch) };
        fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
        let here = scratch.join(name.replace('/', "-"));
        let out = azdrive(program, &["get", &on_drive(folder, name), &here.display().to_string(), "--force"])?;
        match out.end {
            End::Code(0) => Ok(Some(here)),
            End::Code(NOT_ON_DRIVE) => Ok(None),
            _ => Err(complaint(&out)),
        }
    }

    /// Removes a file, and on a disk the folders below this one that are empty then. A file that is not there counts as removed.
    pub fn remove(&self, name: &str) -> Result<(), String> {
        match self {
            Folder::Disk(root) => {
                let file = root.join(name);
                match fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", file.display())),
                    _ => {}
                }
                for folder in file.ancestors().skip(1).take_while(|folder| *folder != root.as_path() && folder.starts_with(root)) {
                    if fs::remove_dir(folder).is_err() {
                        break;
                    }
                }
                Ok(())
            }
            Folder::Drive { program, folder } => {
                let out = azdrive(program, &["rm", &on_drive(folder, name)])?;
                match out.end {
                    End::Code(0 | NOT_ON_DRIVE) => Ok(()),
                    _ => Err(complaint(&out)),
                }
            }
        }
    }

    /// Writes a file of this machine into the folder as `name`.
    pub fn put(&self, name: &str, file: &Path) -> Result<(), String> {
        match self {
            Folder::Disk(root) => {
                let to = root.join(name);
                let failed = |e: std::io::Error| format!("{}: {e}", to.display());
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent).map_err(failed)?;
                }
                // beside it and renamed: nobody reads half a file
                let part = PathBuf::from(format!("{}.{}.part", to.display(), std::process::id()));
                fs::copy(file, &part).map_err(failed)?;
                fs::rename(&part, &to).map_err(failed)
            }
            Folder::Drive { program, folder } => {
                let from = file.display().to_string();
                let remote = on_drive(folder, name);
                let out = azdrive(program, &["put", &from, &remote, "--plain"])?;
                if out.went_well() {
                    Ok(())
                } else {
                    Err(complaint(&out))
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "location_test.rs"]
mod tests;
