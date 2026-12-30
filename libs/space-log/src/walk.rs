//! Whether a newer entry goes on from the one that this device took last.
//!
//! Every entry names the one before it by its hash, so the history of an entry can be read backwards and nobody can put anything into it. A
//! device walks back from the new entry until it meets its own. Each entry on the way is checked like the first one. A checkpoint lists up
//! to [`crate::body::MOST_LISTED`] entries, so a device that was away for a month reads the checkpoints and only the entries after the
//! last. It does not open the entry before a checkpoint, because that one may be gone: a prune keeps the checkpoints and not what they
//! list ([`crate::Origins::in_use`]).
//!
//! [`Walk`] asks for one entry after the other and does no work of its own in between, so a program can fetch them in its own way.
//! [`goes_on`] does the same for a program that has them at hand.

use std::collections::BTreeMap;

use azlin_chain::is_earlier;
use azlin_known::Read;
use azlin_regbase::Place as PlaceInAList;
use azlin_seams::{AccountId, Hash48, RestoreEpoch};

use crate::body::{Author, Body, Kind, Position};
use crate::check::{
    check_named, history_is_named, still_counts, Checked, Claim, NotTaken, Refusal, Unknown,
};
use crate::codec;
use crate::cuts::{Cut, Cuts};
use crate::guests::GuestPlaces;
pub use crate::guests::{MOST_GUESTS, MOST_PLACES};
use crate::history::History;
pub use crate::history::KEPT_IN_A_ROW;
use crate::names::{EntryNumber, EntryRef, LogPoint, UpTo};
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
        last.go_on(core::iter::once(self));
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

    /// Notes what the entries on the way say, the oldest first.
    pub(crate) fn go_on<'c>(&mut self, way: impl Iterator<Item = &'c Checked> + Clone) {
        for entry in way.clone() {
            self.guests.note_entry(entry.body());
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
}

/// Whether `to` goes on from the last entry that this device took.
pub fn goes_on(space: Space<'_>, from: &Remembered, to: &Checked, entries: &dyn Entries) -> GoesOn {
    let mut walk = Walk::new(space, from, to);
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

/// What a later entry says about one before it.
#[derive(Clone, Copy)]
pub(crate) struct Link {
    later: Facts,
    named: Named,
}

/// How a later entry names an earlier one.
#[derive(Clone, Copy)]
enum Named {
    /// As the entry before it.
    Before { with_a_gap: bool },
    /// In the list of a checkpoint. What lies in between was checked by the one who made the checkpoint.
    InAList {
        /// The entry that the restore of the checkpoint's epoch names, when the list does not have it.
        misses: Option<UpTo>,
    },
}

/// What an entry says about itself, as far as it counts for the ones around it.
#[derive(Clone, Copy)]
pub(crate) struct Facts {
    number: EntryNumber,
    position: Position,
    restore_epoch: RestoreEpoch,
}

impl Facts {
    pub(crate) const fn of(body: &Body) -> Facts {
        Facts {
            number: body.number,
            position: body.position,
            restore_epoch: body.restore_epoch,
        }
    }
}

impl Link {
    /// What may never go down along a log has not gone down, and the numbers leave a gap exactly where the storage was restored.
    pub(crate) fn fits(&self, earlier: &Facts) -> Result<(), Refusal> {
        let later = &self.later;
        if !later.position.reaches(&earlier.position) {
            return Err(Refusal::PositionFell {
                number: later.number,
                named: later.position,
                before: earlier.position,
            });
        }
        if later.restore_epoch < earlier.restore_epoch {
            return Err(Refusal::RestoreEpochFell {
                number: later.number,
                before: earlier.restore_epoch,
            });
        }
        let restored = later.restore_epoch > earlier.restore_epoch;
        match self.named {
            Named::Before { with_a_gap } if with_a_gap != restored => Err(Refusal::Numbers {
                before: earlier.number.get(),
                number: later.number,
            }),
            // Between the two the storage was set back. The entries after that go on from the one that the restore names, so an honest list
            // has it.
            Named::InAList {
                misses: Some(set_back_to),
            } if restored => Err(Refusal::NotOnTheRestored {
                number: later.number,
                epoch: later.restore_epoch,
                set_back_to,
            }),
            Named::Before { .. } | Named::InAList { .. } => Ok(()),
        }
    }
}

/// The entries directly before a body, each with what the body says about it.
fn before(body: &Body) -> impl Iterator<Item = (EntryRef, Link)> + '_ {
    let link = Link {
        later: Facts::of(body),
        named: Named::Before {
            with_a_gap: body.leaves_a_gap(),
        },
    };
    body.before.entries().map(move |entry| (*entry, link))
}

/// The entries from which the way back goes on, each with what the body says about it: the ones before it, or the start of a checkpoint's
/// list.
pub(crate) fn named_by(body: &Body, space: &Space<'_>) -> Vec<(EntryRef, Link)> {
    match &body.kind {
        Kind::Checkpoint { start, listed, .. } => {
            let set_back_to = space.set_back_by(body.restore_epoch);
            let misses = set_back_to.filter(|end| match end {
                UpTo::Entry(end) => start.point != *end && !listed.contains(&end.hash),
                UpTo::Nothing => true,
            });
            let link = Link {
                later: Facts::of(body),
                named: Named::InAList { misses },
            };
            vec![(*start, link)]
        }
        Kind::Change { .. } | Kind::Compaction { .. } | Kind::SetBack { .. } | Kind::Yes { .. } => {
            before(body).collect()
        }
    }
}

/// An entry that the walk has to open, and what the later ones say about it.
struct Wanted {
    entry: EntryRef,
    links: Vec<Link>,
}

/// The way back from an entry to the last one that this device took.
pub struct Walk<'a> {
    space: Space<'a>,
    from: Remembered,
    /// Every entry that was read, the newest first.
    way: Vec<Checked>,
    /// The restores after the last entry of this device. When the way ends without that entry, one of them can be the reason.
    cuts: Cuts,
    /// Those of them whose copy ended before the entry, until the history has shown that it goes on from one of the copies. A history that
    /// shows none of them is another one than this device knows, and no restore is a reason for that.
    unseen: Vec<Cut>,
    /// What is still to be read. The one with the highest number comes first, so an entry that two later ones name is read once.
    open: BTreeMap<LogPoint, Wanted>,
    /// The one that was asked for last.
    asked: Option<Wanted>,
    /// For each account of a guest on the way, the place in the entry that was read last, and the number of that entry.
    guests: BTreeMap<AccountId, (PlaceInAList, EntryNumber)>,
    met: bool,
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
            cuts,
            unseen,
            open: BTreeMap::new(),
            asked: None,
            guests: BTreeMap::new(),
            met: false,
            answer: None,
        };
        // An entry that was lost with a restore is judged by nobody any more. So first it has to be seen whether this one was.
        if walk.cuts.is_empty() {
            walk.answer = walk.ours_falls();
        }
        if walk.answer.is_none() {
            if let Err(why) = walk.enter(to.clone()) {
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
                let mut bodies = self.way.iter().map(Checked::body);
                let falls = bodies.find_map(|body| self.from.guests.check(body).err());
                falls.map_or(GoesOn::Yes, GoesOn::Refused)
            }
        }
    }

    /// What it needs next. Until [`Walk::give`] is called the answer stays the same.
    pub fn step(&mut self) -> Step<GoesOn> {
        if let Some(answer) = self.answer {
            return Step::Done(answer);
        }
        if let Some(asked) = &self.asked {
            return Step::Open(asked.entry);
        }
        while let Some((_, wanted)) = self.open.pop_last() {
            if wanted.entry.point == self.from.entry.point {
                if let Err(why) = self.meet(&wanted.links) {
                    return self.end(GoesOn::Refused(why));
                }
                continue;
            }
            // The numbers fall on the way back, so what is looked for cannot lie behind this one.
            if wanted.entry.number() <= self.reads_down_to() && !self.is_beside_ours(&wanted.entry)
            {
                continue;
            }
            if self.way.len() > MOST_OPENED {
                return self.end(GoesOn::NotKnown(Unknown::TooFar));
            }
            let entry = wanted.entry;
            self.asked = Some(wanted);
            return Step::Open(entry);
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
        self.answer = match self.take(&wanted, opened) {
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

    /// Whether an entry was met on the way, read or in the list of a checkpoint. A device asks this for an entry of its own whose answer
    /// got lost: when it is here, it has arrived.
    #[must_use]
    pub fn has(&self, point: &LogPoint) -> bool {
        self.way
            .iter()
            .any(|entry| entry.entry().point == *point || entry.lists(point))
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
        last.go_on(self.way.iter().rev());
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
            (Place::AtTheSameTime, _) | (Place::OneAfterTheOther, Ok(false)) => GoesOn::No,
            (Place::OneAfterTheOther, Ok(true)) => {
                GoesOn::OursFell(Refusal::OtherHistory { number })
            }
            (Place::OneAfterTheOther, Err(why)) => GoesOn::NotKnown(why),
        }
    }

    fn take(&mut self, wanted: &Wanted, opened: Read<&[u8]>) -> Result<(), NotTaken> {
        let entry = check_named(opened, &self.space, &wanted.entry)?;
        let facts = Facts::of(entry.body());
        for link in &wanted.links {
            link.fits(&facts)?;
        }
        self.enter(entry)?;
        Ok(())
    }

    /// Notes what a checked entry names.
    fn enter(&mut self, entry: Checked) -> Result<(), Refusal> {
        self.guest(entry.body())?;
        if self.unseen.iter().any(|cut| cut.is_seen_in(&entry)) {
            self.unseen.clear();
        }
        let ours = self.from.entry.point;
        if entry.entry().point == ours {
            self.met = true;
        } else if let Some((_, link)) = before(entry.body()).find(|(at, _)| at.point == ours) {
            // Also when this is a checkpoint: what ours says is known without a look into the storage.
            self.meet(&[link])?;
            self.want_all(
                named_by(entry.body(), &self.space)
                    .into_iter()
                    .filter(|(at, _)| at.point != ours),
            );
        } else if entry.lists(&ours) {
            for (_, link) in named_by(entry.body(), &self.space) {
                self.meet(&[link])?;
            }
        } else {
            self.want_all(named_by(entry.body(), &self.space));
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
        if self.space.place == Place::AtTheSameTime {
            return Ok(());
        }
        if let Some((later, number)) = self.guests.insert(account, (log, body.number)) {
            if is_earlier(&later, &log) {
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
            wanted.links.push(link);
        }
    }

    /// The last entry of this device was met.
    fn meet(&mut self, links: &[Link]) -> Result<(), Refusal> {
        let ours = Facts {
            number: self.from.entry.number(),
            position: self.from.position,
            restore_epoch: self.from.restore_epoch,
        };
        self.met = true;
        links.iter().try_for_each(|link| link.fits(&ours))
    }
}

/// The hashes that the next checkpoint lists: every entry on the way that is newer than `start`, oldest first.
///
/// The way comes from a [`Walk`] from the last checkpoint to the newest entry.
#[must_use]
pub fn to_list(way: &[Checked], start: &LogPoint) -> Vec<Hash48> {
    let newer = way.iter().filter(|entry| entry.entry().point != *start);
    let mut listed: Vec<(EntryNumber, Hash48)> = newer
        .map(|entry| (entry.entry().number(), entry.entry().hash()))
        .collect();
    listed.sort_unstable();
    listed.into_iter().map(|(_, hash)| hash).collect()
}
