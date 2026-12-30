//! This device's side of a synced folder.
//!
//! The local index (`<state>/sync/<id>.json`, never in the folder) is the
//! BASE of the three-way merge: for every file, the content both sides agreed
//! on at the last sync. It is also the scan's cache: a file whose size and
//! modification time (nanoseconds) are what the base recorded keeps the
//! base's hash without being read - unless its time lies within two seconds
//! of that scan, when a second edit in the same clock tick could hide behind
//! the same time (git's "racy" files); those are read again.
//!
//! A JSON-merge file (`config.json` of the `.azlin` folder) is synced as its
//! object with ONLY the keys that leave the computer (azlin-appkit's `SYNCED_KEYS`: the look,
//! `currentTheme` and `mode`; every other key - `endpoints`, `updates`, `trust`, `oauth` with its
//! client secrets, a section of a later build - is this computer's own), keys sorted,
//! pretty-printed: its hash is that blob's, so a change of this computer's endpoints or update
//! cohort is no change for the sync, and a downloaded copy gets this computer's own keys back.
//! One that does not parse as an object is skipped (its keys cannot be held back).

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azul_appkit_config::azlin_config::is_synced;
use azul_crypto::hash::{blake3_256, Blake3Hasher};
use azul_storage::beneath::{self, BeneathError, FileId, Fingerprint, InnerLink, Kind, Rel, Stat};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    clock::ClockRecord,
    guard::Guard,
    names::{self, System, Volume},
    problems::{Code, Problem, Severity, Tally},
    rules::{Rule, Rules},
};
use crate::{
    error::{fail, CloudResult, Context},
    period::hex,
    state::{read_json, write_json},
};

/// The `format` of a local index.
pub const LOCAL_FORMAT: &str = "azcloud.sync-local";
/// The newest format version of it this version reads (and the one it writes). Format 2 keeps
/// the folders both sides had next to the files; format 1 kept files only.
pub const LOCAL_VERSION: u32 = 2;
/// The most links on the way of one link: as many as Linux follows.
const MOST_LINKS: u32 = 40;
/// A file whose time lies this close to the scan that recorded it is read
/// again by the next scan.
pub const RACY_NS: u64 = 2_000_000_000;

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// What both sides agreed on for one file at the last sync.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseEntry {
    /// The BLAKE3 of the blob.
    pub hash: String,
    /// The file's bytes on this device.
    pub size: u64,
    /// The file's modification time on this device (nanoseconds; 0 for a
    /// cloud-only file).
    pub mtime_ns: u64,
    /// This device keeps no bytes of it (an app's on-demand file: left in the
    /// cloud, or freed): the next run takes it as unchanged here at `hash`, so
    /// it is never a delete; deleted on the drive it is forgotten.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cloud_only: bool,
    /// The user's executable bit: part of the file's content for the merge.
    #[serde(default, skip_serializing_if = "is_false")]
    pub exec: bool,
    /// The status-change time, inode and device the file had (0: not known - a base an older
    /// version wrote). With size and time they say the file was not touched since, so its hash
    /// is kept; `touch -r` can set the time back, never the status-change time.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ctime_ns: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ino: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dev: u64,
    /// A link, not a file: `hash` is its target's.
    #[serde(default, skip_serializing_if = "is_false")]
    pub link: bool,
    /// The rules left the file out of the last pass (the ignore file, selective sync). A copy that is
    /// removed here meanwhile is no delete of the file: taken in again, it comes down.
    #[serde(default, skip_serializing_if = "is_false")]
    pub left_out: bool,
}

impl BaseEntry {
    /// Which file it was; unknown for a base an older version wrote or a system that has no
    /// inodes (`ino` 0): then it never says "the same file".
    #[must_use]
    pub fn id(&self) -> FileId {
        FileId::new(self.dev, self.ino)
    }

    /// Whether `st` (an `lstat` now) is, for certain, this file untouched since it was hashed:
    /// the size, the time, the status-change time and the identity all as they were. A file
    /// whose identity cannot be told is read again (its hash is not trusted on a guess).
    #[must_use]
    pub fn untouched(&self, st: &Stat) -> bool {
        let kind = if self.link { Kind::Link } else { Kind::File };
        Fingerprint::from_parts(kind, self.size, self.mtime_ns, self.ctime_ns, self.dev, self.ino)
            .matches(st)
            .is_same()
    }

    /// Whether this entry's hash is, for certain, the hash of the file `st` shows: the file is
    /// untouched since it was hashed ([`BaseEntry::untouched`]: size, time, status-change time and
    /// identity) and was not written in the two seconds before the scan that hashed it started
    /// (`scanned_ns`; git's "racy" files, which a timestamp of whole seconds cannot tell from a
    /// later edit). The scan trusts a kept hash on exactly this, the read-back judges rot by it,
    /// and "Free up space" unlinks a file unread on it (AZ-S13): one question, one answer.
    #[must_use]
    pub fn holds(&self, st: &Stat, scanned_ns: u64) -> bool {
        self.untouched(st) && st.mtime_ns.saturating_add(RACY_NS) < scanned_ns
    }
}

/// A folder both sides had at the last sync.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseFolder {
    /// The folder's identity on the drive: it stays the same when the folder is renamed.
    pub id: String,
    /// Its inode and device here (0: not known): a folder renamed here keeps them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ino: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dev: u64,
    /// The rules left the folder out of the last pass ([`BaseEntry::left_out`]).
    #[serde(default, skip_serializing_if = "is_false")]
    pub left_out: bool,
}

/// The local index of one folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalIndex {
    pub format: String,
    pub version: u32,
    /// The folder, the bucket and the prefix it was synced with.
    pub root: String,
    pub bucket: String,
    pub prefix: String,
    /// The index generation of the last sync.
    pub generation: u64,
    /// When the last scan started (nanoseconds): the "racy" bound.
    pub scanned_at_ns: u64,
    /// The ETag of the index as last read or written (the next poll's
    /// `If-None-Match`).
    #[serde(default)]
    pub remote_etag: Option<String>,
    /// The base.
    #[serde(default)]
    pub files: BTreeMap<String, BaseEntry>,
    /// The folders of the base, by key (no trailing slash): empty ones too.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub folders: BTreeMap<String, BaseFolder>,
    /// The burst guard's memory, and its pause ([`super::guard`]).
    #[serde(default)]
    pub guard: Guard,
    /// The folder's identity ([`super::root`]'s marker): a pass whose folder lacks it changes
    /// nothing. `None` until the first pass that checked the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_id: Option<String>,
    /// The drive's restore epoch at the last sync: an index older than the last one seen is
    /// refused unless its restore epoch is higher (the drive was restored and announced it).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub restore_epoch: u64,
    /// What the disk under the folder does with names, probed at the first pass and again when
    /// the folder is on another disk ([`LocalIndex::volume_dev`]). Never the answer of a probe that
    /// could not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<Volume>,
    /// The device the volume was probed on (0: not known - a base an older version wrote, or a
    /// system with no device numbers).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume_dev: u64,
    /// The wall clock this pairing last judged an expiry by and since when it has been steady
    /// ([`super::clock`]).
    #[serde(default, skip_serializing_if = "ClockRecord::is_unset")]
    pub clock: ClockRecord,
    /// The trash folders of this pairing by name, each with the seconds the pairing has itself
    /// watched it lie there (what the wall clock advanced between passes, a step or a jump counting
    /// for [`super::clock::MAX_GAP_SECS`] at most): the second clock of the trash's purge, which a
    /// folder named by a clock that was reset cannot fake (X-DELTA-AZDRIVE-SYNC-8).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub trash_watched: BTreeMap<String, i64>,
    /// Files here the drive deleted before this pairing knew them (D5): kept, listed and not
    /// sent until the user chooses ([`super::session::SyncSession::send_kept`]).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub kept: BTreeSet<String>,
}

impl LocalIndex {
    /// The index of a folder never synced.
    #[must_use]
    pub fn new(root: &Path, bucket: &str, prefix: &str) -> LocalIndex {
        LocalIndex {
            format: LOCAL_FORMAT.to_string(),
            version: LOCAL_VERSION,
            root: root.display().to_string(),
            bucket: bucket.to_string(),
            prefix: prefix.to_string(),
            generation: 0,
            scanned_at_ns: 0,
            remote_etag: None,
            files: BTreeMap::new(),
            folders: BTreeMap::new(),
            guard: Guard::default(),
            root_id: None,
            restore_epoch: 0,
            volume: None,
            volume_dev: 0,
            clock: ClockRecord::default(),
            trash_watched: BTreeMap::new(),
            kept: BTreeSet::new(),
        }
    }

    /// Reads the index at `path`; `None` when the folder was never synced.
    ///
    /// # Errors
    ///
    /// When it cannot be read or is no local index.
    pub fn load(path: &Path) -> CloudResult<Option<LocalIndex>> {
        // A `.db` path is the base as a state database (an older JSON base beside it is
        // imported once).
        #[cfg(feature = "state-db")]
        if super::base::is_database(path) {
            return super::base::load(path);
        }
        let Some(index) = read_json::<LocalIndex>(path)? else {
            return Ok(None);
        };
        index.upgraded(path).map(Some)
    }

    /// The index as this version keeps it, whichever store it was read from. One a newer
    /// version wrote may mean things this one cannot read: never taken as one of its own (a run
    /// pairs afresh and deletes nothing, D5). One of an older format is brought up to this one.
    ///
    /// # Errors
    ///
    /// When it is no local index, or of a newer format.
    pub fn upgraded(mut self, path: &Path) -> CloudResult<LocalIndex> {
        if self.format != LOCAL_FORMAT {
            fail!("{} is no azcloud local index", path.display());
        }
        if self.version > LOCAL_VERSION {
            fail!(
                "{} was written by a newer version of the app (state format {}; this one reads up \
                 to {LOCAL_VERSION})",
                path.display(),
                self.version
            );
        }
        // Format 1 kept no folders: they stay unknown until the next pass records the ones both
        // sides have, so nothing is taken for renamed or deleted on its account.
        if self.version < 2 {
            self.folders.clear();
        }
        self.version = LOCAL_VERSION;
        Ok(self)
    }

    /// Moves the base at `path` that [`LocalIndex::load`] could not read out of the way: kept
    /// beside it as `<name>.unreadable` (the newest such), so the fresh pairing of the run
    /// (D5) is saved anew. Written into, a base database nothing can read failed every later
    /// pass of its folder.
    ///
    /// # Errors
    ///
    /// When it cannot be moved.
    pub fn set_aside(path: &Path) -> std::io::Result<()> {
        #[cfg(feature = "state-db")]
        let files = if super::base::is_database(path) {
            super::base::files_of(path)
        } else {
            vec![path.to_path_buf()]
        };
        #[cfg(not(feature = "state-db"))]
        let files = vec![path.to_path_buf()];
        for from in files {
            if fs::symlink_metadata(&from).is_ok() {
                let mut to = from.clone().into_os_string();
                to.push(".unreadable");
                fs::rename(&from, to)?;
            }
        }
        Ok(())
    }

    /// Writes it.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    pub fn save(&self, path: &Path) -> CloudResult<()> {
        #[cfg(feature = "state-db")]
        if super::base::is_database(path) {
            return super::base::save(path, self);
        }
        write_json(path, self, true)
    }
}

/// Where the local index of `root` synced with `bucket` / `prefix` lives in
/// the state folder's `sync/` (`sync_dir`): one file per triple, named after
/// its hash, so two folders never share a base.
#[must_use]
pub fn index_path(sync_dir: &Path, bucket: &str, prefix: &str, root: &Path) -> PathBuf {
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
    let id = hex(&blake3_256(format!("{bucket}\n{prefix}\n{}", root.display()).as_bytes()));
    sync_dir.join(format!("{}.json", &id[..16]))
}

/// How a file is synced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Content {
    /// Its bytes.
    #[default]
    Raw,
    /// Its JSON object without the machine-local keys.
    JsonMerge,
}

/// One file of the folder as the scan found it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalFile {
    /// The BLAKE3 of its blob (for [`Content::JsonMerge`]: of the filtered
    /// object).
    pub hash: String,
    /// The file's bytes.
    pub size: u64,
    /// The file's modification time (nanoseconds).
    pub mtime_ns: u64,
    /// The blob's bytes.
    pub blob_size: u64,
    pub content: Content,
    /// The user's executable bit.
    pub exec: bool,
    /// The status-change time, inode and device as the scan saw them (0 where the system has
    /// none): an upload and a replace check the file is still this one.
    pub ctime_ns: u64,
    pub ino: u64,
    pub dev: u64,
    /// A link inside the folder ([`link_stays_inside`]), never followed: its target, which is
    /// its content (`hash` and the sizes are the target's).
    pub link: Option<String>,
}

impl LocalFile {
    /// What the base keeps of it.
    #[must_use]
    pub fn base_entry(&self) -> BaseEntry {
        BaseEntry {
            hash: self.hash.clone(),
            size: self.size,
            mtime_ns: self.mtime_ns,
            cloud_only: false,
            exec: self.exec,
            ctime_ns: self.ctime_ns,
            ino: self.ino,
            dev: self.dev,
            link: self.link.is_some(),
            left_out: false,
        }
    }

    /// What the scan saw of it, to be matched against what is there later.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        let kind = if self.link.is_some() {
            Kind::Link
        } else {
            Kind::File
        };
        Fingerprint::from_parts(
            kind,
            self.size,
            self.mtime_ns,
            self.ctime_ns,
            self.dev,
            self.ino,
        )
    }

    /// Whether `st` (an `lstat` now) is, for certain, this file - or this link - untouched: a
    /// file whose identity cannot be told (a system without inodes, a scan that kept none) is
    /// not "still there", so nothing is replaced or deleted on a guess.
    #[must_use]
    pub fn matches(&self, st: &Stat) -> bool {
        self.fingerprint().matches(st).is_same()
    }
}

/// A file the rules leave out, as the scan met it ([`Scan::temps`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Temp {
    /// Its bytes.
    pub size: u64,
    /// Its modification time (nanoseconds): a temp written moments ago is an app saving now.
    pub mtime_ns: u64,
    /// Its status change time (nanoseconds): a file an app renamed aside as its old version keeps
    /// its old modification time and changes this one.
    pub ctime_ns: u64,
    /// Whether the rule that took it names a file an app saves through ([`rules::TEMP`], a swap or
    /// a backup file; [`rules::LOCK`], an owner file) and not the operating system's bookkeeping, a
    /// database's side file, a log or a line of the folder's own ignore file: only such a file is
    /// a save in progress (X-DELTA-SYNC4-3).
    pub saves: bool,
}

/// How many files and folders a pass leaves out for one reason, and the names of the first ones. What is in such a folder is not counted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    pub count: usize,
    pub first: Vec<String>,
}

impl LeftOut {
    /// How many of them are named.
    const NAMED: usize = 5;

    pub(crate) fn add(&mut self, key: &str) {
        self.count += 1;
        if self.first.len() < Self::NAMED {
            self.first.push(key.to_string());
        }
    }

    /// The names of the first ones, for a sentence.
    #[must_use]
    pub fn names(&self) -> String {
        let more = if self.count > self.first.len() { ", ..." } else { "" };
        format!("{}{more}", self.first.join(", "))
    }
}

/// What a scan found.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub files: BTreeMap<String, LocalFile>,
    /// Files and folders a rule took.
    pub excluded: usize,
    /// Those of them that a line of the folder's ignore file took.
    pub ignored: LeftOut,
    /// The repositories and secrets among them that a line with `!` names in vain ([`Rules::line_in_vain`]).
    pub in_vain: LeftOut,
    /// Files not synced, and why (symbolic links, unreadable, too big, ...).
    pub skipped: Vec<(String, String)>,
    /// Files read and hashed (the rest kept their base's hash).
    pub hashed: usize,
    /// When it started (nanoseconds).
    pub started_ns: u64,
    /// The folders found (keys, no trailing slash): a file of the drive cannot come down under
    /// such a name, nor one whose folder is a file here.
    pub dirs: BTreeSet<String>,
    /// Each folder's inode and device: a folder renamed here keeps them.
    pub folder_ids: BTreeMap<String, (u64, u64)>,
    /// The links found, with their targets: never followed. What a link now hides where a
    /// synced folder was is unknown, never deleted, and nothing is written through one.
    pub links: BTreeMap<String, String>,
    /// The folders that are another disk mounted inside the folder: never walked into, and
    /// unmounting one deletes nothing.
    pub mounts: BTreeSet<String>,
    /// Files and folders that could not be read, or changed while read, or are still being
    /// written, and why: unknown this pass, never a delete (nothing below such a folder
    /// either).
    pub unknown: BTreeMap<String, Why>,
    /// The files the rules leave out, with their sizes and times: an app that saves a file writes it
    /// aside and renames the old one to such a name for a moment, which is no delete.
    pub temps: BTreeMap<String, Temp>,
    /// What the scan has to tell, file by file (links, special files, names, unreadable): the first
    /// [`LISTED_PER_CODE`](super::problems::LISTED_PER_CODE) of each code, and one row of it that
    /// says how many more there were ([`Problem::more`]; X-DELTA-EDGE-3).
    pub problems: Vec<Problem>,
    /// The local spelling of a key the drive spells otherwise (decomposed here, composed
    /// there, on a disk that takes both for one name): paths here use it.
    pub spelled: BTreeMap<String, String>,
    /// How many problems of each code the scan told, kept or not: the pass counts them as its own.
    pub(crate) told: Tally,
}

impl Scan {
    /// The name the file of `key` has here.
    #[must_use]
    pub fn here<'a>(&'a self, key: &'a str) -> &'a str {
        self.spelled.get(key).map_or(key, String::as_str)
    }

    /// Whether `key`, or a folder of it, is unknown this pass (unreadable, settling, behind a
    /// link or on another disk): nothing of it is deleted or written.
    #[must_use]
    pub fn hides(&self, key: &str) -> bool {
        let covers = |p: &str| key == p || key.strip_prefix(p).is_some_and(|r| r.starts_with('/'));
        self.unknown.keys().any(|p| covers(p))
            || self.links.keys().any(|p| covers(p))
            || self.mounts.iter().any(|p| covers(p))
    }

    /// Counts `key` (`is_dir`: a folder), which one of the `rules` leaves out for this `reason`.
    fn leave_out(&mut self, rules: &Rules, key: &str, is_dir: bool, reason: &str) {
        self.excluded += 1;
        if reason == super::rules::IGNORED {
            self.ignored.add(key);
        } else if rules.line_in_vain(key, is_dir).is_some_and(Rule::has_a_name) {
            self.in_vain.add(key);
        }
    }

    fn tell(&mut self, code: Code, key: &str, detail: impl Into<String>) {
        self.note(Problem::new(code, key, detail));
    }

    /// Keeps `problem` while its code has room in the list; past that it is only counted
    /// ([`Tally`]).
    fn note(&mut self, problem: Problem) {
        if self.told.admit(problem.code) {
            self.problems.push(problem);
        }
    }

    /// An entry the scan refuses: said in `skipped` with `why` and in the problems with `detail`
    /// while its code has room, only counted past that - a tree of a hundred thousand names no key
    /// can be is no hundred thousand lines in memory (X-DELTA-EDGE-3).
    fn refuse(&mut self, code: Code, key: &str, why: impl Into<String>, detail: impl Into<String>) {
        if self.told.admit(code) {
            self.skipped.push((key.to_string(), why.into()));
            self.problems.push(Problem::new(code, key, detail));
        }
    }

    /// The folder as the merge sees it: every entry the scan met, a file that could not be told
    /// kept apart from one that is not there ([`LocalView`]).
    #[must_use]
    pub fn view(&self) -> LocalView {
        let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
        for key in &self.dirs {
            entries.insert(key.clone(), Entry::Dir);
        }
        for (key, file) in &self.files {
            entries.insert(key.clone(), Entry::File(file.clone()));
        }
        // What could not be told wins over anything else met under the name.
        for (key, target) in &self.links {
            entries.insert(key.clone(), Entry::Link(target.clone()));
        }
        for key in &self.mounts {
            entries.insert(key.clone(), Entry::Mount);
        }
        for (key, why) in &self.unknown {
            entries.insert(key.clone(), Entry::Unknown(*why));
        }
        LocalView {
            entries,
            complete: true,
        }
    }
}

/// Why a file or folder here is unknown this pass: what the scan could not tell. Such a name is
/// never taken for deleted and never overwritten - nothing is planned for it, whatever the base
/// and the drive say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// It, or a folder above it, could not be read.
    Unreadable,
    /// Another app holds it locked: it is mid-write.
    Locked,
    /// It changed (or was swapped for something else) while it was read.
    Changed,
    /// The scan refused it for a reason of its own (too big, not a JSON object).
    Refused(Code),
    /// It changed moments ago; it is taken once it is quiet.
    Settling,
    /// A link is here (never followed): what it hides is unknown.
    Link,
    /// Another disk is mounted here (never walked into).
    Mount,
}

/// One entry of the folder as the scan met it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A file (or a link the sync takes as one), read.
    File(LocalFile),
    /// A folder: the name is no file.
    Dir,
    /// A link that is not synced (never followed), with its target.
    Link(String),
    /// Another disk mounted here.
    Mount,
    /// Met, and not told.
    Unknown(Why),
}

/// What the folder says about one name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Local<'a> {
    /// The file is here, as read.
    Present(&'a LocalFile),
    /// Known to be absent: the folder it would be in was listed completely and holds nothing of
    /// that name. Only this is a delete.
    Absent,
    /// Not told. Never a delete, never an overwrite.
    Unknown(Why),
}

/// The folder as the merge sees it (RF46): for every name, present, absent or unknown. The merge
/// reads nothing else of the disk, so a file the scan refused, could not read or found locked
/// cannot be taken for a delete by a parallel collection a closure forgot to consult (S6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalView {
    entries: BTreeMap<String, Entry>,
    /// Every folder was listed to its end. A view that is not complete knows nothing: no name is
    /// absent in it.
    complete: bool,
}

impl LocalView {
    /// A complete view of a folder that holds nothing.
    #[must_use]
    pub fn empty() -> LocalView {
        LocalView {
            entries: BTreeMap::new(),
            complete: true,
        }
    }

    /// A complete view of a folder that holds exactly these files.
    #[must_use]
    pub fn of_files(files: &BTreeMap<String, LocalFile>) -> LocalView {
        LocalView {
            entries: files
                .iter()
                .map(|(key, file)| (key.clone(), Entry::File(file.clone())))
                .collect(),
            complete: true,
        }
    }

    /// The same view with `key` met as `entry`.
    #[must_use]
    pub fn with(mut self, key: &str, entry: Entry) -> LocalView {
        self.entries.insert(key.to_string(), entry);
        self
    }

    /// The same view, not listed to its end: nothing in it is absent.
    #[must_use]
    pub fn incomplete(mut self) -> LocalView {
        self.complete = false;
        self
    }

    /// The same view with the files this device keeps in the cloud only - unchanged here, at their
    /// base's version - as present (an app's on-demand files): a name the scan could not tell
    /// stays unknown.
    #[must_use]
    pub fn with_cloud_only(mut self, base: &BTreeMap<String, BaseEntry>) -> LocalView {
        for (key, entry) in base.iter().filter(|(_, e)| e.cloud_only) {
            let taken = matches!(
                self.entries.get(key),
                Some(Entry::File(_) | Entry::Unknown(_) | Entry::Link(_) | Entry::Mount)
            );
            if !taken {
                self.entries.insert(
                    key.clone(),
                    Entry::File(LocalFile {
                        hash: entry.hash.clone(),
                        size: entry.size,
                        mtime_ns: 0,
                        blob_size: entry.size,
                        content: Content::Raw,
                        exec: entry.exec,
                        ..LocalFile::default()
                    }),
                );
            }
        }
        self
    }

    /// What the folder says about `key`. A name under a folder that could not be read, a link or
    /// another disk is unknown with it (nothing below such a folder is told).
    #[must_use]
    pub fn get(&self, key: &str) -> Local<'_> {
        let mut end = 0;
        while let Some(at) = key[end..].find('/') {
            end += at;
            match self.entries.get(&key[..end]) {
                Some(Entry::Unknown(why)) => return Local::Unknown(*why),
                Some(Entry::Link(_)) => return Local::Unknown(Why::Link),
                Some(Entry::Mount) => return Local::Unknown(Why::Mount),
                _ => {}
            }
            end += 1;
        }
        match self.entries.get(key) {
            Some(Entry::File(file)) => Local::Present(file),
            Some(Entry::Unknown(why)) => Local::Unknown(*why),
            Some(Entry::Link(_)) => Local::Unknown(Why::Link),
            Some(Entry::Mount) => Local::Unknown(Why::Mount),
            // A folder took the name: the file is not there, and that is known.
            Some(Entry::Dir) => Local::Absent,
            None if self.complete => Local::Absent,
            None => Local::Unknown(Why::Unreadable),
        }
    }

    /// Whether the name is known to be absent.
    #[must_use]
    pub fn is_absent(&self, key: &str) -> bool {
        matches!(self.get(key), Local::Absent)
    }

    /// The files that are present (not the ones hidden under a folder that could not be read), in
    /// key order.
    pub fn files(&self) -> impl Iterator<Item = (&String, &LocalFile)> {
        self.entries.iter().filter_map(|(key, entry)| match entry {
            Entry::File(file) if matches!(self.get(key), Local::Present(_)) => Some((key, file)),
            _ => None,
        })
    }
}

/// Waits until nothing under `root` changed for `quiet` - the newest modification time of its
/// files and folders (a rule's leave out) is that old, or it stayed the same while this looked
/// for `quiet` - or until `most` passed, or `stop` says so: a burst (a checkout, an unzip, a
/// build) is then synced by one run as a whole, and the burst guard sees all of it. A folder's
/// time moves when an entry is made, renamed or removed, so an unzip whose files keep their old
/// dates still counts. A time in the future (a file from a computer whose clock runs ahead, a
/// clock that jumped back) cannot tell its age, so only the watching decides then. How long it
/// waited.
pub fn settle(
    root: &Path,
    rules: &Rules,
    quiet: Duration,
    most: Duration,
    stop: &dyn Fn() -> bool,
) -> Duration {
    let started = Instant::now();
    if quiet.is_zero() {
        return Duration::ZERO;
    }
    // The newest time seen, and since when it has not moved.
    let mut seen: Option<(SystemTime, Instant)> = None;
    loop {
        let Some(newest) = newest_change(root, rules) else {
            return started.elapsed();
        };
        let age = SystemTime::now()
            .duration_since(newest)
            .unwrap_or(Duration::ZERO);
        let still = match seen {
            Some((time, since)) if time == newest => since.elapsed(),
            _ => {
                seen = Some((newest, Instant::now()));
                Duration::ZERO
            }
        };
        let waited = started.elapsed();
        if age >= quiet || still >= quiet || waited >= most || stop() {
            return waited;
        }
        // Short steps, so a stop is heard and a burst that ends is noticed soon.
        let wait = (quiet - age.max(still))
            .min(most - waited)
            .clamp(Duration::from_millis(10), Duration::from_millis(250));
        std::thread::sleep(wait);
    }
}

/// `read` (a [`scan`]) of a folder that did not change while it was read. A change made during
/// the read - a folder deleted midway, an unzip still writing - leaves a torn scan, half of the
/// change, and a run planned from it takes half a delete for what the user did (the burst guard
/// asked about the files a `rm -rf` had removed when the scan passed, the mass-delete question
/// about all of them only after). So the newest time under `root` is read before and after;
/// when it moved, the folder is let settle and read anew, for at most `most` in all - a folder
/// that never stops changing is taken as the last read saw it, as [`settle`] takes it. With
/// `quiet` zero (no settling) or once `stop` says so, the first read stands.
///
/// # Errors
///
/// `read`'s.
pub fn scan_unchanged(
    root: &Path,
    rules: &Rules,
    quiet: Duration,
    most: Duration,
    stop: &dyn Fn() -> bool,
    mut read: impl FnMut() -> CloudResult<Scan>,
) -> CloudResult<Scan> {
    let started = Instant::now();
    loop {
        let before = newest_change(root, rules);
        let scan = read()?;
        if quiet.is_zero()
            || stop()
            || started.elapsed() >= most
            || newest_change(root, rules) == before
        {
            return Ok(scan);
        }
        settle(
            root,
            rules,
            quiet,
            most.saturating_sub(started.elapsed()),
            stop,
        );
    }
}

/// The newest modification time of `root`, its folders and its files (symbolic links and what
/// `rules` leave out are not looked at); `None` when `root` cannot be read.
fn newest_change(root: &Path, rules: &Rules) -> Option<SystemTime> {
    let mut newest = fs::metadata(root).and_then(|m| m.modified()).ok()?;
    let mut stack: Vec<(PathBuf, String)> = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let key = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let skipped = if kind.is_dir() {
                rules.excluded_dir(&key).is_some()
            } else {
                kind.is_symlink() || rules.excluded(&key).is_some()
            };
            if skipped {
                continue;
            }
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                newest = newest.max(modified);
            }
            if kind.is_dir() {
                stack.push((entry.path(), format!("{key}/")));
            }
        }
    }
    Some(newest)
}

/// The modification time of `meta` in nanoseconds since 1970 (0 when the
/// file system has none).
#[must_use]
pub fn mtime_ns(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

/// The user's executable bit of `meta` (never set where the system has none).
#[must_use]
pub fn is_executable(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o100 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

/// The BLAKE3 of a file, read in pieces.
///
/// # Errors
///
/// When it cannot be read.
pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Blake3Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.snapshot()))
}

/// The BLAKE3 of `bytes`, lowercase hex.
#[must_use]
pub fn hash_bytes(bytes: &[u8]) -> String {
    hex(&blake3_256(bytes))
}

/// `v` with every object's keys in order (whatever map serde_json is built
/// with), so equal content always gives equal bytes.
#[must_use]
pub fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let mut out = Map::new();
            for (key, value) in entries {
                out.insert(key.clone(), canonical(value));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

/// The bytes of a JSON-merge blob or file: canonical, pretty-printed, with a
/// final newline (the shape azlin-appkit writes the shared config in).
#[must_use]
pub fn pretty(v: &Value) -> Vec<u8> {
    let mut text = serde_json::to_string_pretty(&canonical(v)).unwrap_or_else(|_| "{}".into());
    text.push('\n');
    text.into_bytes()
}

/// The JSON object in `bytes`; `None` when they are none.
#[must_use]
pub fn json_object(bytes: &[u8]) -> Option<Map<String, Value>> {
    match serde_json::from_slice::<Value>(bytes).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// `map` with only the keys that leave the computer ([`is_synced`]): everything else is this
/// computer's own, a key a later build adds included (it was a deny-list of three keys, so the
/// `oauth` section with its client secrets synced).
#[must_use]
pub fn without_local_keys(mut map: Map<String, Value>) -> Map<String, Value> {
    map.retain(|key, _| is_synced(key));
    map
}

/// The blob of a JSON-merge file: its object without the machine-local keys;
/// `None` when the bytes are no JSON object.
#[must_use]
pub fn json_blob(bytes: &[u8]) -> Option<Vec<u8>> {
    json_object(bytes).map(|map| pretty(&Value::Object(without_local_keys(map))))
}

/// The file to write for a JSON-merge blob from the drive: its object (any
/// machine-local key in it dropped - one from the bucket is never taken) with
/// this computer's own machine-local keys from `current` (the file as it is
/// now) put back. `None` when the blob is no JSON object.
#[must_use]
pub fn json_with_local_keys(blob: &[u8], current: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut map = without_local_keys(json_object(blob)?);
    if let Some(current) = current.and_then(json_object) {
        for (key, value) in current {
            if !is_synced(&key) {
                map.insert(key, value);
            }
        }
    }
    Some(pretty(&Value::Object(map)))
}

/// The file of `key` under `root`.
#[must_use]
pub fn path_of(root: &Path, key: &str) -> PathBuf {
    azul_appkit_config::data::local_path(root, key)
}

/// The open files a process that syncs folders may hold: a pass holds a descriptor for each folder on
/// the path of its scan and for each file it reads or uploads at once (X-DELTA-EDGE-2). macOS and
/// Linux give a process 256 and 1,024 by default; macOS refuses a soft limit above its own 10,240.
#[cfg(unix)]
pub const OPEN_FILES: libc::rlim_t = 10_240;

/// Raises this process's soft limit of open files to [`OPEN_FILES`], or to its hard limit when that
/// is lower: called where an app or a command line starts. Best effort - the scan opens each folder
/// when its turn comes and holds a descriptor for the folders on the path to the one it lists, so
/// a limit that stays where it was costs depth, not breadth. Nothing happens where the system has
/// no such limit.
pub fn raise_open_files_limit() {
    #[cfg(unix)]
    {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit only writes the struct it is given.
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
            return;
        }
        let want = limit.rlim_max.min(OPEN_FILES);
        if limit.rlim_cur < want {
            let raised = libc::rlimit {
                rlim_cur: want,
                rlim_max: limit.rlim_max,
            };
            // SAFETY: setrlimit only reads the struct it is given. Refused (a hard limit lower than
            // asked, a sandbox): the limit stays what it was.
            let _ = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) };
        }
    }
}

/// Walks `root` and finds every file the `rules` let through, reusing the `base`'s hash of a
/// file whose size, times and inode did not move since the scan at `base_scanned_ns`. A key
/// of `json_merge` is synced as JSON without its machine-local keys.
///
/// Every folder is opened from the one above it without following a link
/// ([`azul_storage::beneath`]), and every file is opened without following a link and without
/// blocking on a FIFO, then checked to be the file the folder listed: a link or a FIFO swapped
/// in between is never read. Links, special files, other disks mounted inside and files that
/// cannot be read are listed ([`Scan::problems`]) and never taken for deleted.
///
/// # Errors
///
/// When the folder itself is missing or cannot be read: a missing folder is no empty folder
/// (an unplugged disk would read as "every file deleted").
pub fn scan(
    root: &Path,
    rules: &Rules,
    base: &BTreeMap<String, BaseEntry>,
    base_scanned_ns: u64,
    json_merge: &[String],
    max_file_bytes: u64,
) -> CloudResult<Scan> {
    scan_settled(
        root,
        rules,
        base,
        base_scanned_ns,
        json_merge,
        max_file_bytes,
        Duration::ZERO,
    )
}

/// [`scan`], leaving the files written within the last `settle` for a later pass: a file still
/// being written (an export, a copy, a download) is taken once it is quiet, and is never a
/// delete meanwhile.
///
/// # Errors
///
/// As [`scan`].
pub fn scan_settled(
    root: &Path,
    rules: &Rules,
    base: &BTreeMap<String, BaseEntry>,
    base_scanned_ns: u64,
    json_merge: &[String],
    max_file_bytes: u64,
    settle: Duration,
) -> CloudResult<Scan> {
    let mut out = Scan {
        started_ns: crate::now_ns(),
        ..Scan::default()
    };
    let tree =
        beneath::Root::open(root).with_context(|| format!("the folder {}", root.display()))?;
    let top = tree
        .top()
        .with_context(|| format!("the folder {}", root.display()))?;
    let settle_ns = u64::try_from(settle.as_nanos()).unwrap_or(u64::MAX);
    let here = System::here();
    // A test harness may play a folder that cannot be listed in this scan (the fault seam).
    super::faults::scan_started(root);
    // The folders whose items carry attributes the sync does not carry: said once each.
    let mut noted: BTreeSet<String> = BTreeSet::new();
    // The folders still to be listed, an explicit stack: no recursion, whatever the depth. A
    // sub-folder is opened when its turn comes, never when its parent is listed (X-DELTA-EDGE-2).
    let mut stack: Vec<Visit> = vec![Visit::Top(top)];
    while let Some(visit) = stack.pop() {
        let (dir, prefix) = match visit {
            Visit::Top(dir) => (Rc::new(dir), String::new()),
            Visit::Folder(listed) => match open_listed(&tree, &mut out, listed) {
                Some(opened) => opened,
                None => continue,
            },
        };
        let folder = prefix.trim_end_matches('/').to_string();
        if !folder.is_empty() {
            note_attributes(&mut out, &mut noted, root, &folder, &folder);
        }
        super::faults::listing(root, &folder);
        let listed = match super::faults::readdir_error(root, &folder) {
            Some(e) => Err(e),
            None => dir.names(),
        };
        let mut entries = match listed {
            Ok(entries) => entries,
            Err(e) if prefix.is_empty() => {
                return Err(e).with_context(|| format!("the folder {}", root.display()));
            }
            Err(e) => {
                out.unknown.insert(folder.clone(), Why::Unreadable);
                out.refuse(
                    Code::Unreadable,
                    &folder,
                    format!("cannot be read ({e})"),
                    format!("the folder cannot be read ({e}); nothing in it is taken for deleted"),
                );
                continue;
            }
        };
        entries.sort();
        for raw in entries {
            let name = match raw.into_string() {
                Ok(name) => name,
                Err(raw) => {
                    let key = format!("{prefix}{}", raw.to_string_lossy());
                    out.refuse(
                        Code::BadName,
                        &key,
                        "its name is not UTF-8",
                        "its name is not UTF-8, so no other device could name it",
                    );
                    continue;
                }
            };
            let key = format!("{prefix}{name}");
            let st = match dir.lstat(&name) {
                Ok(st) => st,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    // A name the walk refuses to open (a backslash) is a name no device can
                    // sync: said as such, not as a file that cannot be read.
                    if let Err(why) = super::remote::check_key(&key) {
                        out.refuse(
                            Code::BadName,
                            &key,
                            format!("its name cannot be a key ({why})"),
                            format!("not synced: {why}"),
                        );
                        continue;
                    }
                    out.unknown.insert(key.clone(), Why::Unreadable);
                    out.refuse(
                        Code::Unreadable,
                        &key,
                        format!("cannot be read ({e})"),
                        "it cannot be read; it is not taken for deleted",
                    );
                    continue;
                }
            };
            match st.kind {
                Kind::Link => {
                    let read = dir.read_link(&name).ok();
                    // A relative link that stays inside the folder syncs as a link (never
                    // followed): its target is its content. Any other is skipped and listed.
                    let inside = read
                        .as_deref()
                        .and_then(Path::to_str)
                        .filter(|target| link_stays_inside(&key, target))
                        .map(str::to_string);
                    if let Some(target) = inside {
                        if let Some(reason) = rules.excluded(&key) {
                            out.leave_out(rules, &key, false, reason);
                            continue;
                        }
                        if super::remote::check_key(&key).is_ok() && names::key_problem(&key).is_none()
                        {
                            let file = LocalFile {
                                hash: hash_bytes(target.as_bytes()),
                                size: st.size,
                                mtime_ns: st.mtime_ns,
                                blob_size: target.len() as u64,
                                content: Content::Raw,
                                exec: false,
                                ctime_ns: st.ctime_ns,
                                ino: st.ino,
                                dev: st.dev,
                                link: Some(target),
                            };
                            out.files.insert(key, file);
                            continue;
                        }
                    }
                    let target = read
                        .map(|t| t.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    out.refuse(
                        Code::SymlinkSkipped,
                        &key,
                        "a symbolic link (never followed)",
                        link_detail(&target),
                    );
                    out.links.insert(key, target);
                    continue;
                }
                Kind::Dir => {
                    if let Some(reason) = rules.excluded_dir(&key) {
                        out.leave_out(rules, &key, true, reason);
                        continue;
                    }
                    // A folder whose own key is longer than a key may be holds no file that can
                    // sync: it is told once and nothing below it is walked - a tree ten thousand
                    // levels deep is no ten thousand keys of ten thousand names in memory.
                    if key.len() > names::PATH_MAX_BYTES {
                        out.refuse(
                            Code::BadName,
                            &key,
                            "its path is longer than a key may be",
                            format!(
                                "not synced: a path longer than {} bytes; nothing below it is \
                                 walked",
                                names::PATH_MAX_BYTES
                            ),
                        );
                        continue;
                    }
                    // Opened when it is popped, not now: a folder with a thousand sub-folders
                    // holds one descriptor, its own.
                    stack.push(Visit::Folder(Listed {
                        parent: Rc::clone(&dir),
                        name,
                        key,
                        id: (st.ino, st.dev),
                    }));
                    continue;
                }
                Kind::File => {}
                Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => {
                    let what = match st.kind {
                        Kind::Fifo => "a FIFO",
                        Kind::Socket => "a socket",
                        Kind::Device => "a device file",
                        _ => "not a regular file",
                    };
                    out.refuse(
                        Code::SpecialFile,
                        &key,
                        "not a regular file",
                        format!("{what} is never opened or synced"),
                    );
                    continue;
                }
            }
            if let Some(reason) = rules.excluded(&key) {
                out.leave_out(rules, &key, false, reason);
                let saves = matches!(reason, super::rules::TEMP | super::rules::LOCK);
                out.temps.insert(
                    key,
                    Temp {
                        size: st.size,
                        mtime_ns: st.mtime_ns,
                        ctime_ns: st.ctime_ns,
                        saves,
                    },
                );
                continue;
            }
            if let Err(e) = super::remote::check_key(&key) {
                out.refuse(
                    Code::BadName,
                    &key,
                    format!("its name cannot be a key ({e})"),
                    format!("not synced: {e}"),
                );
                continue;
            }
            if let Some(why) = names::key_problem(&key) {
                out.refuse(
                    Code::BadName,
                    &key,
                    format!("its name cannot be a key ({why})"),
                    format!("not synced: {why}"),
                );
                continue;
            }
            // A write sets the time to now: a time in the future (a file from a computer whose
            // clock runs ahead) is no write in progress, and would otherwise wait for ever.
            let now_ns = crate::now_ns();
            if settle_ns > 0
                && st.mtime_ns <= now_ns
                && st.mtime_ns.saturating_add(settle_ns) > now_ns
            {
                out.unknown.insert(key.clone(), Why::Settling);
                out.tell(
                    Code::Settling,
                    &key,
                    "it changed moments ago; it is taken once it is quiet",
                );
                continue;
            }
            for (system, why) in names::portability(&key, here) {
                out.tell(
                    Code::Portability,
                    &key,
                    format!("{} cannot hold it: {why}", system.label()),
                );
            }
            if st.nlink > 1 {
                // For the record only: it syncs as any file does.
                let mut note = Problem::new(
                    Code::Hardlink,
                    &key,
                    "it has other names (hard links); it syncs as its own copy",
                );
                note.severity = Severity::Warning;
                out.note(note);
            }
            note_attributes(&mut out, &mut noted, root, &folder, &key);
            match scan_file(
                &dir,
                &name,
                &key,
                &st,
                base,
                base_scanned_ns,
                json_merge,
                max_file_bytes,
            ) {
                Ok(Some((file, hashed))) => {
                    if hashed {
                        out.hashed += 1;
                    }
                    out.files.insert(key, file);
                }
                Ok(None) => {}
                Err(Skip::Changed) => {
                    out.unknown.insert(key.clone(), Why::Changed);
                    out.tell(
                        Code::ChangedDuringSync,
                        &key,
                        "it changed while it was read; the next pass takes it",
                    );
                }
                Err(Skip::Unreadable(why)) => {
                    out.unknown.insert(key.clone(), Why::Unreadable);
                    out.refuse(
                        Code::Unreadable,
                        &key,
                        why,
                        "it cannot be read; it is not taken for deleted",
                    );
                }
                Err(Skip::Refused(code, why)) => {
                    // Not synced, and not gone: a file the base and the drive agree on that the
                    // scan refuses (grown past the size cap) is unknown, never a delete (AZ-S6).
                    out.unknown.insert(key.clone(), Why::Refused(code));
                    out.refuse(code, &key, why.clone(), why);
                }
                Err(Skip::Locked) => {
                    out.unknown.insert(key.clone(), Why::Locked);
                    out.tell(
                        Code::Locked,
                        &key,
                        "another app holds it locked; it goes up once that app lets it go",
                    );
                }
            }
        }
    }
    // A disk a test harness plays as one that gives its folders no identity (FAT, exFAT, a share).
    if super::faults::blank_folder_ids(root) {
        for id in out.folder_ids.values_mut() {
            *id = (0, 0);
        }
    }
    // The problems the list left out are one row each.
    let told = out.told.clone();
    told.close(&mut out.problems);
    Ok(out)
}

/// A sub-folder the scan listed in its parent and has not opened yet. The parent stays open for as
/// long as one of its sub-folders waits - the scan holds one descriptor for each folder on the path
/// to the one it is in, never one for each sibling it has seen (X-DELTA-EDGE-2: 600 sibling folders
/// left the rest of them unreadable under a limit of 256 descriptors).
struct Listed {
    parent: Rc<beneath::Dir>,
    name: String,
    key: String,
    /// Its inode and device as the parent's listing saw them.
    id: (u64, u64),
}

/// A folder the scan has still to list.
enum Visit {
    /// The synced folder itself.
    Top(beneath::Dir),
    /// A sub-folder, not opened yet.
    Folder(Listed),
}

/// Opens `listed` when its turn comes, the way the scan always opened a sub-folder - never through a
/// link, never into another disk - and says what it met when it cannot: the folder and the prefix
/// of its entries' keys, or `None` (listed, nothing below it taken for deleted). Its parent is let
/// go of here, so its descriptor is closed with its last sub-folder's open.
fn open_listed(
    tree: &beneath::Root,
    out: &mut Scan,
    listed: Listed,
) -> Option<(Rc<beneath::Dir>, String)> {
    let Listed {
        parent,
        name,
        key,
        id,
    } = listed;
    match parent.child(&name) {
        Ok(child) if !tree.is_mount_point(child.rel()) => {
            out.dirs.insert(key.clone());
            out.folder_ids.insert(key.clone(), id);
            let prefix = format!("{key}/");
            Some((Rc::new(child), prefix))
        }
        Ok(_) | Err(BeneathError::CrossesMount(_)) => {
            out.refuse(
                Code::MountPoint,
                &key,
                "another disk mounted here (never walked into)",
                "another disk is mounted here; it is not synced, and unmounting it deletes \
                 nothing",
            );
            out.mounts.insert(key);
            None
        }
        // Swapped for a link since it was listed.
        Err(BeneathError::ThroughLink(_)) => {
            out.skipped.push((
                key.clone(),
                String::from("a symbolic link (never followed)"),
            ));
            out.links.insert(key, String::new());
            None
        }
        Err(e) => {
            out.refuse(
                Code::Unreadable,
                &key,
                format!("cannot be read ({e})"),
                format!("the folder cannot be opened ({e}); nothing in it is taken for deleted"),
            );
            out.unknown.insert(key, Why::Unreadable);
            None
        }
    }
}

/// What the problem list says of an entry the scan met as a link and does not follow: where it
/// points when that can be read. A Windows entry that is a reparse point but no link - a cloud
/// placeholder whose bytes are not on this computer, which reading would download - has no target
/// (AZ-W15: it used to be told as "a link to \"\"").
pub(crate) fn link_detail(target: &str) -> String {
    if target.is_empty() {
        String::from(
            "it is a link, or a file whose bytes are not on this computer (a cloud placeholder): \
             it is never followed or downloaded, and not taken for deleted",
        )
    } else {
        format!("a link to {target:?} is never followed")
    }
}

/// Says once for `folder` that its items' extended attributes and flags are not synced, when
/// the item `key` (in it, or the folder itself) carries any (rule P6: their content syncs).
fn note_attributes(
    out: &mut Scan,
    noted: &mut BTreeSet<String>,
    root: &Path,
    folder: &str,
    key: &str,
) {
    if noted.contains(folder) || !super::attrs::has_user_attributes(&path_of(root, key)) {
        return;
    }
    noted.insert(folder.to_string());
    out.tell(
        Code::XattrsNotSynced,
        folder,
        "items here carry extended attributes, a resource fork or flags (tags, comments, \
         hidden or locked): their content syncs, these do not",
    );
}

/// Why a file the scan found is not taken.
pub(crate) enum Skip {
    /// It changed (or was swapped for something else) while it was read: the next pass.
    Changed,
    /// It cannot be read: unknown, never a delete.
    Unreadable(String),
    /// It is never synced (too big, not a JSON object): the code and why.
    Refused(Code, String),
    /// Another app holds it locked (an exclusive lock, a share-deny open): it is mid-write, so
    /// it waits for a pass after the lock is let go - unknown meanwhile, never a delete.
    Locked,
}

/// One regular file of `dir`, as its `lstat` `st` found it: `Ok(None)` when it vanished.
#[allow(clippy::too_many_arguments)]
fn scan_file(
    dir: &beneath::Dir,
    name: &str,
    key: &str,
    st: &Stat,
    base: &BTreeMap<String, BaseEntry>,
    base_scanned_ns: u64,
    json_merge: &[String],
    max_file_bytes: u64,
) -> Result<Option<(LocalFile, bool)>, Skip> {
    if st.size > max_file_bytes {
        return Err(Skip::Refused(
            Code::TooLarge,
            format!(
                "{} bytes, over the {max_file_bytes} a sync takes (--max-file-mb)",
                st.size
            ),
        ));
    }
    let file_of = |hash: String, blob_size: u64, content: Content, at: &Stat| LocalFile {
        hash,
        size: at.size,
        mtime_ns: at.mtime_ns,
        blob_size,
        content,
        exec: at.executable(),
        ctime_ns: at.ctime_ns,
        ino: at.ino,
        dev: at.dev,
        link: None,
    };
    if json_merge.iter().any(|k| k == key) {
        let (bytes, at) = match read_checked(dir, name, st) {
            Ok(Some(read)) => read,
            Ok(None) => return Ok(None),
            Err(skip) => return Err(skip),
        };
        let blob = json_blob(&bytes).ok_or_else(|| {
            Skip::Refused(
                Code::Unreadable,
                String::from(
                    "not a JSON object, so its machine-local keys cannot be held back; not \
                     synced until it is one",
                ),
            )
        })?;
        let file = file_of(
            hash_bytes(&blob),
            blob.len() as u64,
            Content::JsonMerge,
            &at,
        );
        return Ok(Some((file, true)));
    }
    // The base's hash is kept for a file that is, for certain, the file it was hashed from: an
    // unknown identity reads the file again (its hash is not taken on a guess).
    let unchanged = base
        .get(key)
        .filter(|b| b.holds(st, base_scanned_ns) && b.exec == st.executable());
    if let Some(b) = unchanged {
        return Ok(Some((
            file_of(b.hash.clone(), st.size, Content::Raw, st),
            false,
        )));
    }
    match hash_checked(dir, name, st) {
        Ok(Some((hash, at))) => Ok(Some((file_of(hash, at.size, Content::Raw, &at), true))),
        Ok(None) => Ok(None),
        Err(skip) => Err(skip),
    }
}

/// Opens the file `name` of `dir` without following a link and checks it is the file `st`
/// describes; `Ok(None)` when it is gone.
pub(crate) fn open_checked(
    dir: &beneath::Dir,
    name: &str,
    st: &Stat,
) -> Result<Option<(fs::File, Stat)>, Skip> {
    match dir.open_read(name) {
        // Another file than the one listed is a change; a system that gives no identity leaves
        // nothing to tell by, and what is read is the file that was opened (its own fstat is
        // what the scan records, and the hash is of its bytes), so that goes on.
        Ok((file, at)) if !at.id().same(&st.id()).is_different() => {
            // An exclusive lock of another app's (flock, LockFileEx) means it is being written.
            // Where locks are advisory ours says so without waiting; where they are mandatory
            // (Windows) the read says so, and no lock of ours stands in the way of the other app's
            // writes while the file is read (AZ-W8): `beneath::held_by_another`.
            if beneath::held_by_another(&file) {
                return Err(Skip::Locked);
            }
            Ok(Some((file, at)))
        }
        Ok(_) | Err(BeneathError::ThroughLink(_)) => Err(Skip::Changed),
        Err(e) if e.is_not_found() => Ok(None),
        // Another app holds it open without sharing it (Windows' sharing and lock violations).
        Err(BeneathError::Io(io)) if beneath::is_held_open(&io) => Err(Skip::Locked),
        Err(e) => Err(Skip::Unreadable(format!("cannot be read ({e})"))),
    }
}

/// Why a read of an opened file failed: a range another app has locked (Windows' mandatory locks
/// answer the read, not the open) is "busy", the same as a lock the probe found; anything else
/// means the file cannot be read.
pub(crate) fn read_failed(e: &std::io::Error) -> Skip {
    if beneath::is_held_open(e) {
        Skip::Locked
    } else {
        Skip::Unreadable(format!("cannot be read ({e})"))
    }
}

/// After a read: the file's `fstat` must still be what it was when it was opened.
fn still_same(file: &fs::File, at: &Stat) -> Result<(), Skip> {
    match beneath::stat_of(file) {
        Ok(now)
            if now.size == at.size
                && now.mtime_ns == at.mtime_ns
                && now.ctime_ns == at.ctime_ns =>
        {
            Ok(())
        }
        _ => Err(Skip::Changed),
    }
}

/// The bytes of the file `name` of `dir` (the file `st` describes), read whole.
fn read_checked(
    dir: &beneath::Dir,
    name: &str,
    st: &Stat,
) -> Result<Option<(Vec<u8>, Stat)>, Skip> {
    let Some((mut file, at)) = open_checked(dir, name, st)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| read_failed(&e))?;
    still_same(&file, &at)?;
    Ok(Some((bytes, at)))
}

/// The BLAKE3 of the file `name` of `dir` (the file `st` describes), read in pieces.
fn hash_checked(dir: &beneath::Dir, name: &str, st: &Stat) -> Result<Option<(String, Stat)>, Skip> {
    let Some((mut file, at)) = open_checked(dir, name, st)? else {
        return Ok(None);
    };
    let mut hasher = Blake3Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| read_failed(&e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    still_same(&file, &at)?;
    Ok(Some((hex(&hasher.snapshot()), at)))
}

/// The `lstat` of the file of `key` under `root` now, reached without a link; `Ok(None)` when
/// nothing is there.
///
/// # Errors
///
/// When a folder of its path is a link or another disk, or cannot be read.
pub fn stat_now(root: &Path, key: &str) -> Result<Option<Stat>, BeneathError> {
    let tree = beneath::Root::open(root)?;
    // A look at a name the engine knows (an entry of a scan, a base entry): nothing is made for it.
    let on_disk = names::OnDisk::of_record(key)?;
    let (dir, name) = match tree.parent_of_existing(&on_disk) {
        Ok(found) => found,
        Err(e) if e.is_not_found() => return Ok(None),
        Err(e) => return Err(e),
    };
    match dir.lstat(name) {
        Ok(st) => Ok(Some(st)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// What the look of [`not_gone`] says of one folder, by the name the key spells it.
enum Folder {
    /// The folder is there under exactly that spelling: the names it lists.
    Names(BTreeSet<std::ffi::OsString>),
    /// No folder of that spelling is there (it was removed or renamed), or one of its parents
    /// is not.
    Gone,
    /// A folder of its path is a link or another disk, or cannot be read or opened.
    Unknown,
}

/// A folder the look cannot tell anything of.
static UNKNOWN: Folder = Folder::Unknown;

/// The listing of the folder `key` (`""`: the root), read once: a folder counts as there only when
/// its parent's listing holds its name exactly as the key spells it - a disk that folds case or
/// accents opens `Docs` for `docs`, and a folder renamed by its case is gone under the old spelling
/// (X-DELTA-SYNC4-29).
fn folder_listing<'m>(
    tree: &beneath::Root,
    folders: &'m mut BTreeMap<String, Folder>,
    key: &str,
) -> &'m Folder {
    if !folders.contains_key(key) {
        let found = if key.is_empty() {
            listed(tree.dir_existing(""))
        } else {
            let (parent, name) = beneath::split_key(key);
            match folder_listing(tree, folders, parent) {
                Folder::Gone => Folder::Gone,
                Folder::Unknown => Folder::Unknown,
                Folder::Names(names) if !names.contains(std::ffi::OsStr::new(name)) => Folder::Gone,
                Folder::Names(_) => listed(tree.dir_existing(key)),
            }
        };
        folders.insert(key.to_string(), found);
    }
    folders.get(key).unwrap_or(&UNKNOWN)
}

/// The names of the opened folder, or what stops the look.
fn listed(opened: Result<beneath::Dir, BeneathError>) -> Folder {
    match opened {
        Ok(dir) => match dir.names() {
            Ok(names) => Folder::Names(names.into_iter().collect()),
            Err(_) => Folder::Unknown,
        },
        Err(e) if e.is_not_found() => Folder::Gone,
        Err(_) => Folder::Unknown,
    }
}

/// Of the files `keys` (the plan deletes them on the drive because they are gone here), the ones
/// that are NOT known to be gone now: back (an app that unlinked a file and renames its new one in
/// later), or not to be told - a folder of the path is a link or another disk or cannot be read, or
/// the folder cannot be opened at all. A name nobody could look at is no delete (X-DELTA-EDGE-5).
/// Asked as the scan asked: of the listing of the folder, by the name as it is spelled - a disk that
/// takes `File.txt` for `file.txt` finds a file by the one name that is the other's rename, and a
/// delete of the old spelling stands - and so for every folder of the path, each found in its
/// parent's listing by the spelling the key has (X-DELTA-SYNC4-29: a folder renamed by its case is
/// gone under the old spelling, and its files' deletes stand beside the uploads under the new one).
/// One listing for all the keys of a folder.
#[must_use]
pub fn not_gone(root: &Path, keys: &[String]) -> BTreeSet<String> {
    let Ok(tree) = beneath::Root::open(root) else {
        return keys.iter().cloned().collect();
    };
    let mut folders: BTreeMap<String, Folder> = BTreeMap::new();
    let mut back = BTreeSet::new();
    for key in keys {
        let (folder, name) = beneath::split_key(key);
        let gone = match folder_listing(&tree, &mut folders, folder) {
            Folder::Names(names) => !names.contains(std::ffi::OsStr::new(name)),
            Folder::Gone => true,
            Folder::Unknown => false,
        };
        if !gone {
            back.insert(key.clone());
        }
    }
    back
}

/// Whether the file of `key` is still as the scan found it (`None`: still absent) - checked
/// right before a download replaces or a delete removes it, so an edit made during the sync is
/// never lost; it waits for the next run. A folder of its path that became a link or another
/// disk is never as scanned.
#[must_use]
pub fn still_as_scanned(root: &Path, key: &str, scanned: Option<&LocalFile>) -> bool {
    match (stat_now(root, key), scanned) {
        (Ok(None), None) => true,
        (Ok(Some(st)), Some(file)) => file.matches(&st),
        _ => false,
    }
}

/// The name a file here answers to when `key`'s own name is asked for but is not in its folder:
/// a disk that folds case or accents (macOS, Windows) finds `Notes.txt` for `notes.txt` and
/// `Café` written one way for `Café` written the other (NFC / NFD). Such a disk cannot hold both
/// files of the drive; `None` when nothing answers or the name itself is there.
#[must_use]
pub fn other_spelling(root: &Path, key: &str) -> Option<String> {
    let path = path_of(root, key);
    let wanted = path.file_name()?;
    let folder = path.parent()?;
    // Which entry is the file is the disk's identity of it (Windows' file index too: AZ-W6); a disk
    // that gives none leaves the size and the time. Nothing answers to the name: no other spelling.
    let here = beneath::Dir::open_following(folder).ok()?;
    let found_stat = here.lstat(wanted.to_str()?).ok()?;
    let mut other = None;
    for entry in fs::read_dir(folder).ok()?.flatten() {
        let name = entry.file_name();
        if name.as_os_str() == wanted {
            return None;
        }
        let is_it = other.is_none()
            && name
                .to_str()
                .and_then(|n| here.lstat(n).ok())
                .is_some_and(|st| same_entry(&found_stat, &st));
        if is_it {
            other = Some(name.to_string_lossy().into_owned());
        }
    }
    // Something answers to the name and no entry has it: another spelling (unnamed when this
    // platform cannot tell which entry it is).
    Some(other.unwrap_or_else(|| String::from("another spelling of the name")))
}

/// Whether `other` is the file `found` describes: the identity when both have one, else (a disk
/// that gives none) the size and the time.
pub(crate) fn same_entry(found: &Stat, other: &Stat) -> bool {
    match found.id().same(&other.id()) {
        beneath::Tri::Same => true,
        beneath::Tri::Different => false,
        beneath::Tri::Unknown => found.size == other.size && found.mtime_ns == other.mtime_ns,
    }
}

/// Whether a link at `key` holding `target` may sync as a link: it stays inside the synced folder by the
/// one rule for links ([`InnerLink`]), whatever other links the drive holds, and out of the folder's
/// bookkeeping, so the same link made on another device never points out of that device's folder. The names
/// it reaches are checked as a key's ([`azul_storage::key::check_path_key`]): none that this system
/// reads as a stream, a drive or a device.
///
/// A link of the user's own that leads out of the folder is not synced and no member of the drive knows it. The
/// one who makes a link here looks whether the way goes through such a one ([`way_leads_out`]).
#[must_use]
pub fn link_stays_inside(key: &str, target: &str) -> bool {
    // Windows reads a backslash as a slash, and the drive holds the link for every system.
    if target.contains('\\') || !Rel::parse(key).is_ok_and(|at| InnerLink::read(&at, target).is_ok()) {
        return false;
    }
    let mut chars = target.chars();
    if matches!((chars.next(), chars.next()), (Some(c), Some(':')) if c.is_ascii_alphabetic()) {
        return false;
    }
    // Read from the link's own folder.
    let mut parts: Vec<&str> = key.split('/').collect();
    parts.pop();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return false;
                }
            }
            name => parts.push(name),
        }
    }
    // The names it reaches are held to what a drive's keys are: the bookkeeping as the first name
    // and a version-control name at any depth, in any spelling a disk reads as theirs - a link to
    // `.GIT/hooks` is as much a way in as one to `.git/hooks` (X-DELTA-AZDRIVE-FILES-32).
    let reached = parts.join("/");
    if names::Protected::in_key(&reached).is_some() {
        return false;
    }
    parts.is_empty() || azul_storage::key::check_path_key(&reached).is_ok()
}

/// Whether the way of a link at `key` with the text `target` ends outside of the folder `root` on this disk, because it goes through
/// a link that the user made to another place. What is not there yet is taken by its name. `root` and the folder of `key`
/// are reached without a link.
#[must_use]
pub fn way_leads_out(root: &Path, key: &str, target: &str) -> bool {
    let Ok(top) = root.canonicalize() else {
        return true;
    };
    let steps = |text: &Path| -> Vec<PathBuf> { text.components().rev().map(|part| PathBuf::from(part.as_os_str())).collect() };
    let mut at = path_of(&top, beneath::split_key(key).0);
    let mut todo = steps(Path::new(target));
    let mut links_left = MOST_LINKS;
    while let Some(step) = todo.pop() {
        match step.components().next() {
            Some(Component::ParentDir) => {
                at.pop();
                continue;
            }
            Some(Component::CurDir) | None => continue,
            Some(Component::Normal(_) | Component::RootDir | Component::Prefix(_)) => at.push(&step),
        }
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let Ok(text) = fs::read_link(&at) else {
                    return true;
                };
                if links_left == 0 {
                    return true;
                }
                links_left -= 1;
                at.pop();
                todo.extend(steps(&text));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            // Nobody knows where it leads.
            Err(_) => return true,
        }
    }
    !at.starts_with(&top)
}

/// Takes the links out of `scan`'s files, for a drive that keeps no links: each is skipped and
/// listed, never followed, as every link was before links were synced.
pub fn skip_links(scan: &mut Scan) {
    let links: Vec<String> = scan
        .files
        .iter()
        .filter(|(_, file)| file.link.is_some())
        .map(|(key, _)| key.clone())
        .collect();
    for key in links {
        let Some(file) = scan.files.remove(&key) else {
            continue;
        };
        let target = file.link.unwrap_or_default();
        scan.refuse(
            Code::SymlinkSkipped,
            &key,
            "a symbolic link (never followed)",
            format!("a link to {target:?} is never followed"),
        );
        scan.links.insert(key, target);
    }
    let told = scan.told.clone();
    told.close(&mut scan.problems);
}

/// Removes the folders of `key` under `root` that a delete left empty, up to (not including)
/// `root`; never through a link.
pub fn prune_empty_parents(root: &Path, key: &str) {
    let Ok(tree) = beneath::Root::open(root) else {
        return;
    };
    let mut folder = beneath::split_key(key).0;
    while !folder.is_empty() {
        // The folders of a file that was here (its key is a record of the engine's): walked to,
        // never made.
        let Ok(on_disk) = names::OnDisk::of_record(folder) else {
            break;
        };
        let Ok((dir, name)) = tree.parent_of_existing(&on_disk) else {
            break;
        };
        // rmdir only removes an empty folder; anything in it stops the walk.
        if dir.rmdir(name).is_err() {
            break;
        }
        folder = beneath::split_key(folder).0;
    }
}

/// The base entry of a file as it is on disk now (after a download wrote it): `hash` and the
/// file's size, times and inode.
#[must_use]
pub fn entry_now(root: &Path, key: &str, hash: &str) -> Option<BaseEntry> {
    let st = stat_now(root, key).ok()??;
    let link = st.kind == Kind::Link;
    (st.kind == Kind::File || link).then(|| BaseEntry {
        hash: hash.to_string(),
        size: st.size,
        mtime_ns: st.mtime_ns,
        cloud_only: false,
        exec: !link && st.executable(),
        ctime_ns: st.ctime_ns,
        ino: st.ino,
        dev: st.dev,
        link,
        left_out: false,
    })
}
