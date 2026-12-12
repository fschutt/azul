//! A [`Drive`] over a tree of documents the platform keeps for the person: a folder Android's storage access framework granted to the
//! app, a folder an iOS app was granted.
//!
//! Such a folder has no path: its documents are named by opaque locators the platform made, and the only way to a file is a walk down
//! the listings of the folders above it. [`DocumentTree`] is what [`SafDrive`] needs of the platform (list a folder, read a range, write,
//! create, rename, remove, each by locator); `azul_storage_azul::azul_documents` is the one adapter that calls azul's `Documents`. A
//! tree keeps no state for the drive: [`SafDrive`] holds a short-lived copy of the listings it walked, dropped by every change it makes.
//!
//! What a tree cannot do is said, not hidden:
//!
//! * a write through the storage framework is in place, not atomic: a write that is cut leaves a cut file, so [`MAX_WRITE`] bounds one
//!   and a copy keeps its source until the copy has landed;
//! * a document provider has no lookup by name: a key is found by listing each folder of its path (the listings are cached for
//!   [`CACHE_FOR`]);
//! * two documents of one name in a folder are possible with some providers, a key can name only the first;
//! * no version is asked for: a conditional write or read is [`DriveError::Unsupported`].

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use crate::{
    key,
    limits::Limit,
    ops, ByteRange, Drive, DriveError, ListPage, ListRequest, ObjectInfo,
};

/// How long the listing of a folder is trusted: a walk to a key lists every folder of its path, and a browser lists the same folder
/// again at once; a change made through the drive drops what it touched, and a refresh ([`ListRequest::refresh`]) drops all.
pub const CACHE_FOR: Duration = Duration::from_secs(3);

/// The most bytes one write carries: a write through the storage framework takes the whole content in one call, so a bigger file
/// would sit in memory whole (and on a phone that ends the app).
pub const MAX_WRITE: u64 = 128 * 1024 * 1024;

/// The most bytes [`Drive::get`] returns: a bigger object is read in ranges ([`Drive::get_range`]).
pub const MAX_GET: u64 = 256 * 1024 * 1024;

/// The most bytes one read of a range asks the tree for.
pub const READ_CHUNK: u64 = 8 * 1024 * 1024;

/// The most entries a recursive listing walks before it refuses (a phone's whole storage is not one listing).
pub const MAX_WALK: usize = 100_000;

/// One document or folder of a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    /// What the tree takes to name this entry.
    pub locator: String,
    /// The name the person sees: one plain segment.
    pub name: String,
    /// A folder.
    pub is_dir: bool,
    /// Bytes of a file where the platform says.
    pub size: Option<u64>,
    /// When it was last changed, in milliseconds since the Unix epoch, where the platform says.
    pub modified_ms: Option<u64>,
    /// The type of a file where the platform says (`inode/directory` for a folder).
    pub mime: String,
}

/// Why a call on a tree failed: the platform's answers, as the drive reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeError {
    /// The entry is not there (any more).
    NotFound(String),
    /// The permission is not there: the person took the grant back, or never gave one.
    Denied(String),
    /// The provider did not answer in time.
    TimedOut(String),
    /// The platform or provider cannot do it.
    Unsupported(String),
    /// The name is taken.
    Exists(String),
    /// A file where a folder was needed.
    NotADirectory(String),
    /// The call was stopped by the caller.
    Cancelled,
    /// Anything else, in the platform's words.
    Failed(String),
}

/// What [`SafDrive`] needs of the platform: a tree of documents, by locator. Every call blocks until the platform answers.
pub trait DocumentTree: Send + Sync {
    /// The entries of the folder `folder`.
    ///
    /// # Errors
    ///
    /// Why the folder cannot be listed.
    fn children(&self, folder: &str) -> Result<Vec<TreeEntry>, TreeError>;
    /// What the platform says of one entry.
    ///
    /// # Errors
    ///
    /// Why the entry cannot be looked at.
    fn stat(&self, locator: &str) -> Result<TreeEntry, TreeError>;
    /// Up to `len` bytes of a file from `offset` (fewer at its end, none past it).
    ///
    /// # Errors
    ///
    /// Why the file cannot be read.
    fn read(&self, locator: &str, offset: u64, len: u64) -> Result<Vec<u8>, TreeError>;
    /// Replaces the content of an existing file.
    ///
    /// # Errors
    ///
    /// Why the file cannot be written (it is as it was).
    fn write(&self, locator: &str, bytes: &[u8]) -> Result<TreeEntry, TreeError>;
    /// Makes a new empty file called `name` in the folder `parent`; never over a name that is taken.
    ///
    /// # Errors
    ///
    /// `Exists` when the name is taken, or why the file cannot be made.
    fn create_file(&self, parent: &str, name: &str, mime: &str) -> Result<TreeEntry, TreeError>;
    /// Makes a new folder called `name` in the folder `parent`; never over a name that is taken.
    ///
    /// # Errors
    ///
    /// `Exists` when the name is taken, or why the folder cannot be made.
    fn create_dir(&self, parent: &str, name: &str) -> Result<TreeEntry, TreeError>;
    /// Renames an entry in place; the answer carries its new locator.
    ///
    /// # Errors
    ///
    /// `Exists` when the name is taken, or why it cannot be renamed.
    fn rename(&self, locator: &str, new_name: &str) -> Result<TreeEntry, TreeError>;
    /// Deletes a file, or a folder with everything in it.
    ///
    /// # Errors
    ///
    /// Why it cannot be deleted.
    fn remove(&self, locator: &str) -> Result<(), TreeError>;
}

/// The drive error a tree error is: the same words, the same actions (`Denied`: ask for the folder again).
fn drive_error(key: &str, e: TreeError) -> DriveError {
    match e {
        TreeError::NotFound(_) | TreeError::NotADirectory(_) => DriveError::NotFound { key: key.to_string() },
        TreeError::Denied(what) => DriveError::Denied {
            message: format!("{key}: the access to {what} was taken back or never given: ask for the folder again"),
        },
        TreeError::TimedOut(what) => DriveError::Transport(format!("{key}: {what} did not answer in time")),
        TreeError::Unsupported(what) => DriveError::Unsupported(format!("{key}: {what}")),
        TreeError::Exists(_) => DriveError::Conflict { key: key.to_string() },
        TreeError::Cancelled => DriveError::Cancelled,
        TreeError::Failed(what) => DriveError::Io(format!("{key}: {what}")),
    }
}

/// The tag of a version: its size and its time, when the platform says both (it says neither of a provider that keeps no times).
fn etag_of(entry: &TreeEntry) -> Option<String> {
    Some(format!("S1-{:x}-{:x}", entry.size?, entry.modified_ms?))
}

fn info_of(key: String, entry: &TreeEntry) -> ObjectInfo {
    ObjectInfo {
        key,
        size: entry.size.unwrap_or(0),
        modified: entry.modified_ms.map(|ms| ms / 1000),
        etag: etag_of(entry),
    }
}

/// A listing and when it was made.
type Listing = (Instant, Arc<Vec<TreeEntry>>);

/// A [`Drive`] over the tree below the folder `root`.
pub struct SafDrive {
    tree: Arc<dyn DocumentTree>,
    root: String,
    listings: Mutex<HashMap<String, Listing>>,
}

impl SafDrive {
    /// A drive over the tree below `root` (the locator of a folder).
    #[must_use]
    pub fn new(tree: Arc<dyn DocumentTree>, root: impl Into<String>) -> Self {
        Self {
            tree,
            root: root.into(),
            listings: Mutex::new(HashMap::new()),
        }
    }

    fn cached(&self) -> std::sync::MutexGuard<'_, HashMap<String, Listing>> {
        self.listings.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the tree changed under `folder` (or everywhere): its listing is dropped.
    fn forget(&self, folder: Option<&str>) {
        let mut listings = self.cached();
        match folder {
            Some(folder) => {
                listings.remove(folder);
            }
            None => listings.clear(),
        }
    }

    /// The entries of the folder `locator`, from the copy when it is young.
    fn children_of(&self, locator: &str, key: &str) -> Result<Arc<Vec<TreeEntry>>, DriveError> {
        if let Some((made, entries)) = self.cached().get(locator) {
            if made.elapsed() < CACHE_FOR {
                return Ok(Arc::clone(entries));
            }
        }
        let entries = Arc::new(self.tree.children(locator).map_err(|e| drive_error(key, e))?);
        self.cached().insert(locator.to_string(), (Instant::now(), Arc::clone(&entries)));
        Ok(entries)
    }

    /// The entry the names of `path` (`a/b/c`, no trailing slash) lead to, walking down from the root; the root's own entry for `""`.
    fn find(&self, path: &str) -> Result<TreeEntry, DriveError> {
        let mut current = TreeEntry {
            locator: self.root.clone(),
            name: String::new(),
            is_dir: true,
            size: None,
            modified_ms: None,
            mime: String::from("inode/directory"),
        };
        for name in path.split('/').filter(|n| !n.is_empty()) {
            if !current.is_dir {
                return Err(DriveError::NotFound { key: path.to_string() });
            }
            let entries = self.children_of(&current.locator, path)?;
            match entries.iter().find(|e| e.name == name) {
                Some(entry) => current = entry.clone(),
                None => return Err(DriveError::NotFound { key: path.to_string() }),
            }
        }
        Ok(current)
    }

    /// The file `key` names; a folder of that name is no file.
    fn find_file(&self, key: &str) -> Result<TreeEntry, DriveError> {
        key::check_key(key)?;
        let entry = self.find(key)?;
        if entry.is_dir {
            return Err(DriveError::NotFound { key: key.to_string() });
        }
        Ok(entry)
    }

    /// The folder `path` names, made (with every folder above it) when it is not there. A file of one of the names is an error.
    fn ensure_folder(&self, path: &str) -> Result<TreeEntry, DriveError> {
        let mut current = self.find("")?;
        let mut walked = String::new();
        for name in path.split('/').filter(|n| !n.is_empty()) {
            if !walked.is_empty() {
                walked.push('/');
            }
            walked.push_str(name);
            let entries = self.children_of(&current.locator, &walked)?;
            current = match entries.iter().find(|e| e.name == name) {
                Some(found) if found.is_dir => found.clone(),
                Some(_) => {
                    return Err(DriveError::InvalidKey {
                        key: walked,
                        reason: "a file has this name",
                    });
                }
                None => {
                    let made = match self.tree.create_dir(&current.locator, name) {
                        Ok(made) => made,
                        // another thread of a copy made it first (a move copies several files at once): the one that is there
                        Err(TreeError::Exists(_)) => {
                            self.forget(Some(&current.locator));
                            match self.children_of(&current.locator, &walked)?.iter().find(|e| e.name == name && e.is_dir) {
                                Some(found) => found.clone(),
                                None => return Err(DriveError::Conflict { key: walked }),
                            }
                        }
                        Err(e) => return Err(drive_error(&walked, e)),
                    };
                    self.forget(Some(&current.locator));
                    made
                }
            };
        }
        Ok(current)
    }

    /// Every file below the folder `folder` (a folder prefix, `a/b/` or empty), as `(key, entry)`. The walk stops with an error past
    /// [`MAX_WALK`] entries.
    fn walk(&self, folder: &str, files: &mut Vec<(String, TreeEntry)>) -> Result<(), DriveError> {
        let start = match self.find(folder.trim_end_matches('/')) {
            Ok(entry) if entry.is_dir => entry,
            Ok(_) | Err(DriveError::NotFound { .. }) => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut pending = vec![(folder.to_string(), start.locator)];
        while let Some((prefix, locator)) = pending.pop() {
            for entry in self.children_of(&locator, &prefix)?.iter() {
                if files.len() >= MAX_WALK {
                    return Err(DriveError::Unsupported(format!(
                        "more than {MAX_WALK} entries below \"{folder}\": list a folder at a time"
                    )));
                }
                let key = format!("{prefix}{}", entry.name);
                if entry.is_dir {
                    pending.push((format!("{key}/"), entry.locator.clone()));
                } else {
                    files.push((key, entry.clone()));
                }
            }
        }
        Ok(())
    }

    /// A refused write: a file over [`MAX_WRITE`].
    fn too_big(key: &str, size: u64) -> DriveError {
        DriveError::Unsupported(format!(
            "\"{key}\" is {} MiB, more than the {} MiB a write into a granted folder carries (the content goes in one piece)",
            size.div_ceil(1024 * 1024),
            MAX_WRITE / (1024 * 1024)
        ))
    }
}

impl std::fmt::Debug for SafDrive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SafDrive").field("root", &self.root).finish_non_exhaustive()
    }
}

/// An entry of a listing before it is a page.
enum Entry {
    Folder(String),
    Object(ObjectInfo),
}

impl Entry {
    fn key(&self) -> &str {
        match self {
            Entry::Folder(prefix) => prefix,
            Entry::Object(info) => &info.key,
        }
    }
}

impl Drive for SafDrive {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        key::check_prefix(&request.prefix)?;
        if request.refresh {
            self.forget(None);
        }
        let prefix = request.prefix.as_str();
        let folder = key::folder_of(prefix);
        let mut entries: Vec<Entry> = Vec::new();
        match request.delimiter.as_deref() {
            Some("/") => {
                // one level: the folders and files directly in `folder` whose names start with the rest of the prefix
                let start = match self.find(folder.trim_end_matches('/')) {
                    Ok(entry) if entry.is_dir => Some(entry),
                    Ok(_) | Err(DriveError::NotFound { .. }) => None,
                    Err(e) => return Err(e),
                };
                if let Some(start) = start {
                    for entry in self.children_of(&start.locator, folder)?.iter() {
                        let key = format!("{folder}{}", entry.name);
                        if !key.starts_with(prefix) {
                            continue;
                        }
                        entries.push(if entry.is_dir {
                            Entry::Folder(format!("{key}/"))
                        } else {
                            Entry::Object(info_of(key, entry))
                        });
                    }
                }
            }
            delimiter => {
                let mut files = Vec::new();
                self.walk(folder, &mut files)?;
                for (key, entry) in files.into_iter().filter(|(key, _)| key.starts_with(prefix)) {
                    let rest = &key[prefix.len()..];
                    match delimiter.filter(|d| !d.is_empty()).and_then(|d| rest.find(d).map(|i| format!("{prefix}{}", &rest[..i + d.len()]))) {
                        Some(common) => entries.push(Entry::Folder(common)),
                        None => entries.push(Entry::Object(info_of(key, &entry))),
                    }
                }
            }
        }
        // by key, byte-wise, a folder once: the order every drive lists in
        entries.sort_by(|a, b| a.key().cmp(b.key()));
        entries.dedup_by(|a, b| a.key() == b.key());
        if let Some(after) = request.continuation.as_deref() {
            entries.retain(|e| e.key() > after);
        }
        let size = request.page_size() as usize;
        let next = (entries.len() > size).then(|| entries[size - 1].key().to_string());
        entries.truncate(size);
        let mut page = ListPage {
            next,
            ..ListPage::default()
        };
        for entry in entries {
            match entry {
                Entry::Folder(prefix) => page.folders.push(prefix),
                Entry::Object(info) => page.objects.push(info),
            }
        }
        Ok(page)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        let entry = self.find_file(key)?;
        if let Some(size) = entry.size.filter(|size| *size > MAX_GET) {
            return Err(DriveError::Protocol(format!(
                "\"{key}\" is {} MiB, more than the {} MiB read at once: read it in ranges",
                size.div_ceil(1024 * 1024),
                MAX_GET / (1024 * 1024)
            )));
        }
        let mut bytes = Vec::new();
        let mut offset = 0_u64;
        loop {
            let piece = self.tree.read(&entry.locator, offset, READ_CHUNK).map_err(|e| drive_error(key, e))?;
            let got = piece.len() as u64;
            bytes.extend_from_slice(&piece);
            if got < READ_CHUNK {
                return Ok(bytes);
            }
            offset += got;
            if offset > MAX_GET {
                return Err(DriveError::Protocol(format!("\"{key}\" is more than the {} MiB read at once: read it in ranges", MAX_GET / (1024 * 1024))));
            }
        }
    }

    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>, DriveError> {
        limit.get_after_looking(self, key)
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        let entry = self.find_file(key)?;
        let out_of_range = || DriveError::InvalidRange { key: key.to_string() };
        // a provider that does not say the size is asked for the bytes and answers what there is
        if let Some(size) = entry.size {
            if range.start >= size {
                return Err(out_of_range());
            }
        }
        let end = match (range.end, entry.size) {
            (Some(end), Some(size)) => end.min(size.saturating_sub(1)),
            (Some(end), None) => end,
            (None, Some(size)) => size.saturating_sub(1),
            (None, None) => u64::MAX,
        };
        if end < range.start {
            return Err(out_of_range());
        }
        let mut bytes = Vec::new();
        let mut offset = range.start;
        while offset <= end {
            let want = (end - offset).saturating_add(1).min(READ_CHUNK);
            let piece = self.tree.read(&entry.locator, offset, want).map_err(|e| drive_error(key, e))?;
            let got = piece.len() as u64;
            bytes.extend_from_slice(&piece);
            if got < want {
                break;
            }
            offset += got;
            if bytes.len() as u64 > MAX_GET {
                return Err(DriveError::Protocol(format!("\"{key}\": the range is more than the {} MiB read at once", MAX_GET / (1024 * 1024))));
            }
        }
        if bytes.is_empty() {
            return Err(out_of_range());
        }
        Ok(bytes)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        key::check_key(key)?;
        if bytes.len() as u64 > MAX_WRITE {
            return Err(Self::too_big(key, bytes.len() as u64));
        }
        let parent_path = key::folder_of(key).trim_end_matches('/');
        let name = key::last_segment(key);
        let parent = self.ensure_folder(parent_path)?;
        let existing = self.children_of(&parent.locator, key)?.iter().find(|e| e.name == name).cloned();
        let (target, made) = match existing {
            Some(entry) if entry.is_dir => {
                return Err(DriveError::InvalidKey {
                    key: key.to_string(),
                    reason: "a folder has this name",
                });
            }
            Some(entry) => (entry, false),
            // the type keeps the name as it is: a provider adds the extension of a type that is not the name's
            None => match self.tree.create_file(&parent.locator, name, "application/octet-stream") {
                Ok(made) => (made, true),
                // another thread of a copy made it first: the one that is there is written
                Err(TreeError::Exists(_)) => {
                    self.forget(Some(&parent.locator));
                    match self.children_of(&parent.locator, key)?.iter().find(|e| e.name == name && !e.is_dir) {
                        Some(found) => (found.clone(), false),
                        None => return Err(DriveError::Conflict { key: key.to_string() }),
                    }
                }
                Err(e) => return Err(drive_error(key, e)),
            },
        };
        let written = self.tree.write(&target.locator, bytes);
        if written.is_err() && made {
            // the empty file this call made is not left behind
            let _ = self.tree.remove(&target.locator);
        }
        self.forget(Some(&parent.locator));
        written.map(|_| ()).map_err(|e| drive_error(key, e))
    }

    /// The body is read up to [`MAX_WRITE`] and no further: a bigger one is refused before it sits in memory whole.
    fn put_from(&self, key: &str, body: &mut dyn std::io::Read) -> Result<u64, DriveError> {
        use std::io::Read as _;
        let mut bytes = Vec::new();
        body.take(MAX_WRITE + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_WRITE {
            return Err(Self::too_big(key, bytes.len() as u64));
        }
        self.put(key, &bytes)?;
        Ok(bytes.len() as u64)
    }

    /// A file is removed; a key that names no file is not an error. A folder key (`a/b/`, what a move leaves behind) is removed when
    /// nothing is in it ([`Drive::remove_empty_folder`]).
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        if key.ends_with('/') {
            return self.remove_empty_folder(key).map(|_| ());
        }
        key::check_key(key)?;
        match self.find(key) {
            Ok(entry) if !entry.is_dir => {
                let parent = self.find(key::folder_of(key).trim_end_matches('/'))?;
                self.tree.remove(&entry.locator).map_err(|e| drive_error(key, e))?;
                self.forget(Some(&parent.locator));
                Ok(())
            }
            // a folder of that name is no object, and what is not there is not an error (the object stores' rule)
            Ok(_) | Err(DriveError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        let entry = self.find_file(key)?;
        Ok(info_of(key.to_string(), &entry))
    }

    fn create_folder(&self, prefix: &str) -> Result<(), DriveError> {
        ops::check_folder(prefix)?;
        key::check_prefix(prefix)?;
        self.ensure_folder(prefix.trim_end_matches('/')).map(|_| ())
    }

    /// An entry renamed in its own folder is the tree's rename (no byte moves); a file moved to another folder is the copy and delete
    /// of every drive, and so is the content of a folder (the folder it leaves is removed once it is empty; an empty folder inside it
    /// does not travel).
    fn rename(&self, from: &str, to: &str) -> Result<(), DriveError> {
        let folder = from.ends_with('/') || to.ends_with('/');
        if folder {
            ops::check_folder(from)?;
            ops::check_folder(to)?;
        } else {
            key::check_key(from)?;
            key::check_key(to)?;
        }
        let (from_path, to_path) = (from.trim_end_matches('/'), to.trim_end_matches('/'));
        let taken = || DriveError::InvalidKey {
            key: to.to_string(),
            reason: "something has this name already",
        };
        if folder && to.starts_with(from) {
            return Err(DriveError::InvalidKey {
                key: to.to_string(),
                reason: "a folder cannot move into itself",
            });
        }
        if key::folder_of(from_path) == key::folder_of(to_path) {
            let source = self.find(from_path)?;
            if source.is_dir != folder || from_path.is_empty() {
                return Err(DriveError::NotFound { key: from.to_string() });
            }
            if self.find(to_path).is_ok() {
                return Err(taken());
            }
            let parent = self.find(key::folder_of(from_path).trim_end_matches('/'))?;
            self.tree.rename(&source.locator, key::last_segment(to_path)).map_err(|e| drive_error(from, e))?;
            self.forget(Some(&parent.locator));
            return Ok(());
        }
        if !folder {
            return ops::rename_by_copy(self, from, to);
        }
        let mut files = Vec::new();
        self.walk(from, &mut files)?;
        if files.is_empty() {
            // nothing but folders (or nothing): the target is made, the source goes
            if !self.find(from_path).is_ok_and(|entry| entry.is_dir) {
                return Err(DriveError::NotFound { key: from.to_string() });
            }
            if self.find(to_path).is_ok() {
                return Err(taken());
            }
            self.ensure_folder(to_path)?;
            self.remove_empty_folder(from)?;
            return Ok(());
        }
        ops::rename_by_copy(self, from, to)?;
        self.remove_empty_folder(from).map(|_| ())
    }

    fn delete_folder(&self, prefix: &str) -> Result<(), DriveError> {
        ops::check_folder(prefix)?;
        key::check_prefix(prefix)?;
        match self.find(prefix.trim_end_matches('/')) {
            Ok(entry) if entry.is_dir => {
                let parent = self.find(key::parent_prefix(prefix).trim_end_matches('/'))?;
                self.tree.remove(&entry.locator).map_err(|e| drive_error(prefix, e))?;
                self.forget(Some(&parent.locator));
                Ok(())
            }
            Ok(_) | Err(DriveError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// The folder goes when no file is below it (folders inside it go with it); `false` when a file is, `true` when it is gone or was
    /// not there.
    fn remove_empty_folder(&self, prefix: &str) -> Result<bool, DriveError> {
        ops::check_folder(prefix)?;
        key::check_prefix(prefix)?;
        let entry = match self.find(prefix.trim_end_matches('/')) {
            Ok(entry) if entry.is_dir => entry,
            Ok(_) | Err(DriveError::NotFound { .. }) => return Ok(true),
            Err(e) => return Err(e),
        };
        let mut files = Vec::new();
        self.walk(prefix, &mut files)?;
        if !files.is_empty() {
            return Ok(false);
        }
        let parent = self.find(key::parent_prefix(prefix).trim_end_matches('/'))?;
        self.tree.remove(&entry.locator).map_err(|e| drive_error(prefix, e))?;
        self.forget(Some(&parent.locator));
        Ok(true)
    }

    fn metadata(&self, key: &str) -> Result<Vec<(String, String)>, DriveError> {
        let entry = self.find_file(key)?;
        let mut rows = vec![(String::from("Source"), String::from("a folder the system granted"))];
        if !entry.mime.is_empty() {
            rows.push((String::from("Content type"), entry.mime));
        }
        Ok(rows)
    }
}

/// A tree in memory: the tests of the drive, and of an app that browses one, run against it.
#[cfg(any(test, feature = "testing"))]
pub mod memory {
    use std::{
        collections::BTreeMap,
        sync::{
            atomic::{AtomicU64, Ordering},
            Mutex, PoisonError,
        },
    };

    use super::{DocumentTree, TreeEntry, TreeError};

    #[derive(Debug, Clone)]
    struct Node {
        name: String,
        parent: Option<String>,
        is_dir: bool,
        bytes: Vec<u8>,
        modified_ms: u64,
    }

    /// What a test makes the tree do instead of answering.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Fault {
        /// Every call answers `Denied` (the grant was taken back).
        Revoked,
        /// Every call answers `TimedOut`.
        Slow,
        /// A write answers `Failed` after it changed nothing.
        WriteFails,
    }

    /// A tree in memory with locators of its own (`doc:1`, `doc:2` ...): a name is not a locator.
    #[derive(Debug, Default)]
    pub struct MemoryTree {
        nodes: Mutex<BTreeMap<String, Node>>,
        next: AtomicU64,
        calls: AtomicU64,
        fault: Mutex<Option<Fault>>,
        clock: AtomicU64,
    }

    impl MemoryTree {
        /// A tree with one empty root folder; its locator.
        #[must_use]
        pub fn with_root() -> (Self, String) {
            let tree = Self::default();
            let root = tree.insert(None, "root", true, Vec::new());
            (tree, root)
        }

        fn tick(&self) -> u64 {
            1_700_000_000_000 + self.clock.fetch_add(1000, Ordering::Relaxed)
        }

        fn insert(&self, parent: Option<&str>, name: &str, is_dir: bool, bytes: Vec<u8>) -> String {
            let locator = format!("doc:{}", self.next.fetch_add(1, Ordering::Relaxed) + 1);
            let modified_ms = self.tick();
            self.nodes.lock().unwrap_or_else(PoisonError::into_inner).insert(
                locator.clone(),
                Node {
                    name: name.to_string(),
                    parent: parent.map(str::to_string),
                    is_dir,
                    bytes,
                    modified_ms,
                },
            );
            locator
        }

        /// A file made behind the drive's back (what another app does).
        #[must_use]
        pub fn put_file(&self, parent: &str, name: &str, bytes: &[u8]) -> String {
            self.insert(Some(parent), name, false, bytes.to_vec())
        }

        /// A folder made behind the drive's back.
        #[must_use]
        pub fn put_dir(&self, parent: &str, name: &str) -> String {
            self.insert(Some(parent), name, true, Vec::new())
        }

        /// Deletes an entry behind the drive's back (and what is in it).
        pub fn vanish(&self, locator: &str) {
            let mut nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
            let gone: Vec<String> = nodes
                .keys()
                .filter(|k| *k == locator || Self::below(&nodes, k, locator))
                .cloned()
                .collect();
            for key in gone {
                nodes.remove(&key);
            }
        }

        fn below(nodes: &BTreeMap<String, Node>, locator: &str, ancestor: &str) -> bool {
            let mut current = nodes.get(locator).and_then(|n| n.parent.clone());
            while let Some(parent) = current {
                if parent == ancestor {
                    return true;
                }
                current = nodes.get(&parent).and_then(|n| n.parent.clone());
            }
            false
        }

        /// The tree answers with `fault` from now on (`None`: normally).
        pub fn set_fault(&self, fault: Option<Fault>) {
            *self.fault.lock().unwrap_or_else(PoisonError::into_inner) = fault;
        }

        /// How many calls the tree answered or refused so far.
        #[must_use]
        pub fn calls(&self) -> u64 {
            self.calls.load(Ordering::Relaxed)
        }

        /// The bytes of the file `locator`, as the tree holds them.
        #[must_use]
        pub fn bytes_of(&self, locator: &str) -> Option<Vec<u8>> {
            self.nodes.lock().unwrap_or_else(PoisonError::into_inner).get(locator).map(|n| n.bytes.clone())
        }

        fn entered(&self) -> Result<(), TreeError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            match *self.fault.lock().unwrap_or_else(PoisonError::into_inner) {
                Some(Fault::Revoked) => Err(TreeError::Denied(String::from("the tree"))),
                Some(Fault::Slow) => Err(TreeError::TimedOut(String::from("the tree"))),
                _ => Ok(()),
            }
        }

        fn entry(locator: &str, node: &Node) -> TreeEntry {
            TreeEntry {
                locator: locator.to_string(),
                name: node.name.clone(),
                is_dir: node.is_dir,
                size: (!node.is_dir).then_some(node.bytes.len() as u64),
                modified_ms: Some(node.modified_ms),
                mime: if node.is_dir { String::from("inode/directory") } else { String::from("application/octet-stream") },
            }
        }
    }

    impl DocumentTree for MemoryTree {
        fn children(&self, folder: &str) -> Result<Vec<TreeEntry>, TreeError> {
            self.entered()?;
            let nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
            match nodes.get(folder) {
                None => Err(TreeError::NotFound(folder.to_string())),
                Some(node) if !node.is_dir => Err(TreeError::NotADirectory(folder.to_string())),
                Some(_) => Ok(nodes
                    .iter()
                    .filter(|(_, n)| n.parent.as_deref() == Some(folder))
                    .map(|(locator, n)| Self::entry(locator, n))
                    .collect()),
            }
        }

        fn stat(&self, locator: &str) -> Result<TreeEntry, TreeError> {
            self.entered()?;
            let nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
            nodes.get(locator).map(|n| Self::entry(locator, n)).ok_or_else(|| TreeError::NotFound(locator.to_string()))
        }

        fn read(&self, locator: &str, offset: u64, len: u64) -> Result<Vec<u8>, TreeError> {
            self.entered()?;
            let nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
            let node = nodes.get(locator).ok_or_else(|| TreeError::NotFound(locator.to_string()))?;
            if node.is_dir {
                return Err(TreeError::Failed(String::from("a folder is not read")));
            }
            let start = usize::try_from(offset).unwrap_or(usize::MAX).min(node.bytes.len());
            let end = usize::try_from(offset.saturating_add(len)).unwrap_or(usize::MAX).min(node.bytes.len());
            Ok(node.bytes[start..end].to_vec())
        }

        fn write(&self, locator: &str, bytes: &[u8]) -> Result<TreeEntry, TreeError> {
            self.entered()?;
            if *self.fault.lock().unwrap_or_else(PoisonError::into_inner) == Some(Fault::WriteFails) {
                return Err(TreeError::Failed(String::from("the provider refused the write")));
            }
            let modified_ms = self.tick();
            let mut nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
            let node = nodes.get_mut(locator).ok_or_else(|| TreeError::NotFound(locator.to_string()))?;
            if node.is_dir {
                return Err(TreeError::Failed(String::from("a folder is not written")));
            }
            node.bytes = bytes.to_vec();
            node.modified_ms = modified_ms;
            Ok(Self::entry(locator, node))
        }

        fn create_file(&self, parent: &str, name: &str, _mime: &str) -> Result<TreeEntry, TreeError> {
            self.entered()?;
            self.create(parent, name, false)
        }

        fn create_dir(&self, parent: &str, name: &str) -> Result<TreeEntry, TreeError> {
            self.entered()?;
            self.create(parent, name, true)
        }

        fn rename(&self, locator: &str, new_name: &str) -> Result<TreeEntry, TreeError> {
            self.entered()?;
            let mut nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
            let parent = nodes.get(locator).ok_or_else(|| TreeError::NotFound(locator.to_string()))?.parent.clone();
            if nodes.values().any(|n| n.parent == parent && n.name == new_name) {
                return Err(TreeError::Exists(new_name.to_string()));
            }
            let node = nodes.get_mut(locator).ok_or_else(|| TreeError::NotFound(locator.to_string()))?;
            node.name = new_name.to_string();
            Ok(Self::entry(locator, node))
        }

        fn remove(&self, locator: &str) -> Result<(), TreeError> {
            self.entered()?;
            if !self.nodes.lock().unwrap_or_else(PoisonError::into_inner).contains_key(locator) {
                return Err(TreeError::NotFound(locator.to_string()));
            }
            self.vanish(locator);
            Ok(())
        }
    }

    impl MemoryTree {
        fn create(&self, parent: &str, name: &str, is_dir: bool) -> Result<TreeEntry, TreeError> {
            {
                let nodes = self.nodes.lock().unwrap_or_else(PoisonError::into_inner);
                match nodes.get(parent) {
                    None => return Err(TreeError::NotFound(parent.to_string())),
                    Some(node) if !node.is_dir => return Err(TreeError::NotADirectory(parent.to_string())),
                    Some(_) => {}
                }
                if nodes.values().any(|n| n.parent.as_deref() == Some(parent) && n.name == name) {
                    return Err(TreeError::Exists(name.to_string()));
                }
            }
            let locator = self.insert(Some(parent), name, is_dir, Vec::new());
            self.stat(&locator)
        }
    }
}
