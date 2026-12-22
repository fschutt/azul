//! A signed log as files on a drive: numbered places, one file each. What the people log and the chains of the spaces have in common.
//!
//! **A place that does not hold is passed over.** Somebody who writes on the drive can put anything at the next number: bytes that are no entry, an
//! entry that was signed for another place. If a reader stopped there, the account would be over for everybody. So every
//! reader passes over it, by rules that need nothing but the places before it, and all come to the same answer. The hash that the next entry names
//! holds the bytes that were passed over, too, so nobody exchanges them later.
//!
//! **A kind of entry that this program does not know.** An entry that a device which may act signed for its place, and that names the right hash, is a
//! place like any other: whether its signer may do that, or whether this program knows what it says, changes nothing in the hash after it
//! ([`Step::Refused`]). So an older program refuses the one entry and reads the rest of the log as a newer one does. A later version adds a kind of
//! entry like this:
//!
//! - when an older program may go on without it (somebody more may do something): it adds the kind, signed by a device that may act, with the same
//!   fields around `what`, and without a second signature;
//! - when an older program must not go on without it (a right ends, another key may sign entries of this very log, the form of an entry is another
//!   one): it raises the version of the account first (`people`, "Versions"). Then an older program stops, and says that it has to be updated.
//!
//! **What lies behind the last entry that holds is not taken for certain.** It is read again each time: a damaged file can be mended. The next entry
//! settles it.
//!
//! **A log that is damaged or cut.** A device keeps a copy of every place that it has read, in a folder of its own ([`Kept`]). When the drive has
//! something else, there are two histories from that place on, and every device that knows both has to choose the same one ([`choose`]):
//!
//! 1. one in which nothing holds any more is damage: the other one is put back;
//! 2. the one with the word that weighs more: an owner's, then an administrator's; in a space that of a manager, then an editor's;
//! 3. when both have a word of that weight, and one of them is of somebody who is out by the other history, the other one: whoever was put out has
//!    written over the entry that says so;
//! 4. in a space the one with the newer key: the files are sealed under it;
//! 5. the one that has an entry at the first place where the other has only damage;
//! 6. one that takes a right from somebody before one that does not (in the logs of `log`: the one whose first line is of somebody who still writes,
//!    then of somebody who is still in the account), and then the one whose first entry has the lower hash;
//! 7. when both have such a word only of somebody who is out by the other one, those who signed them have put each other out, and nobody can tell who was first. The device goes on with what it has read and adds nothing.
//!
//! What the history says that was not chosen is lost. Whoever said it says it again, when his program finds out: an end of a right, a new space, a role,
//! a line of a log.
//! Entries of that history can be left behind the end of the log. Whoever signed them takes them away when his program finds out
//! ([`take_back`]).
//!
//! A device without a copy sees that something is wrong when an entry was signed by a device that acts and does not follow what lies before it
//! ([`Behind::loose`]), and refuses such a log until another device has mended it. Whoever can delete on the drive can show such a device an older log;
//! nothing on the drive can tell it.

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
/// The most places that were passed over and are looked at again before an entry is added.
const PASSED_LOOKED_AT: usize = 32;
/// More places than any log has. A file with such a number is none of a log, and what names such a state names nothing.
pub(crate) const NUMBER_MAX: u64 = 1 << 50;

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

/// A file with the name of a place.
#[derive(Clone, Debug)]
pub(crate) struct There {
    pub(crate) number: u64,
    pub(crate) tag: Option<String>,
}

/// The files in `folder` whose names are exactly those of places from `from` on. Only names that begin with `prefix` are listed.
pub(crate) fn numbers(drive: &dyn Drive, folder: &str, prefix: &str, from: u64, key: impl Fn(u64) -> String) -> Result<Vec<There>> {
    let number = |name: &str| {
        let digits = name.strip_prefix(folder)?.split('.').next()?;
        digits.parse::<u64>().ok().filter(|number| (from..NUMBER_MAX).contains(number) && key(*number) == name)
    };
    let all = azul_storage::ops::list_all_fresh(drive, prefix)?;
    let mut out: Vec<There> = all.into_iter().filter_map(|object| Some(There { number: number(&object.key)?, tag: object.etag })).collect();
    out.sort_unstable_by_key(|there| there.number);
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
        self.forget(key);
        let _ = std::fs::write(path, file);
    }

    /// What the drive called the version of a file that had these bytes: while it says the same, they need not be read.
    pub(crate) fn tag(&self, key: &str) -> Option<String> {
        std::fs::read_to_string(self.folder.as_ref()?.join(format!("{key}.tag"))).ok()
    }

    pub(crate) fn put_tag(&self, key: &str, tag: &str) {
        let _ = self.folder.as_ref().map(|folder| std::fs::write(folder.join(format!("{key}.tag")), tag));
    }

    /// Keeps something that this device said in the log `of`, and that is lost because the drive was right, until it is said again.
    pub(crate) fn lose(&self, of: &str, number: u64, bytes: &[u8]) {
        self.put(&format!("lost/{of}/{number:012}-{}", file_hash(bytes).get(..8).unwrap_or_default()), bytes);
    }

    /// What was lost in the log `of`, in its order, each with the key to [`Kept::forget`] it by.
    pub(crate) fn lost(&self, of: &str) -> Vec<(String, Vec<u8>)> {
        let Some(files) = self.folder.as_ref().and_then(|folder| std::fs::read_dir(folder.join("lost").join(of)).ok()) else { return Vec::new() };
        let mut keys: Vec<String> = files.flatten().filter_map(|file| Some(format!("lost/{of}/{}", file.file_name().to_str()?))).collect();
        keys.sort();
        keys.into_iter().filter_map(|key| self.get(&key).map(|bytes| (key, bytes))).collect()
    }

    pub(crate) fn forget(&self, key: &str) {
        for name in [key.to_string(), format!("{key}.tag")] {
            let _ = self.folder.as_ref().map(|folder| std::fs::remove_file(folder.join(name)));
        }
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

/// Whether an error says that the account needs a newer program. Nothing may be done then.
pub(crate) fn is_newer(e: &DriveError) -> bool {
    matches!(e, DriveError::Unsupported(_))
}

/// A log in numbered places.
pub(crate) trait Places: Clone {
    /// How many places it has, and the number of the next one.
    fn next(&self) -> u64;
    fn key(&self, place: u64) -> String;
    /// Whether an entry lies at `place`, and was not passed over.
    fn holds(&self, place: u64) -> bool;
    fn hash_after(&self, place: u64) -> Option<Hash32>;
    /// The newest places that were passed over, at most `most`.
    fn passed(&self, most: usize) -> Vec<u64>;
    /// Counts a place that does not hold.
    fn pass_over(&mut self, bytes: &[u8]);
    /// Takes the last `places` back, which were passed over.
    fn back(&mut self, places: usize);
}

/// An entry that does not follow: who signed it, the hash that it names, and its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Loose {
    pub(crate) by: DeviceId,
    pub(crate) prev: Hash32,
    pub(crate) hash: Hash32,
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
    /// Signed for this place by a device that acts, and it does not follow what lies before it.
    Loose(Loose),
    /// It names a state of another log that is not there, and the device that is said to have signed it is not known. Both could come to be there.
    Ahead,
    /// It names a state of another log that is not there, and this device signed it, which is known and not out: that log was cut, or the device
    /// pretends it.
    Cut(DeviceId),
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
    /// behind the last entry that holds is none, because everything before that one is certain. And one that follows another one of these is none: the
    /// two are left from a history that was not the right one ([`choose`]).
    pub(crate) loose: Vec<DeviceId>,
    /// Whether there is any that does not follow.
    pub(crate) is_doubted: bool,
    /// The hashes of the files that name a state which is not there. The log ends before the first of them until that is settled.
    pub(crate) ahead: Vec<String>,
    /// Who signed such a file and is known: nobody settles that by himself.
    pub(crate) cut: Option<DeviceId>,
}

impl<L: Places> Behind<L> {
    /// Whether the drive still has this and nothing more.
    pub(crate) fn is_still_all(&self, drive: &dyn Drive) -> Result<bool> {
        let Some((key, bytes)) = self.files.first().filter(|_| self.ahead.is_empty() && self.cut.is_none()) else { return Ok(false) };
        Ok(place(drive, key, RECORD_LIMIT)?.as_ref() == Some(bytes) && place(drive, &self.log.key(self.log.next()), RECORD_LIMIT)?.is_none())
    }
}

/// Reads the places that came since. `log` ends with the last entry that holds; the rest is the answer. The copies of what is certain are kept.
pub(crate) fn read_on<L: Places>(log: &mut L, drive: &dyn Drive, kept: &Kept, judge: &mut Judge<'_, L>) -> Result<(bool, Option<Behind<L>>)> {
    let Some(mut bytes) = place(drive, &log.key(log.next()), RECORD_LIMIT)? else { return Ok((false, None)) };
    let mut now = log.clone();
    let (mut grew, mut is_doubted) = (false, false);
    let (mut files, mut loose, mut ahead, mut cut) = (Vec::new(), Vec::new(), Vec::new(), None);
    // The hash after the places since the last entry that did not follow, as whoever signed that one saw it.
    let mut left: Option<Hash32> = None;
    loop {
        let key = now.key(now.next());
        match judge(&mut now, &bytes)? {
            Step::Held | Step::Refused => {
                (grew, is_doubted, left) = (true, false, None);
                loose.clear();
                files.push((key, bytes));
                files.drain(..).for_each(|(key, bytes): (String, Vec<u8>)| kept.put(&key, &bytes));
            }
            Step::Ahead => {
                (ahead, cut) = names_ahead(&now, drive, bytes, judge)?;
                break;
            }
            Step::Cut(device) => {
                cut = Some(device);
                break;
            }
            step => {
                if let Step::Loose(entry) = step {
                    is_doubted = true;
                    loose.extend((!files.is_empty() && left != Some(entry.prev)).then_some(entry.by));
                    left = Some(entry.hash);
                } else {
                    left = left.map(|left| passed_over(&left, &bytes));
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
    let is_behind = !files.is_empty() || !ahead.is_empty() || cut.is_some();
    let behind = is_behind.then(|| Behind { log: now.clone(), files, loose, is_doubted, ahead, cut });
    now.back(behind.as_ref().map_or(0, |behind| behind.files.len()));
    *log = now;
    Ok((grew, behind))
}

/// The file at the next place, and those behind it that are like it: so many can be settled at once. And whoever is known and signed one of them.
fn names_ahead<L: Places>(log: &L, drive: &dyn Drive, first: Vec<u8>, judge: &mut Judge<'_, L>) -> Result<(Vec<String>, Option<DeviceId>)> {
    let (mut far, mut out) = (log.clone(), vec![file_hash(&first)]);
    far.pass_over(&first);
    while out.len() < LOOKED_AT_MAX {
        let Some(bytes) = place(drive, &far.key(far.next()), RECORD_LIMIT)? else { break };
        match judge(&mut far, &bytes)? {
            Step::Ahead => out.push(file_hash(&bytes)),
            Step::Cut(device) => return Ok((out, Some(device))),
            Step::Passed | Step::Loose(_) => {}
            Step::Held | Step::Refused => break,
        }
        far.pass_over(&bytes);
    }
    Ok((out, None))
}

/// Applies the copies that this device has kept, up to the place `to`. Answers how many places were passed over at the end.
pub(crate) fn replay<L: Places>(log: &mut L, kept: &Kept, to: u64, judge: &mut Judge<'_, L>) -> Result<usize> {
    let mut passed = 0;
    while log.next() < to {
        let Some(bytes) = kept.get(&log.key(log.next())) else { break };
        match judge(log, &bytes)? {
            Step::Held | Step::Refused => passed = 0,
            Step::Ahead | Step::Cut(_) => break,
            Step::Passed | Step::Loose(_) => {
                log.pass_over(&bytes);
                passed += 1;
            }
        }
    }
    Ok(passed)
}

/// Two histories of a log, from the first place on where they are not the same.
pub(crate) struct Two<'a, L> {
    pub(crate) before: &'a L,
    pub(crate) mine: &'a L,
    pub(crate) theirs: &'a L,
    /// The entries of each that were not passed over.
    pub(crate) my_entries: Vec<Vec<u8>>,
    pub(crate) their_entries: Vec<Vec<u8>>,
    /// The place where they part.
    pub(crate) first: u64,
}

/// The word of whoever signed an entry of one history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    /// What it weighs where the two histories part.
    pub(crate) weight: u8,
    /// Whether the other history takes it from him.
    pub(crate) is_out: bool,
}

/// The weight of an owner, and in a space of a manager.
pub(crate) const HEAVIEST: u8 = 2;

/// The words of a history, whether it takes a right from somebody, and the newest key that it gives a space.
pub(crate) type Says = (Vec<Word>, bool, u32);

/// What one of two histories says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Side {
    pub(crate) words: Vec<Word>,
    /// The newest key that it gives a space.
    pub(crate) key: u32,
    /// Whether it has an entry at the place where the two part. The other one has only damage there, or nothing.
    pub(crate) has_first: bool,
    /// What speaks for it where all else is equal: that it takes a right from somebody.
    pub(crate) grade: u8,
    /// The hash of what it has where the two part.
    pub(crate) hash: Hash32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    Mine,
    Theirs,
    /// Nobody can tell.
    Open,
}

/// Which of two histories is the right one: the rules in the header of this module. The answer for the two in the other order is always the other one.
pub(crate) fn choose(mine: &Side, theirs: &Side) -> Choice {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let which = |mine_first: bool| if mine_first { Choice::Mine } else { Choice::Theirs };
    if theirs.words.is_empty() || mine.words.is_empty() {
        return which(theirs.words.is_empty());
    }
    let heaviest = mine.words.iter().chain(&theirs.words).map(|word| word.weight).max().unwrap_or(0);
    // Whether a side has a word of that weight, and whether one of them is of somebody who is in by the other history, too.
    let has = |side: &Side| {
        let mut heavy = side.words.iter().filter(|word| word.weight == heaviest).peekable();
        (heavy.peek().is_some(), heavy.any(|word| !word.is_out))
    };
    let ((my_word, my_in), (their_word, their_in)) = (has(mine), has(theirs));
    if my_word != their_word {
        return which(my_word);
    }
    if my_in != their_in {
        return which(my_in);
    }
    if !my_in {
        return Choice::Open;
    }
    match mine.key.cmp(&theirs.key).then(mine.has_first.cmp(&theirs.has_first)).then(mine.grade.cmp(&theirs.grade)).then(theirs.hash.as_bytes().cmp(mine.hash.as_bytes())) {
        Greater | Equal => Choice::Mine,
        Less => Choice::Theirs,
    }
}

/// What became of a log that was compared with the drive.
pub(crate) enum Mended<L> {
    /// The drive has what this device has read, or has it again.
    Whole,
    /// The drive is right. The log up to the place where the two part: read on from there. The entries that this device has read are lost.
    Theirs(L),
    /// Nobody can tell ([`Choice::Open`]): the key of the place where they part.
    Open(String),
}

/// Compares the places of `mine`, which this device knows from its copies, with those on the drive. `start` is the log before the first place that is
/// compared. Puts back what is damaged or gone, or answers that the drive is right. `of`: what the log is called in [`Kept::lose`].
pub(crate) fn mend<L: Places>(
    of: &str,
    (start, mine): (&L, &L),
    drive: &dyn Drive,
    kept: &Kept,
    judge: &mut Judge<'_, L>,
    says: &dyn Fn(&Two<'_, L>) -> [Says; 2],
) -> Result<Mended<L>> {
    let (mut other, mut is_left) = (BTreeMap::new(), start.next() > 0);
    for number in start.next()..mine.next() {
        let key = mine.key(number);
        let there = place(drive, &key, RECORD_LIMIT)?;
        is_left |= there.is_some();
        if kept.get(&key).is_some_and(|copy| there.as_ref() != Some(&copy)) {
            other.insert(number, there);
        }
    }
    if !is_left {
        // Nothing is left: somebody took the whole log away, and it is not for this device to bring it back.
        return Err(corrupt(&mine.key(0), "it is not there any more"));
    }
    if other.is_empty() {
        return Ok(Mended::Whole);
    }
    // The place where they part. The same entry in other bytes is no other one.
    let (mut before, mut passed) = (start.clone(), 0);
    let first = loop {
        let number = before.next();
        if number >= mine.next() {
            return Ok(Mended::Whole);
        }
        if let Some(there) = other.get(&number) {
            let mut trial = before.clone();
            let held = there.as_ref().map(|bytes| judge(&mut trial, bytes));
            if !matches!(held, Some(Ok(Step::Held | Step::Refused))) || trial.hash_after(number) != mine.hash_after(number) {
                break number;
            }
        }
        let Some(copy) = kept.get(&before.key(number)) else { return Ok(Mended::Whole) };
        match judge(&mut before, &copy)? {
            Step::Held | Step::Refused => passed = 0,
            _ => {
                before.pass_over(&copy);
                passed += 1;
            }
        }
    };
    let (mut theirs, mut their_entries) = (before.clone(), Vec::new());
    while let Some(bytes) = place(drive, &theirs.key(theirs.next()), RECORD_LIMIT)? {
        match judge(&mut theirs, &bytes) {
            Ok(Step::Held | Step::Refused) => their_entries.push(bytes),
            Ok(Step::Passed | Step::Loose(_)) => theirs.pass_over(&bytes),
            Ok(Step::Ahead | Step::Cut(_)) => break,
            // An entry like any other: whoever signed it may be out by what this device has read.
            Err(e) if is_newer(&e) => {
                their_entries.push(bytes);
                break;
            }
            Err(e) => return Err(e),
        }
    }
    let my_entries = (first..mine.next()).filter(|number| mine.holds(*number)).filter_map(|number| kept.get(&mine.key(number))).collect();
    let first_there = other.get(&first).cloned().flatten();
    let has_first = first_there.is_some() && first_there.as_ref() == their_entries.first();
    let two = Two { before: &before, mine, theirs: &theirs, my_entries, their_entries, first };
    let [mine_says, theirs_say] = says(&two);
    let side = |(words, takes, key): Says, has_first, log: &L| Side { words, key, has_first, grade: u8::from(takes), hash: log.hash_after(first).unwrap_or(Hash32::ZERO) };
    match choose(&side(mine_says, mine.holds(first), mine), &side(theirs_say, has_first, &theirs)) {
        Choice::Mine => {
            for number in first..mine.next() {
                let key = mine.key(number);
                if let Some(copy) = kept.get(&key).filter(|copy| other.contains_key(&number) || !matches!(place(drive, &key, RECORD_LIMIT), Ok(Some(there)) if there == *copy)) {
                    put_back(drive, &key, &copy);
                }
            }
            Ok(Mended::Whole)
        }
        Choice::Theirs => {
            for (number, bytes) in (first..).zip(&two.my_entries) {
                kept.lose(of, number, bytes);
            }
            (first..mine.next()).for_each(|number| kept.forget(&mine.key(number)));
            before.back(passed);
            Ok(Mended::Theirs(before))
        }
        Choice::Open => Ok(Mended::Open(mine.key(first))),
    }
}

/// Writes nothing over the files behind the last entry of a log that `is_mine` says this device signed, also behind a gap: they are left from a
/// history that was not the right one, and look like a sign of damage to the others. Not one that is among the copies: another window of this device
/// has just added it. Answers whether there were any.
pub(crate) fn take_back<L: Places>(
    log: &L,
    behind: Option<&Behind<L>>,
    folder: &str,
    (drive, kept): (&dyn Drive, &Kept),
    is_mine: impl Fn(&[u8]) -> bool,
) -> Result<bool> {
    let mut any = false;
    let is_left = |key: &str, bytes: &Vec<u8>| is_mine(bytes) && kept.get(key).as_ref() != Some(bytes);
    for (key, bytes) in behind.iter().flat_map(|behind| &behind.files).filter(|(key, bytes)| is_left(key, bytes)) {
        any |= clear(drive, key, bytes)?;
    }
    let end = behind.map_or(log.next(), |behind| behind.log.next());
    for key in behind_a_gap(drive, folder, end, true, |number| log.key(number))?.into_iter().map(|number| log.key(number)) {
        if let Some(bytes) = place(drive, &key, RECORD_LIMIT)?.filter(|bytes| is_left(&key, bytes)) {
            any |= clear(drive, &key, &bytes)?;
        }
    }
    Ok(any)
}

/// Writes nothing over the file at `key` while it has these bytes.
pub(crate) fn clear(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<bool> {
    // The tag before the bytes: a file that is exchanged in between is left alone.
    let Ok(Some(tag)) = drive.head(key).map(|there| there.etag) else { return Ok(false) };
    let limit = Limit::new("a file that was signed here", bytes.len() as u64);
    if place(drive, key, limit)?.as_deref() != Some(bytes) {
        return Ok(false);
    }
    Ok(drive.put_if(key, b"", &Precondition::Matches(tag)).is_ok())
}

/// Whether the drive ends the log where this device knows it to end, and still has the damage that this device has passed over: another one may have
/// mended that since. Asked before an entry is added: behind a gap, or behind other places, nobody would read it.
pub(crate) fn is_whole<L: Places>(log: &L, drive: &dyn Drive, kept: &Kept) -> Result<bool> {
    let Some(last) = log.next().checked_sub(1) else { return Ok(true) };
    for number in log.passed(PASSED_LOOKED_AT).into_iter().chain([last]) {
        let key = log.key(number);
        let there = place(drive, &key, RECORD_LIMIT)?;
        if there.is_none() || kept.get(&key).is_some_and(|copy| there != Some(copy)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How many places one listing asks for when only the next ones are looked at.
pub(crate) const BLOCK: u64 = 1_000;

/// The files behind the end `end` of a log, up to the most that are looked at: something that a device of the account signed there says that a place is
/// missing. None when the next place is taken: it came just now. `near`: only this block of places and the next one.
pub(crate) fn behind_a_gap(drive: &dyn Drive, folder: &str, end: u64, near: bool, key: impl Fn(u64) -> String) -> Result<Vec<u64>> {
    let mut found = Vec::new();
    let blocks = if near { vec![format!("{folder}{:09}", end / BLOCK), format!("{folder}{:09}", end / BLOCK + 1)] } else { vec![folder.to_string()] };
    for prefix in blocks {
        found.extend(numbers(drive, folder, &prefix, end, &key)?.into_iter().map(|there| there.number));
    }
    if found.first() == Some(&end) {
        found.clear();
    }
    found.truncate(LOOKED_AT_MAX);
    Ok(found)
}

/// Whether something that was to be said again is done with: it was said, or it does not hold any more.
pub(crate) fn is_settled(said: &Result<()>) -> bool {
    matches!(said, Ok(()) | Err(DriveError::Denied { .. } | DriveError::Conflict { .. } | DriveError::NotFound { .. }))
}

pub(crate) fn damaged(key: &str, why: impl std::fmt::Display) -> DriveError {
    corrupt(key, format!("{why}. A device that has read more of it puts it right"))
}

pub(crate) fn forked(key: &str) -> DriveError {
    corrupt(
        key,
        "two who could do it have put each other out, and nobody can tell who was first. This device goes on with what it has read, and adds nothing. \
         When the others know what this device knows, delete the file, and the device puts the first entry back. When they do not, join this device \
         again with a new code",
    )
}

/// What to say when a device that is known and not out signed something `at` that names what is not there.
pub(crate) fn cut_short(at: &str, device: &DeviceId) -> DriveError {
    let device = hex(device.as_bytes());
    damaged(at, format!("the device {device} signed it, and it names a state of the members that is not there: their list was cut, or that device pretends it and has to be removed"))
}

/// Writes `bytes` at `key` when nothing is there, or when they are there already: a drive that sends a write again can refuse the second one because
/// the first is there.
pub(crate) fn add(drive: &dyn Drive, key: &str, bytes: &[u8]) -> Result<bool> {
    Ok(create(drive, key, bytes)? || read(drive, key, RECORD_LIMIT).is_ok_and(|there| there.as_deref() == Some(bytes)))
}

#[cfg(test)]
#[path = "places_test.rs"]
mod places_test;
