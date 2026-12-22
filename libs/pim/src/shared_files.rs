//! Files in a folder other devices write into too (a synced drive folder, a second computer on one
//! share): how an app notices what changed outside, and how it saves without writing over it.
//!
//! An app keeps [`Known`]: every file as it last read or wrote it. A save ([`save`]) looks at the file
//! first. Unchanged since: the new bytes go in. Changed: the app's [`MergeFn`] makes one file of the app's
//! version, the other one, and the BASE both were made from. The files say themselves what they were made
//! from ([`crate::lineage`]), so the base is right also for a file a sync tool put back, moved or kept as a
//! copy; the versions a device saw in this run are kept for it ([`Past`]). The write holds only for the
//! version that was looked at ([`Precondition`]), so a change that lands between the look and the write
//! starts the save over. A file that was changed outside is not deleted either. [`scan`] finds what changed
//! since, for the app to take into its window ([`Known::take`]).
//!
//! A sync tool's copy of a file ([`is_copy_name`]) is deleted only once the file itself says that it was
//! made from it ([`Known::finished_copies`]).
//!
//! A file that cannot be read (a sync tool is still writing it) is waited for. Only when its bytes stay
//! the same for [`PATIENCE`] is it put aside under a name of its own, and the app's version saved.
//!
//! Everything but [`Known`] blocks: the apps call it on an azul `Thread`. One batch or one scan at a
//! time: an app does not scan while a batch is on its way, nor the other way round.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use azul_storage::{
    ops, sigv4::sha256_hex, time::now_unix, BatchDelete, Drive, DriveError, ListRequest, ObjectInfo,
    Precondition,
};

use crate::{
    lineage::{self, Chain, Line, Relation, Version},
    write_queue::{Write, WriteQueue},
};

/// How often a save starts over because the file changed under it.
const ROUNDS: usize = 16;
/// How often and how long one save waits for a file that is still being written.
const LOOKS: usize = 4;
const LOOK_WAIT: Duration = Duration::from_millis(100);
/// A file that holds the same unreadable bytes for so long is damaged, not on its way.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// A file written this close to the look may change again without a new date (dates are in seconds).
const FRESH_SECS: u64 = 3;
/// The most versions, and bytes of them, a device keeps for the bases of later merges.
const PAST_VERSIONS: usize = 4096;
const PAST_BYTES: usize = 16 * 1024 * 1024;

/// What two versions of a file become.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Merged {
    /// One file that holds both.
    One(Vec<u8>),
    /// A field was changed on both sides: this file, and the version that lost as a file of its own.
    Two {
        bytes: Vec<u8>,
        other_key: String,
        other: Vec<u8>,
    },
    /// The other version cannot be read (half written, damaged).
    Unreadable,
    /// The other version must not be written over (a newer app's file); why.
    Refused(String),
}

/// Merges the versions of the file `key`: `(key, base, mine, theirs)`. Without a base neither side is
/// known to be older. Pure, so that two devices that merge the same versions write the same file.
pub type MergeFn = fn(&str, Option<&[u8]>, &[u8], &[u8]) -> Merged;

/// What a listing says of a file: enough to see that it was written again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stamp {
    size: u64,
    modified: Option<u64>,
    etag: Option<String>,
    /// It was written just before the look: the next scan reads it again whatever the date says.
    fresh: bool,
}

impl Stamp {
    fn of(info: &ObjectInfo, now: u64) -> Stamp {
        Stamp {
            size: info.size,
            modified: info.modified,
            etag: info.etag.clone(),
            fresh: info.etag.is_none() && info.modified.is_none_or(|at| at.saturating_add(FRESH_SECS) >= now),
        }
    }

    /// Whether the listing `now` is the version of this stamp for sure.
    fn is_still(&self, now: &ObjectInfo) -> bool {
        !self.fresh && self.size == now.size && self.modified == now.modified && (self.etag.is_none() || self.etag == now.etag)
    }
}

/// A file as the app last read or wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    bytes: Vec<u8>,
    stamp: Stamp,
    version: Version,
}

impl Seen {
    fn new(bytes: Vec<u8>, stamp: Stamp) -> Seen {
        let version = lineage::version_of(&bytes);
        Seen { bytes, stamp, version }
    }
}

/// The files of a folder as the app last read or wrote them, by key.
type Files = BTreeMap<String, Seen>;

/// The versions a device saw in this run and that are no file any more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Past {
    versions: VecDeque<(Version, Vec<u8>)>,
    size: usize,
}

impl Past {
    fn push(&mut self, version: Version, bytes: Vec<u8>) {
        self.size += bytes.len();
        self.versions.push_back((version, bytes));
        while self.versions.len() > PAST_VERSIONS || self.size > PAST_BYTES {
            let Some((_, old)) = self.versions.pop_front() else {
                return;
            };
            self.size -= old.len();
        }
    }

    /// The newest version that fits, of these and of the files `seen`.
    fn newest<'a>(&'a self, seen: &'a Files, fits: impl Fn(&Version) -> bool) -> Option<&'a [u8]> {
        self.versions
            .iter()
            .map(|(version, bytes)| (version, bytes))
            .chain(seen.values().map(|file| (&file.version, &file.bytes)))
            .filter(|(v, _)| fits(v))
            .max_by_key(|(v, _)| (v.at(), &v.id))
            .map(|(_, bytes)| bytes.as_slice())
    }

    /// The newest version both were made from.
    fn common<'a>(&'a self, seen: &'a Files, x: &Version, y: &Version) -> Option<&'a [u8]> {
        self.newest(seen, |v| v.is_named_by(x) && v.is_named_by(y))
            .or_else(|| self.newest(seen, |v| v.is_before(x) && v.is_before(y)))
    }

    /// The newest version `v` was made from.
    fn before<'a>(&'a self, seen: &'a Files, v: &Version) -> Option<&'a [u8]> {
        self.newest(seen, |past| past.is_before(v))
    }
}

/// What a version is merged against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Against {
    /// Nothing: the app's version was made from it.
    Nothing,
    /// The version both were made from; `None`: nobody has it any more.
    Base(Option<Vec<u8>>),
}

/// Whether the version `known` gives way to `theirs` although nothing says that that one was made from it:
/// one of the two has no line. What is made of both does not name `known` then, so that a sync tool's copy of
/// it that arrives later is merged and not deleted. `aside`: as in [`against`].
fn gives_way(theirs: &Version, known: &Version, aside: bool) -> bool {
    !aside
        && match lineage::relate(theirs, known) {
            Relation::Unsaid => true,
            Relation::Beside => !known.says,
            Relation::Same | Relation::Newer | Relation::Older => false,
        }
}

/// What `theirs` is merged against in an app that knows `known`; `past` and `seen` hold the other versions it
/// has. `aside`: a sync tool keeps `known` as a copy, so whatever has its place was not made from it.
fn against(theirs: &Version, known: Option<(&Version, &[u8])>, past: &Past, seen: &Files, aside: bool) -> Against {
    let Some((version, bytes)) = known else {
        return Against::Base(None);
    };
    Against::Base(match lineage::relate(theirs, version) {
        Relation::Older => return Against::Nothing,
        // The known version has no line, so none can name it (an app that reads a task and writes it later):
        // what is there was made from it, as far as anybody knows.
        Relation::Beside if !version.says && !aside => Some(bytes.to_vec()),
        Relation::Beside => past.common(seen, theirs, version).map(<[u8]>::to_vec),
        Relation::Unsaid if aside => past.before(seen, version).map(<[u8]>::to_vec),
        Relation::Same | Relation::Newer | Relation::Unsaid => Some(bytes.to_vec()),
    })
}

/// What a write replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Base {
    /// A file nobody merges (an export, an attachment): written as it is.
    Untracked,
    /// The app knows of no file there.
    Absent,
    /// The file as the app last saw it.
    Bytes(Vec<u8>),
}

/// A write with what [`save`] checks before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub write: Write,
    pub base: Base,
    /// A delete that goes only once the write of this key landed (a file that moved).
    after: Option<String>,
    /// That write is not in this batch: it failed before, or came after. The delete waits.
    waits: bool,
    /// The unreadable bytes that are there for good: they are put aside.
    damaged: Option<Vec<u8>>,
    /// The file this one's record had before it moved here.
    moved_from: Option<Vec<u8>>,
    /// The versions that were merged into this one in the window.
    also: Line,
    /// What this window wrote of the file last.
    chain: Chain,
    /// A sync tool keeps the base as a copy.
    aside: bool,
    /// Other files are known in the folder: an empty one is a disk that is not there.
    company: bool,
    past: Arc<Past>,
}

impl Checked {
    /// A write of an app that keeps no [`Known`]: `base` is the file as it read it.
    #[must_use]
    pub fn alone(write: Write, base: Base) -> Checked {
        Checked {
            write,
            base,
            after: None,
            waits: false,
            damaged: None,
            moved_from: None,
            also: Line::default(),
            chain: Chain::default(),
            aside: false,
            company: false,
            past: Arc::default(),
        }
    }
}

/// What became of a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub key: String,
    /// The bytes of the write (`None`: a delete).
    pub sent: Option<Vec<u8>>,
    /// The file now (`None`: it is gone).
    pub now: Option<Vec<u8>>,
    /// It is not what was sent: another version was merged in, or was kept from the delete.
    pub other: bool,
    stamp: Stamp,
    tracked: bool,
    /// The app knew a file, and it was gone: the write made it again.
    made_again: bool,
    /// What this window has written of the file now, when it wrote.
    chain: Option<Chain>,
}

/// What a batch did.
#[derive(Debug, Clone, Default)]
pub struct Saved {
    pub landed: Vec<Landed>,
    /// The writes that did not land, with why.
    pub failed: Vec<(Write, String)>,
    /// The unreadable files that were waited for, by key.
    unsettled: Vec<(String, Vec<u8>)>,
    /// The files put beside the ones they lost to, or put aside.
    pub copies: Vec<String>,
}

/// A file whose text is not the one the app knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    /// The version the app's own one is merged against; `None`: unknown.
    pub base: Option<Vec<u8>>,
    /// The file now; `None`: it is gone.
    pub now: Option<Vec<u8>>,
    /// The app's version was made from it (an old file that was put back, a copy that is merged
    /// already): it has nothing to add, and the app's version is written again.
    pub old: bool,
    /// The file is a sync tool's copy of this one.
    pub copy_of: Option<String>,
}

/// What a file is to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    File,
    /// A sync tool's copy of the file with this key.
    CopyOf(String),
    /// It does not read (half written, damaged, a newer app's).
    Unreadable,
}

/// A file a scan read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub key: String,
    pub bytes: Vec<u8>,
    stamp: Stamp,
}

/// What a folder holds that the app does not know yet.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    /// The files that are new or were written since.
    pub files: Vec<Found>,
    /// The known files that are not there.
    pub gone: Vec<String>,
    /// The files the app does not read (attachments): key and size.
    pub others: Vec<(String, u64)>,
    /// The files that could not be read, with why.
    pub errors: Vec<(String, String)>,
}

impl Scan {
    /// Nothing changed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.gone.is_empty() && self.errors.is_empty()
    }
}

/// Every file of the app as it last read or wrote it.
#[derive(Debug, Clone, Default)]
pub struct Known {
    seen: Files,
    past: Arc<Past>,
    /// A delete that waits for the write of another key.
    after: HashMap<String, String>,
    /// Unreadable files: their bytes and when a save found them so first.
    stuck: HashMap<String, (Vec<u8>, Instant)>,
    /// Files the last scan did not find: gone when the next one does not find them either (a sync
    /// tool that replaces a file takes it away for a moment).
    missing: BTreeSet<String>,
    /// The files that were deleted elsewhere, as they were: what a version of the record that turns
    /// up under another name was made from.
    former: BTreeMap<String, Vec<u8>>,
    /// A sync tool's copies, and the file each is a copy of.
    copies: BTreeMap<String, String>,
    /// Versions that were merged in the window and that the next write of a file has to name.
    also: HashMap<String, Line>,
    /// What this window wrote of each file last.
    chains: HashMap<String, Chain>,
    /// The versions of copies that a write was queued for, so that their files name them: once each.
    named: BTreeSet<String>,
    /// The files the last scan could not read, and the ones the last scan or batch found for the first time.
    unread: Vec<String>,
    new: BTreeSet<String>,
    /// The files the last scan found again after they were deleted elsewhere.
    back: BTreeSet<String>,
}

/// The most steps of a file that moved again and again before its first move was written.
const MOVES: usize = 16;

impl Known {
    #[must_use]
    pub fn new() -> Known {
        Known::default()
    }

    /// The file `key` was read as `bytes` some other way than by a scan; the next scan reads it again.
    pub fn saw(&mut self, key: &str, bytes: Vec<u8>) {
        let stamp = Stamp {
            fresh: true,
            ..Stamp::default()
        };
        self.replace(key, Some(Seen::new(bytes, stamp)));
    }

    /// The file `key` is `new` now; what it was is a past version.
    fn replace(&mut self, key: &str, new: Option<Seen>) {
        let old = match new {
            Some(new) => self.seen.insert(key.to_string(), new),
            None => self.seen.remove(key),
        };
        if let Some(old) = old {
            if self.seen.get(key).is_none_or(|now| now.version != old.version) {
                Arc::make_mut(&mut self.past).push(old.version, old.bytes);
            }
        }
    }

    /// The file `key` as the app last saw it.
    #[must_use]
    pub fn bytes(&self, key: &str) -> Option<&[u8]> {
        self.seen.get(key).map(|s| s.bytes.as_slice())
    }

    /// Whether the file `key`, as the app last saw it, holds `text` (without its lineage).
    #[must_use]
    pub fn holds(&self, key: &str, text: &[u8]) -> bool {
        self.seen.get(key).is_some_and(|s| lineage::version_of(text).text == s.version.text)
    }

    /// The known keys, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.seen.keys().map(String::as_str)
    }

    /// The file `key` as it was before it was deleted elsewhere.
    #[must_use]
    pub fn former(&self, key: &str) -> Option<&[u8]> {
        self.former.get(key).map(Vec::as_slice)
    }

    /// The keys of the files that were deleted elsewhere.
    pub fn former_keys(&self) -> impl Iterator<Item = &str> {
        self.former.keys().map(String::as_str)
    }

    /// The last scan did not find the file `key`.
    #[must_use]
    pub fn is_missing(&self, key: &str) -> bool {
        self.missing.contains(key)
    }

    /// The files the last scan could not read.
    #[must_use]
    pub fn unread(&self) -> &[String] {
        &self.unread
    }

    /// What a scan compares with.
    #[must_use]
    pub fn stamps(&self) -> HashMap<String, Stamp> {
        self.seen.iter().map(|(k, s)| (k.clone(), s.stamp.clone())).collect()
    }

    /// The delete of `old` waits until the write of `new` landed.
    pub fn delete_after(&mut self, old: String, new: String) {
        self.after.insert(old, new);
    }

    /// The delete of `old` waits for nothing.
    pub fn delete_at_once(&mut self, old: &str) {
        self.after.remove(old);
    }

    /// What the version `theirs` of a record is merged against, when the app's own one was last the file
    /// `known` (its file in another list).
    #[must_use]
    pub fn against(&self, theirs: &[u8], known: &[u8]) -> Against {
        let version = lineage::version_of(known);
        against(&lineage::version_of(theirs), Some((&version, known)), &self.past, &self.seen, false)
    }

    /// Whether the file `main` says that it was made from the file `other`.
    #[must_use]
    pub fn is_made_from(&self, main: &str, other: &str) -> bool {
        let version = |key: &str| self.seen.get(key).map(|s| &s.version);
        matches!((version(main), version(other)), (Some(main), Some(other)) if other.is_before(main))
    }

    /// What a sync tool's copy is merged against, when the app's own version is `main`.
    fn against_copy(&self, copy: &Version, main: &Version, bytes: &[u8]) -> Against {
        match lineage::relate(copy, main) {
            Relation::Same | Relation::Older => Against::Nothing,
            _ if copy.is_held_by(main) => Against::Nothing,
            // It does not say what it was made from, and it lost its place: from what is unknown.
            Relation::Unsaid => Against::Base(None),
            Relation::Newer | Relation::Beside => against(copy, Some((main, bytes)), &self.past, &self.seen, true),
        }
    }

    /// The copy `key` is one of a file that is somewhere else now, under `main`: what it is merged against.
    pub fn follow(&mut self, key: &str, main: &str) -> Against {
        let Some(own) = self.seen.get(main) else {
            return Against::Base(None);
        };
        let Some(copy) = self.seen.get(key) else {
            return Against::Base(None);
        };
        let base = self.against_copy(&copy.version, &own.version, &own.bytes);
        self.copies.insert(key.to_string(), main.to_string());
        base
    }

    /// The copies whose file is not there: each with the key that file had.
    #[must_use]
    pub fn lone_copies(&self) -> Vec<(String, String)> {
        let lone = |main: &String| !self.seen.contains_key(main) || self.missing.contains(main);
        self.copies.iter().filter(|(_, main)| lone(main)).map(|(copy, main)| (copy.clone(), main.clone())).collect()
    }

    /// The version `bytes` was merged into the record of the file `key` in the window: its next write
    /// says so.
    pub fn merged_in(&mut self, key: &str, bytes: &[u8]) {
        self.name(key, &lineage::version_of(bytes).line);
    }

    fn name(&mut self, key: &str, line: &Line) {
        let also = self.also.entry(key.to_string()).or_default();
        *also = also.join(line);
    }

    /// The file `key` was read for the first time by the last scan or batch: nothing was known of it before.
    #[must_use]
    pub fn is_new(&self, key: &str) -> bool {
        self.new.contains(key)
    }

    /// The last look found the file `key`, which it had not found before: it is new, or was deleted elsewhere
    /// and is back.
    #[must_use]
    pub fn turned_up(&self, key: &str) -> bool {
        self.new.contains(key) || self.back.contains(key)
    }

    /// The copies of the file `key` that hold nothing but what it holds, for whoever deletes it: a copy that is
    /// left says that somebody else may still write the file, which would come back.
    #[must_use]
    pub fn held_copies(&self, key: &str) -> Vec<String> {
        let Some(file) = self.seen.get(key) else {
            return Vec::new();
        };
        let held = |copy: &Seen| copy.version.text == file.version.text || copy.version.is_held_by(&file.version);
        self.copies
            .iter()
            .filter(|(copy, main)| *main == key && self.seen.get(*copy).is_some_and(held))
            .map(|(copy, _)| copy.clone())
            .collect()
    }

    /// A sync tool's copy of the file `key` is there.
    #[must_use]
    pub fn has_copy(&self, key: &str) -> bool {
        self.copies.iter().any(|(copy, main)| main == key && self.seen.contains_key(copy) && !self.is_missing(copy))
    }

    /// The copies that can go: the file each is a copy of is there and says that it was made from it.
    #[must_use]
    pub fn finished_copies(&self) -> Vec<String> {
        self.copies
            .iter()
            .filter(|(copy, main)| {
                !self.is_missing(copy)
                    && !self.is_missing(main)
                    && match (self.seen.get(*copy), self.seen.get(*main)) {
                        (Some(copy), Some(main)) => copy.version.is_held_by(&main.version),
                        _ => false,
                    }
            })
            .map(|(copy, _)| copy.clone())
            .collect()
    }

    /// The files that hold a copy without saying so (two devices merged the same versions, or the tool put
    /// a version in place that has the same text): each has to be written once more, as the app shows it,
    /// and the copy can go then. Every version of a copy is handed out once. `ours` says which files the
    /// caller writes.
    pub fn silent(&mut self, ours: impl Fn(&str) -> bool) -> Vec<String> {
        let mut out = Vec::new();
        for (copy, main) in &self.copies {
            let (Some(theirs), Some(own)) = (self.seen.get(copy), self.seen.get(main)) else {
                continue;
            };
            let there = !self.missing.contains(copy) && !self.missing.contains(main);
            // The same version: the other one, for which the tool made the copy, may still come.
            let open = theirs.version.id != own.version.id && !theirs.version.is_held_by(&own.version);
            let in_window = theirs.version.text == own.version.text
                || self.also.get(main).is_some_and(|line| line.holds(&theirs.version.line));
            if there && open && in_window && !self.named.contains(&theirs.version.id) && ours(main) {
                out.push((theirs.version.clone(), main.clone()));
            }
        }
        for (version, main) in &out {
            self.name(main, &version.line);
            self.named.insert(version.id.clone());
        }
        let mut files: Vec<String> = out.into_iter().map(|(_, main)| main).collect();
        files.sort();
        files.dedup();
        files
    }

    /// The copies of `key` that hold the text of `version`: the tool put that version aside.
    fn aside(&self, key: &str, version: &Version) -> Vec<Version> {
        self.copies
            .iter()
            .filter(|(_, main)| *main == key)
            .filter_map(|(copy, _)| self.seen.get(copy))
            .filter(|copy| copy.version.text == version.text)
            .map(|copy| copy.version.clone())
            .collect()
    }

    /// Whether the file `old` moved to `new`, in however many steps.
    fn leads_to(&self, old: &str, new: &str) -> bool {
        let mut at = old;
        for _ in 0..MOVES {
            match self.after.get(at) {
                Some(next) if next == new => return true,
                Some(next) => at = next,
                None => return false,
            }
        }
        false
    }

    /// `batch`, just taken from `queue`, with what each write replaces; `tracked` says which keys are
    /// merged.
    #[must_use]
    pub fn checked(&self, batch: Vec<Write>, queue: &WriteQueue, tracked: fn(&str) -> bool) -> Vec<Checked> {
        let puts: BTreeSet<String> = batch
            .iter()
            .filter(|w| matches!(w, Write::Put { .. }))
            .map(|w| w.key().to_string())
            .collect();
        let waiting = |key: &str| matches!(queue.waiting(key), Some(Write::Put { .. }));
        // The write a delete follows: a file that moved twice before its first move was written is only
        // at its last place.
        let last = |old: &String| {
            let mut first = self.after.get(old)?;
            for _ in 0..MOVES {
                if puts.contains(first) || waiting(first) {
                    break;
                }
                match self.after.get(first) {
                    Some(next) if next != old => first = next,
                    _ => break,
                }
            }
            Some(first.clone())
        };
        batch
            .into_iter()
            .map(|write| {
                let key = write.key().to_string();
                let seen = self.seen.get(&key);
                let base = match (tracked(&key), seen) {
                    (false, _) => Base::Untracked,
                    (true, None) => Base::Absent,
                    (true, Some(seen)) => Base::Bytes(seen.bytes.clone()),
                };
                let mut also = self.also.get(&key).cloned().unwrap_or_default();
                let mut moved_from = None;
                let mut after = None;
                match &write {
                    Write::Delete { key } => after = last(key),
                    Write::Put { .. } => {
                        for old in self.after.keys().filter(|old| **old != key && self.leads_to(old, &key)) {
                            if let Some(source) = self.seen.get(old) {
                                also = also.join(&source.version.line);
                                moved_from = Some(source.bytes.clone());
                            }
                        }
                    }
                }
                let damaged = self
                    .stuck
                    .get(&key)
                    .filter(|(_, since)| since.elapsed() >= PATIENCE)
                    .map(|(bytes, _)| bytes.clone());
                let folder = folder_of(&key).unwrap_or_default().to_string();
                Checked {
                    // The content of the deleted file is on the drive nowhere else until then.
                    waits: after.as_deref().is_some_and(|first| !puts.contains(first) && waiting(first)),
                    aside: seen.is_some_and(|s| !self.aside(&key, &s.version).is_empty()),
                    company: !folder.is_empty()
                        && self
                            .seen
                            .range(folder.clone()..)
                            .take_while(|(k, _)| k.starts_with(&folder))
                            .any(|(k, _)| *k != key && !self.is_missing(k)),
                    write,
                    base,
                    after,
                    damaged,
                    moved_from,
                    also,
                    chain: self.chains.get(&key).cloned().unwrap_or_default(),
                    past: Arc::clone(&self.past),
                }
            })
            .collect()
    }

    /// Takes in what a batch did; the changes are the files that are not as the app sent them.
    pub fn landed(&mut self, saved: &Saved, kind: impl Fn(&str, &[u8]) -> Kind) -> Vec<Change> {
        let mut out = Vec::new();
        self.new.clear();
        self.back.clear();
        for l in &saved.landed {
            if !l.tracked {
                continue;
            }
            if l.sent.is_none() && l.now.is_some() && !self.seen.contains_key(&l.key) {
                // Kept from its delete, and read for the first time.
                self.new.insert(l.key.clone());
            }
            self.after.remove(&l.key);
            self.stuck.remove(&l.key);
            self.missing.remove(&l.key);
            if l.sent.is_some() {
                self.also.remove(&l.key);
            }
            if let Some(chain) = &l.chain {
                self.chains.insert(l.key.clone(), chain.clone());
            }
            let known = l.now.as_ref().is_none_or(|bytes| kind(&l.key, bytes) != Kind::Unreadable);
            if l.other && known {
                let base = match (&l.sent, &l.now) {
                    (Some(sent), _) => Against::Base(Some(sent.clone())),
                    // Kept from its delete.
                    (None, Some(now)) => {
                        let seen = self.seen.get(&l.key).map(|s| (&s.version, s.bytes.as_slice()));
                        against(&lineage::version_of(now), seen, &self.past, &self.seen, false)
                    }
                    (None, None) => Against::Base(None),
                };
                out.push(Change {
                    key: l.key.clone(),
                    old: base == Against::Nothing,
                    base: match base {
                        Against::Base(base) => base,
                        Against::Nothing => None,
                    },
                    now: l.now.clone(),
                    copy_of: self.copies.get(&l.key).cloned(),
                });
            }
            if l.made_again {
                if let Some(seen) = self.seen.get(&l.key) {
                    self.former.insert(l.key.clone(), seen.bytes.clone());
                }
            }
            // What the app cannot read is not known to it: the next write meets it as a stranger's.
            let new = l.now.as_ref().filter(|_| known).map(|bytes| Seen::new(bytes.clone(), l.stamp.clone()));
            if new.is_none() {
                self.copies.remove(&l.key);
            }
            self.replace(&l.key, new);
        }
        for (write, _) in &saved.failed {
            // It may be on the disk all the same: its event is never given to another text.
            self.chains.remove(write.key());
        }
        for (key, bytes) in &saved.unsettled {
            let entry = self.stuck.entry(key.clone()).or_insert_with(|| (bytes.clone(), Instant::now()));
            if entry.0 != *bytes {
                *entry = (bytes.clone(), Instant::now());
            }
        }
        out
    }

    /// Takes in a scan: the files whose text changed, then a sync tool's copies, then the files that are
    /// gone for good. `kind` says what a file is to the app: one it cannot read is not known, so that a
    /// save still sees it.
    pub fn take(&mut self, scan: Scan, kind: impl Fn(&str, &[u8]) -> Kind) -> Vec<Change> {
        let mut out = Vec::new();
        self.unread.clear();
        self.new.clear();
        self.back.clear();
        let mut files = Vec::new();
        let mut copies = Vec::new();
        for file in scan.files {
            self.missing.remove(&file.key);
            match kind(&file.key, &file.bytes) {
                Kind::Unreadable => {
                    self.unread.push(file.key);
                    continue;
                }
                Kind::File => files.push(file),
                // Into the books first: a copy tells what the file in its place was not made from.
                Kind::CopyOf(main) => {
                    self.stuck.remove(&file.key);
                    let new = Seen::new(file.bytes, file.stamp);
                    if self.seen.get(&file.key).is_none_or(|old| old.version != new.version) {
                        copies.push((file.key.clone(), main.clone()));
                    }
                    self.copies.insert(file.key.clone(), main);
                    self.seen.insert(file.key, new);
                }
            }
        }
        for Found { key, bytes, stamp } in files {
            self.stuck.remove(&key);
            let new = Seen::new(bytes, stamp);
            let Some(before) = self.seen.get(&key).cloned() else {
                // Back after it was deleted elsewhere: the app's version was made from the one before.
                let base = match self.former.remove(&key) {
                    Some(former) => {
                        self.back.insert(key.clone());
                        self.against(&new.bytes, &former)
                    }
                    None => {
                        self.new.insert(key.clone());
                        Against::Base(None)
                    }
                };
                out.push(Change {
                    key: key.clone(),
                    old: base == Against::Nothing,
                    base: match base {
                        Against::Base(base) => base,
                        Against::Nothing => None,
                    },
                    now: Some(new.bytes.clone()),
                    copy_of: None,
                });
                self.replace(&key, Some(new));
                continue;
            };
            if before.version.text != new.version.text {
                let aside = self.aside(&key, &before.version);
                let base = against(
                    &new.version,
                    Some((&before.version, &before.bytes)),
                    &self.past,
                    &self.seen,
                    !aside.is_empty(),
                );
                for copy in &aside {
                    self.name(&key, &copy.line);
                }
                out.push(Change {
                    key: key.clone(),
                    old: base == Against::Nothing,
                    base: match base {
                        Against::Base(base) => base,
                        Against::Nothing => None,
                    },
                    now: Some(new.bytes.clone()),
                    copy_of: None,
                });
            }
            // What the app shows was made from the version before too.
            let gives_way = gives_way(&new.version, &before.version, !self.aside(&key, &before.version).is_empty());
            if !gives_way && !before.version.is_before(&new.version) && before.version.id != new.version.id {
                self.name(&key, &before.version.line);
            }
            self.replace(&key, Some(new));
        }
        for (key, main) in copies {
            let Some(copy) = self.seen.get(&key) else {
                continue;
            };
            let base = match self.seen.get(&main) {
                None => Against::Base(None),
                Some(main) => self.against_copy(&copy.version, &main.version, &main.bytes),
            };
            out.push(Change {
                key,
                old: base == Against::Nothing,
                base: match base {
                    Against::Base(base) => base,
                    Against::Nothing => None,
                },
                now: Some(copy.bytes.clone()),
                copy_of: Some(main),
            });
        }
        let missing: BTreeSet<String> = scan.gone.into_iter().collect();
        for key in &missing {
            if !self.missing.contains(key) {
                continue;
            }
            out.extend(self.forget(key));
        }
        self.missing = missing.into_iter().filter(|key| self.seen.contains_key(key)).collect();
        out
    }

    /// The file `key` is gone for good; what that means for the app (nothing for a sync tool's copy).
    fn forget(&mut self, key: &str) -> Option<Change> {
        let bytes = self.bytes(key)?.to_vec();
        self.replace(key, None);
        if self.copies.remove(key).is_some() {
            return None;
        }
        self.former.insert(key.to_string(), bytes.clone());
        Some(Change {
            key: key.to_string(),
            base: Some(bytes),
            now: None,
            old: false,
            copy_of: None,
        })
    }

    /// This program deleted the files `keys` itself, past the queue (the undo of an import): they are gone at once. A scan could not say
    /// so when the folder is empty now: it takes that for a disk that is not there, and every save after it is refused.
    pub fn removed(&mut self, keys: &[String]) -> Vec<Change> {
        keys.iter()
            .filter_map(|key| {
                self.missing.remove(key);
                self.forget(key)
            })
            .collect()
    }

    /// A file was not there at the last look: another scan says whether it is gone.
    #[must_use]
    pub fn look_again(&self) -> bool {
        !self.missing.is_empty()
    }
}

/// The folder at the top of `key`, with its slash.
fn folder_of(key: &str) -> Option<&str> {
    key.find('/').map(|at| &key[..=at])
}

/// Reads every file under `prefixes` that is not as `seen` says; `reads` says which files the app
/// reads, the others are only listed.
///
/// # Errors
///
/// The folder cannot be listed, or it is empty where files were (a disk that is not there): nothing is
/// taken for deleted then.
pub fn scan(
    drive: &dyn Drive,
    prefixes: &[&str],
    reads: fn(&str) -> bool,
    seen: &HashMap<String, Stamp>,
) -> Result<Scan, String> {
    let mut out = Scan::default();
    let mut there: BTreeSet<String> = BTreeSet::new();
    let mut any = false;
    for prefix in prefixes {
        for info in ops::list_all(drive, prefix).map_err(|e| e.to_string())? {
            any = true;
            if !reads(&info.key) {
                out.others.push((info.key, info.size));
                continue;
            }
            there.insert(info.key.clone());
            if seen.get(&info.key).is_some_and(|stamp| stamp.is_still(&info)) {
                continue;
            }
            // The stamp is the listing's, from before the read: a file written meanwhile differs again.
            let stamp = Stamp::of(&info, now_unix());
            match drive.get(&info.key) {
                Ok(bytes) => out.files.push(Found {
                    key: info.key,
                    bytes,
                    stamp,
                }),
                Err(DriveError::NotFound { .. }) => {
                    there.remove(&info.key);
                }
                Err(e) => out.errors.push((info.key, e.to_string())),
            }
        }
    }
    if !any && !seen.is_empty() {
        return Err(String::from(AWAY));
    }
    let listed = |key: &str| prefixes.iter().any(|p| key.starts_with(p));
    out.gone = seen.keys().filter(|key| listed(key) && !there.contains(*key)).cloned().collect();
    out.gone.sort();
    Ok(out)
}

/// What a write says when its folder is a disk that is not there.
const AWAY: &str = "the folder is empty or not there";

/// What a write did.
struct Done {
    now: Option<Vec<u8>>,
    other: bool,
    made_again: bool,
    /// What this window wrote, when it did.
    chain: Option<Chain>,
}

/// Why a write did not land.
enum Stop {
    Failed(String),
    /// The file's bytes, which are no version of it.
    Unsettled(Vec<u8>),
}

impl From<DriveError> for Stop {
    fn from(e: DriveError) -> Stop {
        Stop::Failed(e.to_string())
    }
}

/// Runs a batch in order, each write against the file as it is now (see the module).
#[must_use]
pub fn save(drive: &dyn Drive, batch: Vec<Checked>, merge: MergeFn) -> Saved {
    let mut out = Saved::default();
    // An empty folder where files were is a disk that is not there (its mount point is): written to, it
    // would hold the edit and hide it when the disk is back.
    let mut away: BTreeSet<String> = BTreeSet::new();
    let folders: BTreeSet<&str> = batch.iter().filter(|c| c.company).filter_map(|c| folder_of(c.write.key())).collect();
    for folder in folders {
        let page = drive.list(&ListRequest::recursive(folder).with_max_keys(1));
        if page.is_ok_and(|page| page.objects.is_empty() && page.folders.is_empty()) {
            away.insert(folder.to_string());
        }
    }
    // A delete that waits for a write goes after it, wherever it stands in the batch.
    let (now, later): (Vec<Checked>, Vec<Checked>) = batch.into_iter().partition(|c| c.after.is_none());
    for item in now.into_iter().chain(later) {
        let key = item.write.key().to_string();
        if item.company && folder_of(&key).is_some_and(|folder| away.contains(folder)) {
            out.failed.push((item.write, String::from(AWAY)));
            continue;
        }
        if let Some(first) = &item.after {
            let failed_now = |(w, _): &(Write, String)| matches!(w, Write::Put { key, .. } if key == first);
            if item.waits || out.failed.iter().any(failed_now) {
                out.failed.push((item.write, format!("{first} is not written yet")));
                continue;
            }
        }
        let tracked = item.base != Base::Untracked;
        let result = match &item.write {
            Write::Put { bytes, .. } => put(drive, &key, bytes, &item, merge, &mut out.copies),
            Write::Delete { .. } => delete(drive, &key, &item),
        };
        match result {
            Ok(Done { now, other, made_again, chain }) => {
                let stamp = match (&now, tracked) {
                    // Read again by the next scan when it was written just now, so a coarse date is no harm.
                    (Some(_), true) => drive.head(&key).map(|i| list_stamp(&i)).unwrap_or_default(),
                    _ => Stamp::default(),
                };
                out.landed.push(Landed {
                    key,
                    sent: match item.write {
                        Write::Put { bytes, .. } => Some(bytes),
                        Write::Delete { .. } => None,
                    },
                    now,
                    other,
                    stamp,
                    tracked,
                    made_again,
                    chain,
                });
            }
            Err(Stop::Failed(why)) => out.failed.push((item.write, why)),
            Err(Stop::Unsettled(bytes)) => {
                out.unsettled.push((key.clone(), bytes));
                out.failed.push((item.write, format!("{key} is being written by another program")));
            }
        }
    }
    out
}

/// A stamp of a file just written: a listing has no tag, so it carries none, and the next scan reads
/// the file once more.
fn list_stamp(info: &ObjectInfo) -> Stamp {
    Stamp {
        size: info.size,
        modified: info.modified,
        etag: None,
        fresh: true,
    }
}

/// The file `key` now, with the tag of the version that was read.
fn look(drive: &dyn Drive, key: &str) -> Result<Option<(Vec<u8>, Option<String>)>, DriveError> {
    // The tag first: a file replaced between the two has another one, and the write starts over.
    let info = match drive.head(key) {
        Ok(info) => info,
        Err(DriveError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    match drive.get(key) {
        Ok(bytes) => Ok(Some((bytes, info.etag))),
        Err(DriveError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `bytes` to `key` while it is still the version `at` (`None`: no file). `false`: it is not.
fn put_over(
    drive: &dyn Drive,
    key: &str,
    bytes: &[u8],
    at: Option<&Option<String>>,
) -> Result<bool, DriveError> {
    let condition = match at {
        None => Precondition::Absent,
        Some(Some(tag)) => Precondition::Matches(tag.clone()),
        // A drive that tells no tag cannot be asked.
        Some(None) => return drive.put(key, bytes).map(|()| true),
    };
    match drive.put_if(key, bytes, &condition) {
        Ok(_) => Ok(true),
        Err(DriveError::Conflict { .. } | DriveError::NotFound { .. }) => Ok(false),
        Err(DriveError::Unsupported(_)) => drive.put(key, bytes).map(|()| true),
        Err(e) => Err(e),
    }
}

/// Writes a file that must not replace another one: the same bytes there already are fine, others
/// make the name one longer (`scan (2).pdf`). Returns the key it has.
///
/// # Errors
///
/// The drive's, or a hundred files have the name already.
pub fn put_beside(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<String, DriveError> {
    let (stem, suffix) = match key.rfind('.') {
        Some(dot) if !key[dot..].contains('/') => key.split_at(dot),
        _ => (key, ""),
    };
    let mut name = key.to_string();
    for n in 2..100 {
        match look(drive, &name)? {
            Some((there, _)) if there == bytes => return Ok(name),
            None if put_over(drive, &name, bytes, None)? => return Ok(name),
            _ => name = format!("{stem} ({n}){suffix}"),
        }
    }
    Err(DriveError::Conflict { key: key.to_string() })
}

/// The name damaged bytes of `key` are put aside under: the same for the same bytes.
fn damaged_key(key: &str, bytes: &[u8]) -> String {
    let hash = sha256_hex(bytes);
    format!("{key}.damaged-{}", hash.get(..8).unwrap_or_default())
}

fn put(
    drive: &dyn Drive,
    key: &str,
    mine: &[u8],
    item: &Checked,
    merge: MergeFn,
    copies: &mut Vec<String>,
) -> Result<Done, Stop> {
    let done = |now: Vec<u8>, other: bool, made_again: bool, chain: Option<Chain>| Done {
        now: Some(now),
        other,
        made_again,
        chain,
    };
    let base = match &item.base {
        Base::Untracked => {
            drive.put(key, mine)?;
            return Ok(done(mine.to_vec(), false, false, None));
        }
        Base::Absent => None,
        Base::Bytes(bytes) => Some(bytes.as_slice()),
    };
    // What the app's version was made from: its file, or the one it had before it moved here.
    let known = base.or(item.moved_from.as_deref()).map(|bytes| (lineage::version_of(bytes), bytes));
    let my_line = known.as_ref().map(|(v, _)| v.line.clone()).unwrap_or_default();
    let my_text = lineage::version_of(mine).text;
    let mut looks = 0;
    for _ in 0..ROUNDS {
        let there = look(drive, key)?;
        let Some((theirs, tag)) = &there else {
            // Deleted elsewhere, edited here: the edit stays.
            let (bytes, chain) = lineage::made_in(mine, &my_line.join(&item.also), &item.chain);
            if put_over(drive, key, &bytes, None)? {
                return Ok(done(bytes, false, base.is_some(), Some(chain)));
            }
            continue;
        };
        let version = lineage::version_of(theirs);
        let gives_way = known.as_ref().is_some_and(|(v, _)| gives_way(&version, v, item.aside));
        let line = if gives_way { version.line.clone() } else { version.line.join(&my_line) };
        let line = line.join(&item.also);
        let merged = match against(&version, known.as_ref().map(|(v, b)| (v, *b)), &item.past, &Files::new(), item.aside) {
            Against::Nothing => Merged::One(mine.to_vec()),
            // Nobody changed it since.
            Against::Base(Some(b)) if lineage::version_of(&b).text == version.text => Merged::One(mine.to_vec()),
            Against::Base(_) if my_text == version.text => Merged::One(mine.to_vec()),
            Against::Base(b) => merge(key, b.as_deref(), mine, theirs),
        };
        let text = match merged {
            Merged::One(text) => text,
            // The version that lost first: a crash after it leaves one too many, not one too few.
            Merged::Two { bytes, other_key, other } => {
                let other = lineage::made_from(&other, &version.line);
                copies.push(put_beside(drive, &other_key, &other)?);
                bytes
            }
            Merged::Refused(why) => return Err(Stop::Failed(why)),
            Merged::Unreadable if item.damaged.as_ref() == Some(theirs) => {
                copies.push(put_beside(drive, &damaged_key(key, theirs), theirs)?);
                mine.to_vec()
            }
            Merged::Unreadable => {
                looks += 1;
                if looks >= LOOKS {
                    return Err(Stop::Unsettled(theirs.clone()));
                }
                std::thread::sleep(LOOK_WAIT);
                continue;
            }
        };
        let new_text = lineage::version_of(&text).text;
        let other = new_text != my_text;
        let as_there = new_text == version.text;
        if as_there && (item.also == Line::default() || version.line.holds(&item.also)) {
            return Ok(done(theirs.clone(), other, false, None));
        }
        // The text that is there, with one more version it holds: no new one, so that two devices write the
        // same file.
        let (bytes, chain) = if as_there && version.says {
            (lineage::with_line(&text, &line), None)
        } else {
            let (bytes, chain) = lineage::made_in(&text, &line, &item.chain);
            (bytes, Some(chain))
        };
        if put_over(drive, key, &bytes, Some(tag))? {
            return Ok(done(bytes, other, false, chain));
        }
    }
    Err(Stop::Failed(format!("{key} keeps changing")))
}

fn delete(drive: &dyn Drive, key: &str, item: &Checked) -> Result<Done, Stop> {
    let gone = Done { now: None, other: false, made_again: false, chain: None };
    if item.base == Base::Untracked {
        drive.delete(key)?;
        return Ok(gone);
    }
    let known = match &item.base {
        Base::Bytes(bytes) => Some(lineage::version_of(bytes)),
        _ => None,
    };
    for _ in 0..ROUNDS {
        let Some((theirs, tag)) = look(drive, key)? else {
            return Ok(gone);
        };
        let version = lineage::version_of(&theirs);
        let seen = known
            .as_ref()
            .is_some_and(|v| matches!(lineage::relate(&version, v), Relation::Same | Relation::Older));
        if !seen {
            // Edited elsewhere since: the edit stays.
            return Ok(Done { now: Some(theirs), other: true, made_again: false, chain: None });
        }
        let Some(tag) = tag else {
            drive.delete(key)?;
            return Ok(gone);
        };
        match drive.delete_many(&[BatchDelete::new(key).of_version(&tag)]).pop() {
            Some(Err(DriveError::Conflict { .. })) => {}
            Some(Err(DriveError::NotFound { .. }) | Ok(())) => return Ok(gone),
            Some(Err(DriveError::Unsupported(_))) | None => {
                drive.delete(key)?;
                return Ok(gone);
            }
            Some(Err(e)) => return Err(e.into()),
        }
    }
    Err(Stop::Failed(format!("{key} keeps changing")))
}

/// Whether `name` (a file name without its folder) is a copy a sync tool made of the file `stem` +
/// `suffix` when two devices wrote it: `<stem> (Ann's conflicted copy 2026-12-21).json`,
/// `<stem> (conflict laptop 2026-12-21).json`, `<stem>.sync-conflict-20261221-101112-ABC.json`,
/// `<stem>-LAPTOP.json`, `<stem> (1).json`, `<stem> 2.json`. The stems here are ids, so whatever
/// follows one is no part of a name somebody chose; the caller checks that the file holds that id.
#[must_use]
pub fn is_copy_name(name: &str, stem: &str, suffix: &str) -> bool {
    name.strip_suffix(suffix)
        .and_then(|rest| rest.strip_prefix(stem))
        .is_some_and(|rest| rest.starts_with([' ', '-', '_', '.', '(', '~']))
}

/// The id of a file made from others: the same parts give the same id on every device (a version 4
/// UUID in form).
#[must_use]
pub fn derived_id(parts: &[&[u8]]) -> String {
    let mut all = Vec::new();
    for part in parts {
        all.extend_from_slice(&(part.len() as u64).to_le_bytes());
        all.extend_from_slice(part);
    }
    let hash = sha256_hex(&all);
    let word = |at: usize| u64::from_str_radix(hash.get(at..at + 16).unwrap_or_default(), 16).unwrap_or_default();
    azul_storage::ids::uuid_from_words(word(0), word(16))
}

#[cfg(test)]
#[path = "shared_files_test.rs"]
mod shared_files_test;
