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
//! | is not to be believed | [`HeadStep::Refused`] |
//! | something that decides cannot be read now | [`HeadStep::NotKnown`] |
//!
//! Example: a laptop adds `a.txt` without a network, a desktop adds `b.txt` meanwhile. The laptop
//! comes back, and the head knows nothing of its work. A client that simply took the head would have
//! `a.txt` in no list any more. Here it hears `Merge` with both.
//!
//! What a server says about a head is a hint where to look. The entry behind it is signed
//! ([`crate::entry`]), and the newest one that this device has accepted has to be in its history.
//! Otherwise somebody shows this device another history than the one that it knows.

use std::{fmt, future::Future};

use azlin_known::{Read, Why};
use azlin_seams::{Epoch, Hash48, RestoreEpoch, SpaceId};
use azlin_sync_node::Version;

use crate::{
    entry::{check, BadEntry, Checked, EntryRef, Field, Members, NotChecked, Root},
    memory::BadHead,
};

/// What the caller knows of one space.
///
/// Its functions are called while the client works on the head of this space, so they may read
/// packs through the same client, and they may not look at the head of the same space.
pub trait History: Sync {
    type Members: Members;

    /// What this device has. [`Read::NotThere`]: nothing yet, it is new in this space.
    fn ours(&self) -> impl Future<Output = Read<Ours>> + Send;

    /// Fetches an entry of the log and opens its seal. The caller believes nothing of it: this crate
    /// checks the bytes, and hands them out as a [`Checked`].
    fn opened(&self, entry: &EntryRef) -> impl Future<Output = Read<Vec<u8>>> + Send;

    /// Who may write in this space.
    fn members(&self) -> &Self::Members;
}

/// The newest state of this device. The caller writes it down together with his files, so it is
/// true after a crash as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ours {
    /// It is this entry, and there is nothing that was not sent.
    At(EntryRef),
    /// Work of this device after this entry. It was not sent, or nobody knows whether it was.
    /// `after` is None when it began before the space had an entry.
    Unsent { after: Option<EntryRef>, root: Root },
}

impl Ours {
    /// The entry on which this device stands.
    pub(crate) const fn on(&self) -> Option<EntryRef> {
        match self {
            Ours::At(entry) => Some(*entry),
            Ours::Unsent { after, .. } => *after,
        }
    }
}

/// The head that a new one replaces. There is no way to make one: it comes with a [`HeadStep`], so
/// nobody moves a head without having heard what stands there now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Base {
    pub(crate) space: SpaceId,
    /// None where the space has no head yet.
    pub(crate) head: Option<At>,
    /// How often the storage was set back to a copy, as far as this device has accepted it.
    pub(crate) restores: RestoreEpoch,
}

/// A head by its number, its value and its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct At {
    pub(crate) number: Version,
    pub(crate) value: Hash48,
    pub(crate) entry: EntryRef,
}

impl Base {
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The entry that the next one comes after.
    #[must_use]
    pub fn entry(&self) -> Option<EntryRef> {
        self.head.map(|head| head.entry)
    }

    /// The count of restores that the next entry has to name ([`Draft::restores`](crate::Draft)).
    #[must_use]
    pub const fn restores(&self) -> RestoreEpoch {
        self.restores
    }

    /// The number of the next head, and of the entry that makes it. None after the last number.
    #[must_use]
    pub fn next_number(&self) -> Option<Version> {
        match self.head {
            None => Some(Version::FIRST),
            Some(head) => head.number.next(),
        }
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
    Ahead { ours: Root, theirs: Theirs },
    /// Both have gone on. They have to be merged into new work on top of theirs.
    Merge { ours: Root, theirs: Theirs },
    /// The storage was set back to a copy and says so with a signature. What only this device has
    /// stays here and is offered again. Every look says this until the caller reports with
    /// [`Client::healed`](crate::Client::healed) that it is done, also after a restart.
    Restored {
        epoch: RestoreEpoch,
        ours: Ours,
        theirs: Survivor,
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
    #[error(transparent)]
    Entry(#[from] BadEntry),
    /// The newest entry that this device has accepted is not in the history of the head: an old
    /// entry under a new number, or a history that was split in two.
    #[error("the storage shows another history than the one that this device knows")]
    OtherHistory,
}

/// What could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsure {
    /// What this device has.
    Ours(Why),
    /// The entry with this number: the newest one, or one on the way back.
    Entry { number: Version, gap: Gap },
    /// The note about the newest head that this device has accepted.
    Memory(Why),
    /// There is no such note. Either [`Client::join`](crate::Client::join) was never called for
    /// this space, or the folder of the client was lost.
    NeverJoined,
}

/// Why an entry that has to be there does not help.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    Missing,
    NotKnown(Why),
    /// It is there, and whether its author may write in the space cannot be found out now.
    Author(Why),
}

impl fmt::Display for Gap {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Gap::Missing => out.write_str("it is missing"),
            Gap::NotKnown(why) => why.fmt(out),
            Gap::Author(why) => write!(out, "its author: {why}"),
        }
    }
}

impl fmt::Display for Unsure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unsure::Ours(why) => write!(out, "the newest state of this device: {why}"),
            Unsure::Entry { number, gap } => write!(out, "the entry {}: {gap}", number.get()),
            Unsure::Memory(why) => write!(out, "the note of what this device has seen: {why}"),
            Unsure::NeverJoined => {
                out.write_str("this device has no note of what it has seen in this space")
            }
        }
    }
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
    /// It is not. The space has another key by now, because a member was removed, and this one
    /// counts. The caller seals a new entry with it, on the same base. A device whose own right has
    /// ended hears [`NotDone::NoRightAnyMore`](crate::NotDone::NoRightAnyMore) instead.
    OldKey { now: Epoch },
    /// Nothing was sent, for this reason.
    NotSent(NotReady),
}

/// Why an entry cannot become the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotReady {
    /// [`History::ours`] does not say that this device has this work. It has to be written down
    /// here first. Otherwise a crash now would leave a head that this device does not know as its
    /// own.
    NotOurs,
    /// Its number, the entry before it or its count of restores are not those of the base.
    OtherBase,
    /// It is no entry that the other devices would take.
    Entry(BadEntry),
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

/// Whether a head and the entry that it names say the same.
///
/// A restore writes a head itself: it gives the next number to an entry from before the restore,
/// which has a lower number of its own and a lower count of restores. That the storage was restored
/// at all is measured before (`Memory::weigh`): it takes a signed announcement.
pub(crate) fn agree(at: &At, restores: RestoreEpoch, entry: &Checked) -> Result<(), BadEntry> {
    let number = entry.entry().number;
    if number < at.number && entry.restores() < restores {
        return Ok(());
    }
    if number != at.number {
        return Err(BadEntry::Contradiction {
            field: Field::Number,
            head: at.number.get(),
            entry: number.get(),
        });
    }
    if entry.restores() != restores {
        return Err(BadEntry::Contradiction {
            field: Field::Restores,
            head: restores.get(),
            entry: entry.restores().get(),
        });
    }
    Ok(())
}

/// Fetches an entry and checks it.
pub(crate) async fn entry<H: History>(
    history: &H,
    space: SpaceId,
    wanted: &EntryRef,
) -> Result<Checked, Halt> {
    let number = wanted.number;
    let gap = |gap| Halt::Unsure(Unsure::Entry { number, gap });
    let bytes = match history.opened(wanted).await {
        Read::Known(bytes) => bytes,
        Read::NotThere => return Err(gap(Gap::Missing)),
        Read::NotKnown(why) => return Err(gap(Gap::NotKnown(why))),
    };
    check(&bytes, wanted, space, history.members()).map_err(|why| match why {
        NotChecked::Bad(why) => Halt::Refused(why.into()),
        NotChecked::NotKnown(why) => gap(Gap::Author(why)),
    })
}

/// The entries of a history from the newest one back to the number `until`, each of them checked.
pub(crate) async fn back<H: History>(
    history: &H,
    space: SpaceId,
    newest: &Checked,
    until: Option<Version>,
) -> Result<Vec<Checked>, Halt> {
    let mut way = vec![newest.clone()];
    let Some(until) = until else {
        return Ok(way);
    };
    let mut last = newest.clone();
    while last.entry().number > until {
        let Some(before) = last.after().copied() else {
            break;
        };
        let checked = entry(history, space, &before).await?;
        // The numbers fall by one from entry to entry, so this ends. Only a restore leaves a gap:
        // the storage goes on above the highest number that it ever gave out.
        let is_next = checked.entry().number.next() == Some(last.entry().number);
        let is_after_restore =
            checked.entry().number < last.entry().number && checked.restores() < last.restores();
        if checked.restores() > last.restores() || !(is_next || is_after_restore) {
            return Err(Halt::Refused(Refusal::OtherHistory));
        }
        way.push(checked.clone());
        last = checked;
    }
    Ok(way)
}

/// The step for a head that was accepted. `way` is its history back to where this device stands,
/// newest first, and empty for a space without a head. `open` is a restore that is not made good yet.
pub(crate) fn step(
    ours: Option<Ours>,
    base: Base,
    way: &[Checked],
    open: Option<RestoreEpoch>,
) -> HeadStep {
    let theirs = way.first().map(|entry| Theirs {
        entry: entry.clone(),
        base,
    });
    let (ours, theirs) = match (ours, theirs, open) {
        (Some(ours), Some(theirs), Some(epoch)) => {
            return HeadStep::Restored {
                epoch,
                ours,
                theirs: Survivor::Head(theirs),
            };
        }
        (Some(ours), None, Some(epoch)) => {
            return HeadStep::Restored {
                epoch,
                ours,
                theirs: Survivor::Nothing(base),
            };
        }
        (_, None, _) => return HeadStep::NoneYet(base),
        // A device that has nothing has lost nothing, whatever happened to the storage.
        (None, Some(theirs), _) => return HeadStep::Forward { theirs },
        (Some(ours), Some(theirs), None) => (ours, theirs),
    };
    let newest = theirs.entry.entry();
    let stands_on = |on: &EntryRef| way.iter().any(|entry| entry.entry() == on);
    if let Some(on) = ours.on() {
        if !stands_on(&on) {
            return HeadStep::Refused(Refusal::OtherHistory);
        }
    }
    match ours {
        Ours::At(on) if on == *newest => HeadStep::Same(base),
        Ours::At(_) => HeadStep::Forward { theirs },
        // It was sent, it has arrived, and the answer got lost: the head is our own work.
        Ours::Unsent { root, .. } if root == *theirs.entry.root() => HeadStep::Same(base),
        // The same, and another device has gone on from there.
        Ours::Unsent { after, root } if has_arrived(way, after, root) => {
            HeadStep::Forward { theirs }
        }
        Ours::Unsent { after, root } if after == Some(*newest) => {
            HeadStep::Ahead { ours: root, theirs }
        }
        Ours::Unsent { root, .. } => HeadStep::Merge { ours: root, theirs },
    }
}

/// Whether the work `root`, which this device did after the entry `after`, is one of the entries that
/// came later.
fn has_arrived(way: &[Checked], after: Option<EntryRef>, root: Root) -> bool {
    way.iter()
        .take_while(|entry| Some(*entry.entry()) != after)
        .any(|entry| *entry.root() == root)
}
