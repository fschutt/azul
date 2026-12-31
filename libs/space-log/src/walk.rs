//! Whether a newer entry goes on from the one that this device took last.
//!
//! Every entry names the one before it by its hash, so the history of an entry can be read backwards and nobody can put anything into it. A
//! device walks back from the new entry until it meets its own. Each entry on the way is checked like the first one. A checkpoint lists up
//! to [`crate::body::MOST_LISTED`] entries, so a device that was away for a month reads the checkpoints and only the entries after the
//! last. It does not open the entry before a checkpoint, because that one may be gone: a prune keeps the checkpoints and not what they
//! list ([`crate::Origins::in_use`]).
//!
//! An entry on the way that is wrong ends the walk, except when a later one has set the files back over it. Then it is left out and named
//! ([`Walk::left_out`]).
//!
//! [`Walk`] asks for one entry after the other and does no work of its own in between, so a program can fetch them in its own way.
//! [`goes_on`] does the same for a program that has them at hand.

use std::collections::{BTreeMap, BTreeSet};

use azlin_known::Read;
use azlin_regbase::Place as PlaceInAList;
use azlin_seams::{AccountId, Hash48, RestoreEpoch};

use crate::body::{Author, Before, Body, FilesRoot, Kind, Position};
use crate::check::{
    history_is_named, named_body, stays_unread, still_counts, Checked, Claim, NotTaken, Refusal,
    Unknown,
};
use crate::codec;
use crate::cuts::{Cut, Cuts};
use crate::guests::{GuestPlace, GuestPlaces};
pub use crate::guests::{MOST_GUESTS, MOST_PLACES};
use crate::history::History;
pub use crate::history::KEPT_IN_A_ROW;
use crate::links::{
    ahead, all_aside, all_fit, as_before, is_another, named_by, one_more, only_as_a_state,
    read_named, Facts, LeftOut, Link, OnTheWay,
};
use crate::names::{EntryNumber, EntryRef, LogPoint, Replaced, UpTo};
use crate::places::{is_there, WhichList};
use crate::space::{Place, Space};

/// The most entries that one walk opens. With checkpoints that is a history of many millions of entries.
pub const MOST_OPENED: usize = 16_384;

/// What a device writes down about the last entry that it took. It lies on the device, so nobody else can change it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub(crate) entry: EntryRef,
    pub(crate) author: Author,
    pub(crate) position: Position,
    pub(crate) restore_epoch: RestoreEpoch,
    /// The places that guests have named in the logs of their own accounts.
    pub(crate) guests: GuestPlaces,
    /// The entries that the device has come past, this one included.
    pub(crate) history: History,
}

impl Checked {
    /// What the device writes down when it takes this entry as the first one of the space. [`crate::LookBack`] fills it with the entries
    /// before this one. Later the device uses [`Walk::remember`], which keeps what it knew before.
    #[must_use]
    pub fn remember(&self) -> Remembered {
        let body = self.body();
        let mut last = Remembered {
            entry: *self.entry(),
            author: body.author,
            position: body.position,
            restore_epoch: body.restore_epoch,
            guests: GuestPlaces::default(),
            history: History::default(),
        };
        if let Some((account, log)) = body.author.guest_place() {
            let named_by = body.number;
            last.guests.note(account, GuestPlace { log, named_by });
        }
        last.history.go_on(core::iter::once(self));
        last
    }
}

impl Remembered {
    /// Which entry it was and where it lies.
    #[must_use]
    pub const fn entry(&self) -> &EntryRef {
        &self.entry
    }

    /// How often the storage had been set back to a copy when the entry was made.
    ///
    /// A higher number of the storage does not say that the entry was lost: whatever is in the copy keeps the number that it has. It was
    /// lost when the restore named an entry before it, or none at all.
    #[must_use]
    pub const fn restore_epoch(&self) -> RestoreEpoch {
        self.restore_epoch
    }

    /// The note as bytes, for a file of the device.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::write_remembered(self)
    }

    /// Reads [`Remembered::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`Unknown::Note`]. A device whose note is damaged knows that it took something and not what. It is not a device that is here for the
    /// first time.
    pub fn from_bytes(bytes: &[u8]) -> Result<Remembered, Unknown> {
        codec::read_remembered(bytes)
    }

    /// Notes what the entries on the way say, the oldest first. `aside` are those of them that somebody has set the files back over.
    pub(crate) fn go_on<'c>(
        &mut self,
        way: impl Iterator<Item = &'c Checked> + Clone,
        aside: &BTreeSet<LogPoint>,
        space: &Space<'_>,
    ) {
        let is_aside = |entry: &&Checked| aside.contains(&entry.entry().point);
        for entry in way.clone().filter(|entry| !is_aside(entry)) {
            self.guests.set_back_by(entry.body());
            self.guests.note_entry(entry.body(), space);
        }
        self.history.go_on(way);
    }

    pub(crate) fn claim(&self) -> Claim<'_> {
        Claim {
            point: self.entry.point,
            author: &self.author,
            position: self.position,
        }
    }
}

/// Whether an entry goes on from another one.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoesOn {
    /// The last entry of this device is in its history, or is the entry itself.
    Yes,
    /// It is not. On a storage that takes one entry after the other this is another history than the one that this device knows. In a
    /// shared folder it can be two entries that were made at the same time. [`crate::part()`] says where the two part.
    No,
    /// An entry on the way is wrong, so this history is not taken.
    Refused(Refusal),
    /// The last entry that this device took does not count any more. Its author had lost the right to write, and a server gave it out all
    /// the same before the space had its new key; or it stands beside the entry with its number that a manager has named with that key. The
    /// device goes on from the entry that [`crate::part()`] finds, when that finds none missing that still counts.
    OursFell(Refusal),
    /// The storage was set back to a copy, and the last entry of this device is not in there. The restore was announced with the signature
    /// that counts, and the history goes on from the entry that it names, so the storage shows no other history now than the one that is
    /// signed. [`crate::part()`] says from which entry on this device has something that the storage has lost, and the program offers it
    /// again. It also says whether this device had been shown something false before.
    ///
    /// Whether that entry still counts is not asked. After a restore of a whole server the signed lists are shorter too: at the place that
    /// the entry names stands nothing now, and later something else. Whether a guest has gone back in the log of his account is said by
    /// [`crate::part()`], which knows how far the notes of this device still count.
    SetBack {
        /// The number of the restore.
        epoch: RestoreEpoch,
    },
    /// An entry on the way could not be judged. The history may go on or not.
    NotKnown(Unknown),
}

/// What a walk needs next.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step<A> {
    /// This entry, fetched and opened: `give`.
    Open(EntryRef),
    /// Nothing. This is the answer.
    Done(A),
}

/// Fetches entries of a log and opens their seal.
pub trait Entries {
    /// The opened bytes of an entry. Nothing about them is believed.
    ///
    /// [`Why::Unreadable`](azlin_known::Why::Unreadable) is for a seal that this device will never open. It does not open with the key that
    /// belongs to it, it asks for a key that the signed member list of the space does not name, or for an old one that this device does
    /// not get.
    ///
    /// There is one case to wait for: the list names the key, and this device will still get it. Then the reason is another one, because
    /// the same question has another answer once the key is there. The number of the key stands beside the seal, and nobody has signed it
    /// there. Example: Bob stores an object with key 4,000,000,000 and leaves. A program that waited for this key would wait for ever.
    fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>>;

    /// The entry of the head that this one has replaced ([`EntryRef::replaced`]), out of the older heads that the storage still has. It is
    /// compared with the hash, so the storage cannot give another one.
    ///
    /// Only [`crate::last_good`] asks this, for a bad entry that does not say itself what was before it. A program that has no older heads
    /// at hand leaves it as it is.
    fn replaced_by(&self, entry: &EntryRef) -> Read<EntryRef> {
        let _ = entry;
        Read::NotThere
    }
}

/// Whether `to` goes on from the last entry that this device took.
pub fn goes_on(space: Space<'_>, from: &Remembered, to: &Checked, entries: &dyn Entries) -> GoesOn {
    to_the_end(&mut Walk::new(space, from, to), entries)
}

/// Gives a walk what it asks for, until it has the answer.
pub(crate) fn to_the_end(walk: &mut Walk<'_>, entries: &dyn Entries) -> GoesOn {
    loop {
        match walk.step() {
            Step::Done(answer) => return answer,
            Step::Open(entry) => {
                let opened = entries.opened(&entry);
                walk.give(opened.as_ref().map(Vec::as_slice));
            }
        }
    }
}

/// An entry that the walk has to open, and what the later ones say about it.
struct Wanted {
    entry: EntryRef,
    links: Vec<Link>,
}

/// What the walk asked for last.
enum Asked {
    /// An entry on the way.
    OnTheWay(Wanted),
    /// An entry to which a later one sets the files back, and that lies at the last one of this device or before it. Only its files are of
    /// interest.
    State(State),
}

/// "The files are again what they were at this entry", as a later one says it.
struct State {
    of: EntryRef,
    says: EntryNumber,
    files: FilesRoot,
}

/// The way back from an entry to the last one that this device took.
pub struct Walk<'a> {
    space: Space<'a>,
    from: Remembered,
    /// Every entry that was read, the newest first.
    way: Vec<Checked>,
    /// Those of them that somebody has set the files back over.
    aside: BTreeSet<LogPoint>,
    /// The ones that are no part of the log, the newest first.
    left_out: Vec<LeftOut>,
    /// The entries to which others set the files back, as far as nothing leads to them that is read anyway.
    states: Vec<State>,
    /// An entry to which another one sets the files back is not in the storage. That is no fault as long as the way goes on without it: a
    /// prune deletes old entries.
    is_missing: bool,
    /// The restores after the last entry of this device. When the way ends without that entry, one of them can be the reason.
    cuts: Cuts,
    /// Those of them whose copy ended before the entry, until the history has shown that it goes on from one of the copies. A history that
    /// shows none of them is another one than this device knows, and no restore is a reason for that.
    unseen: Vec<Cut>,
    /// What is still to be read. The one with the highest number comes first, so an entry that two later ones name is read once.
    open: BTreeMap<LogPoint, Wanted>,
    asked: Option<Asked>,
    /// For each account of a guest on the way, the place in the entry that was read last, and the number of that entry.
    guests: BTreeMap<AccountId, (PlaceInAList, EntryNumber)>,
    /// The last entry of this device was met.
    met: bool,
    /// And something signed names it or an entry after it ([`Space::is_named`]).
    is_vouched: bool,
    answer: Option<GoesOn>,
}

impl<'a> Walk<'a> {
    /// The way from `to` back to `from`.
    #[must_use]
    pub fn new(space: Space<'a>, from: &Remembered, to: &Checked) -> Walk<'a> {
        let cuts = Cuts::after(&space, from.entry.point, from.restore_epoch);
        let unseen: Vec<Cut> = cuts.behind().copied().collect();
        let mut walk = Walk {
            space,
            from: from.clone(),
            way: Vec::new(),
            aside: BTreeSet::new(),
            left_out: Vec::new(),
            states: Vec::new(),
            is_missing: false,
            cuts,
            unseen,
            open: BTreeMap::new(),
            asked: None,
            guests: BTreeMap::new(),
            met: false,
            is_vouched: false,
            answer: None,
        };
        // An entry that was lost with a restore is judged by nobody any more. So first it has to be seen whether this one was.
        if walk.cuts.is_empty() {
            walk.answer = walk.ours_falls();
        }
        if walk.answer.is_none() {
            if let Err(why) = walk.enter(to.clone(), &[]) {
                walk.answer = Some(GoesOn::Refused(why));
            }
        }
        walk
    }

    /// The answer when the last entry of this device does not count any more, or nobody can say whether it does.
    fn ours_falls(&self) -> Option<GoesOn> {
        match still_counts(&self.space, &self.from.claim()) {
            Ok(()) => None,
            Err(NotTaken::Refused(why)) => Some(GoesOn::OursFell(why)),
            Err(NotTaken::NotKnown(why)) => Some(GoesOn::NotKnown(why)),
        }
    }

    /// The answer when ours was met: yes, unless an entry on the way names an earlier place of a guest than this device had noted.
    ///
    /// What it noted counts only here. When ours is not in the history, the entry that named the later place can be false or lost. Then all
    /// other devices take an earlier one, and a device that held on to the later one would refuse the space for ever.
    /// [`crate::Parting`] finds out which places are left.
    fn goes_on_from_ours(&self) -> GoesOn {
        match self.space.place {
            Place::AtTheSameTime => GoesOn::Yes,
            Place::OneAfterTheOther => {
                let mut noted = self.from.guests.clone();
                let new: Vec<&Body> = self.in_the_log().map(Checked::body).collect();
                let mut oldest_first = new.into_iter().rev();
                let falls = oldest_first.find_map(|body| {
                    noted.set_back_by(body);
                    noted.check(body, &self.space).err()
                });
                falls.map_or(GoesOn::Yes, GoesOn::Refused)
            }
        }
    }

    /// What it needs next. Until [`Walk::give`] is called the answer stays the same.
    pub fn step(&mut self) -> Step<GoesOn> {
        if let Some(answer) = self.answer {
            return Step::Done(answer);
        }
        match &self.asked {
            Some(Asked::OnTheWay(wanted)) => return Step::Open(wanted.entry),
            Some(Asked::State(state)) => return Step::Open(state.of),
            None => {}
        }
        while let Some((_, wanted)) = self.open.pop_last() {
            if wanted.entry.point == self.from.entry.point {
                if let Err(why) = self.meet(&wanted.entry, &wanted.links) {
                    return self.end(GoesOn::Refused(why));
                }
                continue;
            }
            // The numbers fall on the way back, so what is looked for cannot lie behind this one.
            if wanted.entry.number() <= self.reads_down_to() && !self.is_beside_ours(&wanted.entry)
            {
                self.note_state(&wanted.entry, &wanted.links);
                continue;
            }
            if self.way.len().saturating_add(self.left_out.len()) > MOST_OPENED {
                return self.end(GoesOn::NotKnown(Unknown::TooFar));
            }
            let entry = wanted.entry;
            self.asked = Some(Asked::OnTheWay(wanted));
            return Step::Open(entry);
        }
        if self.met {
            if let Some(why) = self.names_a_stranger() {
                return self.end(GoesOn::Refused(why));
            }
            if let Some(state) = self.states.pop() {
                let entry = state.of;
                self.asked = Some(Asked::State(state));
                return Step::Open(entry);
            }
        }
        let answer = if !self.met {
            match self.is_set_back() {
                Some(epoch) => GoesOn::SetBack { epoch },
                None => self.not_met(),
            }
        } else if self.cuts.is_empty() {
            self.goes_on_from_ours()
        } else {
            // It is in the copy, and so are the lists as far as it names them.
            self.ours_falls()
                .unwrap_or_else(|| self.goes_on_from_ours())
        };
        self.end(answer)
    }

    /// The entry that [`Walk::step`] asked for, fetched and opened. Without a question before it nothing happens.
    pub fn give(&mut self, opened: Read<&[u8]>) {
        let Some(wanted) = self.asked.take() else {
            return;
        };
        let taken = match wanted {
            Asked::OnTheWay(wanted) => self.take(&wanted, opened),
            Asked::State(state) => self.compare(&state, opened),
        };
        self.answer = match taken {
            Ok(()) => None,
            Err(NotTaken::Refused(why)) => Some(GoesOn::Refused(why)),
            Err(NotTaken::NotKnown(why)) => Some(GoesOn::NotKnown(why)),
        };
    }

    /// The entries that were read, the newest first. The first one is the entry from which the walk began.
    #[must_use]
    pub fn way(&self) -> &[Checked] {
        &self.way
    }

    /// The entries that are no part of the log, the newest first: something is wrong with them, and somebody has set the files back over
    /// them. The person gets to see that, with the member that each one names.
    #[must_use]
    pub fn left_out(&self) -> &[LeftOut] {
        &self.left_out
    }

    /// The new entries whose rows this device compares with the files, the oldest first, each with the files before it
    /// ([`Checked::names_the_difference`]).
    ///
    /// One that somebody has set the files back over is not among them: whatever it did to the files does not count any more.
    #[must_use]
    pub fn to_compare(&self) -> Vec<ToCompare<'_>> {
        let ours = self.from.entry.point;
        let is_new = |entry: &&Checked| entry.entry().number() > ours.number;
        let new = self.in_the_log().filter(is_new);
        let mut all: Vec<ToCompare<'_>> = new
            .map(|entry| ToCompare {
                entry,
                before: self.files_before(entry),
            })
            .collect();
        all.reverse();
        all
    }

    /// The files before an entry that was read.
    fn files_before(&self, entry: &Checked) -> FilesBefore {
        let before = match &entry.body().before {
            Before::First => return FilesBefore::None,
            Before::Merged(..) => return FilesBefore::NotRead,
            Before::After(before) => before.point,
        };
        if before == self.from.entry.point {
            return FilesBefore::Ours;
        }
        if let Some(read) = self.way.iter().find(|read| read.entry().point == before) {
            return FilesBefore::At(*read.root());
        }
        match entry.body().kind {
            // The entry before it does not count, so nobody has its files. What everybody has is the state to which this one goes back.
            Kind::SetBack { .. } => FilesBefore::At(*entry.root()),
            Kind::Change { .. }
            | Kind::Compaction { .. }
            | Kind::Checkpoint { .. }
            | Kind::Yes { .. } => FilesBefore::NotRead,
        }
    }

    /// The entries that were read and that nobody has set the files back over, the newest first.
    pub(crate) fn in_the_log(&self) -> impl Iterator<Item = &Checked> {
        let is_aside = |entry: &&Checked| self.aside.contains(&entry.entry().point);
        self.way.iter().filter(move |entry| !is_aside(entry))
    }

    /// Whether an entry was met on the way, read or in the list of a checkpoint. A device asks this for an entry of its own whose answer
    /// got lost: when it is here, it has arrived. One that was left out is not here: what it brought is in no state of the space, so the
    /// device makes it again.
    #[must_use]
    pub fn has(&self, point: &LogPoint) -> bool {
        self.way
            .iter()
            .any(|entry| entry.entry().point == *point || entry.lists(point))
    }

    /// Whether the last entry of this device was met, and something signed names it or an entry after it.
    pub(crate) const fn has_ours_by_a_name(&self) -> bool {
        self.is_vouched
    }

    /// What the device writes down when it takes the new entry; `None` when the answer was not [`GoesOn::Yes`]. Without its last entry in
    /// the history the note comes from [`crate::Parting::remember`].
    #[must_use]
    pub fn remember(&self) -> Option<Remembered> {
        let (Some(GoesOn::Yes), Some(newest)) = (self.answer, self.way.first()) else {
            return None;
        };
        let mut last = newest.remember();
        last.guests = self.from.guests.clone();
        last.history = self.from.history.clone();
        // The way begins with the newest entry.
        last.go_on(self.way.iter().rev(), &self.aside, &self.space);
        Some(last)
    }

    /// The restore that is the reason why ours is not in the history. See [`crate::cuts`].
    fn is_set_back(&self) -> Option<RestoreEpoch> {
        let is_behind = self.cuts.behind().next().is_some();
        if is_behind && self.unseen.is_empty() {
            return self.cuts.newest();
        }
        let has = |point: &LogPoint| self.has(point);
        self.cuts.says_it_is_false(self.way.iter(), has)
    }

    /// The number at which the way ends: that of ours, or that of the last entry of a copy that was not seen yet. After a restore the
    /// numbers go on above every one that the storage knows of, and it may not know how far this device had come.
    fn reads_down_to(&self) -> EntryNumber {
        let ends = self.unseen.iter().filter_map(Cut::last);
        match ends.map(|end| end.number).min() {
            Some(lowest) if !self.met => lowest,
            Some(_) | None => self.from.entry.number(),
        }
    }

    /// Whether this is another entry than ours with the same number, and a copy ends with it. It says whether that copy was made at the time
    /// of ours, so it is read.
    fn is_beside_ours(&self, entry: &EntryRef) -> bool {
        let is_an_end = self.cuts.ends().any(|end| *end == entry.point);
        is_an_end && !self.met && entry.number() == self.from.entry.number()
    }

    fn end(&mut self, answer: GoesOn) -> Step<GoesOn> {
        self.answer = Some(answer);
        Step::Done(answer)
    }

    /// Ours is not in the history. When a manager has named an entry of that history since, with this number or a later one, it is the true
    /// one, and ours was false.
    fn not_met(&self) -> GoesOn {
        // After a restore to a copy that ended before ours the lists can be too short to judge it.
        if self.cuts.behind().next().is_none() {
            if let Some(answer) = self.ours_falls() {
                return answer;
            }
        }
        let number = self.from.entry.number();
        match (
            self.space.place,
            history_is_named(&self.space, number, |named| self.has(named)),
        ) {
            (Place::AtTheSameTime, _) => GoesOn::No,
            (Place::OneAfterTheOther, Ok(false)) => self.not_in_the_history(),
            (Place::OneAfterTheOther, Ok(true)) => {
                GoesOn::OursFell(Refusal::OtherHistory { number })
            }
            (Place::OneAfterTheOther, Err(why)) => GoesOn::NotKnown(why),
        }
    }

    /// The answer for a history that does not have ours, when nothing signed says why.
    fn not_in_the_history(&self) -> GoesOn {
        if self.is_missing {
            return GoesOn::NotKnown(Unknown::Missing);
        }
        self.goes_over_ours().map_or(GoesOn::No, GoesOn::Refused)
    }

    /// An entry that sets the files back over some that nobody can read, to one before ours. It hides whether ours was in the log.
    ///
    /// Example: Eve writes an entry 101 that nobody can read, and then 102, which sets the files back to entry 50. The computers that have
    /// entry 100 cannot see it any more. That is not the fault of the server, which has shown everybody the same log. So the answer is no
    /// "another history". It is an entry of Eve that does not count, and a device sets the files back over it to entry 100.
    ///
    /// The other entry can lie beside ours too. Example: a computer that never saw entry 100 has asked the bad 101 what was before it.
    fn goes_over_ours(&self) -> Option<Refusal> {
        let ours = self.from.entry.number();
        self.in_the_log().find_map(|entry| {
            let Kind::SetBack { to, .. } = &entry.body().kind else {
                return None;
            };
            let number = entry.entry().number();
            let mut unread = self.left_out.iter().map(|it| it.entry.number());
            let hides = to.number() <= ours && unread.any(|it| it > ours && it < number);
            hides.then_some(Refusal::OverOurs {
                number,
                to: to.number(),
                ours,
            })
        })
    }

    /// An entry that sets the files back to one that is not in the log before it, as far as this device can say that.
    ///
    /// The way from it down to that entry has been read when nothing on it was left out. One that was left out still says which head it has
    /// replaced. For an entry that lies before ours the note of the device says it.
    fn names_a_stranger(&self) -> Option<Refusal> {
        let is_said = |named: &EntryRef| {
            self.way.iter().any(|entry| {
                let mut before = entry.body().before.entries();
                before.any(|it| it == named) || entry.lists(&named.point)
            })
        };
        // What was directly before a bad entry is known, and what lies further back is not.
        let can_be_behind = |to: &EntryRef, bad: &EntryRef| {
            to.number().next() != Some(bad.number())
                || bad.replaced == Replaced::Head(to.value_hash())
        };
        self.in_the_log().find_map(|entry| {
            let Kind::SetBack { to, .. } = &entry.body().kind else {
                return None;
            };
            let number = entry.entry().number();
            let in_between = |it: &LeftOut| {
                (to.number()..number).contains(&it.entry.number()) && can_be_behind(to, &it.entry)
            };
            let is_known = if to.number() > self.from.entry.number() {
                is_said(to) || self.left_out.iter().any(in_between)
            } else {
                let history = &self.from.history;
                history.has_come_past(to) || !history.would_have(to.number())
            };
            (!is_known).then_some(Refusal::NotInItsHistory {
                number,
                to: to.number(),
            })
        })
    }

    fn take(&mut self, wanted: &Wanted, opened: Read<&[u8]>) -> Result<(), NotTaken> {
        match read_named(opened, &self.space, &wanted.entry, &wanted.links) {
            Ok(OnTheWay::Taken(entry)) => Ok(self.enter(entry, &wanted.links)?),
            Ok(OnTheWay::LeftOut(why)) => {
                self.left_out.push(LeftOut {
                    entry: wanted.entry,
                    why,
                });
                Ok(())
            }
            Err(NotTaken::NotKnown(Unknown::Missing)) if only_as_a_state(&wanted.links) => {
                self.is_missing = true;
                Ok(())
            }
            Err(why) => Err(why),
        }
    }

    /// The files of an entry to which a later one goes back. When nobody can read them any more, only the word "back to entry 50" stays
    /// open. What the files are now stands in the later one.
    fn compare(&mut self, state: &State, opened: Read<&[u8]>) -> Result<(), NotTaken> {
        match named_body(opened, self.space.id, &state.of) {
            Ok(body) if body.root == state.files => Ok(()),
            Ok(body) => Err(Refusal::OtherFiles {
                number: state.says,
                like: body.number,
            }
            .into()),
            Err(NotTaken::NotKnown(Unknown::NotRead(why))) if !stays_unread(&why) => {
                Err(Unknown::NotRead(why).into())
            }
            Err(why) if is_another(&why) => Err(Refusal::NotInItsHistory {
                number: state.says,
                to: state.of.number(),
            }
            .into()),
            Err(_) => Ok(()),
        }
    }

    fn note_state(&mut self, entry: &EntryRef, links: &[Link]) {
        let mut says = links
            .iter()
            .filter(|link| link.sets_back_to_it() && !link.is_aside());
        if let Some((says, Some(files))) = says.next().map(Link::later) {
            let of = *entry;
            self.states.push(State { of, says, files });
        }
    }

    /// Notes what a checked entry names. `links_of_it` is what the later ones say about it.
    fn enter(&mut self, entry: Checked, links_of_it: &[Link]) -> Result<(), Refusal> {
        if all_aside(links_of_it) {
            self.aside.insert(entry.entry().point);
        } else {
            self.guest(entry.body())?;
        }
        if self.unseen.iter().any(|cut| cut.is_seen_in(&entry)) {
            self.unseen.clear();
        }
        let ours = self.from.entry;
        if entry.entry().point == ours.point {
            self.met = true;
            self.is_vouched = self.space.is_named(&ours.point);
        } else {
            let named = named_by(&entry, &self.space, links_of_it);
            if entry.lists(&ours.point) {
                let mut links: Vec<Link> = named.into_iter().map(|(_, link)| link).collect();
                let mut before = entry.body().before.entries();
                if before.any(|at| at.point == ours.point) {
                    links.push(as_before(&entry, &ours, &self.space, links_of_it));
                }
                self.meet(&ours, &links)?;
            } else {
                let (at_ours, others): (Vec<_>, Vec<_>) = named
                    .into_iter()
                    .partition(|(at, _)| at.point == ours.point);
                // What ours says is known without a look into the storage.
                let links: Vec<Link> = at_ours.into_iter().map(|(_, link)| link).collect();
                if !links.is_empty() {
                    self.meet(&ours, &links)?;
                }
                self.want_all(others);
            }
        }
        self.way.push(entry);
        Ok(())
    }

    /// The place that a guest names in the log of his own account does not fall either, among the entries of that account on the way. Where
    /// entries can stand side by side the numbers do not say which one is later, so there nothing is compared.
    fn guest(&mut self, body: &Body) -> Result<(), Refusal> {
        let Some((account, log)) = body.author.guest_place() else {
            return Ok(());
        };
        let is_in_the_list = is_there(&self.space, WhichList::Guest(account), &log);
        if self.space.place == Place::AtTheSameTime || !is_in_the_list {
            return Ok(());
        }
        if let Some((later, number)) = self.guests.insert(account, (log, body.number)) {
            if later.seq < log.seq {
                return Err(Refusal::GuestFell {
                    number,
                    named: later,
                    before: log,
                });
            }
        }
        Ok(())
    }

    fn want_all(&mut self, earlier: impl IntoIterator<Item = (EntryRef, Link)>) {
        for (entry, link) in earlier {
            let wanted = self.open.entry(entry.point).or_insert_with(|| Wanted {
                entry,
                links: Vec::new(),
            });
            one_more(&mut wanted.entry, &mut wanted.links, link);
        }
    }

    /// The last entry of this device was met.
    fn meet(&mut self, ours: &EntryRef, links: &[Link]) -> Result<(), Refusal> {
        let from = &self.from;
        let facts = Facts::noted(
            &from.entry,
            &from.author,
            from.position,
            from.restore_epoch,
            &self.space,
        );
        self.met = true;
        self.is_vouched |= ahead(links).vouched || self.space.is_named(&ours.point);
        self.note_state(ours, links);
        all_fit(links, &facts)
    }

    /// The hashes that the next checkpoint lists, when `start` is the last checkpoint and this walk went from there to the newest entry: all
    /// entries that are newer than `start`, the oldest first. Those that were left out are among them, because a restore can name one of
    /// them, and a checkpoint has to list what a restore names.
    #[must_use]
    pub fn to_list(&self, start: &LogPoint) -> Vec<Hash48> {
        let read = self.way.iter().map(|entry| entry.entry().point);
        let left_out = self.left_out.iter().map(|it| it.entry.point);
        let mut listed: Vec<LogPoint> = read
            .chain(left_out)
            .filter(|point| point != start)
            .collect();
        listed.sort_unstable();
        listed.into_iter().map(|point| point.hash).collect()
    }
}

/// A new entry, and the files before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToCompare<'w> {
    /// The entry.
    pub entry: &'w Checked,
    /// The files with which its own are compared.
    pub before: FilesBefore,
}

/// The files before an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesBefore {
    /// There were none: it is the first entry.
    None,
    /// Those of the last entry that this device took.
    Ours,
    /// Those with this root. Another new entry has it, so the device has its trees by now.
    At(FilesRoot),
    /// They are not known: the entries before a checkpoint are not read, and an entry that brings two together has two before it. Then the
    /// device compares its own files with the newest ones, and goes by the number of all files that are gone.
    NotRead,
}
