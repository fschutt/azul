//! What the check has to know of a space.

use azlin_chain::VerifiedRestore;
use azlin_known::Read;
use azlin_regbase::SignerPublic;
use azlin_seams::{Epoch, RestoreEpoch, SpaceId, UnixTime};

use crate::body::{Author, Body, Position};
use crate::check::Checked;
use crate::names::{LogPoint, UpTo};

/// The space, as far as this device knows it.
#[derive(Clone, Copy)]
pub struct Space<'a> {
    /// Its id.
    pub id: SpaceId,
    /// Where its log lies.
    pub place: Place,
    /// Who may write there.
    pub members: &'a dyn Members,
    /// The announced restores that this device holds, each with the signature that counts. The check looks for those that have a row for
    /// the log of this space ([`VerifiedRestore::log`]).
    ///
    /// The newest one is enough to judge a head. Whether an entry was lost, and what two histories have in common, needs every restore
    /// since the newest entry that both have. Example: restore 1 goes back to entry 90, this device writes entry 98 after that, and
    /// restore 2 goes back too. Entry 98 was made after restore 1, and the notice of that one is needed all the same.
    pub restores: &'a [&'a VerifiedRestore],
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

    /// The announced restores that may have taken away an entry of this restore epoch: they came later and set the log back to an entry
    /// before it.
    ///
    /// Such an entry can be in the storage all the same. Example: restore 1 set the log back to entry 90, and restore 2 brought a better
    /// copy with 95 entries. Then entry 93 was lost once and is there again.
    pub(crate) fn set_back_behind(
        &self,
        point: &LogPoint,
        epoch: RestoreEpoch,
    ) -> impl Iterator<Item = Cut> + '_ {
        let number = point.number;
        self.restores.iter().filter_map(move |restore| {
            let cut = Cut {
                epoch: restore.epoch(),
                end: restore.log(&self.id)?.into(),
            };
            let is_before = cut.last().is_none_or(|end| end.number < number);
            (cut.epoch > epoch && is_before).then_some(cut)
        })
    }

    /// Whether an entry was in the log at the time of restore epoch `then`: it was made by then, and no restore up to then had taken it
    /// away.
    ///
    /// Example: restore 1 set the log back to entry 90, and restore 2 brought a better copy with 95 entries. The devices that wrote in
    /// between stand on 90 and never had 91 to 95. Without the notice of restore 1 nobody can say so, and then the answer is no.
    pub(crate) fn was_there(&self, point: &LogPoint, body: &Body, then: RestoreEpoch) -> bool {
        let made = body.restore_epoch;
        let is_known = made == then || self.set_back_by(then).is_some();
        made <= then
            && is_known
            && !self
                .set_back_behind(point, made)
                .any(|cut| cut.epoch <= then)
    }

    /// The epoch of that restore; 0 when there is none.
    pub(crate) fn newest_restore(&self) -> RestoreEpoch {
        self.set_back()
            .map_or(RestoreEpoch::ZERO, |(epoch, _)| epoch)
    }
}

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
    /// - [`Read::NotKnown`]: this device cannot say it now, for example because it has not read the lists as far as `at`. That goes for a
    ///   guest too, whose device is looked up in the log of his own account: along the log no place falls, so a guest with a made-up
    ///   number for the team log would keep everybody else from writing.
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer>;

    /// Every new key of the space so far (`space_rekey`), in the order of the member list. An empty list says that there was none.
    fn key_changes(&self) -> Read<&[KeyChange]>;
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
