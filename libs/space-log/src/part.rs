//! The newest entry that two histories have in common.
//!
//! Example: Bob is taken out of the space. A server that works with him still shows one computer an entry of his that takes `contract.pdf`
//! away, and the computer believes it, because it has not heard of the removal. An hour later it reads the member list with the new key of
//! the space, and its last entry does not count any more. It asks here where its own history and the one of the storage part. That is the
//! entry before Bob's. The files of that entry are the ground on which the two are brought together: Bob's change is left out,
//! `contract.pdf` is there again, and what the person has written on this computer meanwhile is offered to the storage.
//!
//! **A false entry does not explain that good ones are gone.** Example: Anna's entries 101 and 102 count, and this computer has them. Bob, who
//! was taken out, and the server give it an entry 103 of his. Then the server shows 100 again to everybody. The 103 falls with the new key.
//! That Anna's two are gone is said all the same: [`Ours::CountUpTo`].
//!
//! **Nor does it say what both have.** Bob's entry names an earlier one, and that can be one of the storage that this computer has never
//! seen. The same goes for the list of a checkpoint, which has the word of its author and nothing else. So such an entry is the common one
//! only when this computer has read none before it that the storage does not have. Otherwise the search goes on to one that the computer
//! has read itself.
//!
//! In a shared folder two entries can follow the same one. There this is the base of an ordinary merge.
//!
//! **An entry that somebody has set the files back over is no common one when it is bad** ([`crate::links`]). Example: this computer had taken
//! Eve's entry 101. Then the space got a new key, which says that Eve could not write any more, and Anna's entry 102 sets the files back to
//! 100. The storage has 101 and this computer has it too, and the common entry is 100.
//!
//! **After an announced restore** the entries of this device can be gone from the storage, so it cannot read its way back. It has noted their
//! hashes ([`crate::Remembered`]). The common entry is the newest one in the storage's history whose hash is in the note.

use std::collections::{BTreeMap, BTreeSet};

use azlin_known::{Read, Why};
use azlin_seams::{Hash48, RestoreEpoch};

use crate::body::{Body, Kind};
use crate::check::{
    check_named, history_is_named, judge_ours, judge_said, read_ours, Ahead, Checked, NotTaken,
    Refusal, Unknown,
};
use crate::cuts::Cuts;
use crate::guests::GuestPlaces;
use crate::history::{History, KEPT_IN_A_ROW};
use crate::links::{
    ahead, all_aside, named_by, one_more, only_as_a_state, read_named_as, LeftOut, Link, OnTheWay,
};
use crate::names::{EntryRef, LogPoint};
use crate::space::{Place, Space};
use crate::walk::{Entries, Remembered, Step, MOST_OPENED};

/// Where two histories part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The newest entry that both have; `None` when they have none in common.
    pub common: Option<Checked>,
    /// What became of the entries after it that only this device has.
    pub ours: Ours,
    /// An entry of this device's side that nobody can judge and that did not stop the search. With [`PassedOver::NotShown`] the person has
    /// to hear of it.
    ///
    /// It never comes with [`Ours::Lost`] or [`Ours::OnAnotherHistory`]. There a restore is the reason, and the entries that only this
    /// device has are not read.
    pub passed_over: Option<PassedOver>,
}

/// An entry that the search passed over, because only a false entry names it and it cannot be judged.
///
/// Example: Bob makes a checkpoint that lists Anna's newest entry, so this computer takes it without a look at the entry before it. Bob is
/// taken out, his checkpoint falls, and on the way back the computer asks for that entry. Bob has never stored one. If the computer went on
/// asking, somebody who has left could stop every device that took his checkpoint.
///
/// Of several it is one that was not shown, and of those the newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassedOver {
    /// There is no such entry. The bytes have the hash that the false entry names, and they are no entry of this space. That is certain, so
    /// nothing is missing.
    NoEntry(LogPoint),
    /// It is not there, or this device cannot judge it. It can be a good one that the server hides, or one of a newer program.
    ///
    /// So the program takes no file away, neither here nor in the storage, also after [`Ours::Fell`]. What this device has more than the
    /// common entry stays, and the person sees it before it is offered, as with [`Ours::OnAnotherHistory`]. Example: Anna's entry 3 brought
    /// `b.txt`, and this computer has the file from Bob's checkpoint. The server says that there is no entry 3. If the file went with
    /// Bob's changes, Anna's work would be gone without a word.
    NotShown {
        /// The entry.
        entry: LogPoint,
        /// Why it could not be judged.
        why: NotTaken,
    },
}

impl PassedOver {
    /// `None` when the same question can have another answer in a moment: then the search has to wait for it.
    const fn of(entry: LogPoint, why: NotTaken) -> Option<PassedOver> {
        let not_shown = Some(PassedOver::NotShown { entry, why });
        match why {
            // The hash is right, and it is an entry of another space, or its signatures have no form.
            NotTaken::Refused(Refusal::OtherSpace { .. } | Refusal::Signatures(_)) => {
                Some(PassedOver::NoEntry(entry))
            }
            // Everything else can hide a good entry. The bytes have another hash: the name of an object is no sum of its bytes, so the
            // author of the false entry can have stored other ones there. They have another number: he can name Anna's entry 3 as a 4. Or
            // they name a restore of which this device has no notice.
            NotTaken::Refused(_) => not_shown,
            NotTaken::NotKnown(why) => match why {
                Unknown::Unreadable | Unknown::Flaw(_) => Some(PassedOver::NoEntry(entry)),
                Unknown::Missing
                | Unknown::Newer { .. }
                | Unknown::Author { .. }
                | Unknown::TooFar
                | Unknown::NotRead(Why::Unreadable | Why::TooLong { .. })
                // The false entry was judged a moment ago with the same lists. So they can be read, and the entry names a place that is not
                // in them. For a guest it can also be that the log of his account is not here yet. An account that somebody has made up
                // looks just like that, so nobody waits for it.
                | Unknown::NotReadYet { .. }
                | Unknown::ListNotRead { .. }
                | Unknown::Members(Why::NoAnswer) => not_shown,
                Unknown::NotRead(_)
                | Unknown::Members(_)
                | Unknown::Waiting { .. }
                | Unknown::HeadValue
                | Unknown::Rows(_)
                | Unknown::Note => None,
            },
        }
    }
}

/// What became of the entries that only this device has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ours {
    /// They all count. In a shared folder two people have written at the same time. On a storage that takes one entry after the other the
    /// server has shown two histories, and the person has to know.
    Count,
    /// Some of them count, up to this one, and nothing says why the storage does not have them. That is the same as [`Ours::Count`]. The
    /// others do not count any more: they are false, or were built on a false one.
    CountUpTo {
        /// The newest one that counts.
        last: LogPoint,
        /// Why the others do not. In a shared folder nobody may build on one of those.
        why: Refusal,
    },
    /// None of them counts any more. The oldest one is false for this reason, and the others were built on it. Or a new key names an entry of
    /// the storage's history that lies beside them. So nothing good is missing in the storage, except when the search had to pass over an
    /// entry ([`PassedOver::NotShown`]).
    ///
    /// The common entry can be older than the newest one that both had. So **a deletion of this device is only what is gone since the entry
    /// that fell**, and never what is gone since the common one. Example: entry 2 has `list.txt`, Anna's 3 deletes it, and her 4 brings it
    /// back. This device stands on a false entry that was built on 3, and the common entry is 2. If it compared with that one, it would
    /// delete the file for everybody.
    Fell(Refusal),
    /// The storage lost them with a restore that was announced with the signature that counts, and its history goes on from the entry that
    /// the restore names. The program offers again what this device has. Among it can be a change of somebody who may not write any more:
    /// the lists that would say so were set back too, so the person gets to see what is offered.
    Lost {
        /// The number of the restore.
        epoch: RestoreEpoch,
        /// Whether that goes for files that are gone here as well.
        deletions: Deletions,
    },
    /// The storage was set back with such a restore, and this device stood on another history already before that: the copy has entries that
    /// the device never came past. A server has shown it something else than the others. What the operator has signed is the true history.
    ///
    /// The program goes on from the common entry and tells the person. **It offers no deletion** ([`Deletions::NotOffered`]). What was added
    /// and changed here the person sees before it is offered, as with [`Ours::Lost`].
    OnAnotherHistory {
        /// The number of the restore.
        epoch: RestoreEpoch,
        /// The entry to which it set the storage back.
        set_back_to: LogPoint,
    },
}

/// Whether a file that the common entry has, that is still in the storage and that is gone on this device is offered for deletion there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deletions {
    /// Yes: the common entry is the last one of the copy, so the storage has nothing before it that this device does not know.
    Offered,
    /// No, the file comes back on this device. The common entry can be older than the last one that both had, because the note of the device
    /// has a gap there or the entry was deleted.
    ///
    /// Example: entry 80 has `list.txt`, somebody deletes it with entry 88, and the copy ends with 90. After the restore somebody adds a new
    /// `list.txt`. A device that was at 97 finds 80 as the common entry. By that it had the file and has it no more, and it would delete the
    /// new one for everybody. A file that comes back costs little.
    NotOffered,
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
    ours: HadIt,
}

/// Whether this device came past an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum HadIt {
    /// Nothing says so.
    No,
    /// That is the word of somebody else: an entry that does not count names it as the one before, or it is only in the list of a
    /// checkpoint. Whoever made that can have named any entry. The same goes for everything that lies before such an entry.
    IsSaid,
    /// This device has read it, or one that it has read and that counts was built on it.
    Yes,
}

/// An entry that only this device has.
struct OnlyOurs {
    point: LogPoint,
    /// The hashes of the entries directly before it.
    before: Vec<Hash48>,
    /// Whether it counts, without a look at the ones before it.
    counts: Result<(), Refusal>,
}

/// The two ways back, one entry after the other. It asks for entries as [`crate::Walk`] does.
pub struct Parting<'a> {
    space: Space<'a>,
    /// What is still to be read, of both. The highest number comes first, so the first entry that both have is the newest one.
    open: BTreeMap<LogPoint, Wanted>,
    asked: Option<Wanted>,
    /// Every entry of the storage's history that was read or stands in the list of one of its checkpoints.
    theirs: BTreeSet<Hash48>,
    /// Those of them that were read, the newest first, without what only stands in such a list.
    way: Vec<Checked>,
    /// Those of them that somebody has set the files back over.
    set_back_over: BTreeSet<LogPoint>,
    /// The entries of the storage's history that are no part of the log, the newest first.
    left_out: Vec<LeftOut>,
    /// The note of this device about its last entry.
    note: Remembered,
    /// The restores after this entry, as long as one of them can be the reason why the storage does not have it.
    cuts: Cuts,
    /// The last entry of this device while it is not known whether one of them has.
    aside: Option<Wanted>,
    /// The restore that is.
    lost: Option<RestoreEpoch>,
    /// The newest entry of the storage's history that this device is only said to have come past.
    said: Option<Checked>,
    /// How many of the entries that only this device has were read by the word of false ones alone.
    said_of_ours: u64,
    passed_over: Option<PassedOver>,
    /// The entries that were read and that only this device has, the newest first.
    only_ours: Vec<OnlyOurs>,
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
            set_back_over: BTreeSet::new(),
            left_out: Vec::new(),
            note: ours.clone(),
            cuts: Cuts::after(&space, ours.entry().point, ours.restore_epoch),
            aside: None,
            lost: None,
            said: None,
            said_of_ours: 0,
            passed_over: None,
            only_ours: Vec::new(),
            read: 0,
            answer: None,
        };
        parting.want_ours();
        parting.want_theirs(*theirs.entry(), None);
        parting
    }

    /// The entries of this device: the last one, and all those of its note that can be fetched. The way back from the last one can lead past
    /// some of them, when that one is false.
    ///
    /// Example: Bob makes a checkpoint. Its list has Anna's entry 102, so this computer takes it. The entry before it is another 102, which
    /// is his.
    fn want_ours(&mut self) {
        self.want(self.note.entry, HadIt::Yes);
        for entry in self.note.history.read().collect::<Vec<_>>() {
            self.want(entry, HadIt::Yes);
        }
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
    /// Everything of the storage's history with a higher number was read before an entry of this device has its turn. When the last one of
    /// this device is not in there, and a restore can be the reason, it waits, and the others of the note are only looked for.
    ///
    /// An entry that the note has only from the list of a checkpoint does not end the search. So a device that is set back to such an entry
    /// reads on to one that it has read itself, at most about as far as two checkpoints lie apart. When one of those entries cannot be
    /// fetched, the answer is "not known", and the device tries again.
    fn next_to_read(&mut self) -> Option<Wanted> {
        if self.said.is_some() && self.open.values().all(|it| it.ours == HadIt::No) {
            // None of this device is left that could be a better one.
            return None;
        }
        while let Some((point, wanted)) = self.open.pop_last() {
            if wanted.theirs || self.theirs.contains(&point.hash) {
                return Some(wanted);
            }
            if self.aside.is_some() {
                // Another one that only this device has.
                continue;
            }
            if self.cuts.is_empty() || point != self.note.entry.point {
                return Some(wanted);
            }
            self.aside = Some(wanted);
        }
        if self.aside.is_some() && self.was_lost() {
            return None;
        }
        self.read_ours_instead();
        self.open.pop_last().map(|(_, ours)| ours)
    }

    /// Whether a restore is the reason, by what was read so far. Once it is, it stays so.
    fn was_lost(&mut self) -> bool {
        if self.lost.is_none() && self.is_set_back() {
            self.lost = self.cuts.newest();
        }
        self.lost.is_some()
    }

    /// The storage's history goes on from no copy. It is another history, and no restore is a reason for that. So the entries of this device
    /// are read like any others.
    fn read_ours_instead(&mut self) {
        self.cuts.rule_out();
        if self.aside.take().is_some() {
            self.want_ours();
        }
    }

    /// Whether a restore is the reason why the storage's history, as far as it was read, does not have the last entry of this device. See
    /// [`crate::cuts`]. Of a copy without an entry nothing can be seen.
    fn is_set_back(&self) -> bool {
        let has = |end: &LogPoint| self.theirs.contains(&end.hash);
        let goes_on_from_it = self.cuts.behind().any(|cut| cut.last().is_none_or(has));
        goes_on_from_it || self.cuts.says_it_is_false(self.way.iter(), has).is_some()
    }

    /// Whether this device stood on another history already before the restore.
    ///
    /// Every entry of its note up to the end of the copy has to be in the storage's history then, and the end has to be in the note, as far
    /// as the note has no gap. Example: the note has the entries 64, 80 and 96 left, and the copy ends with entry 90. The storage has another
    /// entry 80. So the false history began before that.
    fn was_on_another(&self, common: Option<&Checked>) -> Option<Ours> {
        let read = self.way.iter().chain(&self.said).chain(common);
        let has = |end: &LogPoint| self.theirs.contains(&end.hash);
        let (end, epoch) = self.cuts.newest_of_our_time(read, has)?;
        let ours = &self.note.history;
        let common = common.map(|common| common.entry().point);
        let mut up_to_there = ours.after(common, end.number).iter();
        let has_a_false_one = up_to_there.any(|it| !self.theirs.contains(&it.hash));
        let never_had_the_end = ours.would_have(end.number) && !ours.has(&end.hash);
        (has_a_false_one || never_had_the_end).then_some(Ours::OnAnotherHistory {
            epoch,
            set_back_to: end,
        })
    }

    /// The common entry has to be the last one of a copy. The storage's history can have the end of another copy after it. That one has to be
    /// from after the last entry of this device, otherwise the device can have had it too, and it is only not in the note.
    fn deletions(&self, common: Option<&Checked>) -> Deletions {
        let Some(common) = common.map(|common| common.entry().point) else {
            return Deletions::NotOffered;
        };
        let is_an_end = self.cuts.ends().any(|end| *end == common);
        let mut after_it = self
            .cuts
            .ends()
            .filter(|end| **end > common && self.theirs.contains(&end.hash));
        let is_the_newest = after_it.all(|end| self.cuts.is_from_later(self.way.iter(), end));
        if is_an_end && is_the_newest {
            Deletions::Offered
        } else {
            Deletions::NotOffered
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
            self.take_ours(wanted, opened)?;
            return Ok(None);
        }
        if !wanted.theirs && matches!(opened, Read::NotThere) {
            // A checkpoint of the storage lists it, and a prune has deleted it. An older one that both have does as well.
            return Ok(None);
        }
        let entry = match self.read_theirs(wanted, opened) {
            Ok(OnTheWay::Taken(entry)) => entry,
            Ok(OnTheWay::LeftOut(why)) => {
                self.theirs.insert(hash);
                if wanted.theirs {
                    let entry = wanted.entry;
                    self.left_out.push(LeftOut { entry, why });
                }
                return self.ours_is_left_out(wanted, opened, why);
            }
            Err(NotTaken::NotKnown(Unknown::Missing)) if only_as_a_state(&wanted.links) => {
                return Ok(None);
            }
            Err(why) if !wanted.theirs && wanted.ours == HadIt::IsSaid => {
                // The storage has it in a list and does not ask for it. Only the false entry does, and it can have given the object of the
                // entry another name.
                return PassedOver::of(wanted.entry.point, why).map_or(Err(why), |_| Ok(None));
            }
            Err(why) => return Err(why),
        };
        self.theirs.insert(hash);
        match self.had(wanted) {
            HadIt::Yes => return Ok(Some(entry)),
            HadIt::IsSaid => {
                self.said.get_or_insert_with(|| entry.clone());
            }
            HadIt::No => {}
        }
        if !wanted.theirs {
            // A checkpoint of the storage lists it. The way back goes on at the start of that list and leaves out what lies in between.
            return Ok(None);
        }
        for (earlier, link) in named_by(&entry, &self.space, &wanted.links) {
            self.want_theirs(earlier, Some(link));
        }
        if all_aside(&wanted.links) {
            self.set_back_over.insert(entry.entry().point);
        }
        if let Kind::Checkpoint { listed, .. } = &entry.body().kind {
            self.theirs.extend(listed);
        }
        self.way.push(entry);
        Ok(None)
    }

    /// Checks an entry of the storage's history. One that is only in the list of a checkpoint may be a bad one: somebody had set the files back
    /// over it before the checkpoint was made, and the list has it all the same.
    fn read_theirs(&self, wanted: &Wanted, opened: Read<&[u8]>) -> Result<OnTheWay, NotTaken> {
        let (entry, links) = (&wanted.entry, wanted.links.as_slice());
        let known = ahead(links);
        let ahead = Ahead {
            vouched: known.vouched || wanted.ours == HadIt::Yes,
            ..known
        };
        if wanted.theirs {
            return read_named_as(opened, &self.space, entry, links, ahead);
        }
        match (check_named(opened, &self.space, entry, ahead), wanted.ours) {
            (Ok(entry), _) => Ok(OnTheWay::Taken(entry)),
            (Err(why @ NotTaken::Refused(_)), HadIt::Yes) => Ok(OnTheWay::LeftOut(why)),
            (Err(why), _) => Err(why),
        }
    }

    /// An entry of the storage's history is bad, and somebody has set the files back over it. When this device had taken it, it goes on from
    /// an earlier one.
    fn ours_is_left_out(
        &mut self,
        wanted: &Wanted,
        opened: Read<&[u8]>,
        why: NotTaken,
    ) -> Result<Option<Checked>, NotTaken> {
        match (wanted.ours, why) {
            (HadIt::No | HadIt::IsSaid, _) => Ok(None),
            (HadIt::Yes, NotTaken::Refused(why)) => {
                let body = read_ours(opened, &self.space, &wanted.entry)?;
                self.note_ours(&wanted.entry, &body, Err(why), wanted.ours);
                Ok(None)
            }
            (HadIt::Yes, NotTaken::NotKnown(_)) => Err(why),
        }
    }

    /// Whether this device came past an entry of the storage's history. While it is open whether a restore has taken its last entry away,
    /// the entries of this device are not read, and their hashes in the note have to say it.
    fn had(&mut self, wanted: &Wanted) -> HadIt {
        if self.aside.is_none() {
            return wanted.ours;
        }
        let is_said = self.note.history.has(&wanted.entry.hash());
        let had = wanted
            .ours
            .max(if is_said { HadIt::IsSaid } else { HadIt::No });
        if had == HadIt::No || self.was_lost() {
            return had;
        }
        // Both have it, and the storage goes on from no copy. Now ours are read, and they lead here once more.
        self.read_ours_instead();
        HadIt::No
    }

    /// An entry that only this device has. It took it once; whether it counts today is a part of the answer.
    ///
    /// The way goes from entry to entry here and leaves out none. The storage's checkpoints list what lies behind them, so the first of
    /// ours that is in such a list is found.
    fn take_ours(&mut self, wanted: &Wanted, opened: Read<&[u8]>) -> Result<(), NotTaken> {
        let entry = &wanted.entry;
        let (body, counts) = match wanted.ours {
            HadIt::No | HadIt::Yes => judge_ours(opened, &self.space, entry)?,
            HadIt::IsSaid => {
                self.said_of_ours = self.said_of_ours.saturating_add(1);
                let judged = if self.said_of_ours > KEPT_IN_A_ROW {
                    // Somebody has made a long row of false entries, so that nobody comes to the end of it.
                    Err(Unknown::TooFar.into())
                } else {
                    judge_said(opened, &self.space, entry)
                };
                match judged {
                    Ok(judged) => judged,
                    Err(why) => return self.pass_over(entry.point, why),
                }
            }
        };
        self.note_ours(entry, &body, counts, wanted.ours);
        Ok(())
    }

    /// Notes an entry that this device had and that is no common one, and asks for the ones before it.
    fn note_ours(
        &mut self,
        entry: &EntryRef,
        body: &Body,
        counts: Result<(), Refusal>,
        ours: HadIt,
    ) {
        // Bob can name a true entry of Anna that this device has never seen. What lies before that one is his word too.
        let had = match counts {
            Ok(()) => ours,
            Err(_) => HadIt::IsSaid,
        };
        self.only_ours.push(OnlyOurs {
            point: entry.point,
            before: body.before.entries().map(EntryRef::hash).collect(),
            counts,
        });
        for earlier in body.before.entries() {
            self.want(*earlier, had);
        }
    }

    /// Goes on without an entry that only a false one names. See [`PassedOver`].
    fn pass_over(&mut self, entry: LogPoint, why: NotTaken) -> Result<(), NotTaken> {
        let passed_over = PassedOver::of(entry, why).ok_or(why)?;
        // The newest one comes first.
        match (self.passed_over, passed_over) {
            (None, _) | (Some(PassedOver::NoEntry(_)), PassedOver::NotShown { .. }) => {
                self.passed_over = Some(passed_over);
            }
            (Some(_), _) => {}
        }
        Ok(())
    }

    /// Notes that an entry of this device's side names this one.
    ///
    /// The hash says which entry it is, and the name beside it only where the object lies. A false entry can name a good one and send
    /// everybody to another object. So the name comes from the one that is believed most.
    fn want(&mut self, entry: EntryRef, ours: HadIt) {
        let wanted = self.wanted(entry);
        if ours > wanted.ours {
            wanted.ours = ours;
            if !wanted.theirs {
                wanted.entry = entry;
            }
        }
    }

    /// The same for the storage's side. `link`: what the later entry says about this one.
    fn want_theirs(&mut self, entry: EntryRef, link: Option<Link>) {
        let wanted = self.wanted(entry);
        let mut name = if wanted.theirs { wanted.entry } else { entry };
        if let Some(link) = link {
            one_more(&mut name, &mut wanted.links, link);
        }
        // The own name of this device is as good.
        if wanted.ours != HadIt::Yes {
            wanted.entry = name;
        }
        wanted.theirs = true;
    }

    fn wanted(&mut self, entry: EntryRef) -> &mut Wanted {
        self.open.entry(entry.point).or_insert_with(|| Wanted {
            entry,
            theirs: false,
            links: Vec::new(),
            ours: HadIt::No,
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
        last.history = match common {
            Some(common) => self.note.history.up_to(common),
            None => History::default(),
        };
        last.history.go_on(self.after(common.as_ref()));
        Some(last)
    }

    /// The entries of the storage's history that are no part of the log, the newest first, as far as the way went
    /// ([`crate::Walk::left_out`]).
    #[must_use]
    pub fn left_out(&self) -> &[LeftOut] {
        &self.left_out
    }

    /// The entries of the storage after the common one, the oldest first.
    fn after<'s>(&'s self, common: Option<&Checked>) -> impl Iterator<Item = &'s Checked> + 's {
        let end = common.map(|common| common.entry().number());
        let after = move |entry: &&Checked| Some(entry.entry().number()) > end;
        self.way.iter().rev().filter(after)
    }

    /// The places of guests that both histories have, and after them those that the storage's entries name. They do not fall there either.
    fn guests_after(&self, common: Option<&Checked>) -> Result<GuestPlaces, Refusal> {
        let end = common.map(|it| it.entry().number());
        let mut places = self.note.guests.up_to(end);
        // A device that came past the common entry through the list of a checkpoint has not read it before.
        if let Some(common) = common {
            places.note_entry(common.body(), &self.space);
        }
        let is_aside = |entry: &&Checked| self.set_back_over.contains(&entry.entry().point);
        for entry in self.after(common).filter(|entry| !is_aside(entry)) {
            places.set_back_by(entry.body());
            match self.space.place {
                Place::OneAfterTheOther => places.check(entry.body(), &self.space)?,
                Place::AtTheSameTime => {}
            }
            places.note_entry(entry.body(), &self.space);
        }
        Ok(places)
    }

    /// The answer, when `read` is the newest entry of the storage's history that this device came past for sure.
    fn answer_with(&self, read: Option<Checked>) -> Result<Part, NotTaken> {
        let common = self.read_or_said(read);
        let ours = match self.lost {
            Some(epoch) => {
                let on_another = self.was_on_another(common.as_ref());
                on_another.unwrap_or_else(|| Ours::Lost {
                    epoch,
                    deletions: self.deletions(common.as_ref()),
                })
            }
            None => self.without_a_restore()?,
        };
        self.guests_after(common.as_ref())?;
        Ok(Part {
            common,
            ours,
            passed_over: self.passed_over,
        })
    }

    /// The common entry: the one that this device is said to have come past, or `read`.
    ///
    /// The first is the newer one, and the better one as long as the word is true. It is not when this device has read an entry between the
    /// two that the storage does not have. Example: this computer has read entry 2. Bob's checkpoint lists this 2 and a 3 that was built on
    /// another 2, and the storage shows that 3. The common entry is 1.
    fn read_or_said(&self, read: Option<Checked>) -> Option<Checked> {
        let Some(said) = &self.said else {
            return read;
        };
        let from = read.as_ref().map(|read| read.entry().number());
        let to = said.entry().number();
        let mut in_between = self
            .note
            .history
            .read()
            .filter(|it| Some(it.number()) > from && it.number() <= to);
        if in_between.any(|it| !self.theirs.contains(&it.hash())) {
            read
        } else {
            Some(said.clone())
        }
    }

    /// What became of the entries that only this device has, when no restore took them away.
    fn without_a_restore(&self) -> Result<Ours, Unknown> {
        let mut false_ones = BTreeSet::new();
        let mut why = None;
        let mut last = None;
        // The oldest first, because an entry that was built on a false one falls with it.
        for entry in self.only_ours.iter().rev() {
            let falls = self.falls(entry)?;
            let on_a_false_one = entry.before.iter().any(|it| false_ones.contains(it));
            if falls.is_none() && !on_a_false_one {
                last = Some(entry.point);
            } else {
                false_ones.insert(entry.point.hash);
                why = why.or(falls);
            }
        }
        Ok(match (last, why) {
            (_, None) => Ours::Count,
            (Some(last), Some(why)) => Ours::CountUpTo { last, why },
            (None, Some(why)) => Ours::Fell(why),
        })
    }

    /// Why an entry that only this device has does not count, without a look at the ones before it.
    fn falls(&self, entry: &OnlyOurs) -> Result<Option<Refusal>, Unknown> {
        // In a shared folder an entry beside the one that a new key names is as good as that one.
        if entry.counts.is_err() || self.space.place == Place::AtTheSameTime {
            return Ok(entry.counts.err());
        }
        let number = entry.point.number;
        let has = |named: &LogPoint| self.theirs.contains(&named.hash);
        let is_beside = history_is_named(&self.space, number, has)?;
        Ok(is_beside.then_some(Refusal::OtherHistory { number }))
    }
}
