//! The restores that a storage went through, and what is left of a device's own state after them
//! (planning/architecture.md section 2.17 "What a restore re-anchors", section 5.13 "The only way back is a
//! restore", section 6.10 V3).
//!
//! An example. A laptop was off for two weeks. It stands at entry 97 of a list, and it knows no restore.
//! Meanwhile the storage went back to entry 90 (restore 1), others wrote on, and the storage was set back
//! again, to entry 99 (restore 2). The numbers alone say that the storage is ahead of the laptop. In truth
//! the laptop's own entries 91 to 97 are gone, and it has to offer them again.
//!
//! The signed rows say so. The row of restore 2 names the restore in whose history its entry stands
//! ([`RestoreRow::before`]), and that is restore 1. The row of restore 1 names 0, and that is where the
//! laptop stands. The lowest end on this way is 90, so the two histories have the entries up to 90 in common.
//!
//! The other way round: somebody finds a better copy later, which was made before restore 1 and ends with
//! entry 95. Restore 2 brings that one, and its row names 0. Now the laptop has the entries up to 95 in
//! common with the storage. Another device followed restore 1 and wrote 98 since. Its way goes back to 0 too,
//! and it has the entries up to 90 in common.
//!
//! **What a device has to fetch.** The record of the newest restore, and each one that a row names, until the
//! two ways meet. A record that nobody names is never needed. A copy knows every restore in whose history it
//! was made, so a storage that does not have a record that one of its own names is hiding it, and
//! [`Common::NotRead`] says its number. This way ends: a row names only an earlier restore
//! ([`crate::RestoreRefusal::NotBefore`]).

use std::collections::BTreeMap;

use azlin_regbase::Kept;
use azlin_seams::{mutant, ChainSeq, RestoreEpoch, SpaceId};

use crate::entry::{ChainId, Head};
use crate::restore::{LogEnd, RestoreOf, RestoreRefusal, RestoreRow, RowName, VerifiedRestore};

/// How much the history of a list after one restore has in common with the one after another.
///
/// `T` is the last common entry: the head of a chain, or the end of the log of a space.
///
/// Implements planning/architecture.md section 2.17 and section 5.13.
///
/// Caller: `Moved::resend`; the check of a head in libs/space-log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Common<T> {
    /// It is one history: no restore lies between the two.
    Whole,
    /// Up to this entry, and this one too.
    UpTo(T),
    /// The record of this restore has to be read first.
    NotRead(RestoreEpoch),
    /// The record of this restore was read, and no row for the list was shown with it.
    NotShown(RestoreEpoch),
}

/// The signed restores that a device has read, each with the rows that it was shown.
///
/// Implements planning/architecture.md section 2.17 (what a restore re-anchors) and section 6.10 V3.
///
/// Caller: the device's restore handler; the check of a head in libs/space-log.
#[derive(Debug, Default)]
pub struct Restores {
    known: BTreeMap<RestoreEpoch, VerifiedRestore>,
}

impl Restores {
    /// No restore yet.
    pub fn new() -> Restores {
        Restores::default()
    }

    /// Takes a restore, or more rows of one that is there.
    ///
    /// # Errors
    ///
    /// `AnotherOne` when there is another one with the same number, and `TwoRows` when it is the same one and shows
    /// another row for a list than before. `EndsBelow` when it does not fit to one
    /// that is there: the copy was made in the history of a restore, so it cannot end before the entry with
    /// which that history began. Then nothing of it is taken.
    pub fn add(&mut self, restore: VerifiedRestore) -> Result<(), RestoreRefusal> {
        let number = restore.epoch();
        if let Some(there) = self.known.get(&number) {
            if !there.says_the_same(&restore) {
                return Err(RestoreRefusal::AnotherOne(number));
            }
        }
        for row in restore.rows() {
            let list = row.name();
            let shown = self.row(&list, number);
            if shown.is_some_and(|shown| shown != row)
                && !mutant!("chain_restores_second_row_taken")
            {
                return Err(RestoreRefusal::TwoRows(list));
            }
            let named = self
                .row(&list, row.before())
                .map(|earlier| (row, number, earlier, row.before()));
            let named_by = self
                .known
                .iter()
                .filter_map(|(later, known)| Some((known.row(&list)?, *later, row, number)))
                .filter(|(later, ..)| later.before() == number);
            for (after, later, before, earlier) in named.into_iter().chain(named_by) {
                if !reaches(after, before) && !mutant!("chain_restores_end_below_accepted") {
                    return Err(RestoreRefusal::EndsBelow {
                        list,
                        later,
                        earlier,
                    });
                }
            }
        }
        match self.known.get_mut(&number) {
            Some(there) => there.take_rows(restore),
            None => {
                self.known.insert(number, restore);
            }
        }
        Ok(())
    }

    /// The restore with this number.
    pub fn get(&self, number: RestoreEpoch) -> Option<&VerifiedRestore> {
        self.known.get(&number)
    }

    /// Whether the record of this restore was read, and the restore can have set back this list: it was one of the whole
    /// storage, or of this very space. A head counts a restore by its number only then. A list that is younger than the
    /// copy has no row in the record, and needs none.
    pub fn is_about(&self, list: &RowName, number: RestoreEpoch) -> bool {
        self.known.get(&number).is_some_and(|restore| {
            restore.of().is_about(list) || mutant!("chain_restore_of_another_space_counts")
        })
    }

    /// Whether the record of this restore was read, and says that it did not set back this list: the operator brought back
    /// the files of another space.
    pub fn is_about_another(&self, list: &RowName, number: RestoreEpoch) -> bool {
        self.known.contains_key(&number) && !self.is_about(list, number)
    }

    /// Whether what was written into this list after the restore `earlier` can still be there after the restore `later`:
    /// the copy of `later` was made in the history that `earlier` began, or in one that came out of it. How far the copy
    /// goes is another question.
    ///
    /// Example: restore 1 is of Friday. Restore 2 brings back a copy of Thursday. So nothing that was written on Saturday,
    /// after restore 1, is there any more, and what was written on Wednesday, after the restore 0, can be.
    ///
    /// # Errors
    ///
    /// The restore whose signed record has to be read first, or whose record was shown without the row of this list.
    pub fn goes_on_from(
        &self,
        list: &RowName,
        later: RestoreEpoch,
        earlier: RestoreEpoch,
    ) -> Result<bool, RestoreEpoch> {
        let mut here = later;
        // A row names only an earlier restore, so this ends.
        while here > earlier {
            here = self.row(list, here).ok_or(here)?.before();
        }
        Ok(here == earlier || mutant!("chain_restores_every_history_goes_on"))
    }

    /// The restores of the whole storage that were read, the newest one last. The logs of the spaces are set back by these
    /// alone: whoever brings back the files of one space leaves its messages and orders as they are.
    pub fn of_the_storage(&self) -> impl DoubleEndedIterator<Item = &VerifiedRestore> {
        self.known
            .values()
            .filter(|restore| restore.of() == RestoreOf::Storage)
    }

    /// The newest restore that covers a chain or a log, as far as they were read.
    pub fn newest(&self, list: &RowName) -> Option<&VerifiedRestore> {
        self.known
            .values()
            .rev()
            .find(|restore| restore.row(list).is_some())
    }

    /// How much the history of `chain` after the restore `one` has in common with the one after the restore
    /// `other`. The number 0 is the time before the first restore.
    pub fn common_chain(
        &self,
        chain: &ChainId,
        one: RestoreEpoch,
        other: RestoreEpoch,
    ) -> Common<Head> {
        self.common(
            &RowName::Chain(*chain),
            one,
            other,
            |restore| restore.position(chain).copied(),
            |head| head.seq.get(),
        )
    }

    /// How much of `chain` as it stood after the restore `since` is still there after the restore `now`.
    ///
    /// Example: Anna's laptop names place 95 of a list and knows no restore. Restore 1 has set the list back to entry 90. So
    /// place 95 is gone, and that is no fault of hers. Place 88 is still the same entry.
    ///
    /// Caller: whoever answers `azlin_regbase::ReadList::kept_since` for a team log or the member list of a space.
    pub fn kept_since(&self, chain: &ChainId, since: RestoreEpoch, now: RestoreEpoch) -> Kept {
        match self.common_chain(chain, since, now) {
            // No restore lies in between, so every entry is there. Whether this device has read it is another question.
            Common::Whole => Kept::UpTo(ChainSeq::new(u64::MAX)),
            Common::UpTo(last) => Kept::UpTo(last.seq),
            Common::NotRead(_) | Common::NotShown(_) => Kept::NotKnown,
        }
    }

    /// As [`Restores::common_chain`], for the log of a space.
    pub fn common_log(
        &self,
        space: &SpaceId,
        one: RestoreEpoch,
        other: RestoreEpoch,
    ) -> Common<LogEnd> {
        self.common(
            &RowName::Log(*space),
            one,
            other,
            |restore| restore.log(space),
            |end| end.number(),
        )
    }

    /// Goes back from the later of the two restores to the one that its row names, until both are the same
    /// one, and keeps the lowest end on the way.
    fn common<T: Copy>(
        &self,
        list: &RowName,
        mut one: RestoreEpoch,
        mut other: RestoreEpoch,
        end: impl Fn(&VerifiedRestore) -> Option<T>,
        number: impl Fn(&T) -> u64,
    ) -> Common<T> {
        let mut lowest: Option<T> = None;
        while one != other {
            let later = one.max(other);
            let Some(restore) = self.known.get(&later) else {
                return Common::NotRead(later);
            };
            let (Some(row), Some(here)) = (restore.row(list), end(restore)) else {
                return Common::NotShown(later);
            };
            lowest = match lowest {
                Some(before) if number(&before) <= number(&here) => Some(before),
                Some(_) | None => Some(here),
            };
            if one == later {
                one = row.before();
            } else {
                other = row.before();
            }
        }
        match lowest {
            Some(end) => Common::UpTo(end),
            None => Common::Whole,
        }
    }

    fn row(&self, list: &RowName, number: RestoreEpoch) -> Option<&RestoreRow> {
        self.known.get(&number)?.row(list)
    }
}

/// Whether a copy that ends with `after` can have been made in the history that began with `before`: it ends
/// with the same entry, or with a later one.
fn reaches(after: &RestoreRow, before: &RestoreRow) -> bool {
    match (after, before) {
        (RestoreRow::Chain { head: after, .. }, RestoreRow::Chain { head: before, .. }) => {
            after == before || after.seq > before.seq
        }
        (RestoreRow::Log { end: after, .. }, RestoreRow::Log { end: before, .. }) => {
            after == before || after.number() > before.number()
        }
        (RestoreRow::Chain { .. }, RestoreRow::Log { .. })
        | (RestoreRow::Log { .. }, RestoreRow::Chain { .. }) => false,
    }
}
