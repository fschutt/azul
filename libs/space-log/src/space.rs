//! What the check has to know of a space.

use azlin_chain::VerifiedRestore;
use azlin_known::Read;
use azlin_regbase::{EndOfList, Fits, Place as PlaceInAList, SignerPublic};
use azlin_seams::{Epoch, Hash48, RestoreEpoch, SpaceId, UnixTime};

use crate::body::{Author, Position};
use crate::cuts::Cut;
use crate::names::{LogPoint, UpTo};
use crate::places::{Waits, WhichList};

/// The space, as far as this device knows it.
#[derive(Clone, Copy)]
pub struct Space<'a> {
    /// Its id.
    pub id: SpaceId,
    /// Where its log lies.
    pub place: Place,
    /// Who may write there.
    pub members: &'a dyn Members,
    /// How far this device has read the lists in which the entries name places.
    pub lists: &'a dyn ReadSoFar,
    /// The announced restores that this device holds, each with the signature that counts. The check looks for those that have a row for
    /// the log of this space ([`VerifiedRestore::log`]).
    ///
    /// The newest one is enough to judge a head. Whether an entry was lost can need the earlier ones too, back to the one after which the
    /// last entry of this device was made. What two histories have in common depends on none of them.
    pub restores: &'a [&'a VerifiedRestore],
    /// Since when the device waits for the lists to reach the places that some entries name.
    pub waits: &'a Waits,
}

impl Space<'_> {
    /// The newest announced restore that covers the log of this space, and the entry to which it set the log back; `None` when it was
    /// never set back.
    pub(crate) fn set_back(&self) -> Option<(RestoreEpoch, UpTo)> {
        self.restores
            .iter()
            .filter_map(|restore| Some((restore.epoch(), restore.log(&self.id)?.into())))
            .max_by_key(|(epoch, _)| *epoch)
    }

    /// The entry to which the restore with this number set the log back; `None` when this device does not hold it, or it does not cover the
    /// log of this space.
    pub(crate) fn set_back_by(&self, epoch: RestoreEpoch) -> Option<UpTo> {
        let mut held = self.restores.iter().filter(|it| it.epoch() == epoch);
        held.find_map(|restore| restore.log(&self.id))
            .map(UpTo::from)
    }

    /// The announced restores that cover the log of this space, in any order.
    pub(crate) fn cuts(&self) -> impl Iterator<Item = Cut> + '_ {
        self.restores.iter().filter_map(|restore| {
            Some(Cut {
                epoch: restore.epoch(),
                end: restore.log(&self.id)?.into(),
            })
        })
    }

    /// Whether something signed says that this entry was the last one of the log at some time: the record of a restore, or a new key. What
    /// lies at or below such an entry was taken by everybody then.
    pub(crate) fn is_named(&self, point: &LogPoint) -> bool {
        self.named_ends().any(|end| end == *point)
    }

    /// The same for the entries that a checkpoint lists by their hashes.
    pub(crate) fn names_one_of(&self, hashes: &[Hash48]) -> bool {
        self.named_ends().any(|end| hashes.contains(&end.hash))
    }

    fn named_ends(&self) -> impl Iterator<Item = LogPoint> + '_ {
        let keys = match self.members.key_changes() {
            Read::Known(changes) => changes,
            // Whoever may write is not known then either, and that is said before anybody asks this.
            Read::NotThere | Read::NotKnown(_) => &[],
        };
        let by_restores = self.cuts().map(|cut| cut.end);
        let by_keys = keys.iter().map(|change| change.after);
        by_restores.chain(by_keys).filter_map(|end| match end {
            UpTo::Entry(point) => Some(point),
            UpTo::Nothing => None,
        })
    }

    /// The epoch of that restore; 0 when there is none.
    pub(crate) fn newest_restore(&self) -> RestoreEpoch {
        self.set_back()
            .map_or(RestoreEpoch::ZERO, |(epoch, _)| epoch)
    }
}

/// Where the log of a space lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// On a storage that replaces a head only when it is still the expected one ("compare and swap"), as every Azlin server does. Of two
    /// devices that write at the same time one is first, and each entry has one entry before it.
    OneAfterTheOther,
    /// In a place where nobody decides who was first, for example a folder that another program keeps the same on several computers. Two
    /// entries can follow the same one, and a later entry brings them together.
    AtTheSameTime,
}

/// Who may write in the space. The program answers from the signed member list of the space and the signed team log that it has checked
/// (`azlin_spaces::access`), and not from anything that came with the entry.
pub trait Members: Sync {
    /// Whether this author may write, looked up at this position of the two lists: the member had a right to write there, the device was a
    /// device of that member, and the key was the key of that device.
    ///
    /// - [`Writer::May`], [`Writer::NotYet`] and [`Writer::MayNot`] are for an author that the lists know.
    /// - [`Read::NotThere`]: the lists do not know this member, device or key.
    /// - [`Read::NotKnown`]: this device cannot say it now.
    ///
    /// It is asked only when [`ReadSoFar::fits`] has said [`Fits::Same`] for every place in `at`, and for the place that a guest names in the
    /// log of his own account. So the answer goes by the numbers of the places. One exception: a place in `at` can be the one of a new key
    /// ([`KeyChange::at`]), and since that key a restore can have taken the end of the team log away. Then the last entry of that time
    /// which is still there counts.
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer>;

    /// Every new key of the space so far (`space_rekey`), in the order of the member list. An empty list says that there was none.
    fn key_changes(&self) -> Read<&[KeyChange]>;
}

/// How far this device has read the lists that say who may write. Whoever holds the entries of the lists answers it. The state that comes out
/// of them does not know the hash of each entry any more.
pub trait ReadSoFar: Sync {
    /// How a place that an entry names fits this device's own copy of that list ([`PlaceInAList::fits`]).
    ///
    /// For an account of a guest whose log this device has not read the answer is [`Fits::NotReadYet`], and the program reads that log.
    fn fits(&self, list: WhichList, place: &PlaceInAList) -> Fits;

    /// The end of a list by the newest signed head of it that this device has checked; `None` when it has none. For the account of a guest
    /// it is the head in the proof of that account.
    ///
    /// An answer that is a little old is no fault: the device waits a little longer then.
    fn end(&self, list: WhichList) -> Option<EndOfList>;
}

/// Whether an author may write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Writer {
    /// Yes, and this is the key of the device.
    May(SignerPublic),
    /// Not before this time. An administrator let the device in, and it waits so that the person can say "that is not mine". After the time
    /// the same question has another answer: yes, or no when somebody took the device out.
    NotYet {
        /// When the waiting time ends.
        until: UnixTime,
    },
    /// No: it could only read, its right had ended, or the device was taken out.
    MayNot,
}

/// A new key of the space. Somebody who left still has the old one, so what is sealed with the old key says nothing about who may write.
///
/// After a removal a manager makes the new key and names an entry of the log with it ([`crate::new_key`] says which one). An entry after
/// that one counts only when its author still had the right to write at the position of the new key, or at a later one that the entry
/// itself names. Example: Bob is taken out at place 7 of the member list, and the new key at place 8 names entry 100. An entry 101 of Bob
/// that claims "looked up at place 5" is refused. An entry 101 of Anna, who was still writing with the old key at that moment, counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyChange {
    /// The number of the new key.
    pub epoch: Epoch,
    /// The place of the `space_rekey` in the member list, and the place in the team log that it names.
    pub at: Position,
    /// The entry of the log that it names.
    pub after: UpTo,
}
