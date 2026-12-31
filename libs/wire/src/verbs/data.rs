//! Packs and the objects of a space's repository: `pack_put`, `pack_commit`, `object_get`, `object_delete`, `object_restore`, `pack_cancel`,
//! `object_list`.
//!
//! An object never changes. The same name with other bytes is refused ([`crate::refuse::Lost::OtherBytes`]), and with the same bytes it is there already.

use azlin_content::{pack::pack_id, PackId, PackName};
use azlin_contract::native::{Right, Verb};
use azlin_regbase::{AccountId, LeaderTime, SpaceId};
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{
        Again, DropId, HeadNumber, MapMark, Named, ObjectClass, ObjectName, RepositoryName,
        RequestId, TreeHash, UploadId,
    },
    limits::{
        NAMES_MOST, OBJECT_MOST, RESTORED_ROWS_MOST, RESTORE_MOST, RESTORE_SIGNERS_MOST,
        TREE_PATH_MOST,
    },
    question::{Answer, Ask},
    values::{
        Count, List, ObjectLength, ReadBytes, ReadLength, Rows, Setting, Signatures, TreePlace,
        TreeRows, WhyNotKnown,
    },
    verbs::{logs::Record, papers::PackReceipts},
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
        5 must map: MapMark,
        /// The class of the name that `pack_commit` will give it. An account that is full can still delete: the deletion is an entry of the repository,
        /// and the node takes that a little beyond the quota. With the class it refuses a file before the body comes. `Records` is a pack with the messages
        /// of a log.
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

    fn right(&self) -> Right {
        Right::Change
    }

    fn body(&self) -> BodyLength {
        BodyLength::Exactly(self.length.get())
    }

    fn check(&self) -> Result<(), Bad> {
        if pack_id(&self.hash) != self.pack {
            return Err(Bad::NotAllowed { field: "pack" });
        }
        // `pack_commit` refuses the name of a drop, so the whole body would be sent and written for nothing.
        if self.class == ObjectClass::Drop {
            return Err(Bad::NotAllowed { field: "class" });
        }
        Ok(())
    }
}

impl Answer for PackPutAnswer {}

// ---- pack_commit ----

words! {
    /// How many servers can be lost at this moment without losing the data.
    MayLose {
        1 NoServer,
        2 OneServer,
        3 TwoServers,
        4 ThreeServers,
    }
}

choice! {
    /// Where the parts of an object are. The server tells it, and it is no proof: the receipts are. Of several objects the worst one counts.
    ///
    /// Example: three servers, one is away. A pack is written to the two others and confirmed, `NotHome { may_lose: NoServer }`. A program that
    /// wants to be careful keeps its own copy until a later question answers `Home`.
    #[derive(Copy)]
    Pieces {
        /// All of them lie where the map puts them.
        1 Home { may_lose: MayLose },
        /// The last ones are still being sent, or a server is away.
        2 NotHome { may_lose: MayLose },
    }
}

header! {
    /// Gives an upload its name. From the answer on it is there for every device. A name of another class than the `pack_put` said is refused with
    /// `bad_request`, field `name`; only the node can compare the two.
    PackCommit {
        1 must space: SpaceId,
        2 must upload: UploadId,
        3 must name: ObjectName,
    }
}

header! {
    /// The body is a [`PackReceipts`]: the servers that have the parts say so themselves, each with its own signature.
    PackCommitAnswer {
        /// `Already` when an object with this name and these bytes was there.
        1 must again: Again,
        /// When it got its name.
        2 must time: LeaderTime,
        /// How safe it is now, and not when it got its name.
        3 must pieces: Pieces,
    }
}

impl Ask for PackCommit {
    const VERB: Verb = Verb::PackCommit;
    type Answer = PackCommitAnswer;

    fn right(&self) -> Right {
        Right::Change
    }

    fn check(&self) -> Result<(), Bad> {
        match self.name {
            ObjectName::Pack { .. } | ObjectName::Repository { .. } => Ok(()),
            ObjectName::Drop { .. } => Err(Bad::NotAllowed { field: "name" }),
        }
    }
}

impl Answer for PackCommitAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(PackReceipts::MOST)
    }
}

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
        /// The length of the body.
        3 must length: ReadBytes,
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
        /// The restore in whose history the entry of this row stands, 0 when there was none. It is signed in the row. Example: restore 2 brings a copy from
        /// before restore 1, so its row says 0.
        4 must before: RestoreEpoch,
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

choice! {
    /// What a restore set back, as `azlin_chain::RestoreOf` signs it.
    #[derive(Copy)]
    RestoreOf {
        /// The whole storage, to a copy. A list that has no row is younger than the copy.
        1 Storage,
        /// The files of this space, to an earlier entry. For every other list it is as if there were no such restore.
        2 Space { space: SpaceId },
    }
}

header! {
    /// The body of the answers to `object_get` for [`Wanted::Restore`] and to `restore_get`, and of the question `restore_as_of`: the record of a restore, and
    /// those of its rows that belong to the space that was asked for, or to the account of whoever asks. The number, the time, what was set back, the count of the rows and the root are signed, under `azlin_chain::RESTORE_RECORD_V2`.
    ///
    /// Example: the storage burnt down on Friday, and the newest copy is of Thursday. A device has seen the entry 10 of a log that ends with 6 now. It
    /// takes the 6 only with this document. A guest of the space gets the rows of this space and does not learn which others there are.
    ///
    /// Nothing in it is checked here but its form. `azlin_chain::verify_record` checks the signatures, the order of the rows and their proofs;
    /// [`crate::restore`] has the way there.
    SignedRestore {
        1 must number: RestoreEpoch,
        2 must time: LeaderTime,
        3 must of: RestoreOf,
        4 must rows: TreeRows,
        5 must root: TreeHash,
        /// Only keys that sign the map of the cluster count, so a signature of the metadata group has no place here.
        6 must signed: List<RestoreSigned, 1, RESTORE_SIGNERS_MOST>,
        /// The team log of the account is among them only for a member of it.
        7 must shown: List<RestoredRow, 0, RESTORED_ROWS_MOST>,
    }
}

impl SignedRestore {
    /// Whether two documents are about one restore: all that is signed is the same. Who signed them and which rows they show may differ.
    #[must_use]
    pub fn says_the_same(&self, other: &SignedRestore) -> bool {
        let signed = |one: &SignedRestore| (one.number, one.time, one.of, one.rows, one.root);
        signed(self) == signed(other)
    }
}

impl Ask for ObjectGet {
    const VERB: Verb = Verb::ObjectGet;
    type Answer = ObjectGetAnswer;

    /// A file that somebody sent to a request is for whoever takes it into the space, as in `inbox_list`. Everybody else reads it there afterwards.
    fn right(&self) -> Right {
        match self.object {
            Wanted::Drop { .. } => Right::Change,
            Wanted::Pack { .. } | Wanted::Repository { .. } | Wanted::Restore { .. } => Right::Open,
        }
    }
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
    /// Hides objects, and deletes them for good when their time is over. The body is a [`Record`] of the log of orders with the order `Delete`: the names,
    /// each with its hash, and the signature of the one who wants it. So everybody can see later who deleted what. The node writes the record and hides
    /// the objects in one step.
    ///
    /// A node hides only what nobody needs: no newest entry, no link, no log.
    ObjectDelete {
        1 must space: SpaceId,
    }
}

header! {
    /// The body is a [`Deletions`].
    ObjectDeleteAnswer {
        /// `Already` when the log of orders has this record. Then nothing happens a second time, and the outcomes say how the objects are now.
        1 must again: Again,
    }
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

words! {
    /// What still needs an object.
    NeededBy {
        /// The newest entry of the files.
        1 Head,
        /// A link that works.
        2 Link,
        /// A log whose messages were packed into it.
        3 Record,
    }
}

choice! {
    /// What became of one object of an `object_delete`.
    #[derive(Copy)]
    Deleted {
        /// It is hidden. `object_restore` can bring it back until its time is over.
        1 Gone,
        2 NotThere,
        3 Locked { held: Held },
        /// The node could not read whether it is there, locked or needed, so it did nothing.
        4 NotKnown { why: WhyNotKnown },
        /// The object with this name has another hash, so it is not the one that somebody meant.
        5 Changed { hash: PackName },
        6 StillNeeded { by: NeededBy },
        /// It is so new that the entry which needs it may still be on its way.
        7 TooFresh { until: LeaderTime },
    }
}

header! {
    /// The body of the answer to `object_delete`: one outcome for each name, in the order of the record.
    Deletions {
        1 must outcomes: List<Deleted, 1, NAMES_MOST>,
    }
}

/// Each name of an order with its outcome.
///
/// # Errors
///
/// Another number of outcomes than names. Which outcome belongs to which name is not known then, so there are no pairs at all.
pub(crate) fn paired<'a, N, O>(
    names: &'a [N],
    outcomes: &'a [O],
) -> Result<Vec<(&'a N, &'a O)>, Bad> {
    if names.len() == outcomes.len() {
        Ok(names.iter().zip(outcomes).collect())
    } else {
        Err(Bad::NotAllowed { field: "outcomes" })
    }
}

impl Deletions {
    /// Each name of the order with its outcome.
    ///
    /// # Errors
    ///
    /// Another number of outcomes than names. Which outcome belongs to which name is not known then, so there are no pairs at all.
    pub fn pairs<'a>(&'a self, names: &'a [Named]) -> Result<Vec<(&'a Named, &'a Deleted)>, Bad> {
        paired(names, self.outcomes.as_slice())
    }
}

impl Ask for ObjectDelete {
    const VERB: Verb = Verb::ObjectDelete;
    type Answer = ObjectDeleteAnswer;

    fn right(&self) -> Right {
        Right::Change
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Record::MOST)
    }
}

impl Answer for ObjectDeleteAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Deletions::MOST)
    }
}

// ---- object_restore ----

header! {
    /// Brings hidden objects back. The body is a [`Record`] of the log of orders with the order `Back`, so the way back stands beside the way out. Whoever
    /// may delete may bring back.
    ObjectRestore {
        1 must space: SpaceId,
    }
}

header! {
    /// The body is a [`Returns`].
    ObjectRestoreAnswer {
        /// See [`ObjectDeleteAnswer`].
        1 must again: Again,
    }
}

choice! {
    /// What became of one object of an `object_restore`.
    #[derive(Copy)]
    Returned {
        /// It is there, whether it was hidden before or not.
        1 There,
        /// It was erased by an order, so nobody can bring it back.
        2 Erased,
        /// There is none with this name and this hash, not even a hidden one.
        3 NotThere,
        4 NotKnown { why: WhyNotKnown },
    }
}

header! {
    /// The body of the answer to `object_restore`: one outcome for each name, in the order of the record.
    Returns {
        1 must outcomes: List<Returned, 1, NAMES_MOST>,
    }
}

impl Returns {
    /// Each name of the order with its outcome.
    ///
    /// # Errors
    ///
    /// See [`Deletions::pairs`].
    pub fn pairs<'a>(&'a self, names: &'a [Named]) -> Result<Vec<(&'a Named, &'a Returned)>, Bad> {
        paired(names, self.outcomes.as_slice())
    }
}

impl Ask for ObjectRestore {
    const VERB: Verb = Verb::ObjectRestore;
    type Answer = ObjectRestoreAnswer;

    fn right(&self) -> Right {
        Right::Change
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Record::MOST)
    }
}

impl Answer for ObjectRestoreAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(Returns::MOST)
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

    fn right(&self) -> Right {
        Right::OwnUpload
    }
}

impl Answer for PackCancelAnswer {}

// ---- object_list ----

choice! {
    /// Where a part of a list begins.
    After {
        1 Start,
        /// After this name, whether an object still has it or not.
        2 Name { name: ObjectName },
    }
}

words! {
    /// Which objects a list has.
    WhichObjects {
        1 There,
        /// Those that somebody deleted and that can still be brought back.
        2 Hidden,
    }
}

header! {
    /// The objects of a space in the order of their names. With it a device finds the packs that a broken upload left, and builds a lost index
    /// of its chunks again.
    ObjectList {
        1 must space: SpaceId,
        2 must class: ObjectClass,
        3 must which: WhichObjects,
        4 must after: After,
        5 must most: Count,
    }
}

words! {
    /// Whether a list goes on.
    Rest {
        1 End,
        /// The next question names the last row of this answer, so this answer has at least one. Where the rows stand in the body (`object_list`,
        /// `head_list`, `log_get`, `inbox_list`, `space_key_get`), the client checks this when it has read the body.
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

    /// The one rule for each list that comes in parts. `rows` are the places of the rows of this part, which are in order ([`Body::check`]), and `after` is
    /// the place that the question named. The result is the place that the next question names, and nothing after the last part.
    ///
    /// # Errors
    ///
    /// A row stood in a part before, or more is to come after a part without any. A client would ask the same question for ever.
    pub(crate) fn next<T: PartialOrd>(
        self,
        mut rows: impl DoubleEndedIterator<Item = T>,
        after: Option<T>,
        field: &'static str,
    ) -> Result<Option<T>, Bad> {
        let first = rows.next();
        if let (Some(first), Some(after)) = (&first, &after) {
            if first <= after {
                return Err(Bad::NotAllowed { field });
            }
        }
        match self {
            Rest::End => Ok(None),
            Rest::More => rows
                .next_back()
                .or(first)
                .map(Some)
                .ok_or(Bad::NotAllowed { field: "rest" }),
        }
    }
}

header! {
    /// The body is an [`Objects`].
    ObjectListAnswer {
        1 must rest: Rest,
    }
}

impl ObjectListAnswer {
    /// The place that the next question names, out of the body of this answer. Nothing when this was the last part.
    ///
    /// # Errors
    ///
    /// The names are not in order, one of them stood in a part before or is of another class than the question, or more is to come after a part without any.
    pub fn next(&self, asked: &ObjectList, body: &Objects) -> Result<Option<After>, Bad> {
        body.check()?;
        let names = || body.objects.as_slice().iter().map(|object| &object.name);
        if !names().all(|name| asked.has_room_for(name)) {
            return Err(Bad::NotAllowed { field: "name" });
        }
        let after = match &asked.after {
            After::Start => None,
            After::Name { name } => Some(name),
        };
        let next = self.rest.next(names(), after, "objects")?;
        Ok(next.map(|name| After::Name { name: name.clone() }))
    }
}

choice! {
    /// Whether an object may be deleted.
    #[derive(Copy)]
    Needed {
        1 Free,
        2 Needed { by: NeededBy },
        /// No entry has named it since this time. When it is long enough ago, it is what a broken upload left.
        3 Unnamed { since: LeaderTime },
    }
}

header! {
    /// One object of a list.
    Listed {
        1 must name: ObjectName,
        2 must length: ObjectLength,
        3 must hash: PackName,
        4 must time: LeaderTime,
        /// For a hidden one: until when it can be brought back.
        5 must hidden_until: Setting<LeaderTime>,
        6 must needed: Needed,
    }
}

header! {
    /// The body of the answer to `object_list`, in the order of the names.
    Objects {
        1 must objects: List<Listed, 0, NAMES_MOST>,
    }
}

impl Body for Objects {
    fn check(&self) -> Result<(), Bad> {
        let objects = self.objects.as_slice();
        if objects.is_sorted_by(|one, next| one.name < next.name) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "objects" })
        }
    }
}

impl ObjectList {
    /// Whether an object with this name can stand in the list.
    fn has_room_for(&self, name: &ObjectName) -> bool {
        match self.class {
            // A pack with the records of a log has the name of a pack.
            ObjectClass::Records => name.class() == ObjectClass::Pack,
            ObjectClass::Pack | ObjectClass::Repository | ObjectClass::Drop => {
                name.class() == self.class
            }
        }
    }
}

impl Ask for ObjectList {
    const VERB: Verb = Verb::ObjectList;
    type Answer = ObjectListAnswer;

    /// The files that came in through requests are listed for the same people as in `inbox_list`.
    fn right(&self) -> Right {
        match self.class {
            ObjectClass::Drop => Right::Change,
            ObjectClass::Pack | ObjectClass::Repository | ObjectClass::Records => Right::Read,
        }
    }

    fn check(&self) -> Result<(), Bad> {
        match &self.after {
            After::Name { name } if !self.has_room_for(name) => {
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

/// Whether each object stands once and in order, so there is one way to write the list.
pub(crate) fn names_rise(names: &[Named], field: &'static str) -> Result<(), Bad> {
    if names.is_sorted_by(|one, next| one.name < next.name) {
        Ok(())
    } else {
        Err(Bad::NotAllowed { field })
    }
}
