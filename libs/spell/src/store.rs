//! The dictionaries on this computer: downloaded on the person's request, checked by their pins, compiled once, removed.
//!
//! `<root>/<id>/<version>/` holds the files as they were published, with their licence texts beside them, and `compiled.azspell`. The
//! sources stay: a newer version of this crate compiles them again without a download, and whoever gets the compiled file has its source.
//!
//! `<version>` is 16 hex digits made of the version and the pins of the catalog entry. A new version is complete in its own folder before
//! the old one goes, and an app whose catalog names a version that is not there takes the one that is. `entry.txt` keeps what that app
//! needs to compile it again: the version and the names and pins of the two files. The name of the folder proves it.

use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    time::Duration,
};

use azul_crypto::{
    hash::{hash, HashAlg},
    ids::AlgId,
};
use azul_storage::{
    durable::{self, Mode},
    lock::LockDir,
    transport::ExpectedBody,
    CallLimits, HttpCall, Method, Transport,
};

use crate::{
    aff::Encoding,
    build::{compile, digest_text, Report, Source},
    catalog::{DictSpec, Download, FileSpec, Origin},
    dict::Dictionary,
    error::SpellError,
    limits,
};

const COMPILED: &str = "compiled.azspell";
const ENTRY: &str = "entry.txt";
/// Bytes of [`ENTRY`].
const ENTRY_BYTES: usize = 4_096;
/// Digits of the name of a version's folder.
const VERSION_CHARS: usize = 16;
/// How long an install waits for one of another app.
const LOCK_WAIT: Duration = Duration::from_secs(60);

/// Whether the entry can be used at all: names without folders, sizes within the caps.
fn sound(spec: &DictSpec) -> Result<(), SpellError> {
    let good = plain(spec.id)
        && !spec.version.contains('\n')
        && spec.downloads().iter().all(|d| d.bytes <= limits::DIC_BYTES as u64)
        && spec.files().all(|f| plain(f.name) && ![COMPILED, ENTRY].contains(&f.name) && f.bytes() <= limits::DIC_BYTES as u64);
    if good {
        Ok(())
    } else {
        Err(SpellError::Catalog(spec.id.to_string()))
    }
}

/// A name that stays in its folder.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// How bytes arrive.
pub trait Fetch {
    /// The whole of it. More than `what.bytes` is refused.
    ///
    /// # Errors
    /// [`SpellError::Fetch`].
    fn fetch(&self, what: &Download) -> Result<Vec<u8>, SpellError>;
}

/// The real download, through the HTTP client of the app. Not on the thread of a window.
pub struct TransportFetch<'a>(pub &'a dyn Transport);

impl Fetch for TransportFetch<'_> {
    fn fetch(&self, what: &Download) -> Result<Vec<u8>, SpellError> {
        let limits = CallLimits { answer: ExpectedBody::Stream { max: what.bytes }, ..CallLimits::object(what.bytes) };
        let call = HttpCall {
            method: Method::Get,
            url: what.url.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits,
        };
        let reply = self.0.send(&call).map_err(SpellError::Fetch)?;
        if reply.status != 200 {
            return Err(SpellError::Fetch(format!("the server answered {}", reply.status)));
        }
        Ok(reply.body)
    }
}

/// What is on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Absent,
    Installed,
    /// Another version is there and is used. This one can be installed.
    Other,
    /// Something is there, but not all of it: install again.
    Incomplete,
}

/// The file at `path`, when it has no more than `max` bytes.
pub(crate) fn read_capped(path: &Path, max: usize, what: &'static str) -> Result<Vec<u8>, SpellError> {
    let file = File::open(path).map_err(|e| match e.kind() {
        ErrorKind::NotFound => SpellError::NotInstalled,
        _ => SpellError::disk(&e),
    })?;
    let size = file.metadata().map_or(0, |m| usize::try_from(m.len()).unwrap_or(usize::MAX));
    let mut out = Vec::with_capacity(size.min(max));
    file.take(max as u64 + 1).read_to_end(&mut out).map_err(|e| SpellError::disk(&e))?;
    if out.len() > max {
        return Err(SpellError::TooLarge { what, max });
    }
    Ok(out)
}

/// The file `path` of the zip archive `archive`, no larger than `file` says.
fn member(archive: &[u8], path: &str, file: &FileSpec) -> Result<Vec<u8>, SpellError> {
    let wrong = || SpellError::Mismatch(file.name.to_string());
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(|_| wrong())?;
    let entry = archive.by_name(path).map_err(|_| wrong())?;
    let max = file.bytes().min(limits::DIC_BYTES as u64);
    let mut out = Vec::with_capacity(usize::try_from(max).unwrap_or(0));
    entry.take(max + 1).read_to_end(&mut out).map_err(|_| wrong())?;
    if out.len() as u64 > max {
        return Err(wrong());
    }
    Ok(out)
}

/// Whether `bytes` are the file of `spec`.
fn fits(spec: &FileSpec, bytes: &[u8]) -> Result<bool, SpellError> {
    Ok(has_pin(spec.name, spec.pin(), bytes)? && bytes.len() as u64 == spec.bytes())
}

/// Whether `pin` is the digest of `bytes`. A pin that cannot be read is an error, never a no.
fn has_pin(name: &str, pin: &str, bytes: &[u8]) -> Result<bool, SpellError> {
    let broken = || SpellError::Catalog(name.to_string());
    let (number, hex) = pin.split_once(':').ok_or_else(broken)?;
    let alg = number.parse().ok().and_then(|n| HashAlg::from_id(AlgId(n)).ok()).filter(|a| a.for_ids()).ok_or_else(broken)?;
    if hex.len() != 2 * alg.digest_len() || !hex.is_ascii() {
        return Err(broken());
    }
    let digest = hash(alg, bytes).bytes;
    Ok(digest.iter().enumerate().all(|(i, b)| hex.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()) == Some(*b)))
}

/// What is needed to compile a version: of the catalog, or of a folder another catalog made.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    version: String,
    /// Name and pin.
    aff: (String, String),
    dic: (String, String),
}

impl Entry {
    fn of(spec: &DictSpec) -> Entry {
        let pair = |f: &FileSpec| (f.name.to_string(), f.pin().to_string());
        Entry { version: spec.version.to_string(), aff: pair(&spec.aff), dic: pair(&spec.dic) }
    }

    /// The name of its folder: made of the version and the pins, so that no two have the same.
    fn folder(&self) -> String {
        let text = format!("{}\n{}\n{}", self.version, self.aff.1, self.dic.1);
        digest_text(text.as_bytes()).split_once(':').and_then(|(_, hex)| hex.get(..VERSION_CHARS)).unwrap_or_default().to_string()
    }

    fn write(&self) -> String {
        [&self.version, &self.aff.0, &self.aff.1, &self.dic.0, &self.dic.1].map(|t| format!("{t}\n")).concat()
    }

    /// The entry of the folder `dir`, when it names that folder.
    fn read(dir: &Path) -> Option<Entry> {
        let text = String::from_utf8(read_capped(&dir.join(ENTRY), ENTRY_BYTES, "dictionary entry").ok()?).ok()?;
        let mut lines = text.lines().map(str::to_string);
        let mut line = || lines.next();
        let entry = Entry { version: line()?, aff: (line()?, line()?), dic: (line()?, line()?) };
        let own = plain(&entry.aff.0) && plain(&entry.dic.0) && dir.file_name()?.to_str()? == entry.folder();
        own.then_some(entry)
    }
}

fn version_folder(spec: &DictSpec) -> String {
    Entry::of(spec).folder()
}

/// Compiles the sources in `dir`, which have to be those of `entry`.
fn compile_again(dir: &Path, lang: &str, entry: &Entry) -> Result<Dictionary, SpellError> {
    let source = |(name, pin): &(String, String)| {
        let bytes = read_capped(&dir.join(name), limits::DIC_BYTES, "dictionary file")?;
        if has_pin(name, pin, &bytes)? {
            Ok(bytes)
        } else {
            Err(SpellError::Mismatch(name.clone()))
        }
    };
    let (aff, dic) = (source(&entry.aff)?, source(&entry.dic)?);
    let (bytes, _) = compile(&Source { lang, version: &entry.version, aff: &aff, dic: &dic })?;
    // a disk that is full costs time at the next start, not the spell check
    let _ = durable::replace_cache(&dir.join(COMPILED), &bytes);
    Dictionary::from_bytes(bytes)
}

fn is_version_folder(name: &str) -> bool {
    name.len() == VERSION_CHARS && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Removes a folder of a version with its files. A folder inside it is not ours: then both stay, without the dictionary.
fn clear(dir: &Path) -> std::io::Result<()> {
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    // the compiled file first. A removal that is ended before the sources are gone leaves a dictionary that is compiled again
    gone(std::fs::remove_file(dir.join(COMPILED)))?;
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            gone(std::fs::remove_file(entry.path()))?;
        }
    }
    match std::fs::remove_dir(dir) {
        Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => Ok(()),
        done => gone(done),
    }
}

/// The folder of the dictionaries.
#[derive(Debug, Clone)]
pub struct DictStore {
    root: PathBuf,
    locks: LockDir,
}

impl DictStore {
    /// The store in `root`; `locks` is the folder every app of the person uses. Nothing is made until an install.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>, locks: LockDir) -> DictStore {
        DictStore { root: root.into(), locks }
    }

    fn path(&self, spec: &DictSpec, name: &str) -> PathBuf {
        self.root.join(spec.id).join(version_folder(spec)).join(name)
    }

    /// The folders of the other versions of this dictionary.
    fn others(&self, spec: &DictSpec) -> Vec<PathBuf> {
        let own = version_folder(spec);
        let mut out: Vec<PathBuf> = std::fs::read_dir(self.root.join(spec.id))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter(|e| e.file_name().to_str().is_some_and(|n| is_version_folder(n) && n != own))
            .map(|e| e.path())
            .collect();
        out.sort_unstable();
        out
    }

    fn lock(&self, spec: &DictSpec) -> Result<azul_storage::lock::HeldLock, SpellError> {
        let name = format!("azlin-spell/{}", self.root.join(spec.id).display());
        self.locks.lock_best_effort(&name, LOCK_WAIT).map_err(|e| {
            if e.is_busy() {
                SpellError::Busy
            } else {
                SpellError::Disk(e.to_string())
            }
        })
    }

    /// What is there, by names and sizes; [`DictStore::open`] checks the bytes.
    #[must_use]
    pub fn status(&self, spec: &DictSpec) -> Status {
        let there = |f: &FileSpec| std::fs::metadata(self.path(spec, f.name)).is_ok_and(|m| m.is_file() && m.len() == f.bytes());
        if spec.files().all(there) {
            Status::Installed
        } else if self.others(spec).iter().any(|dir| dir.join(COMPILED).is_file() && Entry::read(dir).is_some()) {
            Status::Other
        } else if spec.files().any(|f| self.path(spec, f.name).exists()) {
            Status::Incomplete
        } else {
            Status::Absent
        }
    }

    /// Downloads, checks and compiles a dictionary. Call it only from the button that showed [`DictSpec::total_bytes`] and the licence.
    /// `progress` gets the bytes done of the whole. Not on the thread of a window.
    ///
    /// # Errors
    /// [`SpellError::Fetch`], [`SpellError::Mismatch`], [`SpellError::Cancelled`], the compiler's and the disk's. No file that
    /// does not match its pin is ever written.
    pub fn install(
        &self,
        spec: &DictSpec,
        fetch: &dyn Fetch,
        progress: &dyn Fn(u64),
        cancel: &dyn Fn() -> bool,
    ) -> Result<Report, SpellError> {
        sound(spec)?;
        let _held = self.lock(spec)?;
        let mut done = 0;
        let mut files = Vec::new();
        // an archive is fetched once for all its files
        let mut fetched: Vec<(&str, Vec<u8>)> = Vec::new();
        for file in spec.files() {
            if cancel() {
                return Err(SpellError::Cancelled);
            }
            // an install that was stopped goes on with the files it has
            let kept = read_capped(&self.path(spec, file.name), limits::DIC_BYTES, "dictionary file").ok();
            let bytes = match kept.filter(|b| fits(file, b) == Ok(true)) {
                Some(bytes) => bytes,
                None => {
                    let what = file.download();
                    if !fetched.iter().any(|(url, _)| *url == what.url) {
                        let bytes = fetch.fetch(what)?;
                        if bytes.len() as u64 != what.bytes || !has_pin(file.name, what.pin, &bytes)? {
                            return Err(SpellError::Mismatch(file.name.to_string()));
                        }
                        fetched.push((what.url, bytes));
                        done += what.bytes;
                        progress(done);
                    }
                    let whole = fetched.iter().find(|(url, _)| *url == what.url).map(|(_, b)| b.as_slice()).unwrap_or_default();
                    let bytes = match file.origin {
                        Origin::File(_) => whole.to_vec(),
                        Origin::Member { path, .. } => member(whole, path, file)?,
                    };
                    if !fits(file, &bytes)? {
                        return Err(SpellError::Mismatch(file.name.to_string()));
                    }
                    durable::replace(&self.path(spec, file.name), &bytes, Mode::Shared).map_err(|e| SpellError::disk(&e))?;
                    bytes
                }
            };
            files.push(bytes);
        }
        progress(spec.total_bytes());
        if cancel() {
            return Err(SpellError::Cancelled);
        }
        let [aff, dic, ..] = files.as_slice() else { return Err(SpellError::NotInstalled) };
        let (bytes, report) = compile(&Source { lang: spec.id, version: spec.version, aff, dic })?;
        durable::replace(&self.path(spec, ENTRY), Entry::of(spec).write().as_bytes(), Mode::Shared).map_err(|e| SpellError::disk(&e))?;
        durable::replace_cache(&self.path(spec, COMPILED), &bytes).map_err(|e| SpellError::disk(&e))?;
        // the new one is whole: the old ones go. One that stays costs room on the disk and nothing else
        for dir in self.others(spec) {
            let _ = clear(&dir);
        }
        Ok(report)
    }

    /// Loads an installed dictionary. A compiled file that is damaged, missing or of another version is made again from the sources,
    /// which are checked against their pins first. When this version is not there or not whole, another one that is there is loaded:
    /// [`Dictionary::meta`] says which. Not on the thread of a window.
    ///
    /// # Errors
    /// [`SpellError::NotInstalled`], [`SpellError::Mismatch`] for a source somebody changed, the compiler's and the disk's.
    pub fn open(&self, spec: &DictSpec) -> Result<Dictionary, SpellError> {
        sound(spec)?;
        let own = self.root.join(spec.id).join(version_folder(spec));
        self.open_in(spec, &own, &Entry::of(spec)).or_else(|e| {
            let other = |dir: &PathBuf| self.open_in(spec, dir, &Entry::read(dir)?).ok();
            self.others(spec).iter().find_map(other).ok_or(e)
        })
    }

    /// The dictionary in the folder `dir`, which `entry` describes.
    fn open_in(&self, spec: &DictSpec, dir: &Path, entry: &Entry) -> Result<Dictionary, SpellError> {
        if let Ok(dictionary) = Dictionary::open(&dir.join(COMPILED)) {
            let m = dictionary.meta();
            if m.aff_digest == entry.aff.1 && m.dic_digest == entry.dic.1 && m.version == entry.version && m.lang == spec.id {
                return Ok(dictionary);
            }
        }
        // without its sources there is nothing to make, and no lock to wait for
        if !dir.join(&entry.aff.0).is_file() || !dir.join(&entry.dic.0).is_file() {
            return Err(SpellError::NotInstalled);
        }
        let _held = self.lock(spec)?;
        compile_again(dir, spec.id, entry)
    }

    /// The licence texts and notices of an installed dictionary, by the names of their files. Empty when it is not installed: then nothing of it
    /// is on this computer.
    #[must_use]
    pub fn papers(&self, spec: &DictSpec) -> Vec<(&'static str, String)> {
        let read = |file: &'static FileSpec| {
            let bytes = read_capped(&self.path(spec, file.name), limits::DIC_BYTES, "licence text").ok()?;
            let text = Encoding::Utf8.decode(&bytes, "licence text").or_else(|_| Encoding::Latin1.decode(&bytes, "licence text")).ok()?;
            Some((file.name, text.into_owned()))
        };
        spec.papers.iter().filter_map(read).collect()
    }

    /// Removes a dictionary, every version of it. Nothing else that lies in the folder.
    ///
    /// # Errors
    /// The disk's.
    pub fn remove(&self, spec: &DictSpec) -> Result<(), SpellError> {
        sound(spec)?;
        let _held = self.lock(spec)?;
        // every one of them, also when one cannot be removed
        let mut first = Ok(());
        for dir in [self.root.join(spec.id).join(version_folder(spec))].into_iter().chain(self.others(spec)) {
            first = first.and(clear(&dir).map_err(|e| SpellError::disk(&e)));
        }
        // stays when something else is in it
        let _ = std::fs::remove_dir(self.root.join(spec.id));
        first
    }
}

#[cfg(test)]
#[path = "store_test.rs"]
mod store_test;
