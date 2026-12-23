//! The model store: a folder with one sub-folder per model and commit, a manifest of what was verified, and the rules of the download.
//!
//! * `<root>/<id>/<commit12>/<file>` holds the files; `MANIFEST.json` next to them says they were checked and when.
//! * A model is downloaded only with a [`Consent`], which a button handler makes after it showed the size. Nothing else makes one.
//! * A file lands in `<file>.partial` and is resumed after an interruption; it is renamed only after its size and its SHA-256 match the catalog.
//! * A file that does not match is deleted and the download fails with the file's name.
//! * [`ModelStore::files`] checks what it hands out: sizes always, and the hash again when the file's modified time is not the one recorded.
//! * Nothing here talks to the network (the [`Fetch`] seam does) and nothing keeps global state.

use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};

use crate::{
    catalog::{FileSpec, ModelSpec, CATALOG, KEV_0_6B},
    digest::{self, Digest, HashAlg},
    fetch::{Fetch, FetchError},
};

pub(crate) const MANIFEST: &str = "MANIFEST.json";

/// The person asked for this download after the app showed what it costs. Make one only in the handler of that button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consent {
    model_id: &'static str,
    bytes_shown: u64,
}

impl Consent {
    /// The person pressed "Download" for `spec` and saw `spec.total_bytes()`.
    #[must_use]
    pub fn given_for(spec: &ModelSpec) -> Self {
        Self { model_id: spec.id, bytes_shown: spec.total_bytes() }
    }

    /// The size the person was shown.
    #[must_use]
    pub fn bytes_shown(&self) -> u64 {
        self.bytes_shown
    }
}

/// Where a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Index of the file being fetched (0-based) and how many there are.
    pub file: usize,
    pub files: usize,
    /// Bytes of the whole model that are on disk, and the size of the whole model.
    pub done: u64,
    pub total: u64,
}

/// What the store says about a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing on disk.
    Absent,
    /// A download was interrupted: this many bytes are kept to resume from.
    Partial { bytes: u64 },
    /// Complete and checked.
    Installed { bytes: u64 },
    /// Something is wrong with a file: its name. `delete` and download again.
    Damaged { file: String },
}

/// Why the store did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The consent was given for another model.
    NoConsent,
    /// The model is not installed (or not complete).
    NotInstalled,
    /// The disk has less room than the model needs: needed and free, bytes.
    NotEnoughSpace { needed: u64, free: u64 },
    /// The download was stopped; the partial file is kept.
    Cancelled,
    /// The transport refused or failed.
    Fetch(String),
    /// A file does not match the catalog: its name and what it was.
    Mismatch { file: String, what: &'static str },
    /// A pin of the catalog cannot be read (a mistake of the build, not of the user's files).
    Catalog { file: String },
    /// The disk said no.
    Io(String),
}

impl StoreError {
    /// The l10n key of the sentence the app says.
    #[must_use]
    pub fn key(&self) -> &'static str {
        match self {
            StoreError::NoConsent => "ai-error-no-consent",
            StoreError::NotInstalled => "ai-error-not-installed",
            StoreError::NotEnoughSpace { .. } => "ai-error-no-space",
            StoreError::Cancelled => "ai-error-cancelled",
            StoreError::Fetch(_) => "ai-error-fetch",
            StoreError::Mismatch { .. } => "ai-error-mismatch",
            StoreError::Catalog { .. } => "ai-error-catalog",
            StoreError::Io(_) => "ai-error-disk",
        }
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::NoConsent => write!(f, "no consent for this model"),
            StoreError::NotInstalled => write!(f, "the model is not installed"),
            StoreError::NotEnoughSpace { needed, free } => write!(f, "the disk has {free} bytes free, the model needs {needed}"),
            StoreError::Cancelled => write!(f, "stopped"),
            StoreError::Fetch(why) => write!(f, "download failed: {why}"),
            StoreError::Mismatch { file, what } => write!(f, "{file}: {what}"),
            StoreError::Catalog { file } => write!(f, "{file}: the pin in the catalog cannot be read"),
            StoreError::Io(why) => write!(f, "disk: {why}"),
        }
    }
}

impl std::error::Error for StoreError {}

fn io(e: &std::io::Error) -> StoreError {
    StoreError::Io(e.to_string())
}

#[derive(Debug, Serialize, Deserialize)]
struct ManifestFile {
    name: String,
    bytes: u64,
    /// The pin the file was verified against, as `number:hex` ([`Digest`]'s text form).
    pin: String,
    /// Modified time when the file was verified, nanoseconds since 1970.
    mtime_ns: u128,
}

/// What `format` of a manifest says.
const MANIFEST_FORMAT: &str = "azlocalai.model-manifest";
/// The version of the layout of a manifest. A manifest of another version is refused, not guessed.
const MANIFEST_VERSION: u16 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    /// Always [`MANIFEST_FORMAT`].
    format: String,
    /// The layout version of this file.
    fmt_ver: u16,
    /// The number (registry of algorithms) of the hash of every pin in `files`.
    hash_alg: u16,
    id: String,
    commit: String,
    installed_unix: u64,
    files: Vec<ManifestFile>,
}

/// The paths of an installed, checked model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledFiles {
    pub dir: PathBuf,
    /// The version string a cached verdict names.
    pub version: &'static str,
}

impl InstalledFiles {
    /// The path of a file of the model by its catalog name.
    #[must_use]
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

/// A folder of models.
#[derive(Debug, Clone)]
pub struct ModelStore {
    root: PathBuf,
}

fn mtime_ns(path: &Path) -> Result<u128, StoreError> {
    let modified = fs::metadata(path).and_then(|m| m.modified()).map_err(|e| io(&e))?;
    Ok(modified.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()))
}

/// Whether the file at `path` is what the catalog pins. A pin that cannot be read is a mistake of the catalog.
fn matches_pin(path: &Path, file: &FileSpec) -> Result<bool, StoreError> {
    let pin = Digest::parse(file.pin).map_err(|_| StoreError::Catalog { file: file.name.to_string() })?;
    Ok(digest::hash_file(pin.alg, path).map_err(|e| io(&e))? == pin)
}

/// Reads and checks the header of a manifest.
fn read_manifest(dir: &Path) -> Result<Manifest, StoreError> {
    let text = fs::read_to_string(dir.join(MANIFEST)).map_err(|_| StoreError::NotInstalled)?;
    let unreadable = StoreError::Mismatch { file: MANIFEST.to_string(), what: "the manifest cannot be read" };
    let manifest: Manifest = serde_json::from_str(&text).map_err(|_| unreadable)?;
    if manifest.format != MANIFEST_FORMAT || manifest.fmt_ver != MANIFEST_VERSION || HashAlg::from_id(manifest.hash_alg).is_none() {
        return Err(StoreError::Mismatch { file: MANIFEST.to_string(), what: "the manifest is of a version or a hash this build does not know" });
    }
    Ok(manifest)
}

impl ModelStore {
    /// A store in `root` (the shared Azlin data root's `models` folder, or an app's own on a phone).
    #[must_use]
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder of this commit of the model.
    #[must_use]
    pub fn dir(&self, spec: &ModelSpec) -> PathBuf {
        self.root.join(spec.id).join(spec.commit_dir())
    }

    /// Where the model is, without hashing anything.
    #[must_use]
    pub fn status(&self, spec: &ModelSpec) -> Status {
        let dir = self.dir(spec);
        if dir.join(MANIFEST).is_file() {
            for f in spec.files {
                match fs::metadata(dir.join(f.name)) {
                    Ok(m) if m.len() == f.bytes => {}
                    _ => return Status::Damaged { file: f.name.to_string() },
                }
            }
            return Status::Installed { bytes: spec.total_bytes() };
        }
        let mut kept = 0;
        for f in spec.files {
            for name in [f.name.to_string(), format!("{}.partial", f.name)] {
                if let Ok(m) = fs::metadata(dir.join(name)) {
                    kept += m.len();
                }
            }
        }
        if kept == 0 {
            Status::Absent
        } else {
            Status::Partial { bytes: kept }
        }
    }

    /// Every model of the catalog with its status: what the settings page lists.
    #[must_use]
    pub fn list(&self) -> Vec<(&'static ModelSpec, Status)> {
        CATALOG.iter().map(|spec| (*spec, self.status(spec))).collect()
    }

    /// The models an earlier version offered whose files are still here ([`KEV_0_6B`]: no runtime reads the ONNX file).
    #[must_use]
    pub fn leftovers(&self) -> Vec<(&'static ModelSpec, Status)> {
        let status = self.status(&KEV_0_6B);
        if status == Status::Absent {
            Vec::new()
        } else {
            vec![(&KEV_0_6B, status)]
        }
    }

    /// The folders of the commits this model had before ([`ModelSpec::superseded`]) that are on the disk.
    fn stale_dirs(&self, spec: &ModelSpec) -> Vec<PathBuf> {
        let of_model = self.root.join(spec.id);
        spec.superseded.iter().filter_map(|commit| commit.get(..12)).filter(|dir| *dir != spec.commit_dir()).map(|dir| of_model.join(dir)).filter(|dir| dir.is_dir()).collect()
    }

    /// Bytes of older commits of this model that are still on disk (a catalog update left them).
    #[must_use]
    pub fn stale_bytes(&self, spec: &ModelSpec) -> u64 {
        self.stale_dirs(spec).iter().map(|dir| dir_bytes(dir)).sum()
    }

    /// Removes the folders of older commits. Returns the bytes freed.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when the disk refuses.
    pub fn prune_stale(&self, spec: &ModelSpec) -> Result<u64, StoreError> {
        let freed = self.stale_bytes(spec);
        for dir in self.stale_dirs(spec) {
            fs::remove_dir_all(dir).map_err(|err| io(&err))?;
        }
        Ok(freed)
    }

    /// Downloads the model: only with the person's consent for THIS model, only when the disk has room, resuming what an earlier
    /// attempt left, checking every file against the catalog before it is kept.
    ///
    /// `free_bytes` is what the disk has free (the app asks the platform; `None` skips the check).
    ///
    /// # Errors
    ///
    /// [`StoreError`]: no consent, no space, cancelled, a failed transport, a file that does not match, a disk error.
    pub fn download(
        &self,
        spec: &ModelSpec,
        consent: &Consent,
        free_bytes: Option<u64>,
        fetch: &dyn Fetch,
        progress: &dyn Fn(Progress),
        cancel: &dyn Fn() -> bool,
    ) -> Result<(), StoreError> {
        if consent.model_id != spec.id {
            return Err(StoreError::NoConsent);
        }
        let dir = self.dir(spec);
        fs::create_dir_all(&dir).map_err(|e| io(&e))?;
        let total = spec.total_bytes();
        let on_disk = match self.status(spec) {
            Status::Partial { bytes } => bytes,
            Status::Installed { .. } => total,
            _ => 0,
        };
        if let Some(free) = free_bytes {
            let needed = total.saturating_sub(on_disk);
            if free < needed {
                return Err(StoreError::NotEnoughSpace { needed, free });
            }
        }
        let mut done_before = 0u64;
        for (index, file) in spec.files.iter().enumerate() {
            let target = dir.join(file.name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| io(&e))?;
            }
            let base = done_before;
            let report = |inside: u64| progress(Progress { file: index, files: spec.files.len(), done: base + inside, total });
            if !(target.is_file() && fs::metadata(&target).map_err(|e| io(&e))?.len() == file.bytes && matches_pin(&target, file)?) {
                self.fetch_one(file, &target, fetch, &report, cancel)?;
            }
            report(file.bytes);
            done_before += file.bytes;
        }
        self.write_manifest(spec, &dir)?;
        // The new files are checked and named: the older ones of this model go. Where the system holds one open they stay and count as
        // stale; the model that was just fetched is good all the same.
        drop(self.prune_stale(spec));
        Ok(())
    }

    fn fetch_one(&self, file: &FileSpec, target: &Path, fetch: &dyn Fetch, report: &dyn Fn(u64), cancel: &dyn Fn() -> bool) -> Result<(), StoreError> {
        let mut partial = target.as_os_str().to_owned();
        partial.push(".partial");
        let partial = PathBuf::from(partial);
        report(fs::metadata(&partial).map_or(0, |m| m.len()));
        fetch.fetch(file, &partial, report, cancel).map_err(|e| match e {
            FetchError::Cancelled => StoreError::Cancelled,
            FetchError::Refused(why) => StoreError::Fetch(why),
            FetchError::Failed(why) => StoreError::Fetch(why),
        })?;
        let size = fs::metadata(&partial).map_err(|e| io(&e))?.len();
        let wrong = if size != file.bytes {
            Some("the size is not the one in the catalog")
        } else if !matches_pin(&partial, file)? {
            Some("the digest is not the one in the catalog")
        } else {
            None
        };
        if let Some(what) = wrong {
            drop(fs::remove_file(&partial));
            return Err(StoreError::Mismatch { file: file.name.to_string(), what });
        }
        fs::rename(&partial, target).map_err(|e| io(&e))
    }

    fn write_manifest(&self, spec: &ModelSpec, dir: &Path) -> Result<(), StoreError> {
        let mut files = Vec::new();
        for f in spec.files {
            files.push(ManifestFile { name: f.name.to_string(), bytes: f.bytes, pin: f.pin.to_string(), mtime_ns: mtime_ns(&dir.join(f.name))? });
        }
        let installed_unix = std::time::SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let manifest = Manifest {
            format: MANIFEST_FORMAT.to_string(),
            fmt_ver: MANIFEST_VERSION,
            hash_alg: HashAlg::DEFAULT.id(),
            id: spec.id.to_string(), commit: spec.commit.to_string(),
            installed_unix,
            files,
        };
        let text = serde_json::to_string_pretty(&manifest).map_err(|e| StoreError::Io(e.to_string()))?;
        let tmp = dir.join(format!("{MANIFEST}.tmp"));
        fs::write(&tmp, text).map_err(|e| io(&e))?;
        fs::rename(&tmp, dir.join(MANIFEST)).map_err(|e| io(&e))
    }

    /// The model's files, checked: every size, and the SHA-256 of a file whose modified time is not the one recorded when it was verified.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotInstalled`] without a manifest, [`StoreError::Mismatch`] when a file is not what the catalog says.
    pub fn files(&self, spec: &ModelSpec) -> Result<InstalledFiles, StoreError> {
        let dir = self.dir(spec);
        let manifest = read_manifest(&dir)?;
        if manifest.commit != spec.commit {
            return Err(StoreError::NotInstalled);
        }
        for f in spec.files {
            let path = dir.join(f.name);
            let len = fs::metadata(&path).map_err(|_| StoreError::Mismatch { file: f.name.to_string(), what: "the file is missing" })?.len();
            if len != f.bytes {
                return Err(StoreError::Mismatch { file: f.name.to_string(), what: "the size is not the one in the catalog" });
            }
            let recorded = manifest.files.iter().find(|m| m.name == f.name);
            let same = recorded.is_some_and(|m| m.pin == f.pin && m.mtime_ns == mtime_ns(&path).unwrap_or(0));
            if !same && !matches_pin(&path, f)? {
                return Err(StoreError::Mismatch { file: f.name.to_string(), what: "the digest is not the one in the catalog" });
            }
        }
        Ok(InstalledFiles { dir, version: spec.version })
    }

    /// Hashes every file again, whatever the manifest says (the "Check files" button).
    ///
    /// # Errors
    ///
    /// The first [`StoreError::Mismatch`].
    pub fn verify_all(&self, spec: &ModelSpec) -> Result<(), StoreError> {
        let dir = self.dir(spec);
        for f in spec.files {
            let path = dir.join(f.name);
            if !path.is_file() {
                return Err(StoreError::Mismatch { file: f.name.to_string(), what: "the file is missing" });
            }
            if !matches_pin(&path, f)? {
                return Err(StoreError::Mismatch { file: f.name.to_string(), what: "the digest is not the one in the catalog" });
            }
        }
        Ok(())
    }

    /// Deletes the model (this commit). Returns the bytes freed.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] when the disk refuses.
    pub fn delete(&self, spec: &ModelSpec) -> Result<u64, StoreError> {
        let dir = self.dir(spec);
        let freed = dir_bytes(&dir);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| io(&e))?;
        }
        Ok(freed)
    }

    /// Bytes the store holds in total, for the settings page's line "uses 1.4 GB".
    #[must_use]
    pub fn disk_bytes(&self) -> u64 {
        dir_bytes(&self.root)
    }
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

#[cfg(test)]
#[path = "store_test.rs"]
mod store_test;
