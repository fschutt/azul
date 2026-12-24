//! A drive, a disk and dice for the tests: everything that can go wrong with them does, by the dice, so that a seed always gives the same run.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Mutex, MutexGuard},
};

use crate::{
    ground::{Care, Changing, ChangingOwn, Etag, Ground, Line, Noted, Own, Page, Put, Right, Shelf, ShelfTrouble, Trouble, When},
    ids::Dice,
};

/// Splitmix64.
#[derive(Debug, Clone)]
pub(crate) struct Roll(pub(crate) u64);

impl Dice for Roll {
    fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

impl Roll {
    pub(crate) fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.roll() % (n.max(1) as u64)).unwrap()
    }

    pub(crate) fn percent(&mut self, chance: usize) -> bool {
        self.below(100) < chance
    }

    pub(crate) fn of<'a, T>(&mut self, from: &'a [T]) -> Option<&'a T> {
        if from.is_empty() { None } else { from.get(self.below(from.len())) }
    }
}

pub(crate) fn locked<T>(it: &Mutex<T>) -> MutexGuard<'_, T> {
    // A test runs in one thread: whoever finds the lock taken has asked for it twice.
    it.try_lock().expect("something was asked while the book was locked")
}

/// Something that was sent and has not arrived.
#[derive(Debug, Clone)]
pub(crate) enum Late {
    File(String, Vec<u8>, When),
    Line(String, String),
}

/// The drive of the group.
#[derive(Debug, Clone, Default)]
pub(crate) struct Bucket {
    pub(crate) files: BTreeMap<String, (Vec<u8>, u64)>,
    pub(crate) logs: BTreeMap<String, Vec<(String, u64)>>,
    pub(crate) late: VecDeque<Late>,
    /// No version and no mark is ever given twice.
    pub(crate) next: u64,
    /// The planted fault: the drive does not look whether a file is there.
    pub(crate) overwrites: bool,
}

impl Bucket {
    pub(crate) fn write(&mut self, name: &str, bytes: &[u8], when: &When) -> Put {
        let there = self.files.get(name).map(|(_, etag)| Etag(etag.to_string()));
        let can = match when {
            When::New => there.is_none(),
            When::Still(etag) => there.as_ref() == Some(etag),
        };
        if !can && !self.overwrites {
            return Put::Theirs;
        }
        self.next += 1;
        self.files.insert(name.to_owned(), (bytes.to_vec(), self.next));
        Put::Done(Etag(self.next.to_string()))
    }

    pub(crate) fn line(&mut self, log: &str, text: &str) {
        self.next += 1;
        self.logs.entry(log.to_owned()).or_default().push((text.to_owned(), self.next));
    }

    /// What was on its way arrives.
    pub(crate) fn arrive(&mut self) {
        match self.late.pop_front() {
            Some(Late::File(name, bytes, when)) => drop(self.write(&name, &bytes, &when)),
            Some(Late::Line(log, text)) => self.line(&log, &text),
            None => {}
        }
    }
}

/// What the way to the drive does with one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    Fine,
    /// The call did not arrive.
    CutBefore,
    /// The call arrived, the answer did not.
    CutAfter,
    /// Neither did, but the call still will.
    Late,
}

/// The way from one device to the drive. `way` is asked before every call, and can do other things in between.
pub(crate) struct Link<'a> {
    pub(crate) bucket: &'a Mutex<Bucket>,
    pub(crate) way: &'a (dyn Fn() -> Way + Send + Sync),
}

pub(crate) fn fine() -> Way {
    Way::Fine
}

fn cut() -> Trouble {
    Trouble::NotReached("the line was cut".to_owned())
}

impl Ground for Link<'_> {
    fn right(&self) -> Right {
        Right::Write
    }

    fn list(&self, below: &str) -> Result<Vec<(String, Etag)>, Trouble> {
        if (self.way)() != Way::Fine {
            return Err(cut());
        }
        let bucket = locked(self.bucket);
        let files = bucket.files.iter().filter(|(name, _)| name.starts_with(below));
        Ok(files.map(|(name, (_, etag))| (name.clone(), Etag(etag.to_string()))).collect())
    }

    fn read(&self, name: &str) -> Result<Option<(Vec<u8>, Etag)>, Trouble> {
        if (self.way)() != Way::Fine {
            return Err(cut());
        }
        Ok(locked(self.bucket).files.get(name).map(|(bytes, etag)| (bytes.clone(), Etag(etag.to_string()))))
    }

    fn write(&self, name: &str, bytes: &[u8], when: &When) -> Result<Put, Trouble> {
        let way = (self.way)();
        let mut bucket = locked(self.bucket);
        match way {
            Way::Fine => Ok(bucket.write(name, bytes, when)),
            Way::CutBefore => Err(cut()),
            Way::CutAfter => {
                drop(bucket.write(name, bytes, when));
                Err(cut())
            }
            Way::Late => {
                bucket.late.push_back(Late::File(name.to_owned(), bytes.to_vec(), when.clone()));
                Err(cut())
            }
        }
    }

    fn note(&self, log: &str, text: &str) -> Noted {
        let way = (self.way)();
        let mut bucket = locked(self.bucket);
        match way {
            Way::Fine => {
                bucket.line(log, text);
                Noted::Done
            }
            Way::CutBefore => Noted::Not(cut()),
            Way::CutAfter => {
                bucket.line(log, text);
                Noted::Unsure(cut())
            }
            Way::Late => {
                bucket.late.push_back(Late::Line(log.to_owned(), text.to_owned()));
                Noted::Unsure(cut())
            }
        }
    }

    fn lines(&self, log: &str, from: u64) -> Result<Page, Trouble> {
        if (self.way)() != Way::Fine {
            return Err(cut());
        }
        // Pages of seven, so that a run has more than one.
        const PAGE: usize = 7;
        let bucket = locked(self.bucket);
        let all = bucket.logs.get(log).map(Vec::as_slice).unwrap_or_default();
        let first = usize::try_from(from.max(1) - 1).unwrap();
        let lines: Vec<Line> = all
            .iter()
            .enumerate()
            .skip(first)
            .take(PAGE)
            .map(|(at, (text, mark))| Line { number: at as u64 + 1, text: text.clone(), mark: mark.to_string() })
            .collect();
        let next = (first + PAGE < all.len()).then_some((first + PAGE) as u64 + 1);
        Ok(Page { lines, next })
    }
}

/// A file that must not come back from the past, with what the file system knows of it, and what was written down of that.
#[derive(Debug, Clone)]
pub(crate) struct Sealed {
    pub(crate) bytes: Vec<u8>,
    pub(crate) inode: u64,
    pub(crate) sealed: u64,
}

/// The folder of a device.
#[derive(Debug, Clone, Default)]
pub(crate) struct Files {
    pub(crate) files: BTreeMap<String, Vec<u8>>,
    pub(crate) own: BTreeMap<String, Sealed>,
    /// What was not yet safe on the disk: the name, and what was there before.
    pub(crate) unsafe_yet: Vec<(String, Option<Vec<u8>>)>,
    pub(crate) next_inode: u64,
    pub(crate) is_full: bool,
    /// The computer is going down: nothing reaches the disk any more.
    pub(crate) is_dying: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Disk(pub(crate) Mutex<Files>);

impl Disk {
    /// A power cut: what was not safe yet is there, or is as it was before, or is half a file.
    pub(crate) fn power_cut(&self, dice: &mut Roll) {
        let mut files = locked(&self.0);
        files.is_dying = false;
        if dice.percent(5) {
            // Between a file and the note of what the file system knows of it.
            files.own.values_mut().for_each(|own| own.sealed = 0);
        }
        for (name, before) in std::mem::take(&mut files.unsafe_yet).into_iter().rev() {
            match dice.below(6) {
                0 => match before {
                    Some(before) => drop(files.files.insert(name, before)),
                    None => drop(files.files.remove(&name)),
                },
                1 => {
                    if let Some(bytes) = files.files.get_mut(&name) {
                        bytes.truncate(bytes.len() / 2);
                    }
                }
                _ => {}
            }
        }
    }

    /// The same files on another disk, or from a backup. `is_noticed`: the file system gives them new numbers, as every one does.
    pub(crate) fn copied(from: &Files, is_noticed: bool, inode: u64) -> Files {
        let mut files = Files { is_full: false, is_dying: false, next_inode: inode, ..from.clone() };
        if is_noticed {
            for own in files.own.values_mut() {
                files.next_inode += 1;
                own.inode = files.next_inode;
            }
        }
        files
    }
}

impl Files {
    fn can_write(&self) -> Result<(), ShelfTrouble> {
        if self.is_full || self.is_dying { Err(ShelfTrouble::Full) } else { Ok(()) }
    }
}

impl Shelf for Disk {
    fn load(&self, name: &str) -> Result<Option<Vec<u8>>, ShelfTrouble> {
        Ok(locked(&self.0).files.get(name).cloned())
    }

    fn change(&self, name: &str, change: &mut Changing<'_>) -> Result<(), ShelfTrouble> {
        let mut files = locked(&self.0);
        let before = files.files.get(name).cloned();
        let (bytes, care) = change(before.clone())?;
        files.can_write()?;
        match care {
            // Safe on the disk, with everything that was written to this file before.
            Care::OnlyCopy => files.unsafe_yet.retain(|(other, _)| other != name),
            Care::OnTheDrive => files.unsafe_yet.push((name.to_owned(), before)),
        }
        files.files.insert(name.to_owned(), bytes);
        Ok(())
    }

    fn change_own(&self, name: &str, change: &mut ChangingOwn<'_>) -> Result<(), ShelfTrouble> {
        let mut files = locked(&self.0);
        let own = match files.own.get(name).cloned() {
            None => Own::Nothing,
            Some(own) if own.inode == own.sealed => Own::Ours(own.bytes),
            Some(own) => Own::Foreign(own.bytes),
        };
        let bytes = change(own)?;
        files.can_write()?;
        files.next_inode += 1;
        let inode = files.next_inode;
        files.own.insert(name.to_owned(), Sealed { bytes, inode, sealed: inode });
        Ok(())
    }

    fn forget(&self, name: &str, can_go: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), ShelfTrouble> {
        let mut files = locked(&self.0);
        files.can_write()?;
        if !files.files.get(name).is_some_and(|bytes| can_go(bytes)) {
            return Ok(());
        }
        if let Some(before) = files.files.remove(name) {
            files.unsafe_yet.push((name.to_owned(), Some(before)));
        }
        Ok(())
    }

    fn names(&self, below: &str) -> Result<Vec<String>, ShelfTrouble> {
        Ok(locked(&self.0).files.keys().filter(|name| name.starts_with(below)).cloned().collect())
    }
}
