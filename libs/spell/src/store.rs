//! The dictionaries on this computer: downloaded on the person's request, checked by their pins, compiled once, removed.
//!
//! `<root>/<id>/` holds the files as they were published, with their licence texts beside them, and `compiled.azspell`. The sources stay:
//! a newer version of this crate compiles them again without a download, and whoever gets the compiled file has its source.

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
    build::{compile, Report, Source},
    dict::Dictionary,
    error::SpellError,
    limits,
};

const COMPILED: &str = "compiled.azspell";
/// How long an install waits for one of another app.
const LOCK_WAIT: Duration = Duration::from_secs(60);

/// One file of a dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSpec {
    /// Its name in the folder.
    pub name: &'static str,
    /// Where it is fetched from, pinned to a commit or a release.
    pub url: &'static str,
    pub bytes: u64,
    /// `33:` and the 96 hex digits of its SHA-384 ([`crate::build::digest_text`]).
    pub pin: &'static str,
}

/// One dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictSpec {
    /// `de_DE`, `en_US`: the folder and the language.
    pub id: &'static str,
    /// The l10n key of its name.
    pub name_key: &'static str,
    pub version: &'static str,
    /// The licence as the page shows it.
    pub licence: &'static str,
    /// The page of the people who make it.
    pub home: &'static str,
    pub aff: FileSpec,
    pub dic: FileSpec,
    /// The licence texts and the notices that must stand beside it.
    pub papers: &'static [FileSpec],
}

impl DictSpec {
    /// The size shown before the download.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.files().map(|f| f.bytes).sum()
    }

    fn files(&self) -> impl Iterator<Item = &FileSpec> {
        [&self.aff, &self.dic].into_iter().chain(self.papers)
    }

    /// Whether the entry can be used at all: names without folders, sizes within the caps.
    fn sound(&self) -> Result<(), SpellError> {
        let plain = |name: &str| {
            !name.is_empty() && !name.starts_with('.') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        };
        let good = plain(self.id)
            && self.files().all(|f| plain(f.name) && f.name != COMPILED && f.bytes <= limits::DIC_BYTES as u64);
        if good {
            Ok(())
        } else {
            Err(SpellError::Catalog(self.id.to_string()))
        }
    }
}

/// The dictionaries the apps offer. Empty: the owner approves the first ones (STATE-spell.md, "For the owner").
pub static CATALOG: &[DictSpec] = &[];

/// How bytes arrive.
pub trait Fetch {
    /// The whole file. More than `file.bytes` is refused.
    ///
    /// # Errors
    /// [`SpellError::Fetch`].
    fn fetch(&self, file: &FileSpec) -> Result<Vec<u8>, SpellError>;
}

/// The real download, through the HTTP client of the app. Not on the thread of a window.
pub struct TransportFetch<'a>(pub &'a dyn Transport);

impl Fetch for TransportFetch<'_> {
    fn fetch(&self, file: &FileSpec) -> Result<Vec<u8>, SpellError> {
        let limits = CallLimits { answer: ExpectedBody::Stream { max: file.bytes }, ..CallLimits::object(file.bytes) };
        let call = HttpCall {
            method: Method::Get,
            url: file.url.to_string(),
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
    /// Something is there, but not all of it or another version: install again.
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

/// Whether `bytes` are the file of `spec`.
fn fits(spec: &FileSpec, bytes: &[u8]) -> Result<bool, SpellError> {
    let broken = || SpellError::Catalog(spec.name.to_string());
    let (number, hex) = spec.pin.split_once(':').ok_or_else(broken)?;
    let alg = number.parse().ok().and_then(|n| HashAlg::from_id(AlgId(n)).ok()).filter(|a| a.for_ids()).ok_or_else(broken)?;
    if hex.len() != 2 * alg.digest_len() || !hex.is_ascii() {
        return Err(broken());
    }
    if bytes.len() as u64 != spec.bytes {
        return Ok(false);
    }
    let digest = hash(alg, bytes).bytes;
    Ok(digest.iter().enumerate().all(|(i, b)| hex.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()) == Some(*b)))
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
        self.root.join(spec.id).join(name)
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
        let there = |f: &FileSpec| std::fs::metadata(self.path(spec, f.name)).is_ok_and(|m| m.is_file() && m.len() == f.bytes);
        if spec.files().all(there) {
            Status::Installed
        } else if self.root.join(spec.id).exists() {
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
        spec.sound()?;
        let _held = self.lock(spec)?;
        let mut done = 0;
        let mut files = Vec::new();
        for file in spec.files() {
            if cancel() {
                return Err(SpellError::Cancelled);
            }
            // an install that was stopped goes on with the files it has
            let kept = read_capped(&self.path(spec, file.name), limits::DIC_BYTES, "dictionary file").ok();
            let bytes = match kept.filter(|b| fits(file, b) == Ok(true)) {
                Some(bytes) => bytes,
                None => {
                    let bytes = fetch.fetch(file)?;
                    if !fits(file, &bytes)? {
                        return Err(SpellError::Mismatch(file.name.to_string()));
                    }
                    durable::replace(&self.path(spec, file.name), &bytes, Mode::Shared).map_err(|e| SpellError::disk(&e))?;
                    bytes
                }
            };
            done += file.bytes;
            progress(done);
            files.push(bytes);
        }
        if cancel() {
            return Err(SpellError::Cancelled);
        }
        let [aff, dic, ..] = files.as_slice() else { return Err(SpellError::NotInstalled) };
        let (bytes, report) = compile(&Source { lang: spec.id, version: spec.version, aff, dic })?;
        durable::replace_cache(&self.path(spec, COMPILED), &bytes).map_err(|e| SpellError::disk(&e))?;
        Ok(report)
    }

    /// Loads an installed dictionary. A compiled file that is damaged, missing or of another version is made again from the sources,
    /// which are checked against their pins first. Not on the thread of a window.
    ///
    /// # Errors
    /// [`SpellError::NotInstalled`], [`SpellError::Mismatch`] for a source somebody changed, the compiler's and the disk's.
    pub fn open(&self, spec: &DictSpec) -> Result<Dictionary, SpellError> {
        spec.sound()?;
        let current = |d: &Dictionary| {
            let m = d.meta();
            m.aff_digest == spec.aff.pin && m.dic_digest == spec.dic.pin && m.version == spec.version && m.lang == spec.id
        };
        if let Ok(dictionary) = Dictionary::open(&self.path(spec, COMPILED)) {
            if current(&dictionary) {
                return Ok(dictionary);
            }
        }
        let _held = self.lock(spec)?;
        let source = |file: &FileSpec| {
            let bytes = read_capped(&self.path(spec, file.name), limits::DIC_BYTES, "dictionary file")?;
            if fits(file, &bytes)? {
                Ok(bytes)
            } else {
                Err(SpellError::Mismatch(file.name.to_string()))
            }
        };
        let (aff, dic) = (source(&spec.aff)?, source(&spec.dic)?);
        let (bytes, _) = compile(&Source { lang: spec.id, version: spec.version, aff: &aff, dic: &dic })?;
        // a disk that is full costs time at the next start, not the spell check
        let _ = durable::replace_cache(&self.path(spec, COMPILED), &bytes);
        Dictionary::from_bytes(bytes)
    }

    /// Removes a dictionary: its own files, nothing else that lies in the folder.
    ///
    /// # Errors
    /// The disk's.
    pub fn remove(&self, spec: &DictSpec) -> Result<(), SpellError> {
        spec.sound()?;
        let _held = self.lock(spec)?;
        for name in spec.files().map(|f| f.name).chain([COMPILED]) {
            match std::fs::remove_file(self.path(spec, name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(SpellError::disk(&e)),
                _ => {}
            }
        }
        // stays when something else is in it
        let _ = std::fs::remove_dir(self.root.join(spec.id));
        Ok(())
    }
}

#[cfg(test)]
#[path = "store_test.rs"]
mod store_test;
