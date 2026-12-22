//! Files in a folder other devices write into too (a synced drive folder, a second computer on one
//! share): how an app notices what changed outside, and how it saves without writing over it.
//!
//! An app keeps [`Known`]: every file as it last read or wrote it, the BASE of the next merge. A save
//! ([`save`]) looks at the file first. Unchanged since the base: the new bytes go in. Changed: the
//! app's [`MergeFn`] makes one file of the base, the app's version and the other one. The write itself
//! holds only for the version that was looked at ([`Precondition`]), so a change that lands between the
//! look and the write starts the save over. A file that was changed outside is not deleted either.
//! [`scan`] finds what changed since, for the app to take into its window ([`Known::take`]).
//!
//! A file that cannot be read (a sync tool is still writing it) is waited for. Only when its bytes stay
//! the same for [`PATIENCE`] is it put aside under a name of its own, and the app's version saved.
//!
//! Everything but [`Known`] blocks: the apps call it on an azul `Thread`. One batch or one scan at a
//! time: an app does not scan while a batch is on its way, nor the other way round.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::{Duration, Instant},
};

use azul_storage::{
    ops, sigv4::sha256_hex, time::now_unix, BatchDelete, Drive, DriveError, ObjectInfo, Precondition,
};

use crate::write_queue::{Write, WriteQueue};

/// How often a save starts over because the file changed under it.
const ROUNDS: usize = 16;
/// How often and how long one save waits for a file that is still being written.
const LOOKS: usize = 4;
const LOOK_WAIT: Duration = Duration::from_millis(100);
/// A file that holds the same unreadable bytes for so long is damaged, not on its way.
pub const PATIENCE: Duration = Duration::from_secs(60);
/// A file written this close to the look may change again without a new date (dates are in seconds).
const FRESH_SECS: u64 = 3;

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
    pub after: Option<String>,
    /// That write is not in this batch: it failed before, or came after. The delete waits.
    pub waits: bool,
    /// The unreadable bytes that are there for good: they are put aside.
    pub damaged: Option<Vec<u8>>,
}

/// What became of a write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landed {
    pub key: String,
    /// The bytes of the write (`None`: a delete).
    pub sent: Option<Vec<u8>>,
    /// The file now (`None`: it is gone). Not `sent`: another version was merged in, or was kept
    /// from the delete.
    pub now: Option<Vec<u8>>,
    stamp: Stamp,
    tracked: bool,
    /// The app knew a file, and it was gone: the write made it again.
    made_again: bool,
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

/// A file whose bytes are not the ones the app knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub key: String,
    /// The version the app's own one was made from; `None`: unknown.
    pub base: Option<Vec<u8>>,
    /// The file now; `None`: it is gone.
    pub now: Option<Vec<u8>>,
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
    seen: BTreeMap<String, Seen>,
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
}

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
        self.seen.insert(key.to_string(), Seen { bytes, stamp });
    }

    /// The file `key` as the app last saw it.
    #[must_use]
    pub fn bytes(&self, key: &str) -> Option<&[u8]> {
        self.seen.get(key).map(|s| s.bytes.as_slice())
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

    /// What a scan compares with.
    #[must_use]
    pub fn stamps(&self) -> HashMap<String, Stamp> {
        self.seen.iter().map(|(k, s)| (k.clone(), s.stamp.clone())).collect()
    }

    /// The delete of `old` waits until the write of `new` landed.
    pub fn delete_after(&mut self, old: String, new: String) {
        self.after.insert(old, new);
    }

    /// `batch`, just taken from `queue`, with what each write replaces; `tracked` says which keys are
    /// merged.
    #[must_use]
    pub fn checked(&self, batch: Vec<Write>, queue: &WriteQueue, tracked: fn(&str) -> bool) -> Vec<Checked> {
        batch
            .into_iter()
            .map(|write| {
                let key = write.key();
                let base = match (tracked(key), self.seen.get(key)) {
                    (false, _) => Base::Untracked,
                    (true, None) => Base::Absent,
                    (true, Some(seen)) => Base::Bytes(seen.bytes.clone()),
                };
                let after = match &write {
                    Write::Delete { key } => self.after.get(key).cloned(),
                    Write::Put { .. } => None,
                };
                let damaged = self
                    .stuck
                    .get(key)
                    .filter(|(_, since)| since.elapsed() >= PATIENCE)
                    .map(|(bytes, _)| bytes.clone());
                // The content of the deleted file is on the drive nowhere else until then.
                let waits = after.as_deref().is_some_and(|first| matches!(queue.waiting(first), Some(Write::Put { .. })));
                Checked { write, base, after, waits, damaged }
            })
            .collect()
    }

    /// Takes in what a batch did; the changes are the files that are not as the app sent them.
    pub fn landed(&mut self, saved: &Saved) -> Vec<Change> {
        let mut out = Vec::new();
        for l in &saved.landed {
            if !l.tracked {
                continue;
            }
            self.after.remove(&l.key);
            self.stuck.remove(&l.key);
            self.missing.remove(&l.key);
            if l.now != l.sent {
                out.push(Change {
                    key: l.key.clone(),
                    base: match &l.sent {
                        Some(sent) => Some(sent.clone()),
                        None => self.bytes(&l.key).map(<[u8]>::to_vec),
                    },
                    now: l.now.clone(),
                });
            }
            if l.made_again {
                if let Some(seen) = self.seen.get(&l.key) {
                    self.former.insert(l.key.clone(), seen.bytes.clone());
                }
            }
            match &l.now {
                Some(bytes) => {
                    self.seen.insert(
                        l.key.clone(),
                        Seen {
                            bytes: bytes.clone(),
                            stamp: l.stamp.clone(),
                        },
                    );
                }
                None => {
                    self.seen.remove(&l.key);
                }
            }
        }
        for (key, bytes) in &saved.unsettled {
            let entry = self.stuck.entry(key.clone()).or_insert_with(|| (bytes.clone(), Instant::now()));
            if entry.0 != *bytes {
                *entry = (bytes.clone(), Instant::now());
            }
        }
        out
    }

    /// Takes in a scan: the files whose bytes changed (each with the base the app had) and the ones
    /// that are gone for good. `readable` says whether the app can read a file: one it cannot read is
    /// not known, so that a save still sees it.
    pub fn take(&mut self, scan: Scan, readable: impl Fn(&Found) -> bool) -> Vec<Change> {
        let mut out = Vec::new();
        for file in scan.files {
            self.missing.remove(&file.key);
            if !readable(&file) {
                continue;
            }
            self.stuck.remove(&file.key);
            let before = self.seen.insert(
                file.key.clone(),
                Seen {
                    bytes: file.bytes.clone(),
                    stamp: file.stamp,
                },
            );
            let base = before.map(|s| s.bytes);
            if base.as_ref() != Some(&file.bytes) {
                out.push(Change {
                    key: file.key,
                    base,
                    now: Some(file.bytes),
                });
            }
        }
        let missing: BTreeSet<String> = scan.gone.into_iter().collect();
        for key in &missing {
            if self.missing.contains(key) {
                if let Some(seen) = self.seen.remove(key) {
                    self.former.insert(key.clone(), seen.bytes.clone());
                    out.push(Change {
                        key: key.clone(),
                        base: Some(seen.bytes),
                        now: None,
                    });
                }
            }
        }
        self.missing = missing.into_iter().filter(|key| self.seen.contains_key(key)).collect();
        out
    }

    /// A file was not there at the last look: another scan says whether it is gone.
    #[must_use]
    pub fn look_again(&self) -> bool {
        !self.missing.is_empty()
    }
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
        return Err(String::from("the folder is empty or not there"));
    }
    let listed = |key: &str| prefixes.iter().any(|p| key.starts_with(p));
    out.gone = seen.keys().filter(|key| listed(key) && !there.contains(*key)).cloned().collect();
    out.gone.sort();
    Ok(out)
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
    // A delete that waits for a write goes after it, wherever it stands in the batch.
    let (now, later): (Vec<Checked>, Vec<Checked>) = batch.into_iter().partition(|c| c.after.is_none());
    for item in now.into_iter().chain(later) {
        let key = item.write.key().to_string();
        if let Some(first) = &item.after {
            let failed_now = |(w, _): &(Write, String)| matches!(w, Write::Put { key, .. } if key == first);
            if item.waits || out.failed.iter().any(failed_now) {
                out.failed.push((item.write, format!("{first} is not written yet")));
                continue;
            }
        }
        let tracked = item.base != Base::Untracked;
        let mut made_again = false;
        let result = match &item.write {
            Write::Put { bytes, .. } => {
                put(drive, &key, bytes, &item, merge, &mut out.copies, &mut made_again).map(Some)
            }
            Write::Delete { .. } => delete(drive, &key, &item.base),
        };
        match result {
            Ok(now) => {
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
                    stamp,
                    tracked,
                    made_again,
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
    made_again: &mut bool,
) -> Result<Vec<u8>, Stop> {
    let base = match &item.base {
        Base::Untracked => {
            drive.put(key, mine)?;
            return Ok(mine.to_vec());
        }
        Base::Absent => None,
        Base::Bytes(bytes) => Some(bytes.as_slice()),
    };
    let mut looks = 0;
    for _ in 0..ROUNDS {
        let there = look(drive, key)?;
        let (bytes, at) = match &there {
            // Deleted elsewhere, edited here: the edit stays.
            None => {
                *made_again = base.is_some();
                (mine.to_vec(), None)
            }
            Some((theirs, tag)) => {
                if theirs == mine {
                    return Ok(mine.to_vec());
                }
                let merged = if Some(theirs.as_slice()) == base {
                    Merged::One(mine.to_vec())
                } else {
                    merge(key, base, mine, theirs)
                };
                let bytes = match merged {
                    Merged::One(bytes) => bytes,
                    // The version that lost first: a crash after it leaves one too many, not one too few.
                    Merged::Two { bytes, other_key, other } => {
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
                if bytes == *theirs {
                    return Ok(bytes);
                }
                (bytes, Some(tag))
            }
        };
        if put_over(drive, key, &bytes, at)? {
            return Ok(bytes);
        }
    }
    Err(Stop::Failed(format!("{key} keeps changing")))
}

fn delete(drive: &dyn Drive, key: &str, base: &Base) -> Result<Option<Vec<u8>>, Stop> {
    if *base == Base::Untracked {
        drive.delete(key)?;
        return Ok(None);
    }
    for _ in 0..ROUNDS {
        let Some((theirs, tag)) = look(drive, key)? else {
            return Ok(None);
        };
        if *base != Base::Bytes(theirs.clone()) {
            // Edited elsewhere since: the edit stays.
            return Ok(Some(theirs));
        }
        let Some(tag) = tag else {
            drive.delete(key)?;
            return Ok(None);
        };
        match drive.delete_many(&[BatchDelete::new(key).of_version(&tag)]).pop() {
            Some(Err(DriveError::Conflict { .. })) => {}
            Some(Err(DriveError::NotFound { .. }) | Ok(())) => return Ok(None),
            Some(Err(DriveError::Unsupported(_))) | None => {
                drive.delete(key)?;
                return Ok(None);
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
