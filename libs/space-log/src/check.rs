//! From a head and the bytes that it points to, to an entry that the program can use.
//!
//! [`check()`] is the only way to a [`Checked`]. Whoever has one knows that the entry stands in the log of this space under the number of
//! the head, that the device named in it has signed it with both keys, and that this device was allowed to write there.
//!
//! What it decides, in this order:
//!
//! | what is wrong | the answer |
//! |---|---|
//! | the entry cannot be fetched, opened or read, or is of a newer program | [`Unknown`] |
//! | the hash, the number or the restore epoch of the head is not that of the entry, or the two name another one before it | [`Refusal::Contradiction`] |
//! | it belongs to another space | [`Refusal::OtherSpace`] |
//! | the head stands in a restore epoch that nobody announced, or in one before the last restore | [`Refusal::NotAnnounced`], [`Refusal::BeforeTheRestore`] |
//! | the storage was set back, and it shows another entry than the one that the signed restore names | [`Refusal::NotTheRestored`] |
//! | it brings two entries together on a storage that lets nobody write at the same time | [`Refusal::MergedHere`] |
//! | its number leaves a gap and nothing was restored | [`Refusal::Numbers`] |
//! | the gap after a restore is longer than [`MOST_LEFT_OUT`], for an entry or for the head | [`Refusal::TooManyLeftOut`] |
//! | it is the first one after a restore, and does not stand on the entry that the signed restore names | [`Refusal::NotOnTheRestored`] |
//! | the signed member list names a newer entry, or another one with this number | [`Refusal::Behind`], [`Refusal::OtherHistory`] |
//! | it names a place in one of the lists that was never there, or one that a restore has taken away | [`Refusal::NoSuchPlace`], [`Refusal::LostPlace`] |
//! | its author may not write, or could not any more when the space got its new key | [`Refusal::NoRight`], [`Refusal::NoRightAtTheNewKey`] |
//! | it is sealed with an older key than the one that the space had at the place that it names, or with a newer one | [`Refusal::OldKey`], [`Refusal::KeyNotThereYet`] |
//! | one of its two signatures is missing or wrong | [`Refusal::Signatures`], [`Refusal::BadSignature`] |
//! | its author's device is still in its waiting time | [`Unknown::Waiting`] |
//! | who wrote it cannot be found out now | [`Unknown`] |

use core::cmp::Ordering;

use azlin_known::{Read, Why};
use azlin_regbase::{document_verifier, LeaderTime, Place as PlaceInAList, SetError, SignerPublic};
use azlin_seams::{
    DeviceId, Epoch, Hash48, MemberId, RestoreEpoch, SpaceId, UnixTime, VerifyError,
};

use crate::body::{Author, Before, Body, FilesRoot, Flaw, Kind, Position};
use crate::codec::{self, RawEntry};
use crate::entry::{hash_of, signed_input};
use crate::names::{EntryNumber, EntryRef, LogPoint, Replaced, ShownHead, UpTo};
use crate::places::{self, Stand, WhichList};
use crate::space::{KeyChange, Place, Space, Writer};
use crate::versions::ListFault;

/// The most numbers that a head or an entry leaves out after a restore. The storage goes on above the highest number that it ever gave out,
/// and the copy is at most some weeks older than that. Without a limit one false number near the highest one there is would be the last
/// entry that the space ever gets.
pub const MOST_LEFT_OUT: u64 = 1 << 32;

/// An entry that was checked. Only this crate makes one.
///
/// ```compile_fail,E0451
/// // Nobody can write one down and skip the check.
/// fn by_hand(entry: azlin_space_log::EntryRef, body: azlin_space_log::Body) -> azlin_space_log::Checked {
///     azlin_space_log::Checked { entry, body }
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    entry: EntryRef,
    body: Body,
}

impl Checked {
    /// Which entry it is and where it lies.
    #[must_use]
    pub const fn entry(&self) -> &EntryRef {
        &self.entry
    }

    /// What it says.
    #[must_use]
    pub const fn body(&self) -> &Body {
        &self.body
    }

    /// The files of the space with this entry.
    #[must_use]
    pub const fn root(&self) -> &FilesRoot {
        &self.body.root
    }

    /// Whether this is a checkpoint that has the entry in its list, or begins its list at it.
    #[must_use]
    pub fn lists(&self, point: &LogPoint) -> bool {
        match &self.body.kind {
            Kind::Checkpoint { start, listed, .. } => {
                start.point == *point || listed.contains(&point.hash)
            }
            Kind::Change { .. }
            | Kind::Compaction { .. }
            | Kind::SetBack { .. }
            | Kind::Yes { .. } => false,
        }
    }
}

/// The entry of a head that was taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// The head stands under the number of its entry, as after every write.
    Newest(Checked),
    /// The storage was set back to a copy, and the restore was announced with the signature that counts. The head points to an entry from
    /// before, under a new and higher number, and the signed restore names this very entry. What only this device has is not in there; it
    /// stays on the device and is offered again.
    Restored {
        /// The entry that was the newest one in the copy.
        entry: Checked,
        /// The number under which the head stands now. The next entry gets the one after it.
        number: EntryNumber,
        /// The restore epoch of the announcement.
        epoch: RestoreEpoch,
    },
}

/// What an entry takes from the head on which it is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Next {
    /// Its number.
    pub number: EntryNumber,
    /// What was before it.
    pub before: Before,
    /// Its restore epoch.
    pub restore_epoch: RestoreEpoch,
}

impl Taken {
    /// The entry.
    #[must_use]
    pub const fn entry(&self) -> &Checked {
        match self {
            Taken::Newest(entry) | Taken::Restored { entry, .. } => entry,
        }
    }

    /// What an entry says that is made on top of this head; `None` after the largest number.
    #[must_use]
    pub fn next(&self) -> Option<Next> {
        let (number, restore_epoch) = match self {
            Taken::Newest(entry) => (entry.entry.number(), entry.body.restore_epoch),
            Taken::Restored { number, epoch, .. } => (*number, *epoch),
        };
        Some(Next {
            number: number.next()?,
            before: Before::After(self.entry().entry),
            restore_epoch,
        })
    }
}

impl Next {
    /// What an entry says that brings two entries together, in a place where two can stand side by side; `None` after the largest number.
    #[must_use]
    pub fn after_both(a: &Checked, b: &Checked) -> Option<Next> {
        Some(Next {
            number: a.entry.number().max(b.entry.number()).next()?,
            before: Before::merged(a.entry, b.entry),
            restore_epoch: a.body.restore_epoch.max(b.body.restore_epoch),
        })
    }
}

/// Why a head or an entry is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotTaken {
    /// It is wrong. Nothing on the device is changed, and the person gets to know why.
    #[error("{0}")]
    Refused(#[from] Refusal),
    /// It could not be judged now. This never means that there is nothing new.
    #[error("{0}")]
    NotKnown(#[from] Unknown),
}

impl NotTaken {
    /// Whether every device of the space comes to the same answer, today and tomorrow, and the entry is at fault. Then a program may set the
    /// files back over it without asking anybody ([`crate::last_good`]).
    ///
    /// Where the answer is no, a person decides. Example: the storage says that it does not have the entry. A server that works with
    /// somebody can say so about good work of Anna's, and a program that set the files back at once would help it.
    #[must_use]
    pub const fn is_final(&self) -> bool {
        match self {
            NotTaken::Refused(why) => match why {
                // The notice of the restore, or the newest list, can come late.
                Refusal::NotAnnounced { .. }
                | Refusal::BeforeTheRestore { .. }
                | Refusal::NotTheRestored { .. }
                | Refusal::Behind { .. }
                | Refusal::OtherHistory { .. }
                // The server has shown two histories.
                | Refusal::WithoutOurs { .. }
                // One of the two is wrong, and the entry alone does not say which. [`crate::LastGood::who`] may know it.
                | Refusal::Contradiction(Contradiction::Replaced { .. })
                // The record that names the entry can be one that this device has not read.
                | Refusal::LostPlace { .. }
                // The bytes are not the ones that are meant, and the storage may have those too.
                | Refusal::Contradiction(Contradiction::Hash { .. }) => false,
                Refusal::Contradiction(
                    Contradiction::Number { .. } | Contradiction::RestoreEpoch { .. },
                )
                | Refusal::OtherSpace { .. }
                | Refusal::NotOnTheRestored { .. }
                | Refusal::MergedHere
                | Refusal::Numbers { .. }
                | Refusal::TooManyLeftOut { .. }
                | Refusal::NoSuchPlace { .. }
                | Refusal::NoRight { .. }
                | Refusal::NoRightAtTheNewKey { .. }
                | Refusal::OldKey { .. }
                | Refusal::KeyNotThereYet { .. }
                | Refusal::Signatures(_)
                | Refusal::BadSignature(_)
                | Refusal::PositionFell { .. }
                | Refusal::GuestFell { .. }
                | Refusal::RestoreEpochFell { .. }
                | Refusal::OtherFiles { .. }
                | Refusal::OtherRows { .. }
                | Refusal::NotInItsHistory { .. }
                | Refusal::OverOurs { .. } => true,
            },
            NotTaken::NotKnown(why) => match why {
                Unknown::Unreadable | Unknown::Flaw(_) | Unknown::Author { .. } => true,
                // The signed entry names the bytes by their sum, so these are the ones that its author has stored.
                Unknown::Rows(why) => matches!(why, ListFault::TooLong | ListFault::Unreadable),
                Unknown::HeadValue
                | Unknown::Missing
                | Unknown::NotRead(_)
                | Unknown::Newer { .. }
                | Unknown::Waiting { .. }
                | Unknown::Members(_)
                | Unknown::NotReadYet { .. }
                | Unknown::ListNotRead { .. }
                | Unknown::Note
                | Unknown::TooFar => false,
            },
        }
    }

    /// Whether the device asks again, and does nothing before it has another answer. That is so when something could not be read, and when the
    /// fault is not one of the entry. Example: the head is one from before a restore, so the storage has to show another one.
    pub(crate) const fn asks_again(&self) -> bool {
        match self {
            NotTaken::Refused(why) => matches!(
                why,
                Refusal::NotAnnounced { .. }
                    | Refusal::BeforeTheRestore { .. }
                    | Refusal::NotTheRestored { .. }
                    | Refusal::Behind { .. }
                    | Refusal::OtherHistory { .. }
            ),
            NotTaken::NotKnown(why) => match why {
                Unknown::NotRead(why) => !stays_unread(why),
                Unknown::Members(_)
                | Unknown::NotReadYet { .. }
                | Unknown::ListNotRead { .. }
                | Unknown::HeadValue
                | Unknown::Note
                | Unknown::TooFar => true,
                Unknown::Missing
                | Unknown::Unreadable
                | Unknown::Flaw(_)
                | Unknown::Newer { .. }
                | Unknown::Author { .. }
                | Unknown::Waiting { .. }
                | Unknown::Rows(
                    ListFault::OtherBytes
                    | ListFault::TooLong
                    | ListFault::Missing
                    | ListFault::Unreadable
                    | ListFault::Newer { .. },
                ) => false,
                Unknown::Rows(ListFault::NotRead(why)) => !stays_unread(why),
            },
        }
    }

    /// Whether an entry that somebody has set the files back over is left out for this. It is, whatever is wrong with it, or the device
    /// would need the answer that it cannot get. There are two exceptions: the connection is gone, so the device asks again; and the
    /// signed member list names another entry with this number, so this is another log.
    pub(crate) const fn leaves_it_out(&self) -> bool {
        match self {
            NotTaken::NotKnown(Unknown::NotRead(why)) => stays_unread(why),
            NotTaken::NotKnown(_) => true,
            NotTaken::Refused(Refusal::OtherHistory { .. }) => false,
            NotTaken::Refused(_) => true,
        }
    }
}

/// Whether the same question for the bytes has the same answer again: a seal that this device never opens, or more bytes than an entry has.
pub(crate) const fn stays_unread(why: &Why) -> bool {
    match why {
        Why::Unreadable | Why::TooLong { .. } => true,
        Why::Refused | Why::Failed(_) | Why::Ended { .. } | Why::NoAnswer => false,
    }
}

/// What is wrong with a head or an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The head says one thing and the entry another. Neither of the two is right.
    #[error("the storage and the signed entry do not agree: {0}")]
    Contradiction(#[from] Contradiction),
    /// The entry was made for another space.
    #[error("the entry belongs to another space ({entry}, and not {asked})")]
    OtherSpace {
        /// The space that was asked for.
        asked: SpaceId,
        /// The space of the entry.
        entry: SpaceId,
    },
    /// A restore that nobody with the right to it has announced to this device.
    #[error("the storage says that it was set back to a copy (restore {epoch}), and there is no signed announcement of it")]
    NotAnnounced {
        /// The restore epoch.
        epoch: RestoreEpoch,
    },
    /// The head is one from before a restore that was announced.
    #[error("the storage was set back to a copy (restore {announced}), and it shows a state from before that")]
    BeforeTheRestore {
        /// The restore epoch of the head.
        head: RestoreEpoch,
        /// The epoch of the newest announcement.
        announced: RestoreEpoch,
    },
    /// The storage was set back, and shows another entry than the one that the signed restore names: an older one, or one that came later
    /// and is not in the copy.
    #[error("the announced restore {epoch} set the space back to {set_back_to}, and the storage shows entry {shown}")]
    NotTheRestored {
        /// The restore epoch.
        epoch: RestoreEpoch,
        /// What the signed restore says.
        set_back_to: UpTo,
        /// The number of the entry that was shown.
        shown: EntryNumber,
    },
    /// The first entry after a restore stands on the one that the signed restore names. This one stands on another, or it is a checkpoint
    /// and its list leaves that one out. So entries would be gone, and the log would say that they never were there.
    #[error("entry {number} was made after the announced restore {epoch}, and does not stand on {set_back_to}, which that restore names")]
    NotOnTheRestored {
        /// The number of the entry.
        number: EntryNumber,
        /// The restore epoch that it names.
        epoch: RestoreEpoch,
        /// What the signed restore says.
        set_back_to: UpTo,
    },
    /// It brings two entries together, and on this storage no two can stand side by side.
    #[error("the entry brings two states together, and on this storage there is only ever one")]
    MergedHere,
    /// Between two entries numbers are left out although nothing was restored, or none although something was.
    #[error("entry {number} says that it follows entry {before}, and the numbers do not fit")]
    Numbers {
        /// The number of the entry before; 0 when there is none.
        before: u64,
        /// The number of the entry.
        number: EntryNumber,
    },
    /// After a restore more than [`MOST_LEFT_OUT`] numbers are left out.
    #[error(
        "number {number} comes after entry {before}, and no restore leaves out so many numbers"
    )]
    TooManyLeftOut {
        /// The number of the entry before; 0 when there is none.
        before: u64,
        /// The number of the entry, or that of the head.
        number: EntryNumber,
    },
    /// The signed member list of the space names a newer entry than the head. This happens for a moment when the list was read after the
    /// head. Whoever reads the head again gets the newer one, or knows that the server holds something back.
    #[error(
        "the storage shows entry {shown}, and the member list of the space names entry {named}"
    )]
    Behind {
        /// The number of the entry that was shown.
        shown: EntryNumber,
        /// The number that the member list names.
        named: EntryNumber,
    },
    /// The signed member list of the space names another entry with this number.
    #[error("the storage shows another entry {number} than the one that the member list of the space names")]
    OtherHistory {
        /// The number.
        number: EntryNumber,
    },
    /// The author names a place in a list, and there never was such a place: the list has another entry there, or no head of it that is
    /// younger than the entry reaches so far. Nobody can have read it, so he has invented it. That says something about him and nothing
    /// about the server or the others.
    #[error("the entry says that it is from member {member} (device {device}), and it names place {} of {list}, which there never was", .place.seq)]
    NoSuchPlace {
        /// The number of the entry.
        number: EntryNumber,
        /// The member that the entry names.
        member: MemberId,
        /// The device that the entry names.
        device: DeviceId,
        /// The list.
        list: WhichList,
        /// The place that it names.
        place: PlaceInAList,
    },
    /// The author names a place that a restore has taken away, and nothing signed names this entry or a later one. So it was made after the
    /// restore, by somebody who names what is gone, or it never was in the log.
    #[error("the entry says that it is from member {member} (device {device}), and it names place {} of {list}, which a restore has taken away", .place.seq)]
    LostPlace {
        /// The number of the entry.
        number: EntryNumber,
        /// The member that the entry names.
        member: MemberId,
        /// The device that the entry names.
        device: DeviceId,
        /// The list.
        list: WhichList,
        /// The place that it names.
        place: PlaceInAList,
    },
    /// The author may not write in this space.
    #[error("the entry was made by somebody who may not write in this space (member {member}, device {device}, looked up at {at})")]
    NoRight {
        /// The member that the entry names.
        member: MemberId,
        /// The device that the entry names.
        device: DeviceId,
        /// The position that the entry names.
        at: Position,
    },
    /// The author could write at the position that the entry names, and not any more when the space got its new key.
    #[error("the entry was made by somebody who could not write in this space any more when it got its key {key} (member {member}, device {device})")]
    NoRightAtTheNewKey {
        /// The member that the entry names.
        member: MemberId,
        /// The device that the entry names.
        device: DeviceId,
        /// The number of the new key.
        key: Epoch,
    },
    /// At the position that the entry names the space had a newer key already.
    #[error("the entry is sealed with key {used}, and its author had read that the space has key {needed}")]
    OldKey {
        /// The key epoch of the entry.
        used: Epoch,
        /// The key epoch at its position.
        needed: Epoch,
    },
    /// At the position that the entry names the space did not have this key yet. Whoever writes on top of an entry cannot use an older key
    /// than it, so an entry with a made-up key number would keep everybody else from writing.
    #[error("the entry is sealed with key {used}, and at the place that it names the space had key {newest}")]
    KeyNotThereYet {
        /// The key epoch of the entry.
        used: Epoch,
        /// The key epoch at its position.
        newest: Epoch,
    },
    /// The signatures are not complete: one of two is missing, or they are none that an entry may have.
    #[error("the signatures of the entry are not complete: {0}")]
    Signatures(SetError),
    /// A signature does not fit the entry.
    #[error("a signature of the entry is wrong: {0}")]
    BadSignature(VerifyError),
    /// An entry names an earlier position than the one before it.
    #[error("entry {number} was looked up at an earlier place ({named}) than the entry before it ({before})")]
    PositionFell {
        /// The number of the entry.
        number: EntryNumber,
        /// Its position.
        named: Position,
        /// The position of the entry before it.
        before: Position,
    },
    /// A guest names an earlier place in the team log of his own account than an entry of the same account before it.
    #[error("entry {number} was looked up at place {} of the log of its guest's account, and an entry before it at place {}", .named.seq, .before.seq)]
    GuestFell {
        /// The number of the entry.
        number: EntryNumber,
        /// The place that it names.
        named: PlaceInAList,
        /// The place that the entry before it names.
        before: PlaceInAList,
    },
    /// An entry stands in an earlier restore epoch than the one before it.
    #[error(
        "entry {number} stands before restore {before}, and the entry before it stands after it"
    )]
    RestoreEpochFell {
        /// The number of the entry.
        number: EntryNumber,
        /// The restore epoch of the entry before it.
        before: RestoreEpoch,
    },
    /// An entry says that it leaves the files as another one has them, and it has other files: one that sets the files back to that entry,
    /// or a yes to it.
    #[error("entry {number} says that the files are those of entry {like}, and they are not")]
    OtherFiles {
        /// The number of the entry.
        number: EntryNumber,
        /// The number of the entry whose files it should have.
        like: EntryNumber,
    },
    /// The rows of the entry do not name what it did to the files ([`Checked::names_the_difference`]). No program of ours makes such an
    /// entry, because it makes the rows from the same difference.
    #[error("entry {number} does not say what it did to the files: by its own words {says} are gone, and {gone} are")]
    OtherRows {
        /// The number of the entry.
        number: EntryNumber,
        /// How many files are gone by its own words.
        says: u64,
        /// How many are gone. When this is the same number, it leaves out another change.
        gone: u64,
    },
    /// The entry sets the files back to one that is not in its own history, or a checkpoint begins its list at such a one.
    #[error("entry {number} names an entry {to} that is not in the log before it")]
    NotInItsHistory {
        /// The number of the entry.
        number: EntryNumber,
        /// The number of the entry that it names.
        to: EntryNumber,
    },
    /// The entry sets the files back over some that nobody can read, and further back than to the last good one: this device has a later one,
    /// and nothing in the storage's history names that.
    #[error("entry {number} sets the files back to entry {to}, and entry {ours} of this device would be gone without a word")]
    OverOurs {
        /// The number of the entry.
        number: EntryNumber,
        /// The number of the entry that it goes back to.
        to: EntryNumber,
        /// The number of the entry of this device.
        ours: EntryNumber,
    },
    /// The entry says what was before it, and the last entry of this device is not in there. This is the word of [`crate::last_good`] for
    /// [`crate::GoesOn::No`]. A person decides which of the two goes on.
    #[error(
        "the log before entry {number} does not have entry {ours}, which this device had taken"
    )]
    WithoutOurs {
        /// The number of the entry.
        number: EntryNumber,
        /// The number of the entry of this device.
        ours: EntryNumber,
    },
}

impl Refusal {
    /// The number of the entry that is at fault, when the refusal says it.
    pub(crate) const fn number(&self) -> Option<EntryNumber> {
        match self {
            Refusal::NotOnTheRestored { number, .. }
            | Refusal::Numbers { number, .. }
            | Refusal::TooManyLeftOut { number, .. }
            | Refusal::OtherHistory { number }
            | Refusal::NoSuchPlace { number, .. }
            | Refusal::LostPlace { number, .. }
            | Refusal::PositionFell { number, .. }
            | Refusal::GuestFell { number, .. }
            | Refusal::RestoreEpochFell { number, .. }
            | Refusal::OtherFiles { number, .. }
            | Refusal::OtherRows { number, .. }
            | Refusal::NotInItsHistory { number, .. }
            | Refusal::OverOurs { number, .. }
            | Refusal::WithoutOurs { number, .. } => Some(*number),
            Refusal::Contradiction(_)
            | Refusal::OtherSpace { .. }
            | Refusal::NotAnnounced { .. }
            | Refusal::BeforeTheRestore { .. }
            | Refusal::NotTheRestored { .. }
            | Refusal::MergedHere
            | Refusal::Behind { .. }
            | Refusal::NoRight { .. }
            | Refusal::NoRightAtTheNewKey { .. }
            | Refusal::OldKey { .. }
            | Refusal::KeyNotThereYet { .. }
            | Refusal::Signatures(_)
            | Refusal::BadSignature(_) => None,
        }
    }
}

/// What a head, or the entry after it, says about an entry, and what the entry says itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Contradiction {
    /// Two numbers: an old entry under a new number, for example.
    #[error("the storage says number {head}, and the entry says {entry}")]
    Number {
        /// The number of the head.
        head: EntryNumber,
        /// The number in the entry.
        entry: EntryNumber,
    },
    /// Two hashes: the storage gave other bytes than the ones that the head means.
    #[error("the storage says hash {head}, and the entry has {entry}")]
    Hash {
        /// The hash in the head.
        head: Hash48,
        /// The hash of the bytes.
        entry: Hash48,
    },
    /// Two entries before it. The storage has replaced another head with this entry than the one on which the entry says that it stands.
    ///
    /// Whoever shows this to a person names nobody: the entry alone does not say whether its author or the server is wrong. The program
    /// asks another server.
    #[error("the storage says that {head} was before it, and the entry says {entry}")]
    Replaced {
        /// What the head says, or a later entry.
        head: Replaced,
        /// What the entry says.
        entry: Replaced,
    },
    /// Two restore epochs.
    #[error("the storage says restore {head}, and the entry says {entry}")]
    RestoreEpoch {
        /// The restore epoch of the head.
        head: RestoreEpoch,
        /// The restore epoch in the entry.
        entry: RestoreEpoch,
    },
}

/// Why something could not be judged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unknown {
    /// The value of the head is not one that this program can read.
    #[error("the head of the space cannot be read")]
    HeadValue,
    /// The storage has no object with the name that the head, or a later entry, gives.
    #[error("the storage does not have the entry that it names")]
    Missing,
    /// The entry could not be fetched or opened.
    #[error("the entry was not read: {0}")]
    NotRead(Why),
    /// The bytes have not the form of an entry.
    #[error("the entry cannot be read")]
    Unreadable,
    /// The entry can be read and makes no sense.
    #[error("the entry cannot be read: {0}")]
    Flaw(#[from] Flaw),
    /// A newer version of the program made it.
    #[error("a newer version of this program made the entry (form {form})")]
    Newer {
        /// The number of the form.
        form: u64,
    },
    /// The signed lists do not know the member, the device or the key that the entry names.
    #[error("nobody in this space knows who made the entry (member {member}, device {device})")]
    Author {
        /// The member that the entry names.
        member: MemberId,
        /// The device that the entry names.
        device: DeviceId,
    },
    /// An administrator let the device in, and its waiting time is not over. The entry counts after it, except when somebody takes the
    /// device out before.
    #[error("the entry was made by a device that is in its waiting time until {} (seconds since 1970; member {member}, device {device})", .until.as_secs())]
    Waiting {
        /// The member that the entry names.
        member: MemberId,
        /// The device that the entry names.
        device: DeviceId,
        /// When its waiting time ends.
        until: UnixTime,
    },
    /// Who may write in the space cannot be found out now.
    #[error("who may write in this space is not known now: {0}")]
    Members(Why),
    /// The entry names a place in a list that this device has not read: the list goes on after the last one that it has, or the device began
    /// with a checkpoint of the list and the place lies before that. The program reads on, or reads the older part, and asks again.
    ///
    /// It gives this to [`crate::Waits::heard`]. A place that was invented is a [`Refusal::NoSuchPlace`] after ten minutes at most.
    #[error("entry {} names place {} of {list}, which this device has not read yet", .entry.number, .place.seq)]
    NotReadYet {
        /// The entry.
        entry: LogPoint,
        /// The list.
        list: WhichList,
        /// The place that it names.
        place: PlaceInAList,
    },
    /// One of the lists, or the record of a restore, could not be read. The entry says something about it, and nobody can say whether that is
    /// right.
    #[error("{list} could not be read")]
    ListNotRead {
        /// The list.
        list: WhichList,
    },
    /// The sealed list of the files that the entry touched cannot be used. So nobody can say whether the entry names what it did.
    #[error("the list of the files that it touched cannot be used: {0}")]
    Rows(ListFault),
    /// The note about the last entry that this device took cannot be read.
    #[error("the note about the last entry of this space cannot be read")]
    Note,
    /// The last entry that this device took lies more than [`crate::walk::MOST_OPENED`] entries back.
    #[error("the last entry that this device took lies too far back")]
    TooFar,
}

/// Checks a head and the entry that it points to.
///
/// `opened` is what the program got for [`ShownHead::entry`]: it fetched the object and opened its seal with the key of the space, and says
/// so when one of the two did not work. Nothing about the bytes is believed.
///
/// # Errors
///
/// [`NotTaken::Refused`] for a head or an entry that is wrong, [`NotTaken::NotKnown`] when that cannot be said now.
pub fn check(opened: Read<&[u8]>, space: &Space<'_>, head: &ShownHead) -> Result<Taken, NotTaken> {
    let raw = read(opened, space.id, &head.entry)?;
    let stands = compare(head, &raw.body, space)?;
    let changes = key_changes(space)?;
    if let (Stands::AtItsEntry, Place::OneAfterTheOther) = (stands, space.place) {
        not_behind(changes, raw.body.number)?;
    }
    let entry = judge(
        raw,
        space,
        changes,
        &head.entry,
        Shown::Alone,
        Ahead::default(),
    )?;
    Ok(match stands {
        Stands::AtItsEntry => Taken::Newest(entry),
        Stands::SetBack => Taken::Restored {
            entry,
            number: head.number,
            epoch: head.restore_epoch,
        },
    })
}

/// What is known of an entry from the ones after it, before anybody has read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ahead {
    /// Something signed names an entry that has this one in its history, so everybody took it at that time ([`Space::is_named`]).
    pub(crate) vouched: bool,
    /// When this device had the first of the entries after it. Each of them names this one with its hash, so it was there at that time.
    pub(crate) since: Option<LeaderTime>,
}

/// Checks an entry that a later, checked entry names.
pub(crate) fn check_named(
    opened: Read<&[u8]>,
    space: &Space<'_>,
    entry: &EntryRef,
    ahead: Ahead,
) -> Result<Checked, NotTaken> {
    let raw = read(opened, space.id, entry)?;
    judge(
        raw,
        space,
        key_changes(space)?,
        entry,
        Shown::ByALaterOne,
        ahead,
    )
}

/// What an entry says that a checked entry or a checked head names. The bytes are compared with the hash, the space, the number and the
/// replaced head of that name, so they are the ones that are meant.
///
/// It does not say that the author could write there. That was asked when the entry was new, by [`check`], and an entry that is named
/// by a checked one stands in the history that this device follows. Example: a program that adds up which packs are in use walks back over
/// the entries of the last year and needs what each of them says, and nothing else.
///
/// # Errors
///
/// [`NotTaken`]: the bytes are not there, could not be read, or are another entry.
pub fn named_body(opened: Read<&[u8]>, space: SpaceId, entry: &EntryRef) -> Result<Body, NotTaken> {
    read(opened, space, entry).map(|raw| raw.body)
}

/// Reads the bytes and compares them with what was asked for.
fn read(opened: Read<&[u8]>, space: SpaceId, asked: &EntryRef) -> Result<RawEntry, NotTaken> {
    let bytes = match opened {
        Read::Known(bytes) => bytes,
        Read::NotThere => return Err(Unknown::Missing.into()),
        Read::NotKnown(why) => return Err(Unknown::NotRead(why).into()),
    };
    let hash = hash_of(bytes);
    if hash != asked.hash() {
        return Err(contradiction(Contradiction::Hash {
            head: asked.hash(),
            entry: hash,
        }));
    }
    let raw = codec::read_entry(bytes)?;
    if raw.body.space != space {
        return Err(Refusal::OtherSpace {
            asked: space,
            entry: raw.body.space,
        }
        .into());
    }
    if raw.body.number != asked.number() {
        return Err(contradiction(Contradiction::Number {
            head: asked.number(),
            entry: raw.body.number,
        }));
    }
    let replaced = raw.body.before.replaced();
    if replaced != asked.replaced {
        return Err(contradiction(Contradiction::Replaced {
            head: asked.replaced,
            entry: replaced,
        }));
    }
    Ok(raw)
}

fn contradiction(what: Contradiction) -> NotTaken {
    Refusal::Contradiction(what).into()
}

/// How a head stands to its entry.
#[derive(Clone, Copy)]
enum Stands {
    AtItsEntry,
    SetBack,
}

/// The number and the restore epoch of a head against those of its entry.
///
/// Only a restore puts a head with a new number onto an old entry, so the two differ together or not at all.
fn compare(head: &ShownHead, body: &Body, space: &Space<'_>) -> Result<Stands, Refusal> {
    let numbers = Contradiction::Number {
        head: head.number,
        entry: body.number,
    };
    let epochs = Contradiction::RestoreEpoch {
        head: head.restore_epoch,
        entry: body.restore_epoch,
    };
    let number = head.number.cmp(&body.number);
    let epoch = head.restore_epoch.cmp(&body.restore_epoch);
    let stands = match (number, epoch) {
        (Ordering::Equal, Ordering::Equal) => Stands::AtItsEntry,
        (Ordering::Greater, Ordering::Greater) => {
            // Nobody signs the number of a head that was set back, and the next entry gets the one after it. So this number is one of
            // those that are left out.
            let left_out = head.number.get().saturating_sub(body.number.get());
            few_left_out(left_out, body.number.get(), head.number)?;
            Stands::SetBack
        }
        (_, Ordering::Equal) | (Ordering::Less, Ordering::Greater) => return Err(numbers.into()),
        (Ordering::Equal, _) | (_, Ordering::Less) => return Err(epochs.into()),
    };
    let epoch = head.restore_epoch;
    let (announced, set_back_to) = match space.set_back() {
        Some((announced, set_back_to)) => (announced, Some(set_back_to)),
        None => (RestoreEpoch::ZERO, None),
    };
    match epoch.cmp(&announced) {
        Ordering::Equal => {}
        Ordering::Greater => return Err(Refusal::NotAnnounced { epoch }),
        Ordering::Less => {
            return Err(Refusal::BeforeTheRestore {
                head: epoch,
                announced,
            });
        }
    }
    match (stands, set_back_to) {
        (Stands::SetBack, Some(set_back_to)) if set_back_to != UpTo::Entry(head.entry.point) => {
            Err(Refusal::NotTheRestored {
                epoch,
                set_back_to,
                shown: body.number,
            })
        }
        (Stands::SetBack | Stands::AtItsEntry, _) => Ok(stands),
    }
}

fn few_left_out(left_out: u64, before: u64, number: EntryNumber) -> Result<(), Refusal> {
    if left_out > MOST_LEFT_OUT {
        return Err(Refusal::TooManyLeftOut { before, number });
    }
    Ok(())
}

fn key_changes<'a>(space: &Space<'a>) -> Result<&'a [KeyChange], Unknown> {
    match space.members.key_changes() {
        Read::Known(changes) => Ok(changes),
        Read::NotThere => Err(Unknown::Members(Why::NoAnswer)),
        Read::NotKnown(why) => Err(Unknown::Members(why)),
    }
}

/// A new key names an entry that was in the log. So there is no head with a lower number any more.
fn not_behind(changes: &[KeyChange], shown: EntryNumber) -> Result<(), Refusal> {
    for change in changes {
        match change.after {
            UpTo::Entry(named) if shown < named.number => {
                return Err(Refusal::Behind {
                    shown,
                    named: named.number,
                });
            }
            UpTo::Entry(_) | UpTo::Nothing => {}
        }
    }
    Ok(())
}

/// Who says that an entry belongs to the log.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown {
    /// Only the head, which anybody can write.
    Alone,
    /// An entry after it that was checked, or this device itself, which took it earlier.
    ByALaterOne,
    /// This device took it earlier, and the storage does not have it in its history.
    InNoHistory,
}

/// What decides whether an entry counts, without the rest of it.
#[derive(Clone, Copy)]
pub(crate) struct Claim<'a> {
    pub(crate) point: LogPoint,
    pub(crate) author: &'a Author,
    pub(crate) position: Position,
}

fn judge(
    raw: RawEntry,
    space: &Space<'_>,
    changes: &[KeyChange],
    entry: &EntryRef,
    shown: Shown,
    ahead: Ahead,
) -> Result<Checked, NotTaken> {
    let RawEntry {
        body,
        text,
        signatures,
    } = raw;
    place_of_the_entry(&body, space)?;
    let claim = Claim {
        point: entry.point,
        author: &body.author,
        position: body.position,
    };
    match may_write(space, changes, &claim, shown, ahead)? {
        Right::With(key) => {
            its_key(&body, changes)?;
            key.check(&document_verifier(), &signed_input(&text), &signatures)
                .map_err(Refusal::BadSignature)?;
        }
        // Its hash stands below a signed name, so these are the bytes that everybody has checked.
        Right::WasTaken => {}
    }
    Ok(Checked {
        entry: *entry,
        body,
    })
}

/// An entry is sealed with the key that the space had at the place that it names. So along a log the key falls no more than the place does.
fn its_key(body: &Body, changes: &[KeyChange]) -> Result<(), Refusal> {
    let place = body.position.space_chain;
    let known = changes
        .iter()
        .filter(|change| change.at.space_chain.seq <= place.seq);
    let at_its_place = known
        .map(|change| change.epoch)
        .max()
        .unwrap_or(Epoch::FIRST);
    let used = body.key_epoch;
    match used.cmp(&at_its_place) {
        Ordering::Equal => Ok(()),
        Ordering::Less => Err(Refusal::OldKey {
            used,
            needed: at_its_place,
        }),
        Ordering::Greater => Err(Refusal::KeyNotThereYet {
            used,
            newest: at_its_place,
        }),
    }
}

/// What an entry says about the ones before it, as far as it can be seen from the entry alone.
fn place_of_the_entry(body: &Body, space: &Space<'_>) -> Result<(), Refusal> {
    if let (Before::Merged(..), Place::OneAfterTheOther) = (&body.before, space.place) {
        return Err(Refusal::MergedHere);
    }
    if body.leaves_a_gap() {
        after_a_gap(body, space)?;
    }
    on_the_restored(body, space)
}

/// The numbers leave a gap only after an announced restore, and a short one.
fn after_a_gap(body: &Body, space: &Space<'_>) -> Result<(), Refusal> {
    if body.restore_epoch == RestoreEpoch::ZERO {
        return Err(Refusal::Numbers {
            before: body.before.highest(),
            number: body.number,
        });
    }
    let before = body.before.highest();
    let above = body.number.get().saturating_sub(before);
    few_left_out(above.saturating_sub(1), before, body.number)?;
    // An older restore needs no announcement of its own: the newest one has a higher number, and nobody announces the second before the
    // first.
    if body.restore_epoch > space.newest_restore() {
        return Err(Refusal::NotAnnounced {
            epoch: body.restore_epoch,
        });
    }
    Ok(())
}

/// The first entry after a restore stands on the entry that the signed restore names.
///
/// Example: restore 1 set the log back to entry 90. A member and a hacked server show entry 98 with "after restore 1", and it stands on
/// entry 50. A device that was away since entry 45 would take it, and 51 to 90 would be gone without a word.
///
/// The first one is seen by its gap, or by having nothing before it. For a restore that this device does not hold nobody can say it.
fn on_the_restored(body: &Body, space: &Space<'_>) -> Result<(), Refusal> {
    let stands_on = match &body.before {
        Before::First => UpTo::Nothing,
        Before::After(entry) if body.leaves_a_gap() => UpTo::Entry(entry.point),
        Before::After(_) | Before::Merged(..) => return Ok(()),
    };
    match space.set_back_by(body.restore_epoch) {
        Some(set_back_to) if set_back_to != stands_on => Err(Refusal::NotOnTheRestored {
            number: body.number,
            epoch: body.restore_epoch,
            set_back_to,
        }),
        Some(_) | None => Ok(()),
    }
}

/// Why an entry counts.
pub(crate) enum Right {
    /// Its author could write, and this is the key of his device.
    With(SignerPublic),
    /// A restore has taken away the places at which he could be looked up. Everybody took the entry before that.
    WasTaken,
}

/// Whether the author of an entry could write there.
///
/// The author is looked up at the position that the entry names. That position is a claim. Somebody who has left can name an old one, so
/// an entry after a new key is looked up a second time, at the position of that key.
fn may_write(
    space: &Space<'_>,
    changes: &[KeyChange],
    claim: &Claim<'_>,
    shown: Shown,
    ahead: Ahead,
) -> Result<Right, NotTaken> {
    let Author { member, device, .. } = *claim.author;
    let noted = space.waits.since(&claim.point);
    let since = ahead.since.into_iter().chain(noted).min();
    match places::look(space, claim.point, claim.author, &claim.position, since)? {
        Stand::Today => {}
        Stand::Lost { .. } if ahead.vouched || space.is_named(&claim.point) => {
            return Ok(Right::WasTaken);
        }
        Stand::Lost { list, place } => {
            return Err(Refusal::LostPlace {
                number: claim.point.number,
                member,
                device,
                list,
                place,
            }
            .into());
        }
    }
    let Some(key) = writer(space, claim.author, &claim.position)? else {
        return Err(Refusal::NoRight {
            member,
            device,
            at: claim.position,
        }
        .into());
    };
    for change in changes {
        let counts_only_with_a_right = comes_after(change, claim.point, space.place, shown)?;
        if !counts_only_with_a_right || claim.position.reaches(&change.at) {
            continue;
        }
        let at = claim.position.later_of(&change.at);
        if writer(space, claim.author, &at)?.is_none() {
            return Err(Refusal::NoRightAtTheNewKey {
                member,
                device,
                key: change.epoch,
            }
            .into());
        }
    }
    Ok(Right::With(key))
}

/// The key of an author who may write at this position; `None` for one who may not.
fn writer(
    space: &Space<'_>,
    author: &Author,
    at: &Position,
) -> Result<Option<SignerPublic>, Unknown> {
    let nobody = Unknown::Author {
        member: author.member,
        device: author.device,
    };
    match space.members.writer(author, at) {
        Read::Known(Writer::May(key)) if key.id() == author.signer => Ok(Some(key)),
        Read::Known(Writer::May(_)) | Read::NotThere => Err(nobody),
        Read::Known(Writer::NotYet { until }) => Err(Unknown::Waiting {
            member: author.member,
            device: author.device,
            until,
        }),
        Read::Known(Writer::MayNot) => Ok(None),
        Read::NotKnown(why) => Err(Unknown::Members(why)),
    }
}

/// Whether an entry comes after the one that a new key names.
///
/// On a storage that takes one entry after the other the number says it. Where entries can stand side by side it does not: an entry that
/// comes alone, with a low number, may be old or may have been made yesterday by somebody who left. So there it counts as a later one,
/// except when a checked entry names it.
fn comes_after(
    change: &KeyChange,
    point: LogPoint,
    place: Place,
    shown: Shown,
) -> Result<bool, Refusal> {
    let named = match change.after {
        UpTo::Nothing => return Ok(true),
        UpTo::Entry(named) => named,
    };
    if point == named {
        return Ok(false);
    }
    if shown == Shown::InNoHistory {
        return Ok(true);
    }
    match (point.number.cmp(&named.number), place) {
        (Ordering::Greater, _) => Ok(true),
        (Ordering::Equal, Place::OneAfterTheOther) => Err(Refusal::OtherHistory {
            number: point.number,
        }),
        (Ordering::Less, Place::OneAfterTheOther) => Ok(false),
        (Ordering::Less | Ordering::Equal, Place::AtTheSameTime) => Ok(shown == Shown::Alone),
    }
}

/// This device took the entry itself. When a restore has taken away the places that it names, it still counts.
pub(crate) const TAKEN_BY_US: Ahead = Ahead {
    vouched: true,
    since: None,
};

/// Whether an entry that this device took earlier still counts with what is known today.
pub(crate) fn still_counts(space: &Space<'_>, claim: &Claim<'_>) -> Result<(), NotTaken> {
    let changes = key_changes(space)?;
    may_write(space, changes, claim, Shown::ByALaterOne, TAKEN_BY_US).map(|_| ())
}

/// The same for an entry that is not in the history of the storage: its author needs the right at each new key, whatever its number says.
pub(crate) fn counts_in_no_history(space: &Space<'_>, claim: &Claim<'_>) -> Result<(), NotTaken> {
    let changes = key_changes(space)?;
    may_write(space, changes, claim, Shown::InNoHistory, TAKEN_BY_US).map(|_| ())
}

/// Reads an entry that this device took earlier, without the question who wrote it.
pub(crate) fn read_ours(
    opened: Read<&[u8]>,
    space: &Space<'_>,
    entry: &EntryRef,
) -> Result<Body, NotTaken> {
    named_body(opened, space.id, entry)
}

/// Reads an entry that this device took earlier and that is not in the history of the storage, and says whether it still counts.
pub(crate) fn judge_ours(
    opened: Read<&[u8]>,
    space: &Space<'_>,
    entry: &EntryRef,
) -> Result<(Body, Result<(), Refusal>), NotTaken> {
    let body = read_ours(opened, space, entry)?;
    let claim = claim_of(&body, entry);
    let still = still_counts(space, &claim);
    let counts = answer(still.and_then(|()| counts_in_no_history(space, &claim)))?;
    Ok((body, counts))
}

/// The same for an entry that this device has never taken, because only a false entry names it. So it is checked like any new one, with the
/// signature. Otherwise the author of the false entry could write one in Anna's name, and this device would say that Anna's work is gone.
pub(crate) fn judge_said(
    opened: Read<&[u8]>,
    space: &Space<'_>,
    entry: &EntryRef,
) -> Result<(Body, Result<(), Refusal>), NotTaken> {
    let raw = read(opened, space.id, entry)?;
    let body = raw.body.clone();
    let claim = claim_of(&body, entry);
    let changes = key_changes(space)?;
    let judged = judge(
        raw,
        space,
        changes,
        entry,
        Shown::ByALaterOne,
        Ahead::default(),
    );
    let counts = answer(judged.and_then(|_| counts_in_no_history(space, &claim)))?;
    Ok((body, counts))
}

const fn claim_of<'a>(body: &'a Body, entry: &EntryRef) -> Claim<'a> {
    Claim {
        point: entry.point,
        author: &body.author,
        position: body.position,
    }
}

/// An entry that does not count is an answer. That nobody can say it now is none.
///
/// The same goes for an entry after a restore of which this device has no notice. The notice can come late, and then the entry is a good
/// one.
fn answer(counts: Result<(), NotTaken>) -> Result<Result<(), Refusal>, NotTaken> {
    match counts {
        Ok(()) => Ok(Ok(())),
        Err(NotTaken::Refused(why @ Refusal::NotAnnounced { .. })) => Err(why.into()),
        Err(NotTaken::Refused(why)) => Ok(Err(why)),
        Err(NotTaken::NotKnown(why)) => Err(why.into()),
    }
}

/// Whether the signed member list says that a history is the true one: a new key names an entry of it with this number or a higher one.
/// Then an entry with this number that is not in that history is a false one, whoever wrote it.
pub(crate) fn history_is_named(
    space: &Space<'_>,
    number: EntryNumber,
    has: impl Fn(&LogPoint) -> bool,
) -> Result<bool, Unknown> {
    let named = |change: &KeyChange| match change.after {
        UpTo::Entry(named) => named.number >= number && has(&named),
        UpTo::Nothing => false,
    };
    Ok(key_changes(space)?.iter().any(named))
}
