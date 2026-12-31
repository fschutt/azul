//! The entries that a device has come past, as hashes.
//!
//! After a restore a device has to know which entry its own history and that of the storage both have. Numbers do not say it. Example: a
//! hacked server shows one computer the false entries 91 to 97, and all others the true ones, 91 to 95. The operator sets the storage back to
//! the true entry 95. That computer had an entry 95 too, another one: its history left the true one after 90. If it went on from 95, it would
//! take the files that the true 91 to 95 have brought for deleted, because it never had them, and would delete them for everybody.
//!
//! So a device writes down the hashes of its own history: the last [`KEPT_IN_A_ROW`] entries, and before them single ones, each about twice
//! as far back as the one after it. When the entry that both have was left out, an older one is found. Then a file may come back or lie there
//! twice, and none is lost, because the program offers no deletion then ([`crate::Deletions`]).
//!
//! An entry that the device has read stands here with its number and its name, so it can be fetched. One that it only knows from the list of a
//! checkpoint has a hash and nothing else. That it lies in the history is the word of the one who made the checkpoint, and he may write in the
//! space anyway.

use azlin_seams::Hash48;

use crate::body::Kind;
use crate::check::Checked;
use crate::names::{EntryName, EntryNumber, EntryRef, LogPoint, Replaced};

/// So many of the last entries are kept without a gap.
pub const KEPT_IN_A_ROW: u64 = 256;

/// The own history of a device, the oldest entry first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct History {
    pub(crate) passed: Vec<Passed>,
}

/// An entry that the device has come past.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Passed {
    /// Two entries that follow each other in the log have two ranks in a row. Where the device has left some out there is a gap.
    pub(crate) rank: u64,
    pub(crate) hash: Hash48,
    /// `None` for one that the device only knows from the list of a checkpoint.
    pub(crate) read: Option<Found>,
}

/// Where an entry lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) number: EntryNumber,
    pub(crate) name: EntryName,
    pub(crate) replaced: Replaced,
    /// It is a checkpoint, or the first entry of a checkpoint's list. A prune keeps those ([`crate::Origins::in_use`]).
    pub(crate) stays: bool,
}

/// How an entry comes after the last one that is noted.
#[derive(Clone, Copy)]
enum Comes {
    /// Directly.
    Next,
    /// With others in between that are not noted.
    AfterAGap,
}

impl Found {
    fn at(entry: &EntryRef, stays: bool) -> Found {
        Found {
            number: entry.point.number,
            name: entry.name,
            replaced: entry.replaced,
            stays,
        }
    }

    /// The entry that has this hash and lies here.
    const fn entry(&self, hash: Hash48) -> EntryRef {
        EntryRef {
            point: LogPoint {
                number: self.number,
                hash,
            },
            name: self.name,
            replaced: self.replaced,
        }
    }
}

impl History {
    /// Notes these entries, each one after the one before it in the log.
    ///
    /// Somebody can have set the files back over an entry that nobody can read. Such a one is not noted, and there is a gap at its place.
    pub(crate) fn go_on<'c>(&mut self, way: impl Iterator<Item = &'c Checked>) {
        for entry in way {
            let mut stays = false;
            let mut comes = match self.passed.last().and_then(|last| last.read) {
                Some(last) if entry.body().before.highest() > last.number.get() => Comes::AfterAGap,
                Some(_) | None => Comes::Next,
            };
            if let Kind::Checkpoint { start, listed, .. } = &entry.body().kind {
                stays = true;
                // Its list has what lies in between.
                comes = Comes::Next;
                if self.passed.is_empty() {
                    let found = Found::at(start, true);
                    self.add(start.point.hash, Some(found), Comes::Next);
                }
                // The list begins before the last entry that is here, or right after it.
                let last = self.passed.last().map(|it| it.hash);
                let known = listed.iter().rposition(|hash| Some(*hash) == last);
                for hash in listed.iter().skip(known.map_or(0, |at| at + 1)) {
                    self.add(*hash, None, Comes::Next);
                }
            }
            let entry = entry.entry();
            self.add(entry.point.hash, Some(Found::at(entry, stays)), comes);
            self.thin_out();
        }
    }

    fn add(&mut self, hash: Hash48, read: Option<Found>, comes: Comes) {
        let rank = match self.passed.last_mut() {
            Some(last) if last.hash == hash => {
                last.read = last.read.or(read);
                return;
            }
            Some(last) => last.rank.saturating_add(match comes {
                Comes::Next => 1,
                Comes::AfterAGap => 2,
            }),
            None => 0,
        };
        self.passed.push(Passed { rank, hash, read });
    }

    pub(crate) fn has(&self, hash: &Hash48) -> bool {
        self.passed.iter().any(|it| it.hash == *hash)
    }

    /// Whether the device has come past just this entry. Of one that it only knows from the list of a checkpoint it has nothing but the hash.
    pub(crate) fn has_come_past(&self, entry: &EntryRef) -> bool {
        self.passed.iter().any(|it| {
            it.hash == entry.hash() && it.read.is_none_or(|found| found.entry(it.hash) == *entry)
        })
    }

    /// The entries that can be fetched.
    pub(crate) fn read(&self) -> impl Iterator<Item = EntryRef> + '_ {
        let read = |it: &Passed| it.read.map(|found| found.entry(it.hash));
        self.passed.iter().filter_map(read)
    }

    /// Whether an entry with this number would be here if it was in the history of this device. Before the last [`KEPT_IN_A_ROW`] entries
    /// some are left out, so there nobody can say it.
    pub(crate) fn would_have(&self, number: EntryNumber) -> bool {
        let mut lowest = None;
        let mut later = None;
        for it in self.passed.iter().rev() {
            if later.is_some_and(|later| it.rank.saturating_add(1) != later) {
                break;
            }
            later = Some(it.rank);
            lowest = it.read.map(|read| read.number).or(lowest);
        }
        lowest.is_some_and(|lowest| lowest <= number)
    }

    /// The entries after `common` that lie, by their numbers, in a copy that ends with `end`. `common` is one of these entries, or there is
    /// none that both histories have.
    pub(crate) fn after(&self, common: Option<LogPoint>, end: EntryNumber) -> &[Passed] {
        let from = common.and_then(|common| {
            let same = |it: &Passed| it.hash == common.hash;
            self.passed.iter().rposition(same).map(|at| at + 1)
        });
        let inside = |it: &Passed| it.read.is_some_and(|read| read.number <= end);
        let to = self.passed.iter().rposition(inside).map_or(0, |at| at + 1);
        self.passed.get(from.unwrap_or(0)..to).unwrap_or_default()
    }

    /// The history up to an entry of it. What came later is false or lost, and a later restore must not find it here.
    pub(crate) fn up_to(&self, end: &Checked) -> History {
        let entry = end.entry();
        let point = entry.point;
        let same = |it: &Passed| it.hash == point.hash;
        let before = |it: &Passed| it.read.is_some_and(|read| read.number < point.number);
        let mut passed = self.passed.iter();
        if let Some(at) = passed.clone().rposition(same) {
            let passed = passed.take(at + 1).copied().collect();
            return History { passed };
        }
        // It was left out, and so was what lies directly before it.
        let kept = passed.rposition(before).map_or(0, |at| at + 1);
        let mut passed: Vec<Passed> = self.passed.iter().take(kept).copied().collect();
        let rank = passed.last().map_or(0, |last| last.rank.saturating_add(2));
        let stays = matches!(end.body().kind, Kind::Checkpoint { .. });
        passed.push(Passed {
            rank,
            hash: point.hash,
            read: Some(Found::at(entry, stays)),
        });
        History { passed }
    }

    /// Leaves out most of what lies far back. A prune deletes single entries and no checkpoints, so of the checkpoints as many are kept as of
    /// all the others.
    fn thin_out(&mut self) {
        let newest = self.passed.last().map_or(0, |last| last.rank);
        let far_back = |it: &Passed| newest.saturating_sub(it.rank) >= KEPT_IN_A_ROW;
        let in_a_row = self.passed.partition_point(far_back);
        if in_a_row == 0 {
            return;
        }
        let last_ones = self.passed.split_off(in_a_row);
        let (staying, others): (Vec<Passed>, Vec<Passed>) = self
            .passed
            .drain(..)
            .partition(|it| it.read.is_some_and(|read| read.stays));
        self.passed.extend(far_apart(staying, newest));
        self.passed.extend(far_apart(others, newest));
        self.passed.sort_unstable_by_key(|it| it.rank);
        self.passed.extend(last_ones);
    }
}

/// Of three entries in a row the middle one goes when the first lies at most twice as far back as the last.
///
/// Both distances grow by the same number with each new entry, so what was close enough once stays so. For a million entries about 25 are
/// left.
fn far_apart(entries: Vec<Passed>, newest: u64) -> Vec<Passed> {
    let back = |it: &Passed| newest.saturating_sub(it.rank);
    let mut kept: Vec<Passed> = Vec::new();
    for entry in entries.into_iter().rev() {
        while let [.., later, _] = kept.as_slice() {
            if back(&entry) > back(later).saturating_mul(2) {
                break;
            }
            kept.pop();
        }
        kept.push(entry);
    }
    kept
}

#[cfg(test)]
#[path = "history_test.rs"]
mod history_test;
