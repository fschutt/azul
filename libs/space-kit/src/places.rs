//! A signed log as files on a drive: numbered places, one file each. What the people log and the chains of the spaces have in common.
//!
//! **A place that does not hold is passed over.** Somebody who writes on the drive can put anything at the next number: bytes that are no entry, an
//! entry that nobody may sign, one that was signed for another place. If a reader stopped there, the account would be over for everybody. So every
//! reader passes over it, by rules that need nothing but the places before it, and all come to the same answer. The hash that the next entry names
//! holds the bytes that were passed over, too, so nobody exchanges them later.
//!
//! **A kind of entry that this program does not know.** An entry that a device which may act signed for its place, and that names the right hash, is a
//! place like any other: whether its signer may do that, or whether this program knows what it says, changes nothing in the hash after it
//! ([`Step::Refused`]). So an older program refuses the one entry and reads the rest of the log as a newer one does. A later version adds a kind of
//! entry like this:
//!
//! - when an older program may go on without it (somebody more may do something): it adds the kind, signed by a device that may act, with the same
//!   fields around `what`;
//! - when an older program must not go on without it (a right ends, somebody else may act, the form of an entry is another one): it raises the version
//!   of the account first (`people`, "Versions"). Then an older program stops, and says that it has to be updated.
//!
//! **What lies behind the last entry that holds is not taken for certain.** It is read again each time: a damaged file can be mended. The next entry
//! settles it.
//!
//! **A log that is damaged or cut.** A device keeps a copy of every place that it has read, in a folder of its own ([`Kept`]). When a place is gone
//! from the drive, or holds other bytes that a later entry does not follow, the device puts its copy back ([`mend`]). A device without a copy sees that
//! something is wrong when an entry was signed by a device that acts and does not follow what lies before it ([`Behind::loose`]), and refuses such a
//! log until another device has mended it. Whoever can delete on the drive can show such a device an older log; nothing on the drive can tell it.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
};

use azlin_seams::{hash32, DeviceId, Hash32};
use azul_crypto::hash::blake3_256;
use azul_storage::{ByteRange, Drive, DriveError, Limit, Precondition};

use crate::util::{corrupt, create, hex, read, Result, RECORD_LIMIT};

const PASSED_OVER: &str = "azlin-space-kit place that is passed over v1";
const FILE_HASH: &str = "azlin-space-kit file of a place v1";
/// The most files of one log that are looked at behind a gap, and that one entry says about that they name what never was.
pub(crate) const LOOKED_AT_MAX: usize = 256;

/// The bytes at `key`: the first ones of a file that is longer than `limit`, one more than it allows, so that such a file has a hash too.
pub(crate) fn place(drive: &dyn Drive, key: &str, limit: Limit) -> Result<Option<Vec<u8>>> {
    match read(drive, key, limit) {
        Err(e) if !matches!(e, DriveError::Cancelled) => match drive.head(key) {
            Ok(there) if there.size > limit.max => drive.get_range(key, ByteRange::new(0, Some(limit.max))).map(Some),
            _ => Err(e),
        },
        other => other,
    }
}

/// The hash after a place that is passed over.
pub(crate) fn passed_over(before: &Hash32, bytes: &[u8]) -> Hash32 {
    hash32(PASSED_OVER, &[before.as_bytes(), bytes])
}

/// What an entry calls a file that names a state that never was.
pub(crate) fn file_hash(bytes: &[u8]) -> String {
    hex(hash32(FILE_HASH, &[bytes]).as_bytes())
}

/// The numbers of the files in `folder` whose names are exactly those of places from `from` on, with their sizes. Only names that begin with `prefix`
/// are listed.
pub(crate) fn numbers(drive: &dyn Drive, folder: &str, prefix: &str, from: u64, key: impl Fn(u64) -> String) -> Result<Vec<(u64, u64)>> {
    let number = |name: &str| {
        let digits = name.strip_prefix(folder)?.split('.').next()?;
        digits.parse::<u64>().ok().filter(|number| *number >= from && key(*number) == name)
    };
    let all = azul_storage::ops::list_all_fresh(drive, prefix)?;
    let mut out: Vec<(u64, u64)> = all.iter().filter_map(|object| Some((number(&object.key)?, object.size))).collect();
    out.sort_unstable();
    Ok(out)
}

/// The copies of the places that this device has read, under the keys that they have on the drive. A copy is never the reason of a failure: one that
/// cannot be written is not there, and one that was damaged is none.
#[derive(Clone, Debug, Default)]
pub(crate) struct Kept {
    folder: Option<PathBuf>,
    /// The copies of a log that is read for the first time: they are written when nothing in it looks wrong. A device with a part of them would take
    /// that part for all there was.
    first: Option<Arc<Mutex<BTreeMap<String, Vec<u8>>>>>,
}

impl Kept {
    pub(crate) fn at(folder: PathBuf) -> Kept {
        Kept { folder: Some(folder), first: None }
    }

    /// The same, for the first time a log is read.
    pub(crate) fn for_the_first_time(&self) -> Kept {
        Kept { folder: None, first: Some(Arc::default()) }
    }

    /// Writes what `first` has read.
    pub(crate) fn take_over(&self, first: &Kept) {
        let copies = first.first.as_ref().map(|first| std::mem::take(&mut *first.lock().unwrap_or_else(PoisonError::into_inner)));
        copies.into_iter().flatten().for_each(|(key, bytes)| self.put(&key, &bytes));
    }

    /// The hash of the bytes in front, then the bytes.
    pub(crate) fn get(&self, key: &str) -> Option<Vec<u8>> {
        if let Some(first) = &self.first {
            return first.lock().unwrap_or_else(PoisonError::into_inner).get(key).cloned();
        }
        let file = std::fs::read(self.folder.as_ref()?.join(key)).ok()?;
        let (hash, bytes) = file.split_at_checked(32)?;
        (blake3_256(bytes) == *hash).then(|| bytes.to_vec())
    }

    pub(crate) fn put(&self, key: &str, bytes: &[u8]) {
        if let Some(first) = &self.first {
            first.lock().unwrap_or_else(PoisonError::into_inner).insert(key.to_string(), bytes.to_vec());
        }
        let Some(path) = self.folder.as_ref().map(|folder| folder.join(key)) else { return };
        let file = [blake3_256(bytes).as_slice(), bytes].concat();
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, file);
    }

    /// How long the bytes are, without reading them.
    pub(crate) fn size(&self, key: &str) -> Option<u64> {
        std::fs::metadata(self.folder.as_ref()?.join(key)).ok()?.len().checked_sub(32)
    }
}

/// Puts a copy back, where nothing lies, or in place of what lies there. A drive that this device may not write keeps what it has: another device mends it.
pub(crate) fn put_back(drive: &dyn Drive, key: &str, copy: &[u8]) {
    let condition = match drive.head(key) {
        Ok(there) => there.etag.map(Precondition::Matches),
        Err(DriveError::NotFound { .. }) => Some(Precondition::Absent),
        Err(_) => None,
    };
    if let Some(condition) = condition {
        let _ = drive.put_if(key, copy, &condition);
    }
}

/// A log in numbered places.
pub(crate) trait Places: Clone {
    /// How many places it has, and the number of the next one.
    fn next(&self) -> u64;
    fn key(&self, place: u64) -> String;
    /// Whether an entry lies at `place`, and was not passed over.
    fn holds(&self, place: u64) -> bool;
    /// Counts a place that does not hold.
    fn pass_over(&mut self, bytes: &[u8]);
    /// Takes the last `places` back, which were passed over.
    fn back(&mut self, places: usize);
}

/// What the bytes of the next place are.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// An entry that holds: it was applied.
    Held,
    /// Signed for this place by a device that acts, and it follows what lies before it. But nobody may do this, or this program does not know it. It
    /// was counted, and changed nothing else.
    Refused,
    /// Nothing that ever holds.
    Passed,
    /// Signed for this place by this device, which acts, and it does not follow what lies before it.
    Loose(DeviceId),
    /// It names a state of another log that is not there. It could come to be there.
    Ahead,
}

/// How the bytes of the next place are judged, and applied when they hold.
pub(crate) type Judge<'a, L> = dyn FnMut(&mut L, &[u8]) -> Result<Step> + 'a;

/// What lies behind the last entry that holds.
#[derive(Clone, Debug)]
pub(crate) struct Behind<L> {
    /// The log with these places.
    pub(crate) log: L,
    pub(crate) files: Vec<(String, Vec<u8>)>,
    /// Who signed an entry there that does not follow: a sign that a place before it was exchanged, or that these devices want it to look so. One right
    /// behind the last entry that holds is none, because everything before that one is certain.
    pub(crate) loose: Vec<DeviceId>,
    /// The hashes of the files that name a state which is not there. The log ends before the first of them until that is settled.
    pub(crate) ahead: Vec<String>,
}

impl<L: Places> Behind<L> {
    /// Whether the drive still has this and nothing more.
    pub(crate) fn is_still_all(&self, drive: &dyn Drive) -> Result<bool> {
        let Some((key, bytes)) = self.files.first().filter(|_| self.ahead.is_empty()) else { return Ok(false) };
        Ok(place(drive, key, RECORD_LIMIT)?.as_ref() == Some(bytes) && place(drive, &self.log.key(self.log.next()), RECORD_LIMIT)?.is_none())
    }
}

/// Reads the places that came since. `log` ends with the last entry that holds; the rest is the answer. The copies of what is certain are kept.
pub(crate) fn read_on<L: Places>(log: &mut L, drive: &dyn Drive, kept: &Kept, judge: &mut Judge<'_, L>) -> Result<(bool, Option<Behind<L>>)> {
    let Some(mut bytes) = place(drive, &log.key(log.next()), RECORD_LIMIT)? else { return Ok((false, None)) };
    let mut now = log.clone();
    let mut grew = false;
    let (mut files, mut loose, mut ahead) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let key = now.key(now.next());
        match judge(&mut now, &bytes)? {
            Step::Held | Step::Refused => {
                grew = true;
                loose.clear();
                files.push((key, bytes));
                files.drain(..).for_each(|(key, bytes): (String, Vec<u8>)| kept.put(&key, &bytes));
            }
            Step::Ahead => {
                ahead = names_ahead(&now, drive, &bytes)?;
                break;
            }
            step => {
                if let (Step::Loose(device), false) = (step, files.is_empty()) {
                    loose.push(device);
                }
                now.pass_over(&bytes);
                files.push((key, bytes));
            }
        }
        match place(drive, &now.key(now.next()), RECORD_LIMIT)? {
            Some(next) => bytes = next,
            None => break,
        }
    }
    let behind = (!files.is_empty() || !ahead.is_empty()).then(|| Behind { log: now.clone(), files, loose, ahead });
    now.back(behind.as_ref().map_or(0, |behind| behind.files.len()));
    *log = now;
    Ok((grew, behind))
}

/// The file at the next place, and those behind it: so many can be settled at once.
fn names_ahead<L: Places>(log: &L, drive: &dyn Drive, first: &[u8]) -> Result<Vec<String>> {
    let mut out = vec![file_hash(first)];
    while out.len() < LOOKED_AT_MAX {
        match place(drive, &log.key(log.next() + out.len() as u64), RECORD_LIMIT)? {
            Some(bytes) => out.push(file_hash(&bytes)),
            None => break,
        }
    }
    Ok(out)
}

/// Applies the copies that this device has kept, up to the place `to`. Answers how many places were passed over at the end.
pub(crate) fn replay<L: Places>(log: &mut L, kept: &Kept, to: u64, judge: &mut Judge<'_, L>) -> Result<usize> {
    let mut passed = 0;
    while log.next() < to {
        let Some(bytes) = kept.get(&log.key(log.next())) else { break };
        match judge(log, &bytes)? {
            Step::Held | Step::Refused => passed = 0,
            Step::Ahead => break,
            Step::Passed | Step::Loose(_) => {
                log.pass_over(&bytes);
                passed += 1;
            }
        }
    }
    Ok(passed)
}

/// What lies on the drive in the place of an entry that this device has read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Instead {
    /// The same entry in other bytes.
    Same,
    /// Nothing that holds there. Or an entry of somebody who is out by what this device has read, while whoever signed the first one is still in by
    /// what the other one says: the one who is out has put it there.
    Less,
    /// An entry that holds as well.
    Other,
}

/// Compares the places of `log`, which this device knows from its copies, with those on the drive, and mends these. Answers the key of the place where
/// the drive goes on with another history: an entry that holds there as well, and nothing that says which one was first.
pub(crate) fn mend<L: Places>(
    log: &L,
    drive: &dyn Drive,
    kept: &Kept,
    instead: &mut dyn FnMut(u64, &[u8], &[u8]) -> Result<Instead>,
) -> Result<Option<String>> {
    let (mut other, mut follows, mut is_left) = (Vec::new(), 0, false);
    for number in 0..log.next() {
        let key = log.key(number);
        let there = place(drive, &key, RECORD_LIMIT)?;
        let copy = kept.get(&key);
        is_left |= there.is_some();
        if there.is_some() && (there == copy || copy.is_none()) {
            if log.holds(number) {
                follows = number;
            }
        } else {
            other.push((number, key, there, copy));
        }
    }
    if !is_left {
        // Nothing is left: somebody took the whole log away, and it is not for this device to bring it back.
        return Err(corrupt(&log.key(0), "it is not there any more"));
    }
    for (number, key, there, copy) in other {
        if let (Some(bytes), Some(copy)) = (there.filter(|_| number > follows), &copy) {
            match instead(number, &bytes, copy)? {
                Instead::Same => continue,
                Instead::Other => return Ok(Some(key)),
                Instead::Less => {}
            }
        }
        if let Some(copy) = copy {
            put_back(drive, &key, &copy);
        }
    }
    Ok(None)
}

/// Whether the drive ends the log where this device knows it to end. Asked before an entry is added: behind a gap nobody would read it.
pub(crate) fn is_whole<L: Places>(log: &L, drive: &dyn Drive, kept: &Kept) -> Result<bool> {
    let Some(last) = log.next().checked_sub(1) else { return Ok(true) };
    let key = log.key(last);
    let there = place(drive, &key, RECORD_LIMIT)?;
    Ok(there.is_some() && kept.get(&key).is_none_or(|copy| there == Some(copy)))
}

/// How many places one listing asks for when only the next ones are looked at.
pub(crate) const BLOCK: u64 = 1_000;

/// Refuses a log with something behind its end that `is_signed` takes for an entry of it: then a place is missing, and nobody adds an entry in the gap.
/// `near`: only as far as one listing goes.
pub(crate) fn check_gap<L: Places>(log: &L, end: u64, folder: &str, near: bool, drive: &dyn Drive, is_signed: impl Fn(u64, &[u8]) -> bool) -> Result<()> {
    let prefix = if near { format!("{folder}{:09}", end / BLOCK) } else { folder.to_string() };
    let behind = numbers(drive, folder, &prefix, end, |number| log.key(number))?;
    if behind.first().is_some_and(|(number, _)| *number == end) {
        // It came just now.
        return Ok(());
    }
    for (number, _) in behind.into_iter().take(LOOKED_AT_MAX) {
        if place(drive, &log.key(number), RECORD_LIMIT)?.is_some_and(|bytes| is_signed(number, &bytes)) {
            return Err(damaged(&log.key(end), format!("it is missing, and there is one with the number {number}")));
        }
    }
    Ok(())
}

pub(crate) fn damaged(key: &str, why: impl std::fmt::Display) -> DriveError {
    corrupt(key, format!("{why}. A device that has read more of it puts it right"))
}

pub(crate) fn forked(key: &str) -> DriveError {
    corrupt(
        key,
        "somebody put another entry there than this device has read. It goes on with what it has read, and adds nothing. When the others know what \
         this device knows, delete the file, and the device puts the first one back. When they do not, join this device again with a new code",
    )
}

/// Writes `bytes` at `key` when nothing is there, or when they are there already: a drive that sends a write again can refuse the second one because
/// the first is there.
pub(crate) fn add(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<bool> {
    Ok(create(drive, key, bytes)? || read(drive, key, RECORD_LIMIT).is_ok_and(|there| there.as_deref() == Some(bytes)))
}
