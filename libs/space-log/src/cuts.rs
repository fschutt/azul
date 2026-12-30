//! The announced restores that came after an entry of this device.
//!
//! When the storage's history does not have that entry, one of them can be the reason, in two ways:
//!
//! - **The copy ended before it.** This device was ahead, and the storage has lost what came after the copy.
//! - **The copy reaches as far as the entry, or further, and does not have it.** Example: a hacked server shows one computer a false entry
//!   86, and all others the true ones. The operator sets the storage back to the true entry 90. What he has signed is the true history up to
//!   there, so the entry of that computer is false.

use azlin_seams::RestoreEpoch;

use crate::check::Checked;
use crate::names::{LogPoint, UpTo};
use crate::space::Space;

/// A restore, and the entry to which it set the log back.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cut {
    pub(crate) epoch: RestoreEpoch,
    pub(crate) end: UpTo,
}

impl Cut {
    /// The last entry of the copy; `None` when it had none.
    pub(crate) const fn last(&self) -> Option<&LogPoint> {
        match &self.end {
            UpTo::Entry(end) => Some(end),
            UpTo::Nothing => None,
        }
    }

    /// Whether an entry shows that its history goes on from this copy: it is the last one of the copy, stands directly on it, or has it in
    /// its list. Of a copy without an entry nothing can be seen.
    pub(crate) fn is_seen_in(&self, entry: &Checked) -> bool {
        self.last().is_none_or(|end| {
            let mut before = entry.body().before.entries();
            entry.entry().point == *end || entry.lists(end) || before.any(|at| at.point == *end)
        })
    }
}

/// The restores after an entry of this device, as far as the device holds them.
#[derive(Clone, Debug)]
pub(crate) struct Cuts {
    ours: LogPoint,
    /// The restore epoch in which that entry was made.
    made_in: RestoreEpoch,
    /// The earliest one first.
    later: Vec<Cut>,
}

impl Cuts {
    pub(crate) fn after(space: &Space<'_>, ours: LogPoint, made_in: RestoreEpoch) -> Cuts {
        let mut later: Vec<Cut> = space.cuts().filter(|cut| cut.epoch > made_in).collect();
        later.sort_unstable_by_key(|cut| cut.epoch);
        Cuts {
            ours,
            made_in,
            later,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.later.is_empty()
    }

    /// The storage's history goes on from none of them.
    pub(crate) fn rule_out(&mut self) {
        self.later.clear();
    }

    /// Those that set the log back to an entry before the one of this device. They may have taken it away.
    ///
    /// It can be in the storage all the same. Example: restore 1 set the log back to entry 90, and restore 2 brought a better copy with 95
    /// entries. Then entry 93 was lost once and is there again.
    pub(crate) fn behind(&self) -> impl DoubleEndedIterator<Item = &Cut> {
        let is_behind = |end: &LogPoint| end.number < self.ours.number;
        let behind = move |cut: &&Cut| cut.last().is_none_or(is_behind);
        self.later.iter().filter(behind)
    }

    /// The restore that a person is told about: the newest one that may have taken the entry away.
    pub(crate) fn newest(&self) -> Option<RestoreEpoch> {
        let newest = self.behind().next_back().or(self.later.last());
        newest.map(|cut| cut.epoch)
    }

    /// The last entries of the copies.
    pub(crate) fn ends(&self) -> impl Iterator<Item = &LogPoint> {
        self.later.iter().filter_map(Cut::last)
    }

    /// Of the copies that end with an entry of this history the last one whose end was made in the same restore epoch as the entry of this
    /// device, with the number of its restore. Up to that end the two have to be one history.
    ///
    /// Of an end from another epoch nothing can be said. Example: restore 1 goes back to entry 90, this device writes 98 after that, and
    /// restore 2 brings a better copy with 95. The device never had 91 to 95, and nobody has shown it anything false.
    ///
    /// `way` are the entries that were read, and `has` says what is in the history. An end that is only in the list of a checkpoint does not
    /// say its epoch. The earliest restore of all ends with an entry from before any restore, so that one is known.
    pub(crate) fn newest_of_our_time<'c>(
        &self,
        way: impl Iterator<Item = &'c Checked> + Clone,
        has: impl Fn(&LogPoint) -> bool,
    ) -> Option<(LogPoint, RestoreEpoch)> {
        let earliest = self.later.first().map(|cut| cut.epoch);
        let of_our_time = |cut: &Cut| {
            let end = *cut.last()?;
            let is_ours = match made_in(way.clone(), &end) {
                Some(epoch) => epoch == self.made_in,
                None => self.made_in == RestoreEpoch::ZERO && earliest == Some(cut.epoch),
            };
            (is_ours && has(&end)).then_some((end, cut.epoch))
        };
        self.later.iter().filter_map(of_our_time).max()
    }

    /// The restore whose copy reaches as far as the entry of this device or further, when the entry would have to be in there. The caller
    /// knows that it is not.
    pub(crate) fn says_it_is_false<'c>(
        &self,
        way: impl Iterator<Item = &'c Checked> + Clone,
        has: impl Fn(&LogPoint) -> bool,
    ) -> Option<RestoreEpoch> {
        let (end, epoch) = self.newest_of_our_time(way, has)?;
        (end.number >= self.ours.number).then_some(epoch)
    }

    /// Whether an entry was surely made after a restore that came after the one of this device. Then this device never had it.
    pub(crate) fn is_from_later<'c>(
        &self,
        way: impl Iterator<Item = &'c Checked>,
        end: &LogPoint,
    ) -> bool {
        made_in(way, end).is_some_and(|epoch| epoch > self.made_in)
    }
}

/// The restore epoch of an entry, when it was read.
fn made_in<'c>(
    mut way: impl Iterator<Item = &'c Checked>,
    entry: &LogPoint,
) -> Option<RestoreEpoch> {
    let found = way.find(|read| read.entry().point == *entry)?;
    Some(found.body().restore_epoch)
}
