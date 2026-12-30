//! How many files may go before a person is asked.
//!
//! The disk with the folder is unplugged. A program with a fault sees an empty folder and makes an entry without files. The entry is real,
//! and every other computer would delete. So both sides ask here, by the same numbers: the device that makes an entry asks **before** it
//! makes it, and each device that gets one asks before it takes a file away.
//!
//! | what | from when on somebody is asked |
//! |---|---|
//! | a lot of the folder | more than 10 files, and more than half of all |
//! | all of it | from 2 files on |
//! | a folder that is still there and empty now | from 2 files on |
//! | many at once | more than 200 files changed or gone within five minutes, from one device |
//! | it looks like blackmail | 10 files that could be read and cannot be read any more, within five minutes. Only the device that makes the entry sees it |
//!
//! The first three are asked twice: for the entry, and for all that is gone since the day before ([`Change::day_before`]). A program with a
//! fault that deletes 40 files in every hour makes no entry above the numbers, and its day is above them.
//!
//! Nobody is asked about an entry with a yes that counts: a passkey over it in the entry, a [`azlin_space_log::kind::Kind::Yes`] after it,
//! or the right of an app to clear a folder. The caller checks these, and asks here for all other entries.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::Duration,
};

use azlin_space_log::VersionId;

/// Up to so many files go without a question, unless they are all of them.
pub const FEW: u64 = 10;
/// So many files are "all of a folder". A folder with one file is emptied every day.
pub const ALL_FROM: u64 = 2;
/// More files than this, changed or gone within [`AT_ONCE`], are too many.
pub const MANY_AT_ONCE: u64 = 200;
/// So many files that cannot be read any more within [`AT_ONCE`] look like blackmail.
pub const UNREADABLE_FROM: u64 = 10;
/// What counts as "at once".
pub const AT_ONCE: Duration = Duration::from_secs(5 * 60);
/// How far back [`Change::day_before`] lies.
pub const A_DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The files of a space at one entry. A path has a slash between its names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files<'a> {
    pub files: BTreeMap<&'a str, VersionId>,
    /// The folders that are there, also the empty ones.
    pub folders: BTreeSet<&'a str>,
}

/// An entry that is to be made, or one that came.
#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
    pub before: &'a Files<'a>,
    pub after: &'a Files<'a>,
    /// The files [`A_DAY`] before this entry, or at the last yes of a person when that was later. For somebody who was away for a year it is
    /// the day before **this** entry and not the day on which he was here last: ten files in each of 400 entries are a year of work.
    pub day_before: &'a Files<'a>,
    /// How many files the device that makes the entry has changed or taken away within [`AT_ONCE`], with this entry ([`Recently`]).
    pub at_once: u64,
    pub unreadable: Unreadable,
}

/// Files that could be read before and look like noise now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// This device makes the entry, and has counted them within [`AT_ONCE`].
    Counted(u64),
    /// The entry came from another device, which has asked its own person.
    NotSeen,
}

/// Why a person is asked. Until the answer this device takes nothing of the entry, keeps its files and goes on with its own state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// "Anna's laptop wants to delete 4,000 of 4,200 files."
    Gone { taken: u64, of: u64, since: Since },
    /// Every file of a folder that is still there is gone.
    Emptied {
        folder: String,
        taken: u64,
        since: Since,
    },
    /// So many files were changed or are gone within five minutes.
    AtOnce { files: u64 },
    /// So many files cannot be read any more.
    LooksLikeBlackmail { files: u64 },
}

/// From where on the files are counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Since {
    TheEntryBefore,
    /// See [`Change::day_before`].
    TheDayBefore,
}

/// Whether a person has to say yes to a change. `None`: it goes without a question.
#[must_use]
pub fn question(change: &Change<'_>) -> Option<Question> {
    if let Unreadable::Counted(files @ UNREADABLE_FROM..) = change.unreadable {
        return Some(Question::LooksLikeBlackmail { files });
    }
    lost(change.before, change.after, Since::TheEntryBefore)
        .or_else(|| lost(change.day_before, change.after, Since::TheDayBefore))
        .or_else(|| {
            let files = change.at_once;
            (files > MANY_AT_ONCE).then_some(Question::AtOnce { files })
        })
}

/// How many files are gone from one state to a later one, and out of how many. A file with another name is not gone. This is what the open
/// part of an entry says ([`azlin_space_log::Losses`]).
#[must_use]
pub fn losses(before: &Files<'_>, after: &Files<'_>) -> (u64, u64) {
    (count(&gone(before, after)), before.files.len() as u64)
}

fn lost(before: &Files<'_>, after: &Files<'_>, since: Since) -> Option<Question> {
    let gone = gone(before, after);
    let (taken, of) = (count(&gone), before.files.len() as u64);
    let is_a_lot = taken > FEW && taken.saturating_mul(2) > of;
    let is_all = taken >= ALL_FROM && taken >= of;
    if is_a_lot || is_all {
        return Some(Question::Gone { taken, of, since });
    }
    let (folder, taken) = emptied(&gone, before, after)?;
    Some(Question::Emptied {
        folder: folder.to_owned(),
        taken,
        since,
    })
}

fn count(paths: &BTreeSet<&str>) -> u64 {
    paths.len() as u64
}

/// The paths of `before` whose file is neither there nor anywhere else in `after`.
fn gone<'a>(before: &Files<'a>, after: &Files<'_>) -> BTreeSet<&'a str> {
    // What came to a path that did not exist. One new file is the new place of one old file and not of two: whoever deletes nine of ten
    // copies and moves the last one has deleted nine.
    let mut arrived: BTreeMap<VersionId, u64> = BTreeMap::new();
    for (path, version) in &after.files {
        if !before.files.contains_key(path) {
            *arrived.entry(*version).or_default() += 1;
        }
    }
    let mut gone = BTreeSet::new();
    for (path, version) in &before.files {
        if after.files.contains_key(path) {
            continue;
        }
        match arrived.get_mut(version) {
            Some(places @ 1..) => *places -= 1,
            Some(0) | None => {
                gone.insert(*path);
            }
        }
    }
    gone
}

/// The outermost folder that is still there and has lost each of its files, with their number.
///
/// Whoever deletes a folder takes the folder away too, and is not asked about it. A tool, a broken disk or an attack takes the files out
/// one by one and leaves it.
fn emptied<'a>(
    gone: &BTreeSet<&'a str>,
    before: &Files<'a>,
    after: &Files<'_>,
) -> Option<(&'a str, u64)> {
    let mut taken: BTreeMap<&str, u64> = BTreeMap::new();
    for folder in gone.iter().flat_map(|path| folders_of(path)) {
        *taken.entry(folder).or_default() += 1;
    }
    taken.retain(|folder, taken| *taken >= ALL_FROM && after.folders.contains(folder));
    if taken.is_empty() {
        return None;
    }
    let mut there: BTreeMap<&str, u64> = BTreeMap::new();
    for folder in before.files.keys().flat_map(|path| folders_of(path)) {
        if taken.contains_key(folder) {
            *there.entry(folder).or_default() += 1;
        }
    }
    taken
        .into_iter()
        .find(|(folder, taken)| there.get(folder) == Some(taken))
}

/// The folders in which a file lies, the outermost first: `a/b/c.txt` lies in `a` and in `a/b`.
fn folders_of(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').filter_map(|(at, _)| path.get(..at))
}

/// What one device has changed or taken away in the last minutes.
///
/// The times are from the clock of that device that only runs forward, or from the entries of another device in their order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recently(VecDeque<(Duration, u64)>);

impl Recently {
    /// Counts these files too, and says how many it are within [`AT_ONCE`]. A time before the last one counts as the last one: a clock that
    /// was set back makes the window no shorter.
    pub fn count(&mut self, at: Duration, files: u64) -> u64 {
        let at = self.0.back().map_or(at, |(last, _)| at.max(*last));
        self.0.push_back((at, files));
        while let Some((first, _)) = self.0.front() {
            if at.saturating_sub(*first) < AT_ONCE {
                break;
            }
            self.0.pop_front();
        }
        self.0
            .iter()
            .fold(0, |sum, (_, files)| sum.saturating_add(*files))
    }

    /// A person has said yes. Everything before that is settled.
    pub fn said_yes(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
#[path = "question_test.rs"]
mod tests;
