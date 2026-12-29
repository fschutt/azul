//! The head of a space, the one value that says which files it has now, and how long the old ones stay: `head_get`, `head_cas`, `head_history`,
//! `restore_as_of`, `retention_set`.

use azlin_contract::native::Verb;
use azlin_regbase::{DeviceId, LeaderTime, SpaceId};
use azlin_seams::{Epoch, Hash48, RestoreEpoch};

use crate::{
    bad::Bad,
    body::BodyLength,
    head::Header,
    ids::{HeadHash, HeadNumber},
    limits::{HEADS_MOST, HEAD_MOST},
    question::{Answer, Ask},
    values::{HeadBytes, HeadCount, List, Setting},
    verbs::data::{Rest, RestoredRow, SignedRestore, Survived},
};

// ---- head_get ----

choice! {
    /// The newest head of the space that this device has seen, from any server.
    #[derive(Copy)]
    Newest {
        1 Never,
        2 Head { number: HeadNumber },
    }
}

header! {
    /// Reads the head of a space.
    HeadGet {
        1 must space: SpaceId,
        /// A server that has not come as far answers `lagging` and not an older head. Otherwise a slow server looks like one that went back.
        2 must newest: Newest,
    }
}

choice! {
    /// The head as the node has it.
    ///
    /// `restores` counts for this space and not for the storage: it is the number of the newest restore whose signed record has a row for the space, and
    /// 0 when there is none. Example: the storage was brought back from a copy once. A space that was in the copy says 1. A space that somebody made
    /// afterwards says 0, because no signed record knows it, and its devices would wait for ever for a row that cannot exist.
    ///
    /// The number is only the server's word: a device that reads a higher one than it remembers asks for the signed record,
    /// [`crate::verbs::Wanted::Restore`].
    #[derive(Copy)]
    HeadNow {
        /// There is no head: nobody has written one yet, or the space was still empty in the copy that a restore brought back. Then `restores` is higher
        /// than before, and a device that knew files here learns from the record why they are gone.
        1 Never { restores: RestoreEpoch },
        /// The body is the head, a reference to the newest entry of the space's log, and `hash` is `azlin_sync_node::HeadValue::hash` of it. What is
        /// signed stands in the log and not here.
        2 At { number: HeadNumber, hash: HeadHash, restores: RestoreEpoch },
    }
}

impl HeadNow {
    /// The body that goes with it: the head, when there is one.
    pub const fn body(&self) -> BodyLength {
        match self {
            HeadNow::Never { .. } => BodyLength::None,
            HeadNow::At { .. } => BodyLength::UpTo(HEAD_MOST),
        }
    }
}

words! {
    /// Who read the head.
    Seen {
        /// The leader of the metadata group: there is no newer one.
        1 Leader,
        /// Another server of the group. A newer head may be on its way, so nobody makes a change on this one.
        2 MaybeOld,
    }
}

header! {
    HeadGetAnswer {
        1 must head: HeadNow,
        2 must seen: Seen,
    }
}

impl Ask for HeadGet {
    const VERB: Verb = Verb::HeadGet;
    type Answer = HeadGetAnswer;
}

impl Answer for HeadGetAnswer {
    fn body(&self) -> BodyLength {
        self.head.body()
    }
}

// ---- head_cas ----

choice! {
    /// The head that a device built the new one on.
    #[derive(Copy)]
    Expected {
        1 Never,
        2 Head { number: HeadNumber, hash: HeadHash },
    }
}

header! {
    /// Puts a new head in the place of the expected one. The body is the new head. When another device was faster, the answer is `conflict` with the
    /// head that is there ([`crate::refuse::Lost::Head`]).
    HeadCas {
        1 must space: SpaceId,
        2 must expected: Expected,
        /// The key with which the new entry of the log is sealed. The node cannot read it there. It refuses an old one with
        /// [`crate::refuse::Lost::KeyEpoch`], so nobody writes with a key that a former member still has.
        3 must key_epoch: Epoch,
    }
}

header! {
    /// The number and the hash under which the new head stands now.
    HeadCasAnswer {
        1 must number: HeadNumber,
        2 must hash: HeadHash,
        /// The newest restore of this space, as in [`HeadNow`].
        3 must restores: RestoreEpoch,
        4 must time: LeaderTime,
    }
}

impl Ask for HeadCas {
    const VERB: Verb = Verb::HeadCas;
    type Answer = HeadCasAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(HEAD_MOST)
    }
}

impl Answer for HeadCasAnswer {}

// ---- head_history ----

header! {
    /// Asks for the older heads of a space. Whoever lost the answer to his `head_cas` looks here whether it happened.
    HeadHistory {
        1 must space: SpaceId,
        /// The first one that he wants. When the node has deleted it already, the answer begins with the oldest that is there.
        2 must from: HeadNumber,
        3 must most: HeadCount,
    }
}

choice! {
    /// Which heads of the space a node still has. So nobody takes "deleted" for "never was".
    #[derive(Copy)]
    KeptHeads {
        /// Nobody has written one yet.
        1 Never,
        2 From { oldest: HeadNumber, newest: HeadNumber },
    }
}

header! {
    /// The body is a [`Heads`].
    HeadHistoryAnswer {
        1 must kept: KeptHeads,
        2 must rest: Rest,
    }
}

choice! {
    /// Who wrote a head.
    #[derive(Copy)]
    Writer {
        1 Device { device: DeviceId },
        /// The operator, with a restore.
        2 Operator,
    }
}

header! {
    /// One head as it was.
    PastHead {
        1 must number: HeadNumber,
        2 must time: LeaderTime,
        3 must writer: Writer,
        /// The newest restore of this space when the head was written, as in [`HeadNow`].
        4 must restores: RestoreEpoch,
        /// Until when a lock keeps it.
        5 must locked: Setting<LeaderTime>,
        /// The head whose value a restore brought back.
        6 must restored: Setting<HeadNumber>,
        7 must value: HeadBytes,
    }
}

header! {
    /// The body of the answer to `head_history`: heads in the order of their numbers. A number that is missing between two others was deleted.
    Heads {
        1 must heads: List<PastHead, 0, HEADS_MOST>,
    }
}

impl Ask for HeadHistory {
    const VERB: Verb = Verb::HeadHistory;
    type Answer = HeadHistoryAnswer;
}

impl Answer for HeadHistoryAnswer {
    fn body(&self) -> BodyLength {
        match self.kept {
            KeptHeads::Never => BodyLength::None,
            KeptHeads::From { .. } => BodyLength::UpTo(Heads::MOST),
        }
    }
}

// ---- restore_as_of ----

choice! {
    /// What the operator wants with the record that he sends.
    #[derive(Copy)]
    Restoring {
        /// The files of the space are to be again what they were with the head `from`. `now` and `hash` are the head that is there.
        1 SetBack { now: HeadNumber, hash: HeadHash, from: HeadNumber },
        /// The storage has this record already, and it brings the signature of a newer map key: a device believes only keys that sign the map now.
        /// This is also the way for the record of a whole storage; the question names any space that has a row in it.
        2 SignAgain,
    }
}

header! {
    /// Sets the files of a space back to those of a former head. Only the operator can do this: the body is the signed record of the restore, a
    /// [`SignedRestore`], and the devices take the new head only with it. The files of today are not lost, their heads stay in the history.
    ///
    /// Example: the files of a space are to be again what they were on Thursday, with the head 4. `azctl` reads the entry that this head names out of
    /// `head_history`, makes a restore with the next number and the one row "the log of this space ends with that entry", and signs it with the key that
    /// signs the map.
    ///
    /// The node takes only signatures of keys that sign the map now, anything else is `bad_request`. Then it looks whether it has the record:
    ///
    /// - It has it, and it says the same ([`SignedRestore::says_the_same`]). Nothing moves. The node keeps the signatures that it does not have yet;
    ///   when there are [`crate::limits::RESTORE_SIGNERS_MOST`] already, those of keys that count no longer make room. The answer is that of the first
    ///   time, so `azctl` simply asks again when an answer was lost.
    /// - It has another one with this number, or the number is not the next one of all restores of the storage: `conflict` with
    ///   [`crate::refuse::Lost::Restore`]. So nobody can use an old record a second time.
    /// - The number is the next one. Before anything changes, the head that is there is `now` (otherwise `conflict` with
    ///   [`crate::refuse::Lost::Head`]), the head `from` is still kept (otherwise `not_found` with [`crate::refuse::Missing::Head`]), and the row is
    ///   the entry that this head names (otherwise `bad_request`). For [`Restoring::SignAgain`] there is nothing to do with a new record: it is
    ///   `not_found` with [`crate::refuse::Missing::Restore`].
    ///
    /// The new head of this space has the number of the record in `restores`, and no other head changes. The signed head of a chain does not take the
    /// number either, because the record has no row for one: the list of the members never goes back with this verb. Otherwise somebody who was
    /// removed would be a member again.
    ///
    /// An owner who wants yesterday's files back does not need this. His device reads the old value with `head_history` and writes an ordinary new
    /// head.
    RestoreAsOf {
        1 must space: SpaceId,
        2 must what: Restoring,
    }
}

/// The last entry of the log of a space after a restore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestoredEntry {
    pub number: HeadNumber,
    /// The hash of the opened entry, not the one in a head.
    pub hash: Hash48,
}

impl RestoreAsOf {
    /// The entry with which the log of the space is to end, out of the body of a [`Restoring::SetBack`]. `azctl` looks here before it sends the
    /// question, and the node before it changes anything; the node compares the entry with the one that the head `from` names.
    ///
    /// # Errors
    ///
    /// [`Bad::NotAllowed`] for a record that has more than this one row, or another one: one of a chain, of another space, or of an empty log.
    pub fn entry(&self, record: &SignedRestore) -> Result<RestoredEntry, Bad> {
        let one_row = record.rows.get() == 1;
        match record.shown.as_slice() {
            [RestoredRow {
                row:
                    Survived::SpaceLog {
                        space,
                        number,
                        hash,
                    },
                ..
            }] if one_row && *space == self.space => Ok(RestoredEntry {
                number: *number,
                hash: *hash,
            }),
            _ => Err(Bad::NotAllowed { field: "shown" }),
        }
    }
}

choice! {
    /// What the node did with the record, now or when it came the first time.
    #[derive(Copy)]
    Restored {
        /// The space has this head since then. Its value is that of the head `from`.
        1 SetBack { number: HeadNumber, hash: HeadHash, time: LeaderTime },
        /// The record has the new signatures.
        2 Signed,
    }
}

header! {
    RestoreAsOfAnswer {
        1 must outcome: Restored,
    }
}

impl Ask for RestoreAsOf {
    const VERB: Verb = Verb::RestoreAsOf;
    type Answer = RestoreAsOfAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SignedRestore::MOST)
    }

    fn check(&self) -> Result<(), Bad> {
        match self.what {
            Restoring::SetBack { now, from, .. } if from >= now => {
                Err(Bad::NotAllowed { field: "from" })
            }
            Restoring::SetBack { .. } | Restoring::SignAgain => Ok(()),
        }
    }
}

impl Answer for RestoreAsOfAnswer {}

// ---- retention_set ----

words! {
    /// For how long a space keeps what was replaced or deleted. The plan has these four.
    Retention {
        1 Days14,
        2 Days60,
        3 Days90,
        4 Days365,
    }
}

header! {
    /// Says for how long a space keeps what was replaced or deleted.
    RetentionSet {
        1 must space: SpaceId,
        2 must keep: Retention,
    }
}

choice! {
    /// What became of a new time.
    #[derive(Copy)]
    RetentionNow {
        1 Now { time: LeaderTime },
        2 Already,
        /// The account has paid for this long at most.
        3 NotInThePlan { longest: Retention },
    }
}

header! {
    RetentionSetAnswer {
        1 must outcome: RetentionNow,
    }
}

impl Ask for RetentionSet {
    const VERB: Verb = Verb::RetentionSet;
    type Answer = RetentionSetAnswer;
}

impl Answer for RetentionSetAnswer {}
