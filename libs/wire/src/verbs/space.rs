//! The head of a space, the one value that says which files it has now, and how long the old ones stay: `head_get`, `head_set`, `head_list`,
//! `restore_as_of`, `retention_set`. And lists of spaces, those that somebody has and those that nobody manages: `space_list`.

use azlin_chain::{Signed, SpaceHead};
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{AccountId, DeviceId, LeaderTime, MemberId, SpaceId};
use azlin_seams::{Epoch, Hash48, RestoreEpoch};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{Again, HeadHash, HeadNumber, Named},
    limits::{HEADS_MOST, HEAD_MOST, NEEDS_MOST, SPACES_MOST},
    question::{Answer, Ask},
    values::{Amount, HeadBytes, HeadCount, List, Setting, Switch},
    verbs::{
        chain::{EntryAdded, SpaceChange},
        data::{names_rise, Pieces, Rest, RestoreOf, RestoredRow, SignedRestore, Survived},
    },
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
        /// Only beside [`HeadNow::Never`]: the metadata group signs that this space has no entry. A device that knows nothing yet believes "there are no
        /// files" only with it. Otherwise a server could show an empty folder to a new laptop, and the laptop would delete the files elsewhere.
        /// `Unset` when the group did not answer in time; the device asks again.
        3 must signed: Setting<Signed<SpaceHead>>,
    }
}

impl Ask for HeadGet {
    const VERB: Verb = Verb::HeadGet;
    type Answer = HeadGetAnswer;

    fn right(&self) -> Right {
        Right::Read
    }
}

impl Answer for HeadGetAnswer {
    fn body(&self) -> BodyLength {
        self.head.body()
    }

    fn check(&self) -> Result<(), Bad> {
        match (&self.head, &self.signed) {
            (HeadNow::At { .. }, Setting::Is(_)) => Err(Bad::NotAllowed { field: "signed" }),
            // `Never` beside a signed head that has an entry goes through here. It is what a server says that keeps the files for itself, and the client
            // must be able to say so to a person: "this server is not honest" is something else than "these bytes are no answer".
            (HeadNow::At { .. }, Setting::Unset) | (HeadNow::Never { .. }, _) => Ok(()),
        }
    }
}

// ---- head_set ----

choice! {
    /// The head that a device built the new one on.
    #[derive(Copy)]
    Expected {
        1 Never,
        2 Head { number: HeadNumber, hash: HeadHash },
    }
}

header! {
    /// Puts a new head in the place of the expected one. The body is a [`NewHead`]. When another device was faster, the answer is `conflict` with the
    /// head that is there ([`crate::refuse::Lost::Head`]). An object that the new head needs and that is not there: `not_found` with its name.
    HeadSet {
        1 must space: SpaceId,
        2 must expected: Expected,
        /// The key with which the new entry of the log is sealed. The node cannot read it there, so the device says it.
        /// [`crate::refuse::Lost::KeyEpoch`] is the answer to an old one.
        3 must key_epoch: Epoch,
    }
}

header! {
    /// The body of `head_set`. The node cannot read which files an entry names, so the device says it: the node keeps a list of what the newest entry needs
    /// and deletes nothing of it.
    NewHead {
        1 must entry: HeadBytes,
        /// What the new entry names and the one before did not, its own object too.
        2 must needs: List<Named, 0, NEEDS_MOST>,
        /// What the one before named and the new one does not. These may be deleted from now on.
        3 must freed: List<Named, 0, NEEDS_MOST>,
    }
}

impl Body for NewHead {
    /// Each object once in each list and in order, and none in both.
    fn check(&self) -> Result<(), Bad> {
        let (needs, freed) = (self.needs.as_slice(), self.freed.as_slice());
        names_rise(needs, "needs")?;
        names_rise(freed, "freed")?;
        let in_both = |one: &Named| {
            needs
                .binary_search_by(|other| other.name.cmp(&one.name))
                .is_ok()
        };
        if freed.iter().any(in_both) {
            return Err(Bad::NotAllowed { field: "freed" });
        }
        Ok(())
    }
}

header! {
    /// The number and the hash under which the new head stands now.
    HeadSetAnswer {
        /// `Already` when this same head was there, for example because the answer to the first question got lost.
        1 must again: Again,
        2 must number: HeadNumber,
        3 must hash: HeadHash,
        4 must time: LeaderTime,
        /// How safe the new entry is.
        5 must pieces: Pieces,
    }
}

impl Ask for HeadSet {
    const VERB: Verb = Verb::HeadSet;
    type Answer = HeadSetAnswer;

    fn right(&self) -> Right {
        Right::Change
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(NewHead::MOST)
    }
}

impl Answer for HeadSetAnswer {}

// ---- head_list ----

header! {
    /// Asks for the older heads of a space. Whoever lost the answer to his `head_set` looks here whether it happened.
    HeadList {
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
    HeadListAnswer {
        1 must kept: KeptHeads,
        2 must rest: Rest,
    }
}

impl HeadListAnswer {
    /// The number that the next question names in `from`, out of the body of this answer. Nothing when this was the last part.
    ///
    /// # Errors
    ///
    /// The heads are not in order, one of them is older than the question or not among those that are kept, or more is to come after a part without any.
    pub fn next(&self, asked: &HeadList, body: &Heads) -> Result<Option<HeadNumber>, Bad> {
        body.check()?;
        let numbers = || body.heads.as_slice().iter().map(|head| head.number);
        let is_kept = |number: HeadNumber| match self.kept {
            KeptHeads::Never => false,
            KeptHeads::From { oldest, newest } => oldest <= number && number <= newest,
        };
        if !numbers().all(|number| asked.from <= number && is_kept(number)) {
            return Err(Bad::NotAllowed { field: "heads" });
        }
        match self.rest.next(numbers(), None, "heads")? {
            None => Ok(None),
            Some(last) => last
                .next()
                .map(Some)
                .ok_or(Bad::NotAllowed { field: "rest" }),
        }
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
    /// The body of the answer to `head_list`: heads in the order of their numbers. A number that is missing between two others was deleted.
    Heads {
        1 must heads: List<PastHead, 0, HEADS_MOST>,
    }
}

impl Body for Heads {
    fn check(&self) -> Result<(), Bad> {
        let heads = self.heads.as_slice();
        if heads.is_sorted_by(|one, next| one.number < next.number) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "heads" })
        }
    }
}

impl Ask for HeadList {
    const VERB: Verb = Verb::HeadList;
    type Answer = HeadListAnswer;

    fn right(&self) -> Right {
        Right::Read
    }
}

impl Answer for HeadListAnswer {
    fn body(&self) -> BodyLength {
        match self.kept {
            KeptHeads::Never => BodyLength::None,
            KeptHeads::From { .. } => BodyLength::UpTo(Heads::MOST),
        }
    }

    fn check(&self) -> Result<(), Bad> {
        match (self.kept, self.rest) {
            (KeptHeads::Never, Rest::More) => Err(Bad::NotAllowed { field: "rest" }),
            (KeptHeads::From { oldest, newest }, _) if oldest > newest => {
                Err(Bad::NotAllowed { field: "kept" })
            }
            (KeptHeads::Never, Rest::End) | (KeptHeads::From { .. }, Rest::End | Rest::More) => {
                Ok(())
            }
        }
    }
}

// ---- restore_as_of ----

choice! {
    /// What the operator wants with the record that he sends.
    #[derive(Copy)]
    Restoring {
        /// The files of the space are to be again what they were with the head `from`. `now` and `hash` are the head that is there. Objects that `from`
        /// needs may be gone for good by now: the answer is [`Restored::Missing`] then, and nothing moves. With `without_the_gone` the operator says
        /// that he wants the rest.
        1 SetBack { now: HeadNumber, hash: HeadHash, from: HeadNumber, without_the_gone: Switch },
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
    /// `head_list`, makes a restore of this space ([`RestoreOf::Space`]) with a new number and the one row "the log of this space ends with that
    /// entry", and signs it with the key that signs the map. The new number is the time in seconds, or one more than the last one when that is higher.
    ///
    /// The node takes only signatures of keys that sign the map now, anything else is `bad_request`. Then it looks whether it has the record:
    ///
    /// - It has it, and it says the same ([`SignedRestore::says_the_same`]). Nothing moves. The node keeps the signatures that it does not have yet;
    ///   when there are [`crate::limits::RESTORE_SIGNERS_MOST`] already, those of keys that count no longer make room. The answer is that of the first
    ///   time, so `azctl` simply asks again when an answer was lost.
    /// - It has another one with this number, or a restore with a higher number is there: `conflict` with [`crate::refuse::Lost::Restore`]. So nobody can
    ///   use an old record a second time. There may be gaps between the numbers.
    /// - The number is above all others. Before anything changes, the head that is there is `now` (otherwise `conflict` with
    ///   [`crate::refuse::Lost::Head`]), the head `from` is still kept (otherwise `not_found` with [`crate::refuse::Missing::Head`]), and the row is
    ///   the entry that this head names (otherwise `bad_request`). For [`Restoring::SignAgain`] there is nothing to do with a new record: it is
    ///   `not_found` with [`crate::refuse::Missing::Restore`].
    ///
    /// The new head of this space has the number of the record in `restores`, and no other head changes. The signed head of a chain does not take the
    /// number either, because the record has no row for one: the list of the members never goes back with this verb. Otherwise somebody who was
    /// removed would be a member again.
    ///
    /// An owner who wants yesterday's files back does not need this. His device reads the old value with `head_list` and writes an ordinary new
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
    /// The restore in whose history the entry stands. The head `from` has the same number in `restores`.
    pub before: RestoreEpoch,
}

impl RestoreAsOf {
    /// The entry with which the log of the space is to end, out of the body of a [`Restoring::SetBack`]. `azctl` looks here before it sends the
    /// question, and the node before it changes anything; the node compares the entry with the one that the head `from` names.
    ///
    /// # Errors
    ///
    /// [`Bad::NotAllowed`] for the record of the whole storage or of another space, and for one that has more than this one row, or another one: one of
    /// a chain, of another space, or of an empty log.
    pub fn entry(&self, record: &SignedRestore) -> Result<RestoredEntry, Bad> {
        match record.of {
            RestoreOf::Space { space } if space == self.space => {}
            RestoreOf::Space { .. } | RestoreOf::Storage => {
                return Err(Bad::NotAllowed { field: "of" })
            }
        }
        let one_row = record.rows.get() == 1;
        match record.shown.as_slice() {
            [RestoredRow {
                row:
                    Survived::SpaceLog {
                        space,
                        number,
                        hash,
                    },
                before,
                ..
            }] if one_row && *space == self.space => Ok(RestoredEntry {
                number: *number,
                hash: *hash,
                before: *before,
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
        1 SetBack { again: Again, number: HeadNumber, hash: HeadHash, time: LeaderTime },
        /// The record has the new signatures.
        2 Signed { again: Again },
        /// So many objects of the head `from` are gone for good. Nothing was changed.
        3 Missing { count: Amount },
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

    fn right(&self) -> Right {
        Right::Service
    }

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

header! {
    /// Says for how long a space keeps what was replaced or deleted. The body is a [`SpaceChange`] with the entry `keep_set`. A shorter time counts after a
    /// wait and needs a person at the keyboard: otherwise a program could empty the history of a company in one minute.
    RetentionSet {
        1 must space: SpaceId,
    }
}

impl Ask for RetentionSet {
    const VERB: Verb = Verb::RetentionSet;
    type Answer = EntryAdded;

    fn right(&self) -> Right {
        Right::Signed
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(SpaceChange::MOST)
    }
}

// ---- space_list ----

choice! {
    /// Which spaces a list names.
    #[derive(Copy)]
    WhichSpaces {
        /// Those in which this person has a role now, directly or through a group, also those of other accounts. An app gets those of its grants. A link
        /// gets nothing, and neither does somebody who is just coming back: first he has a device again.
        ///
        /// Example: Anna loses her only laptop and comes back with the printed code. She has her account and her key again, and no other answer tells her
        /// which spaces are hers. Without this one her program would make a new, empty space, and she would think that her files are gone.
        1 Mine,
        /// The spaces of the asker's own account that have no manager, for an owner or an admin of it. Everybody else hears
        /// [`WhyForbidden::Role`](crate::refuse::WhyForbidden::Role).
        ///
        /// A manager is somebody who has this role himself or through a group. Whoever is suspended does not count, and neither does an app.
        ///
        /// `without` names somebody who is counted as if he had no role any more. Example: Bob leaves the company, and he is the only manager of the
        /// space with the contracts. The admin asks with Bob in `without` before she takes him out, sees that space, and makes Carla its manager first.
        /// With nobody in `without` the list names the spaces that have no manager already.
        2 WithoutManager { without: Setting<MemberId> },
    }
}

header! {
    /// Asks for a list of spaces, a part at a time.
    SpaceList {
        1 must which: WhichSpaces,
        /// The last space of the part before this one.
        2 must after: Setting<SpaceId>,
    }
}

impl SpaceList {
    fn after(&self) -> Option<SpaceId> {
        match self.after {
            Setting::Unset => None,
            Setting::Is(after) => Some(after),
        }
    }
}

header! {
    /// The body is an [`OwnSpaces`], and an [`UnmanagedSpaces`] for [`WhichSpaces::WithoutManager`].
    ///
    /// It is the word of a server and gives nobody a right. The device reads the list of the members of each space and goes by that. A space that it cannot
    /// open is shown as such, and one that it knows and does not find here stays: the device asks another server and says so.
    ///
    /// A server that cannot read its rows answers `retry_after` and never an empty list. So an empty list means that he has no space, and a program
    /// still makes a first one only in an account that it opened itself.
    ///
    /// A body without a space is not the end of the list. That is said only by [`SpacesRest::End`].
    SpaceListAnswer {
        1 must rest: SpacesRest,
    }
}

choice! {
    /// Whether the server has looked at all spaces.
    ///
    /// Example: Bob has a role in 3 of the 200,000 spaces of his company. The server has to look at each of them, so it stops after some thousand and
    /// says how far it came, also when it has found none. Otherwise a single question could keep it busy for minutes.
    #[derive(Copy)]
    SpacesRest {
        1 End,
        /// The next question names this number in its own `after`. The server has looked at every space up to it, and with it.
        ///
        /// It is a place in the order and need not be a space. When the last space that the server looked at is none of the list, it says the number in
        /// the middle between that one and the next: not below the first of the two, and below the second, which would be left out otherwise. So nobody
        /// hears the number of a space in which he has no role. One above the first or one below the second would name it to whoever knows the rule.
        ///
        /// How many parts there are tells roughly how many spaces the account has. That is no secret inside the account.
        2 More { after: SpaceId },
    }
}

impl SpacesRest {
    /// The place that the next question names, for the spaces of this part in their order and the place that this question has named.
    fn next(
        self,
        mut spaces: impl DoubleEndedIterator<Item = SpaceId> + Clone,
        asked: Option<SpaceId>,
    ) -> Result<Option<SpaceId>, Bad> {
        Rest::End.next(spaces.clone(), asked, "spaces")?;
        match self {
            SpacesRest::End => Ok(None),
            SpacesRest::More { after } => {
                let goes_on = asked.is_none_or(|asked| asked < after);
                let has_all = spaces.next_back().is_none_or(|last| last <= after);
                if goes_on && has_all {
                    Ok(Some(after))
                } else {
                    Err(Bad::NotAllowed { field: "rest" })
                }
            }
        }
    }
}

impl SpaceListAnswer {
    /// What the next question names in `after`. Nothing when this was the last part.
    ///
    /// # Errors
    ///
    /// The question was for the other list, the spaces are not in order, one of them stood in a part before, or the server is no further than the
    /// question or the last space of its body: the client would ask the same question for ever, or hear a space twice.
    pub fn next(&self, asked: &SpaceList, body: &OwnSpaces) -> Result<Option<SpaceId>, Bad> {
        match asked.which {
            WhichSpaces::Mine => {}
            WhichSpaces::WithoutManager { .. } => return Err(Bad::NotAllowed { field: "which" }),
        }
        body.check()?;
        let spaces = body.spaces.as_slice().iter().map(|own| own.space);
        self.rest.next(spaces, asked.after(), "spaces")
    }

    /// The same for the list of the spaces without a manager.
    ///
    /// # Errors
    ///
    /// As for [`SpaceListAnswer::next`].
    pub fn next_unmanaged(
        &self,
        asked: &SpaceList,
        body: &UnmanagedSpaces,
    ) -> Result<Option<SpaceId>, Bad> {
        match asked.which {
            WhichSpaces::WithoutManager { .. } => {}
            WhichSpaces::Mine => return Err(Bad::NotAllowed { field: "which" }),
        }
        body.check()?;
        let spaces = body.spaces.as_slice().iter().map(|one| one.space);
        self.rest.next(spaces, asked.after(), "spaces")
    }
}

choice! {
    /// How a space is now. A space is never deleted, so its number is never the one of another space.
    #[derive(Copy)]
    SpaceIs {
        1 InUse,
        /// It takes no writes any more and can be read.
        2 Archived { since: LeaderTime },
    }
}

header! {
    /// A space in which somebody has a role. Its name is not here, because the server does not know it.
    #[derive(Copy)]
    OwnSpace {
        1 must space: SpaceId,
        /// Whose space it is. It can be another account than the one of the person who asks.
        2 must account: AccountId,
        3 must state: SpaceIs,
    }
}

header! {
    /// The body of the answer for [`WhichSpaces::Mine`], in the order of the numbers of the spaces.
    OwnSpaces {
        1 must spaces: List<OwnSpace, 0, SPACES_MOST>,
    }
}

impl Body for OwnSpaces {
    fn check(&self) -> Result<(), Bad> {
        let spaces = self.spaces.as_slice();
        if spaces.is_sorted_by(|one, next| one.space < next.space) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "spaces" })
        }
    }
}

words! {
    /// Whether anybody is left in a space that has no manager. A guest from another account counts. Whoever is suspended, an app, and whoever the
    /// question names in `without` do not.
    Others {
        /// Somebody has a role in it and with it the key. An admin makes this person its manager, or somebody else, to whom this person then leaves the
        /// key with `keys_add`.
        1 SomebodyIsIn,
        /// Nobody has a role in it. Example: Bob made the space for himself and never invited anybody. When he goes, nobody can open its files. So the
        /// program says it before he goes, and he can share it first.
        2 Nobody,
    }
}

header! {
    /// A space of the asker's account that has no manager.
    #[derive(Copy)]
    UnmanagedSpace {
        1 must space: SpaceId,
        2 must state: SpaceIs,
        3 must others: Others,
    }
}

header! {
    /// The body of the answer for [`WhichSpaces::WithoutManager`], in the order of the numbers of the spaces.
    UnmanagedSpaces {
        1 must spaces: List<UnmanagedSpace, 0, SPACES_MOST>,
    }
}

const _: () = assert!(
    UnmanagedSpaces::MOST <= OwnSpaces::MOST,
    "the answer to `space_list` has the limit of the longer one of its bodies"
);

impl Body for UnmanagedSpaces {
    fn check(&self) -> Result<(), Bad> {
        let spaces = self.spaces.as_slice();
        if spaces.is_sorted_by(|one, next| one.space < next.space) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "spaces" })
        }
    }
}

impl Ask for SpaceList {
    const VERB: Verb = Verb::SpaceList;
    type Answer = SpaceListAnswer;

    /// A list of the spaces of an account is for its members, and never for an app. The node then looks whether the member is an owner or an admin.
    fn right(&self) -> Right {
        match self.which {
            WhichSpaces::Mine => Right::Own,
            WhichSpaces::WithoutManager { .. } => Right::Member,
        }
    }
}

impl Answer for SpaceListAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(OwnSpaces::MOST)
    }
}
