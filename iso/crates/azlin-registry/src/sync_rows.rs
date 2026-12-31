//! What the registry knows about the files and the logs of a space: the heads, what needs an object, what was deleted and until when it
//! can come back, the records of the logs, locks and holds.
//!
//! The bytes of the files are not here. They lie on the disks of the servers, and the tables of the objects say where. These rows say what
//! may be done with them. Both are in one database, so an order changes both or neither. Example: somebody deletes a pack. The record that
//! says who it was gets its number in the same step in which the pack is hidden.
//!
//! | row | key inside the account | what |
//! |---|---|---|
//! | [`SyncFact::Account`] | - | how many bytes the logs of the account have, and how many spaces were made in it |
//! | [`SyncFact::Person`] | person | how many of both are his, and how fast he writes new heads |
//! | [`SyncFact::Now`] | space | the newest head, the newest restore, how many holds lie on the whole space |
//! | [`SyncFact::Head`] | space, number | one head as it was |
//! | [`SyncFact::Object`] | space, name | who needs an object, its locks, whether it was deleted |
//! | [`SyncFact::LogEnd`] | space, log | how far a log goes |
//! | [`SyncFact::Record`] | space, log, number | one signed record |
//! | [`SyncFact::Same`] | space, log, hash of a record | its number, so that a record that is sent twice stands there once |
//! | [`SyncFact::Packed`] | space, log, first number | which records lie in a pack now |
//! | [`SyncFact::Hold`] | space, number of the order | a legal hold |
//! | [`SyncFact::Waits`] | space, number of the order | an order that counts after 48 hours |
//! | [`SyncFact::Restore`] | space, number of the restore | what the operator signed when he set the space back |
//! | [`SyncFact::Ends`] | space, number of the key | how far each log went when the key was made, and how far its author had read the logs of the guests' accounts |
//! | [`SyncFact::SetsBack`] | space | how far the servers are with setting the files back |
//! | [`SyncFact::OfTeam`] | number of the restore | what the operator signed when the team log of the account was set back |
//!
//! Two kinds are not about one account. They stand under [`CLUSTER`], which no account can have as its number:
//!
//! | row | key | what |
//! |---|---|---|
//! | [`SyncFact::Restores`] | - | the numbers of the newest restores |
//! | [`SyncFact::Signed`] | number of the restore | the signatures of its record: one record can be about many spaces |
//!
//! They are one table, `reg_sync_row`. The bytes of a key sort like the key itself, so the records of one log lie behind each other.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use azlin_content::pack::pack_id;
use azlin_content::{PackId, PackName};
use azlin_links::PublicLinkId;
use azlin_regbase::{
    AccountId, DeviceId, DropId, LeaderTime, LogIndex, LogName, MemberId, Named, ObjectName,
    RecordNumber, RecordPlace, RepositoryName, RequestId, SpaceId,
};
use azlin_seams::{ByteCount, Epoch, Hash48, Hash48Writer, RestoreEpoch, Span};
use azlin_sync_node::{
    BeforeRecord, HoldOn, LockKind, WhichLog, HEAD_MAX, ORDER_NAMES_MOST, RECORD_OVERHEAD,
};
use azlin_wire::head::Header;
use azlin_wire::ids::{HeadHash, HeadNumber};
use azlin_wire::limits::{LOG_ENDS_BODY_MOST, RESTORE_MOST, TIME_MOST};
use azlin_wire::verbs::{GuestPlaces, Record};

use crate::canon::{Canon, Reader, Writer};
use crate::columns::{Column, ColumnKind, TimeKind};
use crate::error::{CanonError, StoreError};
use crate::store::{PageLimit, RegistryRead};

/// The name of a pack among the objects of a space.
#[must_use]
pub fn pack_object(pack: &PackName) -> ObjectName {
    ObjectName::Pack { id: pack_id(pack) }
}

/// The domain of [`sync_rows_digest`].
const SYNC_ROWS_DOMAIN: &str = "azlin-account-sync-rows-v1";

/// The longest name of a part of a repository. `RepositoryName` takes no longer one.
const NAME_MOST: usize = 255;

/// The most bytes of a record with its signatures. An order can have the answers of passkeys beside them.
const RECORD_ROW_MOST: usize = <Record as Header>::MOST as usize;

// ---- the keys ----

/// The key of a row inside its space.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SyncPart {
    Now,
    Head(HeadNumber),
    Object(ObjectName),
    LogEnd(WhichLog),
    Record(WhichLog, RecordNumber),
    Same(WhichLog, SameHash),
    Packed(WhichLog, RecordNumber),
    Hold(RecordNumber),
    Waits(RecordNumber),
    Restore(RestoreEpoch),
    Ends(Epoch),
    SetsBack,
}

/// Whoever writes into the spaces of an account. All devices of a person count together: a second laptop gives him no second share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Person {
    /// Somebody of the account itself, or a guest out of another one.
    Member {
        account: AccountId,
        member: MemberId,
    },
    /// All who opened the same link. Each browser draws a new key for itself, so one of them alone cannot be counted.
    Visitors { link: PublicLinkId },
}

/// The key of a row inside its account.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SyncRowKey {
    Account,
    Person(Person),
    Of(SpaceId, SyncPart),
    Restores,
    Signed(RestoreEpoch),
    OfTeam(RestoreEpoch),
}

/// Where the rows stand that are not about one account. The number of an account is drawn with 128 random bits or is a hash, so it is never this.
pub const CLUSTER: AccountId = AccountId::from_bytes([0; 16]);

/// The BLAKE3 hash of the signed text of a record. Only the registry uses it, to find the same record again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SameHash([u8; 32]);

impl SameHash {
    #[must_use]
    pub fn of(text: &[u8]) -> SameHash {
        SameHash(*blake3::hash(text).as_bytes())
    }
}

// ---- the rows ----

/// What all people of an account use together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountUses {
    /// The bytes of all records with a name that no pack has yet. The text of a record counts, and its signatures too. Records that a pack has stay
    /// here for a while, and they count as a part of that pack.
    ///
    /// Orders are not in it. Otherwise somebody fills the logs with messages, and a manager can no longer stop the order to erase everything.
    pub bytes: ByteCount,
    /// The spaces that were made in it. An archived one counts too, because its rows stay.
    pub spaces: u32,
}

impl AccountUses {
    /// An account in which nobody has done anything yet.
    pub const NOTHING: AccountUses = AccountUses {
        bytes: ByteCount::ZERO,
        spaces: 0,
    };
}

/// What one person uses of the things that the whole account shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersonRow {
    pub person: Person,
    /// His part of [`AccountUses::bytes`].
    pub logs: ByteCount,
    /// When the last of his heads is paid off. Each one takes 30 seconds, and he may be ahead by a good number of them.
    pub heads: LeaderTime,
    /// The spaces that he has made in this account.
    pub spaces: u32,
}

impl PersonRow {
    /// Somebody who has not done anything in this account yet.
    #[must_use]
    pub const fn new(person: Person) -> PersonRow {
        PersonRow {
            person,
            logs: ByteCount::ZERO,
            heads: LeaderTime::from_secs(0),
            spaces: 0,
        }
    }
}

/// A head that is or was the newest one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadPlace {
    pub number: HeadNumber,
    pub hash: HeadHash,
    pub time: LeaderTime,
}

/// The heads that are still there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeptHeads {
    pub oldest: HeadNumber,
    pub newest: HeadPlace,
}

/// What holds for a whole space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpaceSync {
    /// `None`: the space has no head yet.
    pub heads: Option<KeptHeads>,
    /// The newest restore that touched this space.
    pub restores: RestoreEpoch,
    /// How many holds lie on the whole space.
    pub holds: u32,
    /// How many logs with a name the space has.
    pub logs: u32,
}

impl SpaceSync {
    /// A space in which nobody has written yet.
    pub const EMPTY: SpaceSync = SpaceSync {
        heads: None,
        restores: RestoreEpoch::ZERO,
        holds: 0,
        logs: 0,
    };
}

/// The numbers of the newest restores, of the group and not of one account.
///
/// Example: the storage came back out of a copy with the restore 7. Later the operator set the files of one space back with the restore 9. Then a
/// restore needs a number above 9, and the numbers of new messages begin with 7: every log is still there as it was before the 9.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewestRestores {
    /// The newest one of both kinds. The next restore has a number above it.
    pub any: RestoreEpoch,
    /// The newest one of the whole storage.
    pub of_storage: RestoreEpoch,
}

impl NewestRestores {
    /// A storage that never was set back.
    pub const NONE: NewestRestores = NewestRestores {
        any: RestoreEpoch::ZERO,
        of_storage: RestoreEpoch::ZERO,
    };
}

/// Who wrote a head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadWriter {
    Device(DeviceId),
    /// The operator, with a restore.
    Operator,
}

/// Until when a head stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadStays {
    /// It is the newest one.
    Newest,
    /// A newer one took its place, and its time is over then.
    Until(LeaderTime),
}

/// One head as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadRow {
    pub at: HeadPlace,
    pub writer: HeadWriter,
    /// The number of the space key with which it was written.
    pub key_epoch: Epoch,
    /// The newest restore of the space when it was written.
    pub restores: RestoreEpoch,
    /// The head whose value a restore brought back with this one.
    pub restored: Option<HeadNumber>,
    /// The lock that the rule of the space for new objects gave it.
    pub locked: Option<Lock>,
    pub stays: HeadStays,
    /// The bytes of the head. The registry cannot read them.
    pub value: Vec<u8>,
}

/// Whether a state of the files needs an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByHead {
    /// No head has ever named it.
    Never,
    /// Since this head.
    Needs { since: HeadNumber },
    /// The states from `since` on needed it, until the head `by` said that it is free.
    Freed {
        since: HeadNumber,
        by: HeadNumber,
        time: LeaderTime,
    },
}

/// A lock on one object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lock {
    pub kind: LockKind,
    /// The first moment at which the object may go again.
    pub until: LeaderTime,
}

/// The locks on one object, one of each kind. A strict lock for a year does not make a softer one for ten years stricter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Locks {
    pub governance: Option<LeaderTime>,
    pub compliance: Option<LeaderTime>,
    /// The newest order that makes the first one shorter, or takes it away, when its time has come. A newer order for a longer lock takes it
    /// back.
    pub shorter: Option<RecordNumber>,
}

impl Locks {
    /// An object without a lock.
    pub const NONE: Locks = Locks {
        governance: None,
        compliance: None,
        shorter: None,
    };

    /// Until when nobody may delete the object. `None`: no lock counts at `now`.
    #[must_use]
    pub fn until(&self, now: LeaderTime) -> Option<LeaderTime> {
        self.governance
            .max(self.compliance)
            .filter(|until| *until > now)
    }

    /// Until when not even an order to erase the object counts.
    #[must_use]
    pub fn strict_until(&self, now: LeaderTime) -> Option<LeaderTime> {
        self.compliance.filter(|until| *until > now)
    }

    /// The same with one more lock. A lock never makes an older one of its kind shorter.
    #[must_use]
    pub fn and(self, lock: Lock) -> Locks {
        let later = |old: Option<LeaderTime>| old.max(Some(lock.until));
        match lock.kind {
            LockKind::Governance => Locks {
                governance: later(self.governance),
                shorter: None,
                ..self
            },
            LockKind::Compliance => Locks {
                compliance: later(self.compliance),
                ..self
            },
        }
    }
}

/// Whether somebody has deleted an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    No,
    /// It can come back until this time.
    Hidden {
        since: LeaderTime,
        until: LeaderTime,
    },
    /// Somebody ordered to erase it. Nobody can read it any more, and the order `by` still waits.
    Erasing {
        by: RecordNumber,
        /// Until when it could have come back, if it was deleted already. When the order is stopped, it is deleted as before.
        hidden: Option<(LeaderTime, LeaderTime)>,
    },
    /// Its time was over, so its bytes are gone.
    Purged {
        at: LeaderTime,
    },
    /// Its bytes are gone, by an order to erase it.
    Erased {
        at: LeaderTime,
    },
}

/// What the registry knows about one object, beside what the tables of the objects say. An object that nobody has named, locked or deleted
/// has no row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectRow {
    pub object: Named,
    pub by_head: ByHead,
    /// How many links open it.
    pub links: u32,
    /// The log whose records lie in it. The records of two logs are never in one pack: the running hash of a pack begins in one of them.
    pub log: Option<LogName>,
    pub locks: Locks,
    /// How many holds lie on it, without the ones on the whole space.
    pub holds: u32,
    pub gone: Gone,
    /// What a restore of the files has prepared here.
    pub prepared: Option<Prepared>,
}

/// What a restore does with one object. The files of a space are set back in many steps, because a space can have a million objects. Until the last
/// step the old state counts, and this here says what the object is afterwards. It counts as soon as the row [`SyncFact::Restore`] with the same number
/// is there. When that row never comes, the regular work takes this away again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prepared {
    pub restore: RestoreEpoch,
    pub then: Then,
    /// The object was deleted, and the restore has shown it again already. When the restore ends without effect, it is deleted as before: since when,
    /// and until when it can come back.
    pub hidden: Option<(LeaderTime, LeaderTime)>,
    /// When the regular work looks at it.
    pub look: LeaderTime,
}

/// Whether the state that comes back needs the object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    Needed,
    Free,
}

impl ObjectRow {
    /// An object about which nobody has said anything.
    #[must_use]
    pub const fn new(object: Named) -> ObjectRow {
        ObjectRow {
            object,
            by_head: ByHead::Never,
            links: 0,
            log: None,
            locks: Locks::NONE,
            holds: 0,
            gone: Gone::No,
            prepared: None,
        }
    }
}

/// How far a log goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogEndRow {
    pub log: WhichLog,
    pub end: RecordPlace,
    pub time: LeaderTime,
    /// The newest pack with records of it. `None`: nobody has tidied up yet.
    pub packed: Option<PackedEnd>,
    /// The newest record that is only in a pack and no longer here.
    pub gone: Option<RecordNumber>,
}

/// The newest pack with records of a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedEnd {
    /// The key of its [`PackedRow`].
    pub first: RecordNumber,
    /// Its last record. What comes after it stands here.
    pub through: RecordPlace,
}

/// One record of a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordRow {
    pub log: WhichLog,
    pub place: RecordPlace,
    pub time: LeaderTime,
    /// The record with its signatures, in the form in which it goes to every device (`azlin_wire::verbs::Record`).
    pub record: Vec<u8>,
}

impl RecordRow {
    /// What the record counts against the limit for all logs of an account.
    #[must_use]
    pub fn size(&self) -> ByteCount {
        RECORD_OVERHEAD.saturating_add(ByteCount::of_len(self.record.len()))
    }
}

/// Where a record stands that somebody could send again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SameRow {
    pub log: WhichLog,
    pub text: SameHash,
    pub number: RecordNumber,
}

/// Records of a log that lie in a pack.
///
/// A device adds the records of this week to the pack of last week by making a new pack with both. Then there are two of these rows: each says
/// when its own records leave the registry, and the newer one names the pack that has them all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackedRow {
    pub log: WhichLog,
    /// The number behind the last record of the older pack, or 1. No record from here on was in a pack before.
    pub first: RecordNumber,
    /// The place before the first record in the pack. With the records of an older pack in it, that is long before `first`.
    pub from: BeforeRecord,
    pub through: RecordPlace,
    pub pack: PackName,
    /// The sum over all records in the pack, see [`Sum`].
    pub sum: Sum,
    /// Until when the records from `first` to `through` are still here too.
    pub rows: PackedRows,
}

/// Whether the records of a packed stretch are still in the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackedRows {
    Until(LeaderTime),
    Gone,
}

/// A sum over records, one after the other, each with all its bytes. The running hash of a log leaves the signatures out, and this one does
/// not: a pack in which somebody changed one signature has another sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sum([u8; 32]);

impl Sum {
    /// The sum over no record.
    pub const START: Sum = Sum([0; 32]);

    /// The sum with one more record. The number and the time go in too: they stand in the pack.
    #[must_use]
    pub fn and(self, number: RecordNumber, time: LeaderTime, record: &[u8]) -> Sum {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.0);
        hasher.update(&number.get().to_be_bytes());
        hasher.update(&time.as_secs().to_be_bytes());
        hasher.update(record);
        Sum(*hasher.finalize().as_bytes())
    }
}

/// Whether a hold is still meant to stay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldEnds {
    /// Nobody has ordered its end.
    Open,
    /// The order `by` ends it when its time has come.
    Ordered { by: RecordNumber },
}

/// A legal hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldRow {
    /// The record that began it.
    pub place: RecordPlace,
    pub since: LeaderTime,
    /// The whole space, or those of the named objects that were there.
    pub on: HoldOn,
    pub ends: HoldEnds,
}

/// What an order does when its time has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Waiting {
    Lock {
        names: Vec<Named>,
        lock: Lock,
    },
    Erase {
        names: Vec<Named>,
    },
    HoldEnd {
        hold: RecordNumber,
    },
    /// It waits no longer, and it did nothing: whoever gave it could not give it any more when its time had come. The row stays beside the record, so
    /// that whoever reads the log of orders sees it. Its time is the moment at which that was found out.
    WithoutEffect,
}

/// An order that waits, so that a manager can stop it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaitRow {
    pub place: RecordPlace,
    pub until: LeaderTime,
    pub what: Waiting,
}

impl WaitRow {
    /// When the order counts. `None`: it does not wait any more.
    #[must_use]
    pub const fn waits_until(&self) -> Option<LeaderTime> {
        match self.what {
            Waiting::Lock { .. } | Waiting::Erase { .. } | Waiting::HoldEnd { .. } => {
                Some(self.until)
            }
            Waiting::WithoutEffect => None,
        }
    }

    /// The same for one object of the order. `None` also when the order never waited for this one, for example because of a hold.
    #[must_use]
    pub fn waits_for(&self, named: &Named) -> Option<LeaderTime> {
        match &self.what {
            Waiting::Lock { names, .. } | Waiting::Erase { names } => {
                names.contains(named).then_some(self.until)
            }
            Waiting::HoldEnd { .. } | Waiting::WithoutEffect => None,
        }
    }
}

/// How far the servers are with setting the files of a space back.
///
/// First they count what cannot come back, so that the operator hears it before anything changed. Then they prepare the objects, see [`Prepared`]. The
/// last step writes the new head and takes this row away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetsBackRow {
    pub number: RestoreEpoch,
    /// The head that is the newest one.
    pub now: HeadNumber,
    /// The head whose files come back.
    pub from: HeadNumber,
    pub part: SettingBack,
    /// The object that was looked at last. `None`: the part has just begun.
    pub after: Option<ObjectName>,
    /// How many objects cannot come back.
    pub gone: u64,
    /// When the last step was done.
    pub time: LeaderTime,
}

/// The two parts of the work before the last step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingBack {
    Counts,
    Prepares,
}

impl SetsBackRow {
    /// For how long nobody writes a new head after a step. The next step comes at once, so this ends early only when the server is gone that asks for
    /// the steps.
    pub const QUIET: Span = Span::minutes(1);
    /// When a restore that did not go on is given up.
    pub const GIVEN_UP: Span = Span::hours(1);

    /// Until when nobody writes a new head.
    #[must_use]
    pub fn quiet_until(&self) -> LeaderTime {
        later(self.time, SetsBackRow::QUIET)
    }

    /// When it is given up. What it has prepared is taken back then.
    #[must_use]
    pub fn given_up(&self) -> LeaderTime {
        later(self.time, SetsBackRow::GIVEN_UP)
    }
}

/// The time so much later, and never one that no message can carry.
pub(crate) fn later(time: LeaderTime, by: Span) -> LeaderTime {
    let last = LeaderTime::from_secs(TIME_MOST);
    time.checked_add(by).map_or(last, |later| later.min(last))
}

/// Whether the files of a space are back after a restore. The rows about them come first, and the files one by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesBack {
    /// Some may still be missing here, and come out of the copy.
    OnTheWay,
    /// Whatever is not there now does not come any more.
    All,
}

/// The signed record of a restore, with the rows about this space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestoreRow {
    pub number: RestoreEpoch,
    /// The document as it came (`azlin_wire::verbs::SignedRestore`). Signatures that came later stand in the [`SignedRow`].
    pub document: Vec<u8>,
    /// The head that `restore_as_of` made. `None`: the whole storage was brought back from a copy.
    pub head: Option<HeadPlace>,
    /// `restore_as_of` brings no file from elsewhere, so there all of them are here.
    pub files: FilesBack,
}

/// The record of a restore for everybody ([`SyncFact::Signed`]), or for one account ([`SyncFact::OfTeam`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRow {
    pub number: RestoreEpoch,
    /// An `azlin_wire::verbs::SignedRestore`. In the row for everybody `shown` is empty, and later signatures are added there. In the row of an
    /// account it has one row: how far its team log goes. An account without a space has no other place for it.
    pub document: Vec<u8>,
}

/// The tables that a device sent beside the entry of a new key, byte for byte: the entry names their hashes. A key without a table has no such row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndsRow {
    pub key_epoch: Epoch,
    /// How far each log of the space went. `None`: none of them got a record since the key before.
    pub ends: Option<Vec<u8>>,
    /// How far whoever made the key had read the team log of each guest's account. `None`: there was no guest.
    pub guests: Option<Vec<u8>>,
}

/// What a row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncFact {
    Account(AccountUses),
    Person(PersonRow),
    Now(SpaceId, SpaceSync),
    Head(SpaceId, HeadRow),
    Object(SpaceId, ObjectRow),
    LogEnd(SpaceId, LogEndRow),
    Record(SpaceId, RecordRow),
    Same(SpaceId, SameRow),
    Packed(SpaceId, PackedRow),
    Hold(SpaceId, HoldRow),
    Waits(SpaceId, WaitRow),
    Restore(SpaceId, RestoreRow),
    Ends(SpaceId, EndsRow),
    SetsBack(SpaceId, SetsBackRow),
    Restores(NewestRestores),
    Signed(SignedRow),
    OfTeam(SignedRow),
}

impl SyncFact {
    #[must_use]
    pub fn key(&self) -> SyncRowKey {
        let (space, part) = match self {
            SyncFact::Account(_) => return SyncRowKey::Account,
            SyncFact::Person(row) => return SyncRowKey::Person(row.person),
            SyncFact::Restores(_) => return SyncRowKey::Restores,
            SyncFact::Signed(row) => return SyncRowKey::Signed(row.number),
            SyncFact::OfTeam(row) => return SyncRowKey::OfTeam(row.number),
            SyncFact::Now(space, _) => (space, SyncPart::Now),
            SyncFact::Head(space, row) => (space, SyncPart::Head(row.at.number)),
            SyncFact::Object(space, row) => (space, SyncPart::Object(row.object.name.clone())),
            SyncFact::LogEnd(space, row) => (space, SyncPart::LogEnd(row.log)),
            SyncFact::Record(space, row) => (space, SyncPart::Record(row.log, row.place.number)),
            SyncFact::Same(space, row) => (space, SyncPart::Same(row.log, row.text)),
            SyncFact::Packed(space, row) => (space, SyncPart::Packed(row.log, row.first)),
            SyncFact::Hold(space, row) => (space, SyncPart::Hold(row.place.number)),
            SyncFact::Waits(space, row) => (space, SyncPart::Waits(row.place.number)),
            SyncFact::Restore(space, row) => (space, SyncPart::Restore(row.number)),
            SyncFact::Ends(space, row) => (space, SyncPart::Ends(row.key_epoch)),
            SyncFact::SetsBack(space, _) => (space, SyncPart::SetsBack),
        };
        SyncRowKey::Of(*space, part)
    }

    /// When the regular work has to look at the row. `None`: time changes nothing in it.
    #[must_use]
    pub fn due(&self) -> Option<LeaderTime> {
        match self {
            SyncFact::Head(_, row) => match row.stays {
                HeadStays::Newest => None,
                HeadStays::Until(time) => Some(time),
            },
            SyncFact::Object(_, row) => match row.gone {
                Gone::Hidden { until, .. } => Some(until),
                Gone::No => row.prepared.map(|prepared| prepared.look),
                Gone::Erasing { .. } | Gone::Purged { .. } | Gone::Erased { .. } => None,
            },
            SyncFact::Packed(_, row) => match row.rows {
                PackedRows::Until(time) => Some(time),
                PackedRows::Gone => None,
            },
            SyncFact::Waits(_, row) => row.waits_until(),
            SyncFact::SetsBack(_, row) => Some(row.given_up()),
            SyncFact::Account(_)
            | SyncFact::Person(_)
            | SyncFact::Now(..)
            | SyncFact::LogEnd(..)
            | SyncFact::Record(..)
            | SyncFact::Same(..)
            | SyncFact::Hold(..)
            | SyncFact::Restore(..)
            | SyncFact::Ends(..)
            | SyncFact::Restores(_)
            | SyncFact::Signed(_)
            | SyncFact::OfTeam(_) => None,
        }
    }
}

/// One row with its account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncRow {
    pub account: AccountId,
    pub fact: SyncFact,
}

impl SyncRow {
    #[must_use]
    pub fn key(&self) -> SyncRowKey {
        self.fact.key()
    }
}

/// The columns of `reg_sync_row`. The time is exact: 48 hours are 48 hours and not two days.
pub const SYNC_ROW_COLUMNS: &[Column] = &[
    column("account_id", TimeKind::NotATime, ColumnKind::Id),
    column("key", TimeKind::NotATime, ColumnKind::Id),
    column("due", TimeKind::Exact, ColumnKind::Time),
    // Heads and messages are in some of the rows, sealed. Nobody here can open them.
    column("row", TimeKind::NotATime, ColumnKind::Signed),
];

const fn column(name: &'static str, time: TimeKind, holds: ColumnKind) -> Column {
    Column {
        table: "reg_sync_row",
        name,
        time,
        holds,
    }
}

// ---- the objects themselves ----

/// Where an object lies.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ObjectAt {
    pub account: AccountId,
    pub space: SpaceId,
    pub name: ObjectName,
}

/// Whether an object can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectSeen {
    There,
    Hidden { since: LeaderTime },
}

/// What the tables of the objects say about an object: its newest version. They are not rows of the registry, and this is what an order
/// needs of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectFact {
    pub hash: PackName,
    pub length: ByteCount,
    /// When it got its name.
    pub created: LeaderTime,
    pub seen: ObjectSeen,
}

/// What an order does with an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectMove {
    /// Nobody can read it any more. Its bytes stay.
    Hide { since: LeaderTime },
    /// Everybody who may can read it again. It is a new version of the object, made by the entry `entry` at `time`.
    Show { entry: LogIndex, time: LeaderTime },
    /// Its bytes go.
    Purge,
}

/// A change of an object: what it was, and what happens. A store refuses it ([`StoreError::Corrupt`]) when the object is something else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectChange {
    pub at: ObjectAt,
    pub was: ObjectFact,
    pub to: ObjectMove,
}

impl ObjectChange {
    /// What the tables say afterwards. `None`: it is gone.
    #[must_use]
    pub const fn after(&self) -> Option<ObjectFact> {
        match self.to {
            ObjectMove::Hide { since } => Some(ObjectFact {
                seen: ObjectSeen::Hidden { since },
                ..self.was
            }),
            ObjectMove::Show { entry: _, time } => Some(ObjectFact {
                seen: ObjectSeen::There,
                created: time,
                ..self.was
            }),
            ObjectMove::Purge => None,
        }
    }
}

// ---- the bytes of the keys ----

fn get_record_number(r: &mut Reader<'_>) -> Result<RecordNumber, CanonError> {
    RecordNumber::new(r.u64()?).ok_or(CanonError::BadValue("RecordNumber"))
}

fn put_table(w: &mut Writer, table: Option<&[u8]>) {
    match table {
        None => w.u8(0),
        Some(table) => {
            w.u8(1);
            w.blob(table);
        }
    }
}

fn get_table(r: &mut Reader<'_>, most: u64) -> Result<Option<Vec<u8>>, CanonError> {
    match r.u8()? {
        0 => Ok(None),
        1 => {
            let most = usize::try_from(most).unwrap_or(usize::MAX);
            Ok(Some(r.blob(most)?.to_vec()))
        }
        _ => Err(CanonError::BadTag("a table of a key")),
    }
}

fn get_number_or_none(r: &mut Reader<'_>) -> Result<Option<RecordNumber>, CanonError> {
    match Option::<u64>::get(r)? {
        None => Ok(None),
        Some(number) => match RecordNumber::new(number) {
            Some(number) => Ok(Some(number)),
            None => Err(CanonError::BadValue("RecordNumber")),
        },
    }
}

fn get_head_number(r: &mut Reader<'_>) -> Result<HeadNumber, CanonError> {
    HeadNumber::new(r.u64()?).ok_or(CanonError::BadValue("HeadNumber"))
}

/// The tags rise like the cases, and a name ends with a 0, which stands in none. So the bytes sort like the values.
fn put_name(w: &mut Writer, name: &ObjectName) {
    match name {
        ObjectName::Pack { id } => {
            w.u8(1);
            w.raw(id.as_bytes());
        }
        ObjectName::Repository { name } => {
            w.u8(2);
            w.raw(name.as_str().as_bytes());
            w.u8(0);
        }
        ObjectName::Drop { request, drop } => {
            w.u8(3);
            w.raw(request.as_bytes());
            w.raw(drop.as_bytes());
        }
    }
}

fn get_name(r: &mut Reader<'_>) -> Result<ObjectName, CanonError> {
    match r.u8()? {
        1 => Ok(ObjectName::Pack {
            id: PackId::from_bytes(r.array::<16>()?),
        }),
        2 => {
            const BAD: CanonError = CanonError::BadValue("RepositoryName");
            let mut text = Vec::new();
            loop {
                match r.u8()? {
                    0 => break,
                    _ if text.len() >= NAME_MOST => return Err(BAD),
                    byte => text.push(byte),
                }
            }
            let text = String::from_utf8(text).map_err(|_| BAD)?;
            let name = RepositoryName::parse(&text).map_err(|_| BAD)?;
            Ok(ObjectName::Repository { name })
        }
        3 => Ok(ObjectName::Drop {
            request: RequestId::from_bytes(r.array::<16>()?),
            drop: DropId::from_bytes(r.array::<16>()?),
        }),
        _ => Err(CanonError::BadTag("ObjectName")),
    }
}

fn put_log(w: &mut Writer, log: WhichLog) {
    match log {
        WhichLog::Named { log } => {
            w.u8(1);
            w.raw(log.as_bytes());
        }
        WhichLog::Orders => w.u8(2),
    }
}

fn get_log(r: &mut Reader<'_>) -> Result<WhichLog, CanonError> {
    match r.u8()? {
        1 => Ok(WhichLog::Named {
            log: LogName::from_bytes(r.array::<16>()?),
        }),
        2 => Ok(WhichLog::Orders),
        _ => Err(CanonError::BadTag("WhichLog")),
    }
}

impl Canon for SyncPart {
    fn put(&self, w: &mut Writer) {
        match self {
            SyncPart::Now => w.u8(1),
            SyncPart::Head(number) => {
                w.u8(2);
                w.u64(number.get());
            }
            SyncPart::Object(name) => {
                w.u8(3);
                put_name(w, name);
            }
            SyncPart::LogEnd(log) => {
                w.u8(4);
                put_log(w, *log);
            }
            SyncPart::Record(log, number) => {
                w.u8(5);
                put_log(w, *log);
                w.u64(number.get());
            }
            SyncPart::Same(log, text) => {
                w.u8(6);
                put_log(w, *log);
                w.raw(&text.0);
            }
            SyncPart::Packed(log, from) => {
                w.u8(7);
                put_log(w, *log);
                w.u64(from.get());
            }
            SyncPart::Hold(number) => {
                w.u8(8);
                w.u64(number.get());
            }
            SyncPart::Waits(number) => {
                w.u8(9);
                w.u64(number.get());
            }
            SyncPart::Restore(number) => {
                w.u8(10);
                w.u64(number.get());
            }
            SyncPart::Ends(epoch) => {
                w.u8(11);
                w.u32(epoch.get());
            }
            SyncPart::SetsBack => w.u8(12),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<SyncPart, CanonError> {
        match r.u8()? {
            1 => Ok(SyncPart::Now),
            2 => Ok(SyncPart::Head(get_head_number(r)?)),
            3 => Ok(SyncPart::Object(get_name(r)?)),
            4 => Ok(SyncPart::LogEnd(get_log(r)?)),
            5 => Ok(SyncPart::Record(get_log(r)?, get_record_number(r)?)),
            6 => Ok(SyncPart::Same(get_log(r)?, SameHash(r.array::<32>()?))),
            7 => Ok(SyncPart::Packed(get_log(r)?, get_record_number(r)?)),
            8 => Ok(SyncPart::Hold(get_record_number(r)?)),
            9 => Ok(SyncPart::Waits(get_record_number(r)?)),
            10 => Ok(SyncPart::Restore(RestoreEpoch::new(r.u64()?))),
            11 => Ok(SyncPart::Ends(<Epoch as Canon>::get(r)?)),
            12 => Ok(SyncPart::SetsBack),
            _ => Err(CanonError::BadTag("SyncPart")),
        }
    }
}

impl Canon for Person {
    fn put(&self, w: &mut Writer) {
        match self {
            Person::Member { account, member } => {
                w.u8(1);
                account.put(w);
                member.put(w);
            }
            Person::Visitors { link } => {
                w.u8(2);
                link.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Person, CanonError> {
        match r.u8()? {
            1 => Ok(Person::Member {
                account: AccountId::get(r)?,
                member: MemberId::get(r)?,
            }),
            2 => Ok(Person::Visitors {
                link: PublicLinkId::get(r)?,
            }),
            _ => Err(CanonError::BadTag("Person")),
        }
    }
}

impl Canon for SyncRowKey {
    fn put(&self, w: &mut Writer) {
        match self {
            SyncRowKey::Account => w.u8(1),
            SyncRowKey::Person(person) => {
                w.u8(2);
                person.put(w);
            }
            SyncRowKey::Of(space, part) => {
                w.u8(3);
                w.raw(space.as_bytes());
                part.put(w);
            }
            SyncRowKey::Restores => w.u8(4),
            SyncRowKey::Signed(number) => {
                w.u8(5);
                w.u64(number.get());
            }
            SyncRowKey::OfTeam(number) => {
                w.u8(6);
                w.u64(number.get());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<SyncRowKey, CanonError> {
        match r.u8()? {
            1 => Ok(SyncRowKey::Account),
            2 => Ok(SyncRowKey::Person(Person::get(r)?)),
            3 => Ok(SyncRowKey::Of(
                SpaceId::from_bytes(r.array::<16>()?),
                SyncPart::get(r)?,
            )),
            4 => Ok(SyncRowKey::Restores),
            5 => Ok(SyncRowKey::Signed(RestoreEpoch::new(r.u64()?))),
            6 => Ok(SyncRowKey::OfTeam(RestoreEpoch::new(r.u64()?))),
            _ => Err(CanonError::BadTag("SyncRowKey")),
        }
    }
}

// ---- the bytes of the rows ----

fn get_hash(r: &mut Reader<'_>) -> Result<Hash48, CanonError> {
    Ok(Hash48::from_bytes(r.array::<48>()?))
}

pub(crate) fn put_place(w: &mut Writer, place: &RecordPlace) {
    w.u64(place.number.get());
    w.raw(place.running.as_bytes());
}

pub(crate) fn get_place(r: &mut Reader<'_>) -> Result<RecordPlace, CanonError> {
    Ok(RecordPlace {
        number: get_record_number(r)?,
        running: get_hash(r)?,
    })
}

fn put_named(w: &mut Writer, named: &Named) {
    put_name(w, &named.name);
    w.raw(named.hash.as_bytes());
}

fn get_named(r: &mut Reader<'_>) -> Result<Named, CanonError> {
    Ok(Named {
        name: get_name(r)?,
        hash: PackName::from_bytes(r.array::<32>()?),
    })
}

fn put_names(w: &mut Writer, names: &[Named]) {
    w.count(names.len());
    for named in names {
        put_named(w, named);
    }
}

fn get_names(r: &mut Reader<'_>) -> Result<Vec<Named>, CanonError> {
    let count = r.count()?;
    if count > ORDER_NAMES_MOST {
        return Err(CanonError::BadValue("the names of an order"));
    }
    (0..count).map(|_| get_named(r)).collect()
}

pub(crate) fn put_head_place(w: &mut Writer, at: &HeadPlace) {
    w.u64(at.number.get());
    w.raw(at.hash.as_bytes());
    at.time.put(w);
}

pub(crate) fn get_head_place(r: &mut Reader<'_>) -> Result<HeadPlace, CanonError> {
    Ok(HeadPlace {
        number: get_head_number(r)?,
        hash: get_hash(r)?,
        time: LeaderTime::get(r)?,
    })
}

fn put_lock(w: &mut Writer, lock: &Lock) {
    w.u8(match lock.kind {
        LockKind::Governance => 1,
        LockKind::Compliance => 2,
    });
    lock.until.put(w);
}

fn get_lock(r: &mut Reader<'_>) -> Result<Lock, CanonError> {
    let kind = match r.u8()? {
        1 => LockKind::Governance,
        2 => LockKind::Compliance,
        _ => return Err(CanonError::BadTag("LockKind")),
    };
    Ok(Lock {
        kind,
        until: LeaderTime::get(r)?,
    })
}

impl Canon for SpaceSync {
    fn put(&self, w: &mut Writer) {
        match &self.heads {
            None => w.u8(0),
            Some(kept) => {
                w.u8(1);
                w.u64(kept.oldest.get());
                put_head_place(w, &kept.newest);
            }
        }
        w.u64(self.restores.get());
        w.u32(self.holds);
        w.u32(self.logs);
    }

    fn get(r: &mut Reader<'_>) -> Result<SpaceSync, CanonError> {
        let heads = match r.u8()? {
            0 => None,
            1 => Some(KeptHeads {
                oldest: get_head_number(r)?,
                newest: get_head_place(r)?,
            }),
            _ => return Err(CanonError::BadTag("KeptHeads")),
        };
        Ok(SpaceSync {
            heads,
            restores: RestoreEpoch::new(r.u64()?),
            holds: r.u32()?,
            logs: r.u32()?,
        })
    }
}

impl Canon for HeadRow {
    fn put(&self, w: &mut Writer) {
        put_head_place(w, &self.at);
        match &self.writer {
            HeadWriter::Device(device) => {
                w.u8(1);
                device.put(w);
            }
            HeadWriter::Operator => w.u8(2),
        }
        self.key_epoch.put(w);
        w.u64(self.restores.get());
        self.restored.map(HeadNumber::get).put(w);
        match &self.locked {
            None => w.u8(0),
            Some(lock) => {
                w.u8(1);
                put_lock(w, lock);
            }
        }
        match self.stays {
            HeadStays::Newest => w.u8(1),
            HeadStays::Until(time) => {
                w.u8(2);
                time.put(w);
            }
        }
        w.blob(&self.value);
    }

    fn get(r: &mut Reader<'_>) -> Result<HeadRow, CanonError> {
        let at = get_head_place(r)?;
        let writer = match r.u8()? {
            1 => HeadWriter::Device(DeviceId::get(r)?),
            2 => HeadWriter::Operator,
            _ => return Err(CanonError::BadTag("HeadWriter")),
        };
        let key_epoch = <Epoch as Canon>::get(r)?;
        let restores = RestoreEpoch::new(r.u64()?);
        let restored = match Option::<u64>::get(r)? {
            None => None,
            Some(number) => {
                Some(HeadNumber::new(number).ok_or(CanonError::BadValue("HeadNumber"))?)
            }
        };
        let locked = match r.u8()? {
            0 => None,
            1 => Some(get_lock(r)?),
            _ => return Err(CanonError::BadTag("Lock")),
        };
        let stays = match r.u8()? {
            1 => HeadStays::Newest,
            2 => HeadStays::Until(LeaderTime::get(r)?),
            _ => return Err(CanonError::BadTag("HeadStays")),
        };
        let most = usize::try_from(HEAD_MAX.get()).map_err(|_| CanonError::BadValue("HEAD_MAX"))?;
        Ok(HeadRow {
            at,
            writer,
            key_epoch,
            restores,
            restored,
            locked,
            stays,
            value: r.blob(most)?.to_vec(),
        })
    }
}

impl Canon for ByHead {
    fn put(&self, w: &mut Writer) {
        match self {
            ByHead::Never => w.u8(1),
            ByHead::Needs { since } => {
                w.u8(2);
                w.u64(since.get());
            }
            ByHead::Freed { since, by, time } => {
                w.u8(3);
                w.u64(since.get());
                w.u64(by.get());
                time.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<ByHead, CanonError> {
        match r.u8()? {
            1 => Ok(ByHead::Never),
            2 => Ok(ByHead::Needs {
                since: get_head_number(r)?,
            }),
            3 => Ok(ByHead::Freed {
                since: get_head_number(r)?,
                by: get_head_number(r)?,
                time: LeaderTime::get(r)?,
            }),
            _ => Err(CanonError::BadTag("ByHead")),
        }
    }
}

impl Canon for Gone {
    fn put(&self, w: &mut Writer) {
        match self {
            Gone::No => w.u8(1),
            Gone::Hidden { since, until } => {
                w.u8(2);
                since.put(w);
                until.put(w);
            }
            Gone::Erasing { by, hidden } => {
                w.u8(3);
                w.u64(by.get());
                hidden.put(w);
            }
            Gone::Purged { at } => {
                w.u8(4);
                at.put(w);
            }
            Gone::Erased { at } => {
                w.u8(5);
                at.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Gone, CanonError> {
        match r.u8()? {
            1 => Ok(Gone::No),
            2 => Ok(Gone::Hidden {
                since: LeaderTime::get(r)?,
                until: LeaderTime::get(r)?,
            }),
            3 => Ok(Gone::Erasing {
                by: get_record_number(r)?,
                hidden: Option::<(LeaderTime, LeaderTime)>::get(r)?,
            }),
            4 => Ok(Gone::Purged {
                at: LeaderTime::get(r)?,
            }),
            5 => Ok(Gone::Erased {
                at: LeaderTime::get(r)?,
            }),
            _ => Err(CanonError::BadTag("Gone")),
        }
    }
}

impl Canon for ObjectRow {
    fn put(&self, w: &mut Writer) {
        put_named(w, &self.object);
        self.by_head.put(w);
        w.u32(self.links);
        self.log.map(|log| *log.as_bytes()).put(w);
        self.locks.governance.put(w);
        self.locks.compliance.put(w);
        self.locks.shorter.map(RecordNumber::get).put(w);
        w.u32(self.holds);
        self.gone.put(w);
        self.prepared.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<ObjectRow, CanonError> {
        Ok(ObjectRow {
            object: get_named(r)?,
            by_head: ByHead::get(r)?,
            links: r.u32()?,
            log: Option::<[u8; 16]>::get(r)?.map(LogName::from_bytes),
            locks: Locks {
                governance: Option::<LeaderTime>::get(r)?,
                compliance: Option::<LeaderTime>::get(r)?,
                shorter: get_number_or_none(r)?,
            },
            holds: r.u32()?,
            gone: Gone::get(r)?,
            prepared: Option::get(r)?,
        })
    }
}

impl Canon for Prepared {
    fn put(&self, w: &mut Writer) {
        w.u64(self.restore.get());
        w.u8(match self.then {
            Then::Needed => 1,
            Then::Free => 2,
        });
        self.hidden.put(w);
        self.look.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Prepared, CanonError> {
        Ok(Prepared {
            restore: RestoreEpoch::new(r.u64()?),
            then: match r.u8()? {
                1 => Then::Needed,
                2 => Then::Free,
                _ => return Err(CanonError::BadTag("Then")),
            },
            hidden: Option::get(r)?,
            look: LeaderTime::get(r)?,
        })
    }
}

impl Canon for PersonRow {
    fn put(&self, w: &mut Writer) {
        self.person.put(w);
        self.logs.put(w);
        self.heads.put(w);
        w.u32(self.spaces);
    }

    fn get(r: &mut Reader<'_>) -> Result<PersonRow, CanonError> {
        Ok(PersonRow {
            person: Person::get(r)?,
            logs: <ByteCount as Canon>::get(r)?,
            heads: LeaderTime::get(r)?,
            spaces: r.u32()?,
        })
    }
}

impl Canon for SetsBackRow {
    fn put(&self, w: &mut Writer) {
        w.u64(self.number.get());
        w.u64(self.now.get());
        w.u64(self.from.get());
        w.u8(match self.part {
            SettingBack::Counts => 1,
            SettingBack::Prepares => 2,
        });
        match &self.after {
            None => w.u8(0),
            Some(name) => {
                w.u8(1);
                put_name(w, name);
            }
        }
        w.u64(self.gone);
        self.time.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<SetsBackRow, CanonError> {
        Ok(SetsBackRow {
            number: RestoreEpoch::new(r.u64()?),
            now: get_head_number(r)?,
            from: get_head_number(r)?,
            part: match r.u8()? {
                1 => SettingBack::Counts,
                2 => SettingBack::Prepares,
                _ => return Err(CanonError::BadTag("SettingBack")),
            },
            after: match r.u8()? {
                0 => None,
                1 => Some(get_name(r)?),
                _ => return Err(CanonError::BadTag("SetsBackRow")),
            },
            gone: r.u64()?,
            time: LeaderTime::get(r)?,
        })
    }
}

impl Canon for LogEndRow {
    fn put(&self, w: &mut Writer) {
        put_log(w, self.log);
        put_place(w, &self.end);
        self.time.put(w);
        match &self.packed {
            None => w.u8(0),
            Some(packed) => {
                w.u8(1);
                w.u64(packed.first.get());
                put_place(w, &packed.through);
            }
        }
        self.gone.map(RecordNumber::get).put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<LogEndRow, CanonError> {
        Ok(LogEndRow {
            log: get_log(r)?,
            end: get_place(r)?,
            time: LeaderTime::get(r)?,
            packed: match r.u8()? {
                0 => None,
                1 => Some(PackedEnd {
                    first: get_record_number(r)?,
                    through: get_place(r)?,
                }),
                _ => return Err(CanonError::BadTag("PackedEnd")),
            },
            gone: get_number_or_none(r)?,
        })
    }
}

impl Canon for RecordRow {
    fn put(&self, w: &mut Writer) {
        put_log(w, self.log);
        put_place(w, &self.place);
        self.time.put(w);
        w.blob(&self.record);
    }

    fn get(r: &mut Reader<'_>) -> Result<RecordRow, CanonError> {
        Ok(RecordRow {
            log: get_log(r)?,
            place: get_place(r)?,
            time: LeaderTime::get(r)?,
            record: r.blob(RECORD_ROW_MOST)?.to_vec(),
        })
    }
}

impl Canon for SameRow {
    fn put(&self, w: &mut Writer) {
        put_log(w, self.log);
        w.raw(&self.text.0);
        w.u64(self.number.get());
    }

    fn get(r: &mut Reader<'_>) -> Result<SameRow, CanonError> {
        Ok(SameRow {
            log: get_log(r)?,
            text: SameHash(r.array::<32>()?),
            number: get_record_number(r)?,
        })
    }
}

impl Canon for Sum {
    fn put(&self, w: &mut Writer) {
        w.raw(&self.0);
    }

    fn get(r: &mut Reader<'_>) -> Result<Sum, CanonError> {
        Ok(Sum(r.array::<32>()?))
    }
}

impl Canon for PackedRow {
    fn put(&self, w: &mut Writer) {
        put_log(w, self.log);
        w.u64(self.first.get());
        match &self.from {
            BeforeRecord::First => w.u8(1),
            BeforeRecord::At { place } => {
                w.u8(2);
                put_place(w, place);
            }
        }
        put_place(w, &self.through);
        w.raw(self.pack.as_bytes());
        self.sum.put(w);
        match self.rows {
            PackedRows::Until(time) => {
                w.u8(1);
                time.put(w);
            }
            PackedRows::Gone => w.u8(2),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<PackedRow, CanonError> {
        Ok(PackedRow {
            log: get_log(r)?,
            first: get_record_number(r)?,
            from: match r.u8()? {
                1 => BeforeRecord::First,
                2 => BeforeRecord::At {
                    place: get_place(r)?,
                },
                _ => return Err(CanonError::BadTag("BeforeRecord")),
            },
            through: get_place(r)?,
            pack: PackName::from_bytes(r.array::<32>()?),
            sum: Sum::get(r)?,
            rows: match r.u8()? {
                1 => PackedRows::Until(LeaderTime::get(r)?),
                2 => PackedRows::Gone,
                _ => return Err(CanonError::BadTag("PackedRows")),
            },
        })
    }
}

impl Canon for HoldRow {
    fn put(&self, w: &mut Writer) {
        put_place(w, &self.place);
        self.since.put(w);
        match &self.on {
            HoldOn::Space => w.u8(1),
            HoldOn::Objects { names } => {
                w.u8(2);
                put_names(w, names);
            }
        }
        match self.ends {
            HoldEnds::Open => w.u8(1),
            HoldEnds::Ordered { by } => {
                w.u8(2);
                w.u64(by.get());
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<HoldRow, CanonError> {
        Ok(HoldRow {
            place: get_place(r)?,
            since: LeaderTime::get(r)?,
            on: match r.u8()? {
                1 => HoldOn::Space,
                2 => HoldOn::Objects {
                    names: get_names(r)?,
                },
                _ => return Err(CanonError::BadTag("HoldOn")),
            },
            ends: match r.u8()? {
                1 => HoldEnds::Open,
                2 => HoldEnds::Ordered {
                    by: get_record_number(r)?,
                },
                _ => return Err(CanonError::BadTag("HoldEnds")),
            },
        })
    }
}

impl Canon for WaitRow {
    fn put(&self, w: &mut Writer) {
        put_place(w, &self.place);
        self.until.put(w);
        match &self.what {
            Waiting::Lock { names, lock } => {
                w.u8(1);
                put_names(w, names);
                put_lock(w, lock);
            }
            Waiting::Erase { names } => {
                w.u8(2);
                put_names(w, names);
            }
            Waiting::HoldEnd { hold } => {
                w.u8(3);
                w.u64(hold.get());
            }
            Waiting::WithoutEffect => w.u8(4),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<WaitRow, CanonError> {
        Ok(WaitRow {
            place: get_place(r)?,
            until: LeaderTime::get(r)?,
            what: match r.u8()? {
                1 => Waiting::Lock {
                    names: get_names(r)?,
                    lock: get_lock(r)?,
                },
                2 => Waiting::Erase {
                    names: get_names(r)?,
                },
                3 => Waiting::HoldEnd {
                    hold: get_record_number(r)?,
                },
                4 => Waiting::WithoutEffect,
                _ => return Err(CanonError::BadTag("Waiting")),
            },
        })
    }
}

impl Canon for SignedRow {
    fn put(&self, w: &mut Writer) {
        w.u64(self.number.get());
        w.blob(&self.document);
    }

    fn get(r: &mut Reader<'_>) -> Result<SignedRow, CanonError> {
        Ok(SignedRow {
            number: RestoreEpoch::new(r.u64()?),
            document: r.blob(RESTORE_MOST as usize)?.to_vec(),
        })
    }
}

impl Canon for SyncFact {
    fn put(&self, w: &mut Writer) {
        let mut of = |tag: u8, space: &SpaceId, row: &dyn Fn(&mut Writer)| {
            w.u8(tag);
            w.raw(space.as_bytes());
            row(w);
        };
        match self {
            SyncFact::Account(row) => {
                w.u8(1);
                row.bytes.put(w);
                w.u32(row.spaces);
            }
            SyncFact::Person(row) => {
                w.u8(16);
                row.put(w);
            }
            SyncFact::Restores(newest) => {
                w.u8(13);
                w.u64(newest.any.get());
                w.u64(newest.of_storage.get());
            }
            SyncFact::Signed(row) => {
                w.u8(14);
                row.put(w);
            }
            SyncFact::OfTeam(row) => {
                w.u8(15);
                row.put(w);
            }
            SyncFact::Now(space, row) => of(2, space, &|w| row.put(w)),
            SyncFact::Head(space, row) => of(3, space, &|w| row.put(w)),
            SyncFact::Object(space, row) => of(4, space, &|w| row.put(w)),
            SyncFact::LogEnd(space, row) => of(5, space, &|w| row.put(w)),
            SyncFact::Record(space, row) => of(6, space, &|w| row.put(w)),
            SyncFact::Same(space, row) => of(7, space, &|w| row.put(w)),
            SyncFact::Packed(space, row) => of(8, space, &|w| row.put(w)),
            SyncFact::Hold(space, row) => of(9, space, &|w| row.put(w)),
            SyncFact::Waits(space, row) => of(10, space, &|w| row.put(w)),
            SyncFact::Restore(space, row) => of(11, space, &|w| {
                w.u64(row.number.get());
                w.blob(&row.document);
                match &row.head {
                    None => w.u8(0),
                    Some(at) => {
                        w.u8(1);
                        put_head_place(w, at);
                    }
                }
                w.u8(match row.files {
                    FilesBack::OnTheWay => 1,
                    FilesBack::All => 2,
                });
            }),
            SyncFact::Ends(space, row) => of(12, space, &|w| {
                row.key_epoch.put(w);
                put_table(w, row.ends.as_deref());
                put_table(w, row.guests.as_deref());
            }),
            SyncFact::SetsBack(space, row) => of(17, space, &|w| row.put(w)),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<SyncFact, CanonError> {
        let tag = r.u8()?;
        match tag {
            1 => {
                return Ok(SyncFact::Account(AccountUses {
                    bytes: <ByteCount as Canon>::get(r)?,
                    spaces: r.u32()?,
                }))
            }
            13 => {
                return Ok(SyncFact::Restores(NewestRestores {
                    any: RestoreEpoch::new(r.u64()?),
                    of_storage: RestoreEpoch::new(r.u64()?),
                }))
            }
            14 => return Ok(SyncFact::Signed(SignedRow::get(r)?)),
            15 => return Ok(SyncFact::OfTeam(SignedRow::get(r)?)),
            16 => return Ok(SyncFact::Person(PersonRow::get(r)?)),
            _ => {}
        }
        let space = SpaceId::from_bytes(r.array::<16>()?);
        match tag {
            2 => Ok(SyncFact::Now(space, SpaceSync::get(r)?)),
            3 => Ok(SyncFact::Head(space, HeadRow::get(r)?)),
            4 => Ok(SyncFact::Object(space, ObjectRow::get(r)?)),
            5 => Ok(SyncFact::LogEnd(space, LogEndRow::get(r)?)),
            6 => Ok(SyncFact::Record(space, RecordRow::get(r)?)),
            7 => Ok(SyncFact::Same(space, SameRow::get(r)?)),
            8 => Ok(SyncFact::Packed(space, PackedRow::get(r)?)),
            9 => Ok(SyncFact::Hold(space, HoldRow::get(r)?)),
            10 => Ok(SyncFact::Waits(space, WaitRow::get(r)?)),
            11 => Ok(SyncFact::Restore(
                space,
                RestoreRow {
                    number: RestoreEpoch::new(r.u64()?),
                    document: r.blob(RESTORE_MOST as usize)?.to_vec(),
                    head: match r.u8()? {
                        0 => None,
                        1 => Some(get_head_place(r)?),
                        _ => return Err(CanonError::BadTag("HeadPlace")),
                    },
                    files: match r.u8()? {
                        1 => FilesBack::OnTheWay,
                        2 => FilesBack::All,
                        _ => return Err(CanonError::BadTag("FilesBack")),
                    },
                },
            )),
            12 => {
                let row = EndsRow {
                    key_epoch: <Epoch as Canon>::get(r)?,
                    ends: get_table(r, LOG_ENDS_BODY_MOST)?,
                    guests: get_table(r, GuestPlaces::MOST)?,
                };
                if row.ends.is_none() && row.guests.is_none() {
                    return Err(CanonError::BadValue("EndsRow"));
                }
                Ok(SyncFact::Ends(space, row))
            }
            17 => Ok(SyncFact::SetsBack(space, SetsBackRow::get(r)?)),
            _ => Err(CanonError::BadTag("SyncFact")),
        }
    }
}

impl Canon for SyncRow {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        self.fact.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<SyncRow, CanonError> {
        Ok(SyncRow {
            account: AccountId::get(r)?,
            fact: SyncFact::get(r)?,
        })
    }
}

// ---- reading many ----

/// How many rows are read at once where all of them are looked at. A row can have 80 KB.
const PAGE: usize = 32;

/// Whether to go on with the next row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoOn {
    Yes,
    Enough,
}

/// Gives each row from `from` on to `each`, in the order of their keys, until it has enough or the account has no more.
///
/// # Errors
///
/// A failed read, a page that does not go on where the one before ended, or what `each` says.
pub fn each_sync_row<R, E>(
    r: &R,
    account: &AccountId,
    from: SyncRowKey,
    mut each: impl FnMut(SyncRow) -> Result<GoOn, E>,
) -> Result<(), E>
where
    R: RegistryRead + ?Sized,
    E: From<StoreError>,
{
    const STUCK: StoreError = StoreError::Corrupt("a page of sync rows did not advance");
    let mut from = from;
    // the first row of a page is the last one of the page before
    let mut seen: Option<SyncRowKey> = None;
    loop {
        let page = r.sync_rows_page(account, &from, PageLimit::new(PAGE)?)?;
        let full = page.len() == PAGE;
        let before = seen.clone();
        for row in page {
            let key = row.key();
            if seen.as_ref() == Some(&key) {
                continue;
            }
            if key < from || seen.as_ref().is_some_and(|seen| key < *seen) {
                return Err(STUCK.into());
            }
            seen = Some(key);
            match each(row)? {
                GoOn::Yes => {}
                GoOn::Enough => return Ok(()),
            }
        }
        match &seen {
            Some(last) if full && seen != before => from = last.clone(),
            Some(_) | None if full => return Err(STUCK.into()),
            Some(_) | None => return Ok(()),
        }
    }
}

/// The hash over all of these rows of an account, or `None` when it has none.
///
/// # Errors
///
/// A failed read.
pub fn sync_rows_digest<R: RegistryRead + ?Sized>(
    r: &R,
    account: &AccountId,
) -> Result<Option<Hash48>, StoreError> {
    let mut hash = Hash48Writer::new(SYNC_ROWS_DOMAIN);
    let mut any = false;
    each_sync_row(r, account, SyncRowKey::Account, |row| {
        any = true;
        let mut w = Writer::new();
        row.put(&mut w);
        hash.part(w.as_bytes());
        Ok::<GoOn, StoreError>(GoOn::Yes)
    })?;
    Ok(any.then(|| hash.finish()))
}

// ---- the rows in memory ----

/// These rows and the objects in the memory of a program: the tables of every test, and of the simulation.
#[derive(Clone, Debug, Default)]
pub struct SyncTable {
    rows: BTreeMap<(AccountId, SyncRowKey), SyncRow>,
    due: BTreeSet<(LeaderTime, AccountId, SyncRowKey)>,
    objects: BTreeMap<ObjectAt, ObjectFact>,
}

impl SyncTable {
    /// Says what the tables of the objects say about one from now on. In a node `pack_commit` does this.
    pub fn put_object(&mut self, at: ObjectAt, fact: ObjectFact) {
        self.objects.insert(at, fact);
    }

    pub(crate) fn put(&mut self, row: &SyncRow) {
        let key = row.key();
        self.drop_row(&row.account, &key);
        if let Some(due) = row.fact.due() {
            self.due.insert((due, row.account, key.clone()));
        }
        self.rows.insert((row.account, key), row.clone());
    }

    pub(crate) fn drop_row(&mut self, account: &AccountId, key: &SyncRowKey) {
        let place = (*account, key.clone());
        if let Some(due) = self.rows.remove(&place).and_then(|old| old.fact.due()) {
            self.due.remove(&(due, place.0, place.1));
        }
    }

    pub(crate) fn change(&mut self, change: &ObjectChange) {
        match change.after() {
            Some(fact) => self.objects.insert(change.at.clone(), fact),
            None => self.objects.remove(&change.at),
        };
    }

    /// Whether each object is what the change of it says, the changes before it counted in.
    pub(crate) fn check<'c>(
        &self,
        changes: impl Iterator<Item = &'c ObjectChange>,
    ) -> Result<(), StoreError> {
        let mut now: BTreeMap<&ObjectAt, Option<ObjectFact>> = BTreeMap::new();
        for change in changes {
            let known = now.get(&change.at).copied();
            let is = known.unwrap_or_else(|| self.objects.get(&change.at).copied());
            if is != Some(change.was) {
                return Err(OTHER_OBJECT);
            }
            now.insert(&change.at, change.after());
        }
        Ok(())
    }

    pub(crate) fn row(&self, account: &AccountId, key: &SyncRowKey) -> Option<SyncRow> {
        self.rows.get(&(*account, key.clone())).cloned()
    }

    pub(crate) fn page(
        &self,
        account: &AccountId,
        from: &SyncRowKey,
        limit: PageLimit,
    ) -> Vec<SyncRow> {
        let from = Bound::Included((*account, from.clone()));
        self.rows
            .range((from, Bound::Unbounded))
            .take_while(|((of, _), _)| of == account)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect()
    }

    pub(crate) fn due(&self, now: LeaderTime, limit: PageLimit) -> Vec<(AccountId, SyncRowKey)> {
        self.due
            .iter()
            .take_while(|(due, _, _)| *due <= now)
            .take(limit.get())
            .map(|(_, account, key)| (*account, key.clone()))
            .collect()
    }

    pub(crate) fn object(&self, at: &ObjectAt) -> Option<ObjectFact> {
        self.objects.get(at).copied()
    }

    /// The objects of a space behind `after`, in the order of their names.
    pub(crate) fn objects(
        &self,
        account: &AccountId,
        space: &SpaceId,
        after: Option<&ObjectName>,
        limit: PageLimit,
    ) -> Vec<(ObjectName, ObjectFact)> {
        self.objects
            .range((objects_from(account, space, after), Bound::Unbounded))
            .take_while(|(at, _)| at.account == *account && at.space == *space)
            .take(limit.get())
            .map(|(at, fact)| (at.name.clone(), *fact))
            .collect()
    }
}

/// Where the objects of a space begin, or go on behind `after`.
fn objects_from(
    account: &AccountId,
    space: &SpaceId,
    after: Option<&ObjectName>,
) -> Bound<ObjectAt> {
    let at = |name: ObjectName| ObjectAt {
        account: *account,
        space: *space,
        name,
    };
    match after {
        Some(name) => Bound::Excluded(at(name.clone())),
        None => Bound::Included(at(ObjectName::Pack {
            id: PackId::from_bytes([0; 16]),
        })),
    }
}

/// What a store answers to a change of an object that is something else by now.
pub const OTHER_OBJECT: StoreError =
    StoreError::Corrupt("an object that is not what the order saw");

/// Changes of these rows over a store that does not have them yet. `None`: taken away.
#[derive(Debug, Default)]
pub(crate) struct SyncOver {
    rows: BTreeMap<(AccountId, SyncRowKey), Option<SyncRow>>,
    objects: BTreeMap<ObjectAt, Option<ObjectFact>>,
}

impl SyncOver {
    pub(crate) fn put(&mut self, row: &SyncRow) {
        self.rows
            .insert((row.account, row.key()), Some(row.clone()));
    }

    pub(crate) fn drop_row(&mut self, account: &AccountId, key: &SyncRowKey) {
        self.rows.insert((*account, key.clone()), None);
    }

    pub(crate) fn change(&mut self, change: &ObjectChange) {
        self.objects.insert(change.at.clone(), change.after());
    }

    pub(crate) fn row(
        &self,
        base: &impl RegistryRead,
        account: &AccountId,
        key: &SyncRowKey,
    ) -> Result<Option<SyncRow>, StoreError> {
        match self.rows.get(&(*account, key.clone())) {
            Some(row) => Ok(row.clone()),
            None => base.sync_row(account, key),
        }
    }

    pub(crate) fn page(
        &self,
        base: &impl RegistryRead,
        account: &AccountId,
        from: &SyncRowKey,
        limit: PageLimit,
    ) -> Result<Vec<SyncRow>, StoreError> {
        let changed = (Bound::Included((*account, from.clone())), Bound::Unbounded);
        let mut rows: BTreeMap<SyncRowKey, SyncRow> = self
            .rows
            .range(changed)
            .take_while(|((of, _), _)| of == account)
            .filter_map(|((_, key), row)| Some((key.clone(), row.clone()?)))
            .take(limit.get())
            .collect();
        // One more than the page, so that a page of one row still leads on when that row was taken away.
        let fetch = PageLimit::new(limit.get().saturating_add(1))?;
        let mut from = from.clone();
        loop {
            let page = base.sync_rows_page(account, &from, fetch)?;
            let full = page.len() == fetch.get();
            let last = page.last().map(SyncRow::key);
            for row in page {
                let place = (*account, row.key());
                if !self.rows.contains_key(&place) {
                    rows.insert(place.1, row);
                }
            }
            match last {
                Some(last) if full && last > from => {
                    if rows.range(..=&last).count() >= limit.get() {
                        break;
                    }
                    from = last;
                }
                Some(_) | None => break,
            }
        }
        Ok(rows.into_values().take(limit.get()).collect())
    }

    pub(crate) fn due(
        &self,
        base: &impl RegistryRead,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, SyncRowKey)>, StoreError> {
        let mut due: BTreeSet<(LeaderTime, AccountId, SyncRowKey)> = BTreeSet::new();
        let fetch = PageLimit::new(limit.get().saturating_add(self.rows.len()))?;
        for (account, key) in base.sync_due(now, fetch)? {
            let place = (account, key);
            if self.rows.contains_key(&place) {
                continue;
            }
            let row = base.sync_row(&place.0, &place.1)?;
            if let Some(time) = row.and_then(|row| row.fact.due()) {
                due.insert((time, place.0, place.1));
            }
        }
        for ((account, key), row) in &self.rows {
            let time = row.as_ref().and_then(|row| row.fact.due());
            if let Some(time) = time.filter(|time| *time <= now) {
                due.insert((time, *account, key.clone()));
            }
        }
        Ok(due
            .into_iter()
            .take(limit.get())
            .map(|(_, account, key)| (account, key))
            .collect())
    }

    pub(crate) fn object(
        &self,
        base: &impl RegistryRead,
        at: &ObjectAt,
    ) -> Result<Option<ObjectFact>, StoreError> {
        match self.objects.get(at) {
            Some(fact) => Ok(*fact),
            None => base.object(at),
        }
    }

    /// The objects of a space behind `after`, in the order of their names.
    pub(crate) fn objects(
        &self,
        base: &impl RegistryRead,
        account: &AccountId,
        space: &SpaceId,
        after: Option<&ObjectName>,
        limit: PageLimit,
    ) -> Result<Vec<(ObjectName, ObjectFact)>, StoreError> {
        let mut rows: BTreeMap<ObjectName, ObjectFact> = BTreeMap::new();
        let ours = self
            .objects
            .range((objects_from(account, space, after), Bound::Unbounded))
            .take_while(|(at, _)| at.account == *account && at.space == *space);
        let mut changed: BTreeSet<&ObjectName> = BTreeSet::new();
        for (at, fact) in ours {
            changed.insert(&at.name);
            if let Some(fact) = fact {
                rows.insert(at.name.clone(), *fact);
            }
        }
        let mut theirs = 0_usize;
        let mut start = after.cloned();
        loop {
            let page = base.objects_page(account, space, start.as_ref(), limit)?;
            let full = page.len() == limit.get();
            let last = page.last().map(|(name, _)| name.clone());
            for (name, fact) in page {
                if !changed.contains(&name) {
                    theirs = theirs.saturating_add(1);
                    rows.insert(name, fact);
                }
            }
            match last {
                Some(last) if full && theirs < limit.get() && start.as_ref() < Some(&last) => {
                    start = Some(last);
                }
                Some(_) | None => break,
            }
        }
        Ok(rows.into_iter().take(limit.get()).collect())
    }
}

#[cfg(test)]
#[path = "sync_rows_test.rs"]
mod tests;
