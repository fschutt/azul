//! The newest entry that two histories have in common.
//!
//! Example: Bob is taken out of the space. A server that works with him still shows one computer an entry of his that takes `contract.pdf`
//! away, and the computer believes it, because it has not heard of the removal. An hour later it reads the member list with the new key of
//! the space, and its last entry does not count any more. It asks here where its own history and the one of the storage part. That is the
//! entry before Bob's. The files of that entry are the ground on which the two are brought together: Bob's change is left out,
//! `contract.pdf` is there again, and what the person has written on this computer meanwhile is offered to the storage.
//!
//! In a shared folder two entries can follow the same one. There this is the base of an ordinary merge.

use std::collections::{BTreeMap, BTreeSet};

use azlin_known::Read;
use azlin_seams::Hash48;

use crate::body::Kind;
use crate::check::{
    check_named, counts_in_no_history, history_is_named, read_ours, Checked, Claim, NotTaken,
    Refusal, Unknown,
};
use crate::names::{EntryNumber, EntryRef, LogPoint};
use crate::space::Space;
use crate::walk::{named_by, Entries, Facts, Link, Remembered, Step, Then, MOST_OPENED};

/// Where two histories part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The newest entry that both have; `None` when they have none in common.
    pub common: Option<Checked>,
    /// Why an entry of this device after that one does not count any more. `None`: they all count, so on a storage that takes one entry
    /// after the other the server has shown two histories, and the person has to know.
    pub ours_fell: Option<Refusal>,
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
    /// What the later entries of the storage's history say about it, and whether that history is read on from here.
    links: Vec<Link>,
    then: Then,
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
            only_ours: None,
            ours_fell: None,
            read: 0,
            answer: None,
        };
        parting.wanted(*ours.entry()).ours = true;
        let newest = parting.wanted(*theirs.entry());
        newest.theirs = true;
        newest.then = Then::Further;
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
        match self.open.pop_last() {
            Some((_, wanted)) => {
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
        self.theirs.insert(hash);
        if wanted.then == Then::End {
            return Ok(None);
        }
        for earlier in named_by(entry.body()) {
            let wanted = self.wanted(earlier.entry);
            wanted.theirs = true;
            wanted.links.push(earlier.link);
            wanted.then = wanted.then.max(earlier.then);
        }
        if let Kind::Checkpoint { listed, .. } = &entry.body().kind {
            self.theirs.extend(listed);
        }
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
            then: Then::End,
            ours: false,
        })
    }

    fn answer_with(&self, common: Option<Checked>) -> Result<Part, NotTaken> {
        let mut ours_fell = self.ours_fell;
        if let (None, Some(number)) = (ours_fell, self.only_ours) {
            let has = |named: &LogPoint| self.theirs.contains(&named.hash);
            if history_is_named(&self.space, number, has)? {
                ours_fell = Some(Refusal::OtherHistory { number });
            }
        }
        Ok(Part { common, ours_fell })
    }
}
