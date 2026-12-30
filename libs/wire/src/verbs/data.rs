//! Packs and the objects of a space's repository: `pack_put`, `pack_commit`, `object_get`, `object_delete`, `pack_cancel`, `object_list`.

use azlin_content::{pack::pack_id, PackId, PackName};
use azlin_contract::native::Verb;
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

use crate::{
    bad::Bad,
    body::BodyLength,
    head::Header,
    ids::{
        DropId, HeadNumber, LogName, MapEpoch, ObjectName, ObjectVersion, RecordNumber,
        RepositoryName, RequestId, TreeHash, UploadId,
    },
    limits::{
        NAMES_MOST, OBJECT_MOST, RESTORED_ROWS_MOST, RESTORE_MOST, RESTORE_SIGNERS_MOST,
        TREE_PATH_MOST,
    },
    question::{Answer, Ask},
    values::{
        Count, List, ObjectLength, ReadBytes, ReadLength, Rows, Signatures, TreePlace, TreeRows,
        WhyNotKnown,
    },
};

// ---- pack_put ----

header! {
    /// Sends the bytes of a pack. Nobody sees it before its `pack_commit`.
    PackPut {
        1 must space: SpaceId,
        /// The first 16 bytes of `hash`.
        2 must pack: PackId,
        /// The length of the body.
        3 must length: ObjectLength,
        /// The BLAKE3 hash of the body.
        4 must hash: PackName,
        /// The map by which the client chose this node.
        5 must map: MapEpoch,
        /// The class of the name that `pack_commit` will give it. An account that is full can still delete: the deletion is an entry of the repository,
        /// and the node takes that a little beyond the quota. With the class it refuses a file before the body comes.
        6 must class: ObjectClass,
    }
}

words! {
    /// How much of a pack was written before the node answered.
    Kept {
        /// So many shards that the pack outlives the failures that its layout promises. The rest follows without the client.
        1 Enough,
        2 All,
    }
}

header! {
    PackPutAnswer {
        1 must upload: UploadId,
        2 must kept: Kept,
    }
}

impl Ask for PackPut {
    const VERB: Verb = Verb::PackPut;
    type Answer = PackPutAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::Exactly(self.length.get())
    }

    fn check(&self) -> Result<(), Bad> {
        if pack_id(&self.hash) != self.pack {
            return Err(Bad::NotAllowed { field: "pack" });
        }
        match self.class {
            ObjectClass::Pack | ObjectClass::Repository => Ok(()),
            // `pack_commit` refuses the name of a drop, so the whole body would be sent and written for nothing.
            ObjectClass::Drop => Err(Bad::NotAllowed { field: "class" }),
        }
    }
}

impl Answer for PackPutAnswer {}

// ---- pack_commit ----

choice! {
    /// What has to be true for a new version to count.
    #[derive(Copy)]
    Condition {
        /// There is no object of this name.
        1 New,
        /// The object has this version.
        2 Replaces { version: ObjectVersion },
        /// Nothing: whatever is there, this one is the next version.
        3 Any,
    }
}

choice! {
    /// Whether a pack takes the place of records of a log.
    #[derive(Copy)]
    Covers {
        1 Nothing,
        /// The pack has all records of this log up to this one, so the node deletes them there. This is how a log becomes shorter.
        2 Log { log: LogName, through: RecordNumber },
    }
}

header! {
    /// Gives an upload its name. From the answer on it is there for every device. A name of another class than the `pack_put` said is refused with
    /// `bad_request`, field `name`; only the node can compare the two.
    PackCommit {
        1 must space: SpaceId,
        2 must upload: UploadId,
        3 must name: ObjectName,
        4 must condition: Condition,
        5 must covers: Covers,
    }
}

header! {
    PackCommitAnswer {
        1 must version: ObjectVersion,
        2 must time: LeaderTime,
    }
}

impl Ask for PackCommit {
    const VERB: Verb = Verb::PackCommit;
    type Answer = PackCommitAnswer;

    fn check(&self) -> Result<(), Bad> {
        match self.name {
            ObjectName::Pack { .. } | ObjectName::Repository { .. } => Ok(()),
            ObjectName::Drop { .. } => Err(Bad::NotAllowed { field: "name" }),
        }
    }
}

impl Answer for PackCommitAnswer {}

// ---- object_get ----

choice! {
    /// How much of an object, from a place on.
    #[derive(Copy)]
    HowMuch {
        1 ToTheEnd,
        /// So many bytes, or fewer when the object ends before.
        2 Bytes { count: ReadLength },
    }
}

choice! {
    /// What `object_get` reads: an object of the space, or the record of a restore.
    Wanted {
        1 Pack { id: PackId },
        2 Repository { name: RepositoryName },
        3 Drop { request: RequestId, drop: DropId },
        /// The signed record of the restore with this number, and what it says about this space, with the proofs that it does. A device that reads a higher
        /// `restores` in the answer to `head_get` than it remembers asks for it, and believes the number only when all of this verifies. For a number
        /// that the cluster never announced the answer is `not_found`. The body is a [`SignedRestore`].
        4 Restore { number: RestoreEpoch },
    }
}

impl Wanted {
    /// The most bytes that it can have as a whole.
    #[must_use]
    pub const fn most(&self) -> u64 {
        match self {
            Wanted::Pack { .. } | Wanted::Repository { .. } | Wanted::Drop { .. } => {
                OBJECT_MOST as u64
            }
            Wanted::Restore { .. } => RESTORE_MOST as u64,
        }
    }
}

impl From<ObjectName> for Wanted {
    fn from(name: ObjectName) -> Wanted {
        match name {
            ObjectName::Pack { id } => Wanted::Pack { id },
            ObjectName::Repository { name } => Wanted::Repository { name },
            ObjectName::Drop { request, drop } => Wanted::Drop { request, drop },
        }
    }
}

header! {
    /// Reads an object or a part of it.
    ObjectGet {
        1 must space: SpaceId,
        2 must object: Wanted,
        3 must from: ReadBytes,
        4 must much: HowMuch,
    }
}

header! {
    /// The body is the part. When it breaks off, the stream ends with a reset.
    ObjectGetAnswer {
        /// The length of the whole object.
        1 must whole: ReadLength,
        /// The BLAKE3 hash of the whole object. A part cannot be checked with it.
        2 must hash: PackName,
        3 must version: ObjectVersion,
        /// The length of the body.
        4 must length: ReadBytes,
    }
}

impl ObjectGetAnswer {
    /// Whether this is an answer to `asked`: no more than such an object can have, and as much of it as was asked for. A client looks here before
    /// it takes memory for the body.
    ///
    /// # Errors
    ///
    /// [`Bad::TooLong`], or a `length` that is not the part that was asked for.
    pub fn answers(&self, asked: &ObjectGet) -> Result<(), Bad> {
        let (whole, most) = (self.whole.get(), asked.object.most());
        if whole > most {
            return Err(Bad::TooLong { bytes: whole, most });
        }
        let rest = whole.saturating_sub(asked.from.get());
        let part = match asked.much {
            HowMuch::ToTheEnd => rest,
            HowMuch::Bytes { count } => rest.min(count.get()),
        };
        if self.length.get() == part {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "length" })
        }
    }
}

// ---- the body of object_get for a restore ----

choice! {
    /// What was left after a restore of one log. There is no row for a log that the restore does not have.
    #[derive(Copy)]
    Survived {
        /// The team log of the account ends with this entry.
        1 TeamLog { account: AccountId, seq: ChainSeq, hash: Hash48 },
        /// The chain of the space ends with this entry.
        2 SpaceChain { space: SpaceId, seq: ChainSeq, hash: Hash48 },
        /// The log of the space ends with this entry, so its files are what the entry says. The hash is that of the opened entry, not the one in a head.
        3 SpaceLog { space: SpaceId, number: HeadNumber, hash: Hash48 },
        /// The space was there and had no entry yet.
        4 EmptyLog { space: SpaceId },
    }
}

header! {
    /// A row of a restore with the proof that it stands in the signed tree.
    RestoredRow {
        1 must row: Survived,
        2 must place: TreePlace,
        /// The hashes beside the way from the row to the root, beginning at the row.
        3 must path: List<TreeHash, 0, TREE_PATH_MOST>,
    }
}

header! {
    /// Who signed a restore, and the signature.
    RestoreSigned {
        /// The name of the key, `azlin_cluster_map::MapKeyId`: a SHA-384 hash.
        1 must key: Hash48,
        2 must signatures: Signatures,
    }
}

header! {
    /// The body of the answer to `object_get` for [`Wanted::Restore`], and of the question `restore_as_of`: the record of a restore, and those of its rows that belong to the space that was
    /// asked for. The number, the time, the count of the rows and the root are what is signed, under `azlin_chain::RESTORE_RECORD_V1`.
    ///
    /// Example: the storage burnt down on Friday, and the newest copy is of Thursday. A device has seen the entry 10 of a log that ends with 6 now. It
    /// takes the 6 only with this document. A guest of the space gets the rows of this space and does not learn which others there are.
    ///
    /// Nothing in it is checked here but its form. `azlin_chain::verify_record` checks the signatures, the order of the rows and their proofs;
    /// [`crate::restore`] has the way there.
    SignedRestore {
        1 must number: RestoreEpoch,
        2 must time: LeaderTime,
        3 must rows: TreeRows,
        4 must root: TreeHash,
        /// Only keys that sign the map of the cluster count, so a signature of the metadata group has no place here.
        5 must signed: List<RestoreSigned, 1, RESTORE_SIGNERS_MOST>,
        /// The team log of the account is among them only for a member of it.
        6 must shown: List<RestoredRow, 0, RESTORED_ROWS_MOST>,
    }
}

impl SignedRestore {
    /// Whether two documents are about one restore: all that is signed is the same. Who signed them and which rows they show may differ.
    #[must_use]
    pub fn says_the_same(&self, other: &SignedRestore) -> bool {
        let signed = |one: &SignedRestore| (one.number, one.time, one.rows, one.root);
        signed(self) == signed(other)
    }
}

impl Ask for ObjectGet {
    const VERB: Verb = Verb::ObjectGet;
    type Answer = ObjectGetAnswer;
}

impl Answer for ObjectGetAnswer {
    fn body(&self) -> BodyLength {
        match self.length.get() {
            0 => BodyLength::None,
            length => BodyLength::Exactly(length),
        }
    }

    fn check(&self) -> Result<(), Bad> {
        if self.length.get() <= self.whole.get() {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "length" })
        }
    }
}

// ---- object_delete ----

header! {
    /// Deletes objects. The names are in the body, a [`ObjectDeleteBody`]: 1,000 of them do not fit into a header.
    ObjectDelete {
        1 must space: SpaceId,
    }
}

header! {
    /// The body of `object_delete`.
    ObjectDeleteBody {
        1 must names: List<ObjectName, 1, NAMES_MOST>,
    }
}

header! {
    /// The body is a [`Deletions`].
    ObjectDeleteAnswer {}
}

choice! {
    /// Until when an object cannot be deleted.
    #[derive(Copy)]
    Held {
        1 Until { time: LeaderTime },
        /// Until somebody lifts a legal hold.
        2 LegalHold,
    }
}

choice! {
    /// What became of one object of an `object_delete`.
    #[derive(Copy)]
    Deleted {
        /// It was there, and it is gone.
        1 Gone,
        2 NotThere,
        3 Locked { held: Held },
        /// The node could not read whether it is there or locked, so it deleted nothing.
        4 NotKnown { why: WhyNotKnown },
    }
}

header! {
    /// The body of the answer to `object_delete`: one outcome for each name, in the order of the question.
    Deletions {
        1 must outcomes: List<Deleted, 1, NAMES_MOST>,
    }
}

impl Deletions {
    /// Each name with its outcome.
    ///
    /// # Errors
    ///
    /// Another number of outcomes than names. Which outcome belongs to which name is not known then, so there are no pairs at all.
    pub fn pairs<'a>(
        &'a self,
        asked: &'a ObjectDeleteBody,
    ) -> Result<Vec<(&'a ObjectName, &'a Deleted)>, Bad> {
        let (names, outcomes) = (asked.names.as_slice(), self.outcomes.as_slice());
        if names.len() == outcomes.len() {
            Ok(names.iter().zip(outcomes).collect())
        } else {
            Err(Bad::NotAllowed { field: "outcomes" })
        }
    }
}

impl Ask for ObjectDelete {
    const VERB: Verb = Verb::ObjectDelete;
    type Answer = ObjectDeleteAnswer;

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(ObjectDeleteBody::MOST)
    }
}

impl Answer for ObjectDeleteAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Deletions::MOST)
    }
}

// ---- pack_cancel ----

header! {
    /// Ends an upload. What was sent of it is garbage from now on and was never visible.
    PackCancel {
        1 must upload: UploadId,
    }
}

words! {
    /// What became of an upload that somebody cancelled.
    Cancelled {
        /// It was open, and it is gone.
        1 Now,
        /// There is none with this id: it ended before, or it never was.
        2 NotThere,
        /// Its `pack_commit` was faster. The object is there and stays.
        3 Committed,
    }
}

header! {
    PackCancelAnswer {
        1 must outcome: Cancelled,
    }
}

impl Ask for PackCancel {
    const VERB: Verb = Verb::PackCancel;
    type Answer = PackCancelAnswer;
}

impl Answer for PackCancelAnswer {}

// ---- object_list ----

words! {
    /// The kinds of objects of a space.
    ObjectClass {
        1 Pack,
        2 Repository,
        3 Drop,
    }
}

impl ObjectName {
    #[must_use]
    pub const fn class(&self) -> ObjectClass {
        match self {
            ObjectName::Pack { .. } => ObjectClass::Pack,
            ObjectName::Repository { .. } => ObjectClass::Repository,
            ObjectName::Drop { .. } => ObjectClass::Drop,
        }
    }
}

choice! {
    /// Where a part of a list begins.
    After {
        1 Start,
        /// After this name, whether an object still has it or not.
        2 Name { name: ObjectName },
    }
}

header! {
    /// The objects of a space in the order of their names. With it a device finds the packs that a broken upload left, and builds a lost index
    /// of its chunks again.
    ObjectList {
        1 must space: SpaceId,
        2 must class: ObjectClass,
        3 must after: After,
        4 must most: Count,
    }
}

words! {
    /// Whether a list goes on.
    Rest {
        1 End,
        /// The next question names the last row of this answer, so this answer has at least one.
        2 More,
    }
}

impl Rest {
    /// # Errors
    ///
    /// More is to come, and there is no row that the next question could name. A client would ask the same question for ever.
    pub(crate) fn check(self, rows: Rows) -> Result<(), Bad> {
        match self {
            Rest::More if rows.get() == 0 => Err(Bad::NotAllowed { field: "rest" }),
            Rest::More | Rest::End => Ok(()),
        }
    }
}

header! {
    /// The body is a [`Objects`].
    ObjectListAnswer {
        1 must rest: Rest,
    }
}

header! {
    /// One object of a list.
    Listed {
        1 must name: ObjectName,
        2 must length: ObjectLength,
        3 must version: ObjectVersion,
        4 must time: LeaderTime,
    }
}

header! {
    /// The body of the answer to `object_list`.
    Objects {
        1 must objects: List<Listed, 0, NAMES_MOST>,
    }
}

impl Ask for ObjectList {
    const VERB: Verb = Verb::ObjectList;
    type Answer = ObjectListAnswer;

    fn check(&self) -> Result<(), Bad> {
        match &self.after {
            After::Name { name } if name.class() != self.class => {
                Err(Bad::NotAllowed { field: "after" })
            }
            After::Name { .. } | After::Start => Ok(()),
        }
    }
}

impl Answer for ObjectListAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Objects::MOST)
    }
}
