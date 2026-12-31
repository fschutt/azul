//! The head of a space: the one place where all its devices meet.
//!
//! Every change of a space ends with a head that names the newest entry of its log. Two computers
//! work at the same time, one of them comes second, and what then happens to its files is decided
//! here. So this crate has one way to give a head out, [`HeadStep`], and the caller cannot take a
//! head without hearing what became of his own work:
//!
//! | the head of the storage | the step |
//! |---|---|
//! | is newer, and this device has nothing that is not in there | [`HeadStep::Forward`]: take it |
//! | is what this device has | [`HeadStep::Same`] |
//! | is what this device built on, and it has new work | [`HeadStep::Ahead`]: send it |
//! | is newer, and this device has new work too | [`HeadStep::Merge`] |
//! | the storage was set back to a copy, and said so with its signature | [`HeadStep::Restored`] |
//! | goes on without the entry that this device took last, whose author had lost the right to write | [`HeadStep::OursFell`] |
//! | goes on without it too, and does not show another one that it names as the one before | [`HeadStep::NotShown`] |
//! | was set back to a copy too, and before that a server had shown this device another history than the others | [`HeadStep::OnAnotherHistory`] |
//! | is not to be believed | [`HeadStep::Refused`] |
//! | something that decides cannot be read now | [`HeadStep::NotKnown`] |
//!
//! Example: a laptop adds `a.txt` without a network, a desktop adds `b.txt` meanwhile. The laptop
//! comes back, and the head knows nothing of its work. A client that simply took the head would have
//! `a.txt` in no list any more. Here it hears `Merge` with both.
//!
//! What a server says about a head is a hint where to look. The entry behind it is signed
//! ([`azlin_space_log`]), and the newest one that this device has accepted has to be in its history.
//! Otherwise somebody shows this device another history than the one that it knows.

use std::{collections::BTreeSet, fmt, future::Future};

use azlin_known::{Read, Why};
use azlin_seams::{AccountId, Epoch, Hash48, RestoreEpoch, SpaceId};
use azlin_space_log::{
    self as log, check::Next, Before, Checked, Deletions, EntryNumber, EntryRef, FilesRoot,
    LogPoint, Members, ReadSoFar, Remembered, Unknown,
};
use azlin_sync_node::Version;
use azlin_wire::{
    body::Body,
    claimed::Claimed,
    ids::{Named, ObjectName},
    limits::NEEDS_MOST,
    values::{HeadBytes, List},
    verbs,
};

use crate::{memory::BadHead, never::NoWord};

/// What the caller knows of one space.
///
/// Its functions are called while the client works on the head of this space, so they may read
/// packs through the same client, and they may not look at the head of the same space.
pub trait History: Sync {
    /// The account that the space belongs to. For a guest it is not his own. A head that the metadata group
    /// has signed names it, so that nobody can show the head of another space.
    fn account(&self) -> AccountId;

    /// What this device has. [`Read::NotThere`]: nothing yet, it is new in this space.
    ///
    /// The files have to be those of this entry. When a program was stopped while it took over an entry,
    /// it finishes that or undoes it before it calls the client again. Example: an entry that turns out
    /// false later has no `b.txt`. The program takes `b.txt` off the disk and is stopped before it writes
    /// the entry down. Measured from the older entry, it looks as if this person had deleted `b.txt`.
    fn ours(&self) -> impl Future<Output = Read<Ours>> + Send;

    /// Fetches an entry of the log and opens its seal. The caller believes nothing of it: this crate
    /// checks the bytes, and hands them out as a [`Checked`].
    ///
    /// It is asked for old entries of this device too, which the storage may not have any more. So a
    /// caller keeps the entries that he has taken and made, and looks there first.
    ///
    /// [`Read::NotThere`] is an answer that counts: two servers of the storage have said it, or the only
    /// one that the client knows. One server alone could hide an entry of somebody else with that word.
    /// [`Client::part`](crate::Client::part) asks the second one, so its
    /// [`Found::NotThere`](crate::Found::NotThere) can be passed on as it is. Whatever went wrong on the
    /// way is [`Read::NotKnown`].
    ///
    /// [`Why::Unreadable`] says that this device will never open the seal. The key that belongs to it
    /// does not open it, or the member list of the space does not name the key that it asks for, or that
    /// is an old one that this device does not get. An entry that only a false one names is passed over
    /// then, and also when it is too long ([`HeadStep::NotShown`]).
    ///
    /// With every other reason the look ends, and a later one asks again. So a missing key is such a
    /// reason, for example [`Why::NoAnswer`], only when the member list names it and this device will
    /// still get it. The number of the key stands beside the seal, and nobody has signed it there.
    /// Example: Bob stores an entry with key 4,000,000,000 and leaves. A program that waits for this key
    /// never looks past his entry.
    fn opened(&self, entry: &EntryRef) -> impl Future<Output = Read<Vec<u8>>> + Send;

    /// Who may write in this space, from its signed member list and the signed log of the team.
    ///
    /// The answer depends on the lists and on the time of the day: a device that an administrator let
    /// in counts after its waiting time. So a program makes it anew for each call of the client, and
    /// does not keep one from its start.
    fn members(&self) -> &dyn Members;

    /// How far this device has read the lists in which an entry names places: the member list of the space, the log of
    /// the team, and for a guest the log of his own account. It is made anew for each call too, and out of the same
    /// lists as [`History::members`].
    ///
    /// *Example.* Bob's laptop has read the log of the team up to place 41 and writes an entry, and this device has read
    /// up to place 40. The look says [`Unsure::Entry`] with [`Unknown::NotReadYet`]. The program reads the log on and
    /// looks again.
    ///
    /// It says so for ten minutes at most. Whoever names a place that nobody has read has invented it, and the client
    /// remembers since when it has the entry. The first head of the list that was signed after that decides, so the
    /// program goes on reading the lists as long as it hears this.
    fn lists(&self) -> &dyn ReadSoFar;
}

/// The newest state of this device. The caller writes it down together with his files, so it is
/// true after a crash as well. The entry comes from [`Base::entry`], and
/// [`Remembered::to_bytes`] is its form for a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ours {
    /// It is this entry, and there is nothing that was not sent.
    At(Remembered),
    /// Work of this device after this entry. It was not sent, or nobody knows whether it was.
    /// `after` is None when it began before the space had an entry.
    ///
    /// When nobody knows ([`NotDone::Unknown`](crate::NotDone::Unknown), [`Moved::NotKnown`]), it
    /// stays this until a step says what became of it, also when `root` is that of `after` again.
    /// Example: Anna adds `a.txt`, the answer gets lost, and she deletes it. The files are as before,
    /// and the storage may have `a.txt`. With [`Ours::At`] nobody would see that she has deleted it.
    ///
    /// The client keeps in its own folder what it has sent after `after`. So this and the files belong
    /// into the same backup as that folder ([`ClientSettings::folder`](crate::ClientSettings::folder)).
    /// Example: an entry with `a.txt` was sent, and then only the program gets its files of yesterday
    /// back. `a.txt` is not among them, and that looks as if it was deleted here.
    Unsent {
        after: Option<Remembered>,
        root: FilesRoot,
    },
}

impl Ours {
    /// The entry on which this device stands.
    pub(crate) const fn on(&self) -> Option<&Remembered> {
        match self {
            Ours::At(entry) => Some(entry),
            Ours::Unsent { after, .. } => after.as_ref(),
        }
    }

    /// Whether it is this work after this entry, and nothing else.
    pub(crate) fn is_work(&self, on: Option<&Remembered>, files: &FilesRoot) -> bool {
        match self {
            Ours::At(_) => false,
            Ours::Unsent { after, root } => root == files && is_same(after.as_ref(), on),
        }
    }
}

/// Whether two notes are about the same entry. What else they hold may differ.
fn is_same(a: Option<&Remembered>, b: Option<&Remembered>) -> bool {
    a.map(Remembered::entry) == b.map(Remembered::entry)
}

/// The head that a new one replaces. There is no way to make one: it comes with a [`HeadStep`], so
/// nobody moves a head without having heard what stands there now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    space: SpaceId,
    /// None where the space has no head yet.
    head: Option<At>,
    next: Option<Next>,
}

/// A head that this device has accepted: its number, its value and its entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct At {
    pub(crate) number: Version,
    pub(crate) value: Hash48,
    pub(crate) entry: Remembered,
}

impl Base {
    /// A space without a head. Its next entry is the first one.
    /// `restores`: how often the storage was set back to a copy.
    pub(crate) const fn empty(space: SpaceId, restores: RestoreEpoch) -> Base {
        let next = Next {
            number: EntryNumber::FIRST,
            before: Before::First,
            restore_epoch: restores,
        };
        Base {
            space,
            head: None,
            next: Some(next),
        }
    }

    pub(crate) fn at(space: SpaceId, head: At, next: Option<Next>) -> Base {
        Base {
            space,
            head: Some(head),
            next,
        }
    }

    pub(crate) const fn head(&self) -> Option<&At> {
        self.head.as_ref()
    }

    /// Whether both are about the same head of the same space.
    pub(crate) fn is_same_head(&self, other: &Base) -> bool {
        let head = |base: &Base| base.head().map(|head| (head.number, head.value));
        self.space == other.space && head(self) == head(other)
    }

    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The entry that the next one comes after. The caller keeps it as [`Ours::At`] when he has
    /// taken its files.
    #[must_use]
    pub fn entry(&self) -> Option<&Remembered> {
        self.head.as_ref().map(|head| &head.entry)
    }

    /// What the next entry has to say about the ones before it. None after the last number.
    #[must_use]
    pub const fn next(&self) -> Option<Next> {
        self.next
    }
}

/// The newest entry of the storage, checked, and the head that named it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theirs {
    pub(crate) entry: Checked,
    pub(crate) base: Base,
}

impl Theirs {
    #[must_use]
    pub const fn entry(&self) -> &Checked {
        &self.entry
    }

    /// What the next head has to be made against.
    #[must_use]
    pub const fn base(&self) -> &Base {
        &self.base
    }
}

/// What a restore has left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Survivor {
    Head(Theirs),
    /// The copy was made before the space had a head.
    Nothing(Base),
}

/// The newest entry that this device and the storage both have after a restore.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Common {
    /// The one on which this device stands: `ours` beside it names it. The storage lost nothing that
    /// this device had taken from there. It may not have the entry itself any more, only later ones that
    /// name it. What the person has changed or deleted since then is offered as on any other day.
    Ours,
    /// This one. The storage lost what came after it.
    Entry {
        entry: Checked,
        /// Whether a file that this entry has and that is gone here may be deleted in the storage.
        /// Otherwise it comes back.
        deletions: Deletions,
    },
    /// There is none, so everything on this device counts as new.
    Nothing,
}

/// What the head of a space means for this device. It is the only form in which a head comes out of
/// this crate.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeadStep {
    /// The space has no head, and this device never saw one.
    NoneYet(Base),
    /// The storage has what this device has.
    Same(Base),
    /// Theirs is newer, and everything of this device is in its history, or this device has nothing.
    /// It can be taken.
    Forward { theirs: Theirs },
    /// The storage stands where this device built on. There is nothing to take, and ours is to be
    /// sent.
    ///
    /// `ours` can be the same files as those of `theirs`. Example: Anna adds `a.txt`, the answer to her
    /// entry gets lost, and she deletes the file again. The entry may still be on its way. With another
    /// one after the same base the storage takes the first of the two only, and in both cases `a.txt`
    /// is gone in the end.
    Ahead { ours: FilesRoot, theirs: Theirs },
    /// Both have gone on. They have to be merged into new work on top of theirs.
    ///
    /// `after` is the entry from which on the two differ: what `ours` does not have of its files was
    /// deleted here. It can be a newer one than the caller has written down, namely an entry of this
    /// device whose answer got lost.
    Merge {
        after: Option<Remembered>,
        ours: FilesRoot,
        theirs: Theirs,
    },
    /// The storage was set back to a copy and says so with a signature. What only this device has
    /// stays here and is offered again. Every look says this until the caller reports with
    /// [`Client::healed`](crate::Client::healed) that it is done, also after a restart. While the
    /// files of this device stand on an entry that the storage lost, it is not done, whatever was
    /// reported.
    ///
    /// What this device has added and changed since the entry in `common` is what it offers. Whether
    /// that goes for files that are gone here too stands beside the entry ([`Common::Entry`]).
    ///
    /// `ours` is what [`History::ours`] says. Only the entry in it can be a newer one, as in
    /// [`HeadStep::Merge`].
    Restored {
        epoch: RestoreEpoch,
        common: Common,
        ours: Ours,
        theirs: Survivor,
    },
    /// The entry on which this device stands does not count any more: its author had lost the right
    /// to write, and a server gave it out before the new key of the space was there. The storage
    /// goes on without it. That is no alarm.
    ///
    /// What this device itself has added, changed and deleted **since the entry in `ours`**, the one that
    /// fell, stays so and is offered again on top of theirs. What the false entry has changed is left out,
    /// so a file that it took away comes back. When there was a restore too, the look after this one says
    /// so.
    ///
    /// `common` is the newest entry that both histories have, as far as this device can say. It can be
    /// older than the last one that both had, so nothing counts as deleted because `common` has it.
    /// Example: entry 2 has `list.txt`, Anna's entry 3 deletes it, and her entry 4 brings it back. This
    /// device stands on a false entry that was built on 3, and `common` is 2. Compared with that one the
    /// file looks deleted here, and it would go for everybody. Without a common entry everything on this
    /// device counts as new.
    OursFell {
        why: log::Refusal,
        common: Option<Checked>,
        ours: Ours,
        theirs: Theirs,
    },
    /// The entry on which this device stands does not count any more, as with [`HeadStep::OursFell`].
    /// And it names another one before it that the storage does not show, or that this device cannot
    /// judge. Nobody else says that there is such a one. So the author of the false entry can have made it
    /// up, and just as well a server can hide good work of somebody else. The person has to hear this.
    ///
    /// **The caller takes no file away, neither here nor in the storage.** He goes on from `common`, the
    /// newest entry that both histories have, as with [`HeadStep::OnAnotherHistory`]: a file that is gone
    /// here since then comes back. What this device has more than `common` stays, and the person sees it
    /// before it is offered. Without a common entry everything on this device counts as new.
    ///
    /// Example: Anna adds `b.txt` with entry 3. Bob makes entry 4 on top of it, and Carl's computer takes
    /// both with that one. Then Bob is taken out of the space, his entry falls, and the server says that
    /// there is no entry 3. If Carl's computer left out all that has come with Bob's entry, `b.txt` would
    /// be gone without a word.
    ///
    /// Every look says this until the files stand on `theirs`, as long as the entry is not shown.
    NotShown {
        /// The entry that is not shown.
        entry: LogPoint,
        /// Why it cannot be judged. It is not there, it has another hash or another number than the false
        /// entry says, its seal does not open, or it is too long: then something may be missing. With
        /// [`Unknown::Newer`] a newer program has made it, and the person hears that an update may help.
        /// With [`log::Refusal::NotAnnounced`] it was made after a restore, and this device does not have
        /// the signed notice of that one.
        why: log::NotTaken,
        /// Why the entry on which this device stands does not count any more.
        fell: log::Refusal,
        common: Option<Checked>,
        ours: Ours,
        theirs: Theirs,
    },
    /// The storage was set back to a copy, and this device already stood on another history than the
    /// others before that: a server had shown it something else. What the operator has signed is the
    /// true history. The person has to hear this.
    ///
    /// The caller goes on from `common`, the newest entry that both histories have, and **offers no
    /// deletion.** A file that is gone here since then can have been taken away by a false entry, so
    /// it comes back. What was added or changed here since then the person sees before it is offered.
    /// Without a common entry everything on this device counts as new.
    ///
    /// Example: Anna, Bob and Carl have entry 3. A hacked server shows Carl a false entry 4 that takes
    /// `contract.pdf` away, and the others the true one. The operator sets the storage back to the
    /// true entry 4. Carl's computer goes on from entry 3, and `contract.pdf` is there again.
    ///
    /// Every look says this until the files stand on `theirs`. After that it says
    /// [`HeadStep::Restored`] until the restore is reported as done.
    OnAnotherHistory {
        /// The number of the restore.
        epoch: RestoreEpoch,
        /// The entry to which it set the storage back.
        set_back_to: LogPoint,
        common: Option<Checked>,
        ours: Ours,
        theirs: Theirs,
    },
    /// The head is not to be believed. Nothing was changed; the person has to know.
    Refused(Refusal),
    /// Something that decides cannot be read now. Nothing was changed.
    NotKnown(Unsure),
}

/// Why a head is not to be believed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error(transparent)]
    Head(#[from] BadHead),
    /// The entry that it names is wrong, or one on the way back from there.
    #[error(transparent)]
    Entry(log::Refusal),
    /// The newest entry that this device has accepted is not in the history of the head: an old
    /// entry under a new number, or a history that was split in two.
    #[error("the storage shows another history than the one that this device knows")]
    OtherHistory,
}

impl From<log::Refusal> for Refusal {
    fn from(why: log::Refusal) -> Refusal {
        match why {
            // One word for one thing: the caller asks for the signed notice and looks again.
            log::Refusal::NotAnnounced { epoch } => {
                Refusal::Head(BadHead::UnannouncedRestore { restores: epoch })
            }
            why => Refusal::Entry(why),
        }
    }
}

/// What could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsure {
    /// What this device has.
    Ours(Why),
    /// The entry with this number: the newest one, or one on the way back.
    Entry { number: EntryNumber, why: Unknown },
    /// The member list of the space names an entry that the storage does not show, and the leading
    /// node does not show it either: it holds something back, or it has lost it.
    Behind {
        shown: EntryNumber,
        named: EntryNumber,
    },
    /// The note about the newest head that this device has accepted.
    Memory(Why),
    /// There is no such note. Either [`Client::join`](crate::Client::join) was never called for
    /// this space, or the folder of the client was lost.
    NeverJoined,
    /// The storage says that the space never had a head, and that does not count yet. No empty folder is
    /// begun.
    NothingYet(NoWord),
}

impl fmt::Display for Unsure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unsure::Ours(why) => write!(out, "the newest state of this device: {why}"),
            Unsure::Entry { number, why } => write!(out, "entry {number}: {why}"),
            Unsure::Behind { shown, named } => write!(
                out,
                "the storage shows entry {shown}, and the member list of the space names entry {named}"
            ),
            Unsure::Memory(why) => write!(out, "the note of what this device has seen: {why}"),
            Unsure::NeverJoined => {
                out.write_str("this device has no note of what it has seen in this space")
            }
            Unsure::NothingYet(why) => {
                write!(out, "whether the space has anything in it yet: {why}")
            }
        }
    }
}

/// A head that this device wants to put there.
///
/// The storage cannot read the entry, so the head says in the open which objects it needs. The leading
/// server takes it only when all of these are stored. Example: an entry says "pack 9 is new", and pack 9
/// never arrived. Every other device would wait for it, and the laptop that has it would free its space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewHead {
    /// The entry that this device has made for its work.
    pub entry: EntryRef,
    /// The object of the entry itself, and the objects that the files need now and did not need under the
    /// head before, new ones and old ones that are used again. At most 1,025.
    pub needs: Vec<Named>,
    /// The objects that nothing needs any more with this head. Only these can be deleted later. At most
    /// 1,025.
    pub freed: Vec<Named>,
}

impl NewHead {
    /// The body of the question, or what a server would refuse and what would lose something later. The lists
    /// go out in the order of the names, each name once: the caller need not sort them.
    pub(crate) fn to_body(&self) -> Result<Vec<u8>, NotReady> {
        let (needs, freed) = (sorted(&self.needs)?, sorted(&self.freed)?);
        let object = self.entry.object();
        let is_the_entry = |named: &Named| match &named.name {
            ObjectName::Repository { name } => name.as_str() == object,
            ObjectName::Pack { .. } | ObjectName::Drop { .. } => false,
        };
        if !self.needs.iter().any(is_the_entry) {
            return Err(NotReady::EntryNotNamed);
        }
        let needed: BTreeSet<&ObjectName> = self.needs.iter().map(|named| &named.name).collect();
        if self.freed.iter().any(|named| needed.contains(&named.name)) {
            return Err(NotReady::NeededAndFreed);
        }
        let entry = HeadBytes::new(self.entry.to_head_value());
        let body = verbs::NewHead {
            entry: entry.ok_or(NotReady::TooLong)?,
            needs,
            freed,
        };
        body.write().map_err(|_| NotReady::TooLong)
    }
}

/// A list in the order of its names, each once.
fn sorted(list: &[Named]) -> Result<List<Named, 0, NEEDS_MOST>, NotReady> {
    let sorted: BTreeSet<&Named> = list.iter().collect();
    let sorted: Vec<Named> = sorted.into_iter().cloned().collect();
    if let Some(pair) = sorted.windows(2).find(|pair| pair[0].name == pair[1].name) {
        return Err(NotReady::TwoHashes {
            name: pair[0].name.clone(),
        });
    }
    let count = sorted.len();
    List::new(sorted).ok_or(NotReady::TooManyNames { count })
}

/// What became of a new head.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Moved {
    /// It is the head now, or it was when the storage answered.
    Yes(Base),
    /// It was, and another device has already gone on from there.
    Under(Theirs),
    /// It is not. The step says what stands there instead; after a merge the caller makes a new
    /// entry on top of that.
    No(HeadStep),
    /// Nobody knows. The answer got lost, and the look after it has ended with this step, which is
    /// [`HeadStep::Refused`] or [`HeadStep::NotKnown`]. The work stays written down as it is, and a
    /// later look says what became of it.
    NotKnown(HeadStep),
    /// It is not. The space has another key by now, because a member was removed, and this one
    /// counts. The caller seals a new entry with it, on the same base. A device whose own right has
    /// ended hears [`NotDone::NoRightAnyMore`](crate::NotDone::NoRightAnyMore) instead.
    OldKey { now: Epoch },
    /// It is not, and a server says that these objects of [`NewHead::needs`] are not in the storage. The
    /// caller stores them again and calls once more with the same entry.
    ///
    /// Example: an entry names 40 packs, and one of them waited so long for its entry that it was cleared
    /// away. This one goes out again, and not all 40.
    Lacks(Claimed<Vec<ObjectName>>),
    /// Nothing was sent, for this reason.
    NotSent(NotReady),
}

/// Why an entry cannot become the head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotReady {
    /// [`History::ours`] does not say that this device has this work. It has to be written down
    /// here first. Otherwise a crash now would leave a head that this device does not know as its
    /// own.
    NotOurs,
    /// Its number, the entry before it or its count of restores are not those of [`Base::next`], or
    /// the member list of the space names a newer entry than the base. The caller looks again.
    OtherBase,
    /// It is no entry that the other devices would take.
    Entry(log::Refusal),
    /// [`NewHead::needs`] does not name the object of the entry. Nobody could read the head then.
    EntryNotNamed,
    /// One object stands in both lists of [`NewHead`].
    NeededAndFreed,
    /// A list of [`NewHead`] has more than 1,025 names. The caller makes several entries, with one part
    /// of the work in each.
    TooManyNames { count: usize },
    /// A list of [`NewHead`] names one object with two hashes.
    TwoHashes { name: ObjectName },
    /// The value of the head is longer than any head may be.
    TooLong,
}

/// Why a walk through the history ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Halt {
    Refused(Refusal),
    Unsure(Unsure),
}

impl From<Halt> for HeadStep {
    fn from(halt: Halt) -> HeadStep {
        match halt {
            Halt::Refused(why) => HeadStep::Refused(why),
            Halt::Unsure(why) => HeadStep::NotKnown(why),
        }
    }
}

impl From<BadHead> for Halt {
    fn from(why: BadHead) -> Halt {
        Halt::Refused(why.into())
    }
}

impl Halt {
    /// What the check of an entry says when it gives none out.
    pub(crate) fn of(entry: &EntryRef, why: log::NotTaken) -> Halt {
        match why {
            log::NotTaken::Refused(why) => Halt::Refused(why.into()),
            log::NotTaken::NotKnown(why) => Halt::Unsure(Unsure::Entry {
                number: entry.number(),
                why,
            }),
        }
    }
}

/// An entry that this device took, and that does not count any more.
#[derive(Clone, Debug)]
pub(crate) struct Fell {
    pub(crate) why: log::Refusal,
    /// The newest entry that the history of this device and that of the storage both have.
    pub(crate) common: Option<Checked>,
    pub(crate) not_shown: Option<NotShown>,
}

/// An entry that only a false one names, and that cannot be judged. It can be a good one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NotShown {
    pub(crate) entry: LogPoint,
    pub(crate) why: log::NotTaken,
}

/// An entry that this device took from another history than the one of the others, before the storage
/// was set back.
#[derive(Clone, Debug)]
pub(crate) struct Misled {
    pub(crate) epoch: RestoreEpoch,
    pub(crate) set_back_to: LogPoint,
    /// The newest entry that the history of this device and that of the storage both have.
    pub(crate) common: Option<Checked>,
}

/// What the entry on which the files of this device stand is for an accepted head.
pub(crate) enum Stands {
    /// It counts, or it was lost with a restore. This is the newest entry that both have.
    Sound(Common),
    /// It does not count any more.
    Fell(Fell),
    /// It lies on another history.
    Misled(Misled),
}

/// A head that was accepted and written down.
pub(crate) struct Accepted {
    pub(crate) base: Base,
    /// Its entry. None for a space without a head.
    pub(crate) theirs: Option<Checked>,
    /// A restore that is not made good yet.
    pub(crate) open: Option<RestoreEpoch>,
    pub(crate) stands: Stands,
    /// What this device has. It is not always what the caller has written down, see `arrived`.
    pub(crate) ours: Option<Ours>,
    /// An entry that this device has sent for its work, and that is in the history of the head: only
    /// the answer got lost. The work stands on it, and not on the one before it.
    pub(crate) arrived: Option<EntryRef>,
    pub(crate) under_way: UnderWay,
}

/// Whether an entry may still arrive that this device has sent for its work, and of which it has not
/// heard anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnderWay {
    Nothing,
    Maybe,
}

/// The step for a head that was accepted.
pub(crate) fn step(accepted: Accepted) -> HeadStep {
    let Accepted {
        base,
        theirs,
        open,
        stands,
        ours,
        arrived: _,
        under_way,
    } = accepted;
    let theirs = theirs.map(|entry| Theirs {
        entry,
        base: base.clone(),
    });
    // A device that has nothing has lost nothing, whatever happened to the storage.
    let Some(ours) = ours else {
        return match theirs {
            Some(theirs) => HeadStep::Forward { theirs },
            None => HeadStep::NoneYet(base),
        };
    };
    // Before the restore: what a false entry has changed is no work of this device, and is not to be
    // offered again as if it were.
    let (common, theirs) = match (stands, theirs) {
        (Stands::Fell(fell), Some(theirs)) => {
            let Fell {
                why: fell,
                common,
                not_shown,
            } = fell;
            return match not_shown {
                None => HeadStep::OursFell {
                    why: fell,
                    common,
                    ours,
                    theirs,
                },
                Some(NotShown { entry, why }) => HeadStep::NotShown {
                    entry,
                    why,
                    fell,
                    common,
                    ours,
                    theirs,
                },
            };
        }
        (Stands::Misled(misled), Some(theirs)) => {
            let Misled {
                epoch,
                set_back_to,
                common,
            } = misled;
            return HeadStep::OnAnotherHistory {
                epoch,
                set_back_to,
                common,
                ours,
                theirs,
            };
        }
        (Stands::Sound(common), theirs) => (common, theirs),
        // Without a head there is no history to compare with, and so nothing in common.
        (Stands::Fell(_) | Stands::Misled(_), None) => (Common::Nothing, None),
    };
    if let Some(epoch) = open {
        let theirs = theirs.map_or(Survivor::Nothing(base), Survivor::Head);
        return HeadStep::Restored {
            epoch,
            common,
            ours,
            theirs,
        };
    }
    let Some(theirs) = theirs else {
        // The note of the client may be lost with its folder. The files of the caller say all the
        // same that this space had an entry.
        return match ours.on() {
            Some(_) => HeadStep::Refused(BadHead::Vanished.into()),
            None => HeadStep::NoneYet(base),
        };
    };
    let is_on_theirs = is_same(ours.on(), base.entry());
    match ours {
        Ours::At(_) if is_on_theirs => HeadStep::Same(base),
        Ours::At(_) => HeadStep::Forward { theirs },
        Ours::Unsent { root, .. } if is_on_theirs => {
            let is_like_theirs = root == *theirs.entry.root();
            match under_way {
                UnderWay::Nothing if is_like_theirs => HeadStep::Same(base),
                UnderWay::Nothing | UnderWay::Maybe => HeadStep::Ahead { ours: root, theirs },
            }
        }
        // Somebody else had the same files. What was sent after an older entry never arrives now.
        Ours::Unsent { root, .. } if root == *theirs.entry.root() => HeadStep::Same(base),
        Ours::Unsent { after, root } => HeadStep::Merge {
            after,
            ours: root,
            theirs,
        },
    }
}
