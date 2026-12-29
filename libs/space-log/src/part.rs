//! The newest entry that two histories have in common.
//!
//! Example: Bob is taken out of the space. A server that works with him still shows one computer an entry of his that takes `contract.pdf`
//! away, and the computer believes it, because it has not heard of the removal. An hour later it reads the member list with the new key of
//! the space, and its last entry does not count any more. It asks here where its own history and the one of the storage part. That is the
//! entry before Bob's. The files of that entry are the ground on which the two are brought together: Bob's change is left out,
//! `contract.pdf` is there again, and what the person has written on this computer meanwhile is offered to the storage.
//!
//! In a shared folder two entries can follow the same one. There this is the base of an ordinary merge.
//!
//! **After an announced restore** the two part at the entry to which the storage was set back. The entries of this device after it were
//! lost there. It does not read them for this: a computer that came into the space late has only the last one.

use std::collections::{BTreeMap, BTreeSet};

use azlin_known::Read;
use azlin_seams::{Hash48, RestoreEpoch};

use crate::body::Kind;
use crate::check::{
    check_named, counts_in_no_history, history_is_named, read_ours, Checked, Claim, NotTaken,
    Refusal, Unknown,
};
use crate::guests::GuestPlaces;
use crate::names::{EntryNumber, EntryRef, LogPoint};
use crate::space::{Cut, Place, Space};
use crate::walk::{named_by, Entries, Facts, Link, Remembered, Step, MOST_OPENED};

/// Where two histories part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The newest entry that both have; `None` when they have none in common.
    pub common: Option<Checked>,
    /// What became of the entries after it that only this device has.
    pub ours: Ours,
}

/// What became of the entries that only this device has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ours {
    /// They all count. In a shared folder two people have written at the same time. On a storage that takes one entry after the other the
    /// server has shown two histories, and the person has to know.
    Count,
    /// One of them does not count any more, for this reason.
    Fell(Refusal),
    /// The storage lost them with a restore that was announced with the signature that counts, and its history goes on from the entry that
    /// the restore names. The program offers again what this device has. Among it can be a change of somebody who may not write any more:
    /// the lists that would say so were set back too, so the person gets to see what is offered.
    Lost {
        /// The number of the restore.
        epoch: RestoreEpoch,
    },
}

/// Looks for the newest entry that the history of this device and that of the storage have in common.
///
/// The entries of this device come from its own store when the storage does not have them any more.
///
/// # Errors
///
/// [`NotTaken`]: an entry of the storage's history is wrong, or one of the two histories cannot be read. Without a common entry nothing is
/// lost either: everything on this device is then treated as new.
pub fn part(
    space: Space<'_>,
    ours: &Remembered,
    theirs: &Checked,
    entries: &dyn Entries,
) -> Result<Part, NotTaken> {
    let mut parting = Parting::new(space, ours, theirs);
    loop {
        match parting.step() {
            Step::Done(answer) => return answer,
            Step::Open(entry) => {
                let opened = entries.opened(&entry);
                parting.give(opened.as_ref().map(Vec::as_slice));
            }
        }
    }
}

/// An entry that one of the two histories names, or both.
struct Wanted {
    entry: EntryRef,
    theirs: bool,
    /// What the later entries of the storage's history say about it.
    links: Vec<Link>,
    ours: bool,
}

/// The two ways back, one entry after the other. It asks for entries as [`crate::Walk`] does.
pub struct Parting<'a> {
    space: Space<'a>,
    /// What is still to be read, of both. The highest number comes first, so the first entry that both have is the newest one.
    open: BTreeMap<LogPoint, Wanted>,
    asked: Option<Wanted>,
    /// Every entry of the storage's history that was read or stands in the list of one of its checkpoints.
    theirs: BTreeSet<Hash48>,
    /// Those of them that were read, the newest first.
    way: Vec<Checked>,
    /// The places of guests that this device has noted.
    guests: GuestPlaces,
    /// The last entry of this device, and its restore epoch.
    newest_of_ours: (LogPoint, RestoreEpoch),
    /// The restores that may have taken it away.
    set_back: Vec<Cut>,
    /// The last entry of this device while it is not known whether one of them has.
    aside: Option<Wanted>,
    /// The restore that has.
    lost: Option<RestoreEpoch>,
    /// The lowest number that was read of the entries that only this device has.
    only_ours: Option<EntryNumber>,
    ours_fell: Option<Refusal>,
    read: usize,
    answer: Option<Result<Part, NotTaken>>,
}

impl<'a> Parting<'a> {
    /// The ways back from the last entry of this device and from the one of the storage. Each of them can be the common one itself, so both
    /// are asked for again.
    #[must_use]
    pub fn new(space: Space<'a>, ours: &Remembered, theirs: &Checked) -> Parting<'a> {
        let mut parting = Parting {
            space,
            open: BTreeMap::new(),
            asked: None,
            theirs: BTreeSet::new(),
            way: Vec::new(),
            guests: ours.guests.clone(),
            newest_of_ours: (ours.entry().point, ours.restore_epoch),
            set_back: space
                .set_back_behind(&ours.entry().point, ours.restore_epoch)
                .collect(),
            aside: None,
            lost: None,
            only_ours: None,
            ours_fell: None,
            read: 0,
            answer: None,
        };
        parting.wanted(*ours.entry()).ours = true;
        parting.wanted(*theirs.entry()).theirs = true;
        parting
    }

    /// What it needs next. Until [`Parting::give`] is called the answer stays the same.
    pub fn step(&mut self) -> Step<Result<Part, NotTaken>> {
        if let Some(asked) = &self.asked {
            return Step::Open(asked.entry);
        }
        if self.answer.is_none() && self.read > MOST_OPENED {
            self.answer = Some(Err(Unknown::TooFar.into()));
        }
        if let Some(answer) = &self.answer {
            return Step::Done(answer.clone());
        }
        match self.next_to_read() {
            Some(wanted) => {
                let entry = wanted.entry;
                self.asked = Some(wanted);
                Step::Open(entry)
            }
            None => {
                let answer = self.answer_with(None);
                self.answer = Some(answer.clone());
                Step::Done(answer)
            }
        }
    }

    /// The entry with the highest number of those that are still to be read.
    ///
    /// Everything of the storage's history with a higher number was read before the last entry of this device has its turn. When that one is
    /// not in there, and a restore may have taken it away, it waits: the history has to show first that it goes on from the copy.
    fn next_to_read(&mut self) -> Option<Wanted> {
        let mut next = self.open.pop_last();
        if let Some((_, ours)) = next.take_if(|(point, wanted)| self.may_be_lost(point, wanted)) {
            self.aside = Some(ours);
            next = self.open.pop_last();
        }
        if let Some((_, wanted)) = next {
            return Some(wanted);
        }
        let ours = self.aside.take()?;
        if self.set_back.iter().any(|cut| self.goes_on_from(cut)) {
            self.lost = self.newest_restore();
            return None;
        }
        // It is another history, and no restore is a reason for that. So ours is read like any other.
        self.set_back.clear();
        Some(ours)
    }

    /// Whether this is the last entry of this device, it is not in the storage's history, and a restore can be the reason.
    fn may_be_lost(&self, point: &LogPoint, wanted: &Wanted) -> bool {
        let in_their_history = wanted.theirs || self.theirs.contains(&point.hash);
        *point == self.newest_of_ours.0 && !in_their_history && !self.set_back.is_empty()
    }

    /// Whether the storage's history, as far as it was read, has the last entry of this copy. Of a copy without an entry nothing can be
    /// seen.
    fn goes_on_from(&self, cut: &Cut) -> bool {
        cut.last().is_none_or(|end| self.theirs.contains(&end.hash))
    }

    fn newest_restore(&self) -> Option<RestoreEpoch> {
        self.set_back.iter().map(|cut| cut.epoch).max()
    }

    /// Whether an entry of the storage's history was in the history of this device before ours was lost.
    ///
    /// It is the one to which the storage was set back, or lies before it, and it was there when ours was made. Those are two questions.
    /// Restore 1 goes back to entry 90, this device writes 98 on top of that, and restore 2 brings a better copy with 95 entries. Then the
    /// newest one that both have is 90. A program that took 95 would not find on this device what 91 to 95 had added, would take that for
    /// deleted, and would delete it.
    fn both_had(&self, entry: &Checked) -> bool {
        let point = &entry.entry().point;
        let in_the_copy = self.set_back.iter().filter_map(Cut::last).any(|end| {
            // The entries come with falling numbers, so what is read after the last one of the copy lies before it.
            end == point || self.theirs.contains(&end.hash)
        });
        let (_, then) = self.newest_of_ours;
        self.aside.is_some() && in_the_copy && self.space.was_there(point, entry.body(), then)
    }

    /// The entry that [`Parting::step`] asked for, fetched and opened. Without a question before it nothing happens.
    pub fn give(&mut self, opened: Read<&[u8]>) {
        let Some(wanted) = self.asked.take() else {
            return;
        };
        self.read = self.read.saturating_add(1);
        self.answer = match self.take(&wanted, opened) {
            Ok(None) => None,
            Ok(Some(common)) => Some(self.answer_with(Some(common))),
            Err(why) => Some(Err(why)),
        };
    }

    /// Reads an entry, and gives it back when both histories have it.
    fn take(&mut self, wanted: &Wanted, opened: Read<&[u8]>) -> Result<Option<Checked>, NotTaken> {
        let hash = wanted.entry.hash();
        if !wanted.theirs && !self.theirs.contains(&hash) {
            self.take_ours(&wanted.entry, opened)?;
            return Ok(None);
        }
        let entry = check_named(opened, &self.space, &wanted.entry)?;
        for link in &wanted.links {
            link.fits(&Facts::of(entry.body()))?;
        }
        if wanted.ours {
            return Ok(Some(entry));
        }
        if self.both_had(&entry) {
            self.lost = self.newest_restore();
            return Ok(Some(entry));
        }
        self.theirs.insert(hash);
        for (earlier, link) in named_by(entry.body(), &self.space) {
            let wanted = self.wanted(earlier);
            wanted.theirs = true;
            wanted.links.push(link);
        }
        if let Kind::Checkpoint { listed, .. } = &entry.body().kind {
            self.theirs.extend(listed);
        }
        self.way.push(entry);
        Ok(None)
    }

    /// An entry that only this device has. It took it once; whether it counts today is a part of the answer.
    ///
    /// The way goes from entry to entry here and leaves out none. The storage's checkpoints list what lies behind them, so the first of
    /// ours that is in such a list is found.
    fn take_ours(&mut self, entry: &EntryRef, opened: Read<&[u8]>) -> Result<(), NotTaken> {
        let body = read_ours(opened, &self.space, entry)?;
        let claim = Claim {
            point: entry.point,
            author: &body.author,
            position: body.position,
        };
        match counts_in_no_history(&self.space, &claim) {
            Ok(()) => {}
            Err(NotTaken::Refused(why)) => self.ours_fell = Some(why),
            Err(not_known @ NotTaken::NotKnown(_)) => return Err(not_known),
        }
        self.only_ours = Some(body.number);
        for earlier in body.before.entries() {
            self.wanted(*earlier).ours = true;
        }
        Ok(())
    }

    fn wanted(&mut self, entry: EntryRef) -> &mut Wanted {
        self.open.entry(entry.point).or_insert_with(|| Wanted {
            entry,
            theirs: false,
            links: Vec::new(),
            ours: false,
        })
    }

    /// What the device writes down when it goes on from the storage's entry; `None` as long as there is no answer, or when the answer is an
    /// error. Of the places that it had noted it keeps those that the common entry and the ones before it have named. A false entry can
    /// have named a later one, and an honest guest never has to come up to that.
    #[must_use]
    pub fn remember(&self) -> Option<Remembered> {
        let Some(Ok(Part { common, .. })) = &self.answer else {
            return None;
        };
        let mut last = self.way.first().or(common.as_ref())?.remember();
        last.guests = self.guests_after(common.as_ref()).ok()?;
        Some(last)
    }

    /// The places of guests that both histories have, and after them those that the storage's entries name. They do not fall there either.
    fn guests_after(&self, common: Option<&Checked>) -> Result<GuestPlaces, Refusal> {
        let mut places = self.guests.up_to(common.map(|it| it.entry().number()));
        // A device that came past the common entry through the list of a checkpoint has not read it before.
        if let Some(common) = common {
            places.note_entry(common.body());
        }
        for entry in self.way.iter().rev() {
            match self.space.place {
                Place::OneAfterTheOther => places.check(entry.body())?,
                Place::AtTheSameTime => {}
            }
            places.note_entry(entry.body());
        }
        Ok(places)
    }

    fn answer_with(&self, common: Option<Checked>) -> Result<Part, NotTaken> {
        self.guests_after(common.as_ref())?;
        let ours = match (self.lost, self.ours_fell, self.only_ours) {
            (Some(epoch), _, _) => Ours::Lost { epoch },
            (None, Some(why), _) => Ours::Fell(why),
            (None, None, Some(number)) => {
                let has = |named: &LogPoint| self.theirs.contains(&named.hash);
                if history_is_named(&self.space, number, has)? {
                    Ours::Fell(Refusal::OtherHistory { number })
                } else {
                    Ours::Count
                }
            }
            (None, None, None) => Ours::Count,
        };
        Ok(Part { common, ours })
    }
}
