//! The store seam of the registry (planning/architecture.md section 1.4 rule 1 "I/O is a
//! parameter", section 2.4 "the leader first applies each batch in a scratch transaction", section
//! 5.3 "All tables are in `meta.db`, ... one transaction covers each applied batch"; build unit S9,
//! lane W1-S9a).
//!
//! - [`RegistryRead`]: every read a transition needs. Every list is a BOUNDED PAGE (a cursor and a
//!   [`PageLimit`] of at most [`PAGE_MAX`] rows, in key order); a read that fails is an `Err`, never
//!   "absent" or an empty page (QUALITY rule 4).
//! - [`Change`]: one write. An apply returns its changes and touches nothing; the caller commits
//!   them.
//! - [`RegistryStore`]: a readable store that commits a list of changes in order, atomically. The
//!   SQLite adapter (the integration unit S9-int) implements it inside the batch's one transaction;
//!   [`MemRegistry`] is the implementation of every test and of the simulation.
//! - [`Overlay`]: a scratch view over a base: reads see the pending changes first, then the base;
//!   dropping it discards them. It is the leader's dry run of a batch (S40a) and the way a batch's
//!   later entries see its earlier ones.
//!
//! The reads that are tick work lists (`devices_unapproved_before`, `accounts_step_due`,
//! `revocations_prunable`, `invitations_over`) answer "oldest due first, ties by id" and at most `limit` rows; the row that
//! makes them due is the row's own column, so the store needs no business rule: an enrollment begin nobody approved is a `Pending` device with no
//! `hold_until` that was last seen before `day`, an account is step-due when `step_due <= now`, a
//! revocation is prunable on `day` when `prune_after <= day`.

use core::fmt;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Bound;

use azlin_cluster_map::keys::{Issuer, KeyRow};
use azlin_regbase::{
    AccountId, AnchorSet, BoundError, DayStart, DeviceId, DropId, KeyEpoch, LeaderTime, MemberId,
    MetaGroupId, ObjectName, RequestId, SpaceId, UserGroupId,
};
use azlin_seams::{ByteCount, ChainSeq, Hash48};

use crate::as_guest::{self, ChangedGuests, Guests};
use crate::cluster_rows::{adds_map_key, TakenMap};
use crate::entries::{EntriesLimit, EntryKey, EntryRow, LogMark, LogOf, ENTRY_LENGTH_MOST};
use crate::erase_rows::{
    check_taken, page_over, EraseDrop, EraseRow, EraseRowKey, Owner, TakeOut, Taken,
};
use crate::error::StoreError;
use crate::rows::{
    AccountRow, DeviceRow, DeviceState, GroupMemberRow, GroupPolicyRow, GroupRow, InvitationRow,
    KeyEpochRow, KeyKind, LogLine, MemberRow, RevocationRow, RevocationSubject, VoterSet,
    VOTERS_MAX,
};
use crate::share_rows::{RequestPart, ShareRowKey, ShareRowOf, SharedId};
use crate::space_rows::{Droppable, SpaceRowKey, SpaceRowOf};
use crate::sync_rows::{
    ObjectAt, ObjectChange, ObjectFact, ObjectSeen, SyncOver, SyncRow, SyncRowKey, SyncTable,
};
use crate::team_rows::{TeamRowKey, TeamRowOf};

/// The most rows of a page, whatever limit was asked for (planning/architecture.md section 1.4
/// rule 4).
pub const PAGE_MAX: usize = 1_000;

/// How many lines of an account's log are kept: the oldest line of that account is dropped when a
/// new one would exceed it.
pub const LOG_LINES_KEPT: usize = 200;

/// The most device rows one member can have (revoked ones included): a read of more is
/// [`StoreError::TooLarge`], never truncated.
pub const MEMBER_DEVICES_MAX: usize = 1_024;

/// The most key epoch rows of one metadata group: a read of more is [`StoreError::TooLarge`].
pub const KEY_EPOCHS_PER_GROUP_MAX: usize = 64;

/// The most user groups one member can be put into directly: a read of more is
/// [`StoreError::TooLarge`], never truncated. The member assertion lists at most 128 groups with
/// the ones above, so a member over this bound is a defect of the account, not of the read.
pub const GROUPS_OF_MEMBER_MAX: usize = 1_024;

/// How many rows a page may hold: at least one, at most [`PAGE_MAX`]. A limit of zero is refused
/// ([`StoreError::BadPage`]); one above the maximum is clamped to it.
///
/// Caller: every paged read; the sweeps of S9b to S9d, S9f.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PageLimit(usize);

impl PageLimit {
    /// The largest page.
    pub const MAX: PageLimit = PageLimit(PAGE_MAX);

    /// A page of one row.
    pub const ONE: PageLimit = PageLimit(1);

    /// A page of `rows` rows: `Err(BadPage)` for zero, clamped to [`PAGE_MAX`] above it.
    pub fn new(rows: usize) -> Result<PageLimit, StoreError> {
        if rows == 0 {
            return Err(StoreError::BadPage);
        }
        Ok(PageLimit(rows.min(PAGE_MAX)))
    }

    /// The number of rows.
    pub const fn get(self) -> usize {
        self.0
    }
}

/// The position of a line in an account's log: a counter that the store assigns when the line is
/// appended and that only grows (a dropped line leaves a gap in front, never a reused number).
///
/// Caller: `RegistryRead::log_page`; azctl's lockdown log view (later).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogSeq(u64);

impl LogSeq {
    /// The position with this number.
    pub const fn new(number: u64) -> LogSeq {
        LogSeq(number)
    }

    /// The number.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The next position; `None` at the largest number.
    pub fn next(self) -> Option<LogSeq> {
        self.0.checked_add(1).map(LogSeq)
    }
}

impl fmt::Debug for LogSeq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LogSeq({})", self.0)
    }
}

/// A line of an account's log with the position the store gave it. DRIFT X-DELTA-W1S9A-6: the
/// brief's `log_page` answers `Vec<LogLine>`, but a caller pages with the last position, so the
/// page carries it.
///
/// Caller: `RegistryRead::log_page`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedLine {
    /// The position in the account's log.
    pub seq: LogSeq,
    /// The line.
    pub line: LogLine,
}

/// The key of a key epoch row: its metadata group, kind and epoch, in that order.
///
/// Caller: `RegistryRead::key_epochs_page`; the digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyEpochKey {
    /// The metadata group.
    pub group: MetaGroupId,
    /// Identity or credential.
    pub kind: KeyKind,
    /// The epoch.
    pub epoch: KeyEpoch,
}

impl KeyEpochKey {
    /// The key of a row.
    pub fn of(row: &KeyEpochRow) -> KeyEpochKey {
        KeyEpochKey {
            group: row.group,
            kind: row.kind,
            epoch: row.epoch,
        }
    }
}

/// The key of a membership row inside one account: its group and its member, in that order.
///
/// Implements planning/architecture.md section 5.3 (`reg_group_member`: one row for each person or
/// app in each group).
///
/// Caller: `RegistryRead::group_members_page`; the digest and the dump.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupMemberKey {
    /// The group.
    pub group: UserGroupId,
    /// The member.
    pub member: MemberId,
}

impl GroupMemberKey {
    /// The key of a row.
    pub fn of(row: &GroupMemberRow) -> GroupMemberKey {
        GroupMemberKey {
            group: row.group,
            member: row.member,
        }
    }
}

// ---- the read trait ------------------------------------------------------------------------------

/// The one table of the read methods: the trait, the blanket impl for references and the wrappers
/// of the test kit are all written from it, so a method cannot be in one and missing in another.
macro_rules! registry_read_methods {
    ($callback:ident) => {
        $callback! {
            /// One account, or `None` when there is none.
            fn account(&self, id: &AccountId) -> Option<AccountRow>;
            /// The bytes that count against the plan of an account: what its objects have at this step. They stand in
            /// the tables of the objects and not in a row here; none for an account without objects.
            fn stored(&self, account: &AccountId) -> ByteCount;
            /// One member of an account.
            fn member(&self, account: &AccountId, member: &MemberId) -> Option<MemberRow>;
            /// One device.
            fn device(&self, id: &DeviceId) -> Option<DeviceRow>;
            /// The invitation with this hash of a secret.
            fn invitation(&self, secret_hash: &azlin_seams::Hash48) -> Option<$crate::rows::InvitationRow>;
            /// The revocation of a subject.
            fn revocation(&self, subject: &RevocationSubject) -> Option<RevocationRow>;
            /// Every device of a member, in device-id order; at most [`MEMBER_DEVICES_MAX`], more
            /// is `TooLarge`.
            fn devices_of_member(&self, account: &AccountId, member: &MemberId) -> Vec<DeviceRow>;
            /// The members of an account after `after`, in member-id order.
            fn members_page(&self, account: &AccountId, after: Option<&MemberId>, limit: PageLimit) -> Vec<MemberRow>;
            /// The devices of an account after `after`, in device-id order.
            fn devices_page(&self, account: &AccountId, after: Option<&DeviceId>, limit: PageLimit) -> Vec<DeviceRow>;
            /// The accounts after `after`, in account-id order.
            fn accounts_page(&self, after: Option<&AccountId>, limit: PageLimit) -> Vec<AccountRow>;
            /// The lines of an account's log after position `after`, oldest first.
            fn log_page(&self, account: &AccountId, after: Option<LogSeq>, limit: PageLimit) -> Vec<LoggedLine>;
            /// The revocations after `after`, in subject order.
            fn revocations_page(&self, after: Option<&RevocationSubject>, limit: PageLimit) -> Vec<RevocationRow>;
            /// The invitations after `after`, in the order of their hashes.
            fn invitations_page(&self, after: Option<&azlin_seams::Hash48>, limit: PageLimit) -> Vec<$crate::rows::InvitationRow>;
            /// The keys the voters verify with (replicated state); the empty set if none was
            /// installed.
            fn anchors(&self) -> AnchorSet;
            /// The voters of the group (replicated state); the empty set if none was installed.
            fn voters(&self) -> VoterSet;
            /// The root key and the cluster whose maps the group takes. `None`: it has taken none yet.
            fn issuer(&self) -> Option<azlin_cluster_map::keys::Issuer>;
            /// What the group keeps of the newest map that it has taken.
            fn taken_map(&self) -> Option<$crate::cluster_rows::TakenMap>;
            /// Every map key that the group knows, each with the word of the root key, in the order of their numbers. The ones that
            /// were replaced are among them: their successors end them, and `azlin_cluster_map::keys::key_trust` reads all of them.
            fn map_keys(&self) -> Vec<azlin_cluster_map::keys::KeyRow>;
            /// The latest time on which the servers agreed ([`Sure::Agreed`](crate::apply::Sure)): the time of the newest entry that says
            /// so. Waits end by this one, and never by the clock of one server: see [`settles_to`](crate::apply::settles_to).
            fn agreed_time(&self) -> LeaderTime;
            /// The key epoch rows of one metadata group in key order; at most
            /// [`KEY_EPOCHS_PER_GROUP_MAX`].
            fn key_epochs(&self, group: MetaGroupId) -> Vec<KeyEpochRow>;
            /// The key epoch rows after `after`, in key order.
            fn key_epochs_page(&self, after: Option<&KeyEpochKey>, limit: PageLimit) -> Vec<KeyEpochRow>;
            /// One user group of an account.
            fn group(&self, account: &AccountId, group: &UserGroupId) -> Option<GroupRow>;
            /// The user groups of an account after `after`, in group-id order.
            fn groups_page(&self, account: &AccountId, after: Option<&UserGroupId>, limit: PageLimit) -> Vec<GroupRow>;
            /// One membership: a member in a group.
            fn group_member(&self, account: &AccountId, group: &UserGroupId, member: &MemberId) -> Option<GroupMemberRow>;
            /// Every membership a member was put into, in group-id order; at most
            /// [`GROUPS_OF_MEMBER_MAX`], more is `TooLarge`. The groups above them are not rows:
            /// the caller climbs the `parent` of each group.
            fn groups_of_member(&self, account: &AccountId, member: &MemberId) -> Vec<GroupMemberRow>;
            /// The memberships of an account after `after`, in (group, member) order.
            fn group_members_page(&self, account: &AccountId, after: Option<&GroupMemberKey>, limit: PageLimit) -> Vec<GroupMemberRow>;
            /// The policy patch of one group.
            fn group_policy(&self, account: &AccountId, group: &UserGroupId) -> Option<GroupPolicyRow>;
            /// The policy patches of an account after `after`, in group-id order.
            fn group_policies_page(&self, account: &AccountId, after: Option<&UserGroupId>, limit: PageLimit) -> Vec<GroupPolicyRow>;
            /// One entry of a signed log of an account.
            fn log_entry(&self, account: &AccountId, key: &EntryKey) -> Option<EntryRow>;
            /// The newest entry of a signed log, or `None` when it has none.
            fn log_end(&self, account: &AccountId, log: &LogOf) -> Option<EntryRow>;
            /// The entries of an account from the place `from` on, that one included: the team log
            /// first, then the member lists of its spaces.
            fn entries_page(&self, account: &AccountId, from: &EntryKey, limit: EntriesLimit) -> Vec<EntryRow>;
            /// How far the rows follow a signed log; `None` for a log without an entry.
            fn log_mark(&self, account: &AccountId, log: &LogOf) -> Option<LogMark>;
            /// The signed logs in which something begins to count at `now` or before (`due <= now`),
            /// oldest first, ties by account and log.
            fn logs_due(&self, now: LeaderTime, limit: PageLimit) -> Vec<(AccountId, LogOf)>;
            /// One row about a space of an account.
            fn space_row(&self, account: &AccountId, key: &$crate::space_rows::SpaceRowKey) -> Option<$crate::space_rows::SpaceRowOf>;
            /// The rows about the spaces of an account from the key `from` on, that one included.
            fn space_rows_page(&self, account: &AccountId, from: &$crate::space_rows::SpaceRowKey, limit: EntriesLimit) -> Vec<$crate::space_rows::SpaceRowOf>;
            /// Who has the space with this number, or `None` when nobody ever made one.
            fn space_owner(&self, space: &$crate::base::SpaceId) -> Option<$crate::erase_rows::Owner>;
            /// The spaces of other accounts that somebody was let into and where his grant has not ended, in the order of their numbers, behind `after`.
            fn spaces_as_guest(&self, account: &AccountId, member: &MemberId, after: Option<&$crate::base::SpaceId>, limit: PageLimit) -> Vec<$crate::base::SpaceId>;
            /// One row beside the team log of an account: a wrapped key, a note, a way back.
            fn team_row(&self, account: &AccountId, key: &$crate::team_rows::TeamRowKey) -> Option<$crate::team_rows::TeamRowOf>;
            /// The rows beside the team log of an account from the key `from` on, that one included.
            fn team_rows_page(&self, account: &AccountId, from: &$crate::team_rows::TeamRowKey, limit: EntriesLimit) -> Vec<$crate::team_rows::TeamRowOf>;
            /// One row about a link or a file request of an account.
            fn share_row(&self, account: &AccountId, key: &$crate::share_rows::ShareRowKey) -> Option<$crate::share_rows::ShareRowOf>;
            /// The rows about the links and the file requests of an account from there on, in the order of their keys.
            fn share_rows_page(&self, account: &AccountId, from: core::ops::Bound<&$crate::share_rows::ShareRowKey>, limit: EntriesLimit) -> Vec<$crate::share_rows::ShareRowOf>;
            /// Who has a link, a readable name or a file request, or had it first. `None` when nobody ever had it.
            fn share_owner(&self, id: &$crate::share_rows::SharedId) -> Option<$crate::erase_rows::Owner>;
            /// One row about the files and logs of an account.
            fn sync_row(&self, account: &AccountId, key: &$crate::sync_rows::SyncRowKey) -> Option<$crate::sync_rows::SyncRow>;
            /// The rows about the files and logs of an account from the key `from` on, that one included.
            fn sync_rows_page(&self, account: &AccountId, from: &$crate::sync_rows::SyncRowKey, limit: PageLimit) -> Vec<$crate::sync_rows::SyncRow>;
            /// The rows about files and logs in which something is due at `now` or before, oldest first,
            /// ties by account and key.
            fn sync_due(&self, now: LeaderTime, limit: PageLimit) -> Vec<(AccountId, $crate::sync_rows::SyncRowKey)>;
            /// What the tables of the objects say about one object; `None` when they do not have it.
            fn object(&self, at: &$crate::sync_rows::ObjectAt) -> Option<$crate::sync_rows::ObjectFact>;
            /// The objects of a space after `after`, in the order of their names, with what [`RegistryRead::object`] says about each.
            fn objects_page(&self, account: &AccountId, space: &$crate::base::SpaceId, after: Option<&$crate::base::ObjectName>, limit: PageLimit) -> Vec<($crate::base::ObjectName, $crate::sync_rows::ObjectFact)>;
            /// One row about an erased account: its line in the journal, how far its deletion is, or a space that has to stay.
            fn erase_row(&self, key: &$crate::erase_rows::EraseRowKey) -> Option<$crate::erase_rows::EraseRow>;
            /// The rows about erased accounts from there on, in the order of their keys.
            fn erase_rows_page(&self, from: core::ops::Bound<&$crate::erase_rows::EraseRowKey>, limit: PageLimit) -> Vec<$crate::erase_rows::EraseRow>;
            /// The enrollment begins nobody approved: `Pending` devices with no `hold_until` that
            /// were last seen before `day` (`last_seen < day`), least recently seen first, ties by
            /// id.
            fn devices_unapproved_before(&self, day: DayStart, limit: PageLimit) -> Vec<DeviceId>;
            /// The accounts with a step due at `now` (`step_due <= now`), oldest first, ties by id.
            fn accounts_step_due(&self, now: LeaderTime, limit: PageLimit) -> Vec<AccountId>;
            /// The revocations that may be pruned on `day` (`prune_after <= day`), oldest first,
            /// ties by subject.
            fn revocations_prunable(&self, day: DayStart, limit: PageLimit) -> Vec<RevocationSubject>;
            /// The invitations that are over on `day` (`over_from <= day`), the oldest first, ties by hash.
            fn invitations_over(&self, day: DayStart, limit: PageLimit) -> Vec<azlin_seams::Hash48>;
        }
    };
}

macro_rules! declare_registry_read {
    ($($(#[$meta:meta])* fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        /// Every read a transition of the registry needs. A failed read is an error, never an
        /// absent value; every list is a bounded page.
        ///
        /// Implements planning/architecture.md section 1.4 rules 1, 4 and 11 and QUALITY rule 4.
        ///
        /// Caller: every `apply_*` function (S9b to S9i), `audience_devices`, the digests, the
        /// dump; implemented by `MemRegistry`, `Overlay`, the test kit's wrappers and (later) the
        /// SQLite adapter.
        pub trait RegistryRead {
            $(
                $(#[$meta])*
                fn $name(&self $(, $arg: $ty)*) -> Result<$ret, StoreError>;
            )*
        }
    };
}

registry_read_methods!(declare_registry_read);

macro_rules! delegate_registry_read_to_ref {
    ($($(#[$meta:meta])* fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        /// A reference reads as what it refers to: a function that takes `impl RegistryRead` takes
        /// `&store` as well.
        impl<T: RegistryRead + ?Sized> RegistryRead for &T {
            $(
                fn $name(&self $(, $arg: $ty)*) -> Result<$ret, StoreError> {
                    (**self).$name($($arg),*)
                }
            )*
        }
    };
}

registry_read_methods!(delegate_registry_read_to_ref);

// ---- the writes ----------------------------------------------------------------------------------

/// One write to the registry. An apply returns its changes; the dispatcher commits them in order
/// inside the batch's transaction.
///
/// Implements planning/architecture.md section 5.3 (one transaction per applied batch).
///
/// Caller: every `apply_*` function; `RegistryStore::commit`, `Overlay::push`, `load_dump`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Writes an account row (replacing the row of the same account).
    PutAccount(AccountRow),
    /// Writes a member row.
    PutMember(MemberRow),
    /// Writes a device row.
    PutDevice(DeviceRow),
    /// Writes a revocation row.
    PutRevocation(RevocationRow),
    /// Removes a revocation row.
    DeleteRevocation(RevocationSubject),
    /// Writes an invitation (replacing the one with the same hash).
    PutInvitation(InvitationRow),
    /// Removes an invitation.
    DeleteInvitation(Hash48),
    /// Appends a line to an account's log; the store gives it its position and drops the oldest
    /// line of that account beyond [`LOG_LINES_KEPT`].
    AppendLog(LogLine),
    /// Replaces the anchors (DRIFT D-5).
    PutAnchors(AnchorSet),
    /// Replaces the voter set (DRIFT D-5).
    PutVoters(VoterSet),
    /// Writes whose maps the group takes. The first map brings it, and there is no order that writes it a second time.
    PutIssuer(Issuer),
    /// Writes which map is the newest one.
    PutTakenMap(TakenMap),
    /// Writes a map key. It stays for good, so there is no change that takes one away, and a commit refuses another one with its number
    /// ([`StoreError::Corrupt`]). The same row a second time changes nothing.
    AddMapKey(KeyRow),
    /// Writes a key epoch row.
    PutKeyEpoch(KeyEpochRow),
    /// Removes the row of a key that ended long ago: a group keeps only its newest rows
    /// (`keys::KEY_ROWS_KEPT`), so their number stays below [`KEY_EPOCHS_PER_GROUP_MAX`].
    DeleteKeyEpoch(KeyEpochKey),
    /// Writes a user group row (replacing the row of the same account and group). A group is
    /// archived, never deleted: the team log has no delete.
    PutGroup(GroupRow),
    /// Writes a membership row (replacing the row of the same account, group and member).
    PutGroupMember(GroupMemberRow),
    /// Removes a membership row.
    DeleteGroupMember {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
        /// The member.
        member: MemberId,
    },
    /// Writes the policy patch row of a group.
    PutGroupPolicy(GroupPolicyRow),
    /// Removes the policy patch row of a group (the group sets no field any more).
    DeleteGroupPolicy {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
    },
    /// Writes the next entry of a signed log. A commit refuses it ([`StoreError::NotNext`]) when its
    /// number is not the one behind the newest entry of the log, so an entry is never replaced. No change
    /// takes an entry of the team log out, and one of a member list goes only with its account ([`Change::TakeOut`]).
    AddEntry(EntryRow),
    /// Writes how far the rows follow a signed log (replacing the mark of the same log).
    PutLogMark(LogMark),
    /// Writes a row about a space (replacing the row with the same key). The first row of a space is the one that says what it is; a commit
    /// refuses every other row before it, and any row of a space that another account has ([`StoreError::NotItsSpace`]).
    PutSpaceRow(SpaceRowOf),
    /// Takes a wrapped key or an old move of the head away. The other rows of a space have no such change.
    DropSpaceRow {
        /// The account.
        account: AccountId,
        /// The space.
        space: SpaceId,
        /// Which row.
        which: Droppable,
    },
    /// Writes a row beside the team log (replacing the row with the same key).
    PutTeamRow(TeamRowOf),
    /// Takes a row beside the team log away (nothing when there is none).
    DropTeamRow {
        /// The account.
        account: AccountId,
        /// Which row.
        key: TeamRowKey,
    },
    /// Writes a row about a link or a file request (replacing the row with the same key). A commit refuses it when another account has the
    /// link, the readable name or the request ([`StoreError::NotItsShare`]), and when the row that says what it is does not come first.
    PutShareRow(ShareRowOf),
    /// Takes away the row of a file that lay in a request. The row that says that it was there stays.
    DropShareRow {
        /// The account.
        account: AccountId,
        /// The request.
        request: RequestId,
        /// The file.
        drop: DropId,
    },
    /// Writes a row about the files and logs of an account (replacing the row with the same key).
    PutSyncRow(SyncRow),
    /// Takes such a row away.
    DropSyncRow {
        /// The account.
        account: AccountId,
        /// Which row.
        key: SyncRowKey,
    },
    /// Hides an object, shows it again or lets its bytes go. It is a change of the tables of the
    /// objects, in the same step as the record that orders it.
    ChangeObject(ObjectChange),
    /// Writes a row about an erased account (replacing the row with the same key).
    PutEraseRow(EraseRow),
    /// Takes such a row away. A line of the journal has no such change.
    DropEraseRow {
        /// The account.
        account: AccountId,
        /// Which row.
        which: EraseDrop,
    },
    /// Takes rows of an erased account out of the other tables. A commit refuses it when no deletion of the account is under way
    /// ([`check_taken`]).
    TakeOut(TakeOut),
}

/// A readable store that commits changes.
///
/// Seam: the SQLite adapter of S9-int implements it inside the batch's one transaction.
///
/// Caller: `load_dump`, the dispatcher's commit (S9i), the test kit.
pub trait RegistryStore: RegistryRead {
    /// Applies the changes in order, all or none: on an `Err` nothing was written.
    fn commit(&mut self, changes: &[Change]) -> Result<(), StoreError>;
}

// ---- the work lists' predicates ----------------------------------------------------------------------

/// The ordering key of an enrollment begin nobody approved: a device that is `Pending`, has no
/// hold and was last seen before `day`.
fn unapproved_key(row: &DeviceRow, day: DayStart) -> Option<(DayStart, DeviceId)> {
    match (row.state, row.hold_until) {
        (DeviceState::Pending, None) if row.last_seen < day => Some((row.last_seen, row.device)),
        _ => None,
    }
}

/// The ordering key of an account with a step due at `now`.
fn step_due_key(row: &AccountRow, now: LeaderTime) -> Option<(DayStart, AccountId)> {
    match row.step_due {
        Some(day) if day.start() <= now => Some((day, row.account)),
        _ => None,
    }
}

/// The ordering key of a revocation that may be pruned on `day`.
fn prunable_key(row: &RevocationRow, day: DayStart) -> Option<(DayStart, RevocationSubject)> {
    match row.prune_after {
        Some(after) if after <= day => Some((after, row.subject)),
        _ => None,
    }
}

/// The ordering key of an invitation that is over on `day`.
fn over_key(row: &InvitationRow, day: DayStart) -> Option<(DayStart, Hash48)> {
    (row.over_from <= day).then_some((row.over_from, row.secret_hash))
}

/// The ordering key of a signed log in which something begins to count at `now` or before.
fn log_due_key(mark: &LogMark, now: LeaderTime) -> Option<(LeaderTime, AccountId, LogOf)> {
    match mark.due {
        Some(due) if due <= now => Some((due, mark.account, mark.log)),
        _ => None,
    }
}

// ---- the signed logs -------------------------------------------------------------------------------

/// The newest entry of a log in an ordered map of entries.
fn last_entry<'a>(
    entries: &'a BTreeMap<(AccountId, EntryKey), EntryRow>,
    account: &AccountId,
    log: &LogOf,
) -> Option<&'a EntryRow> {
    entries
        .range((*account, EntryKey::first_of(*log))..=(*account, EntryKey::last_of(*log)))
        .next_back()
        .map(|(_, row)| row)
}

/// The entries of an account from `from` on, that one included.
fn entries_from<'a>(
    entries: &'a BTreeMap<(AccountId, EntryKey), EntryRow>,
    account: &'a AccountId,
    from: &EntryKey,
) -> impl Iterator<Item = &'a EntryRow> {
    entries
        .range((Bound::Included((*account, *from)), Bound::Unbounded))
        .take_while(move |((a, _), _)| a == account)
        .map(|(_, row)| row)
}

/// Takes the entries of the member list of a space out, up to `through`.
fn take_list(
    entries: &mut BTreeMap<(AccountId, EntryKey), EntryRow>,
    account: AccountId,
    space: SpaceId,
    through: ChainSeq,
) {
    let log = LogOf::Space(space);
    let first = (account, EntryKey::first_of(log));
    let last = (account, EntryKey { log, seq: through });
    let goes: Vec<(AccountId, EntryKey)> =
        entries.range(first..=last).map(|(key, _)| *key).collect();
    for key in goes {
        entries.remove(&key);
    }
}

/// The rows about the spaces of an account from `from` on, that one included. The rows of an overlay can be `None`: taken away.
fn space_rows_from<'a, V>(
    rows: &'a BTreeMap<(AccountId, SpaceRowKey), V>,
    account: &'a AccountId,
    from: &SpaceRowKey,
) -> impl Iterator<Item = (&'a SpaceRowKey, &'a V)> {
    rows.range((Bound::Included((*account, *from)), Bound::Unbounded))
        .take_while(move |((a, _), _)| a == account)
        .map(|((_, key), row)| (key, row))
}

/// The rows beside the team log of an account from `from` on, that one included. The rows of an overlay can be `None`: taken away.
fn team_rows_from<'a, V>(
    rows: &'a BTreeMap<(AccountId, TeamRowKey), V>,
    account: &'a AccountId,
    from: &TeamRowKey,
) -> impl Iterator<Item = (&'a TeamRowKey, &'a V)> {
    rows.range((Bound::Included((*account, *from)), Bound::Unbounded))
        .take_while(move |((a, _), _)| a == account)
        .map(|((_, key), row)| (key, row))
}

/// The rows about the links and the file requests of an account from there on. The rows of an overlay can be `None`: taken away.
fn share_rows_from<'a, V>(
    rows: &'a BTreeMap<AccountId, BTreeMap<ShareRowKey, V>>,
    account: &AccountId,
    from: Bound<&ShareRowKey>,
) -> impl Iterator<Item = (&'a ShareRowKey, &'a V)> {
    let from = from.cloned();
    rows.get(account)
        .into_iter()
        .flat_map(move |rows| rows.range((from.clone(), Bound::Unbounded)))
}

/// The link, the name or the request that an account has from this row on.
fn begins_share(row: &ShareRowOf) -> Option<(SharedId, Owner)> {
    let key = row.key();
    key.begins()
        .then(|| (key.id(), Owner::Account(row.account)))
}

/// The link, the name or the request that belongs to nobody when the row with this key goes.
fn ends_share(key: &ShareRowKey) -> Option<(SharedId, Owner)> {
    key.begins().then(|| (key.id(), Owner::Nobody))
}

/// The key of the row that [`Change::DropShareRow`] takes away.
const fn here(request: RequestId, drop: DropId) -> ShareRowKey {
    ShareRowKey::Request(request, RequestPart::Here(drop))
}

/// The space that begins with this row, and its account.
fn begins_space(row: &SpaceRowOf) -> Option<(SpaceId, Owner)> {
    let space = row.key().begins()?;
    Some((space, Owner::Account(row.account)))
}

/// The space that belongs to nobody when the row with this key goes.
fn ends_space(key: &SpaceRowKey) -> Option<(SpaceId, Owner)> {
    key.begins().map(|space| (space, Owner::Nobody))
}

// ---- MemRegistry -----------------------------------------------------------------------------------

/// The lines of one account's log.
#[derive(Clone, Debug, Default)]
struct LogBook {
    /// The position the next line gets.
    next: u64,
    /// The kept lines, oldest first.
    lines: VecDeque<LoggedLine>,
}

/// Adds a map key. The one that stands under its number stays.
fn add_map_key(rows: &mut BTreeMap<u32, KeyRow>, row: &KeyRow) {
    rows.entry(row.gen).or_insert_with(|| row.clone());
}

/// Whether a store may keep these anchors.
///
/// # Errors
///
/// [`StoreError::TooLarge`] for a list that is too long, [`StoreError::Corrupt`] for keys that say of no map that
/// it named them.
///
/// Caller: every store, before it writes a `PutAnchors`.
pub fn anchors_fit(anchors: &AnchorSet) -> Result<(), StoreError> {
    anchors.check().map_err(|why| match why {
        BoundError::KeysWithoutMap => StoreError::Corrupt("trusted keys without a map"),
        BoundError::TooMany { .. }
        | BoundError::TooLong { .. }
        | BoundError::Empty { .. }
        | BoundError::BadChar { .. }
        | BoundError::BadKey { .. }
        | BoundError::WrongLength { .. }
        | BoundError::UnknownSuite { .. } => StoreError::TooLarge("anchors"),
    })
}

/// After every other time.
const ALWAYS: LeaderTime = LeaderTime::from_secs(u64::MAX);

/// The in-memory registry: the implementation every test and the simulation uses, with the same
/// answers a SQL store gives (bounded pages in key order, work lists oldest first).
///
/// Implements planning/architecture.md section 5.3 (the tables) as ordered maps: deterministic
/// iteration, no hash map.
///
/// Caller: the test kit, the tests of every registry lane, S34b and S40a (as the applier's
/// state).
#[derive(Clone, Debug, Default)]
pub struct MemRegistry {
    /// See [`MemRegistry::agree_until`]. In a node it is written with each entry whose time is agreed.
    agreed_time: Option<LeaderTime>,
    accounts: BTreeMap<AccountId, AccountRow>,
    /// What the objects of each account have. In a node their own tables say it.
    stored: BTreeMap<AccountId, ByteCount>,
    members: BTreeMap<(AccountId, MemberId), MemberRow>,
    devices: BTreeMap<DeviceId, DeviceRow>,
    devices_by_account: BTreeSet<(AccountId, DeviceId)>,
    devices_by_member: BTreeSet<(AccountId, MemberId, DeviceId)>,
    revocations: BTreeMap<RevocationSubject, RevocationRow>,
    invitations: BTreeMap<Hash48, InvitationRow>,
    logs: BTreeMap<AccountId, LogBook>,
    anchors: AnchorSet,
    voters: VoterSet,
    issuer: Option<Issuer>,
    taken_map: Option<TakenMap>,
    map_keys: BTreeMap<u32, KeyRow>,
    key_epochs: BTreeMap<KeyEpochKey, KeyEpochRow>,
    groups: BTreeMap<(AccountId, UserGroupId), GroupRow>,
    group_members: BTreeMap<(AccountId, UserGroupId, MemberId), GroupMemberRow>,
    group_members_by_member: BTreeSet<(AccountId, MemberId, UserGroupId)>,
    group_policies: BTreeMap<(AccountId, UserGroupId), GroupPolicyRow>,
    entries: BTreeMap<(AccountId, EntryKey), EntryRow>,
    log_marks: BTreeMap<(AccountId, LogOf), LogMark>,
    space_rows: BTreeMap<(AccountId, SpaceRowKey), SpaceRowOf>,
    share_rows: BTreeMap<AccountId, BTreeMap<ShareRowKey, ShareRowOf>>,
    space_owners: BTreeMap<SpaceId, Owner>,
    guests: Guests,
    share_owners: BTreeMap<SharedId, Owner>,
    team_rows: BTreeMap<(AccountId, TeamRowKey), TeamRowOf>,
    sync: SyncTable,
    erase: BTreeMap<EraseRowKey, EraseRow>,
}

/// The smallest member id: the start of an account's members in key order.
fn min_member() -> MemberId {
    MemberId::from_bytes([0; 16])
}

/// The smallest device id.
fn min_device() -> DeviceId {
    DeviceId::from_bytes([0; 16])
}

/// The smallest user group id.
fn min_group() -> UserGroupId {
    UserGroupId::from_bytes([0; 16])
}

impl MemRegistry {
    /// An empty registry.
    pub fn new() -> MemRegistry {
        MemRegistry::default()
    }

    /// Says what the objects of `account` have from now on.
    pub fn store_bytes(&mut self, account: AccountId, stored: ByteCount) {
        self.stored.insert(account, stored);
    }

    /// Puts an object there, as `pack_commit` does in a node.
    pub fn put_object(&mut self, at: ObjectAt, fact: ObjectFact) {
        self.sync.put_object(at, fact);
    }

    /// Says up to which time the servers agree from now on. Before the first call they agree on every time.
    pub fn agree_until(&mut self, time: LeaderTime) {
        self.agreed_time = Some(time);
    }

    /// How many accounts there are.
    pub fn account_count(&self) -> usize {
        self.accounts.len()
    }

    /// Checks what a commit can refuse, before anything is written.
    fn validate(change: &Change) -> Result<(), StoreError> {
        match change {
            Change::PutAnchors(anchors) => anchors_fit(anchors),
            Change::PutKeyEpoch(row) if row.sealed.len() > crate::rows::KEY_SEALED_MAX => {
                Err(StoreError::TooLarge("key epoch sealed blobs"))
            }
            Change::PutVoters(voters) if voters.len() > VOTERS_MAX => {
                Err(StoreError::TooLarge("voters"))
            }
            Change::AddEntry(row) if row.entry.len() > ENTRY_LENGTH_MOST => {
                Err(StoreError::TooLarge("a log entry"))
            }
            _ => Ok(()),
        }
    }

    /// Checks that each entry in `changes` has the next number of its log. The entries of one commit
    /// follow each other: with number 7 as the newest, 8 and 9 in one commit are right, 9 and 8 are not.
    fn validate_entries(&self, changes: &[Change]) -> Result<(), StoreError> {
        let mut newest: BTreeMap<(AccountId, LogOf), EntryKey> = BTreeMap::new();
        for change in changes {
            let Change::AddEntry(row) = change else {
                continue;
            };
            let log = (row.account, row.key.log);
            let end = match newest.get(&log) {
                Some(key) => Some(*key),
                None => last_entry(&self.entries, &row.account, &row.key.log).map(|row| row.key),
            };
            let expected = match end {
                Some(key) => key.next(),
                None => Some(EntryKey::first_of(row.key.log)),
            };
            if expected != Some(row.key) {
                return Err(StoreError::NotNext);
            }
            newest.insert(log, row.key);
        }
        Ok(())
    }

    /// Checks that each row of a space in `changes` belongs to the account that has the space. A space that begins with one of these changes
    /// counts for the rows behind it.
    fn validate_spaces(&self, changes: &[Change]) -> Result<(), StoreError> {
        let mut begun: BTreeMap<SpaceId, Owner> = BTreeMap::new();
        for change in changes {
            let Change::PutSpaceRow(row) = change else {
                continue;
            };
            let Some(space) = row.key().space() else {
                continue;
            };
            let owner = begun.get(&space).or_else(|| self.space_owners.get(&space));
            match (owner, begins_space(row)) {
                (Some(owner), _) if owner.is(&row.account) => {}
                (None, Some((space, owner))) => {
                    begun.insert(space, owner);
                }
                (Some(_), _) | (None, None) => return Err(StoreError::NotItsSpace),
            }
        }
        Ok(())
    }

    /// Checks that each row of a link or a request in `changes` belongs to the account that has it. One that begins with one of these changes
    /// counts for the rows behind it.
    fn validate_shares(&self, changes: &[Change]) -> Result<(), StoreError> {
        let mut begun: BTreeMap<SharedId, Owner> = BTreeMap::new();
        for change in changes {
            let Change::PutShareRow(row) = change else {
                continue;
            };
            let key = row.key();
            let id = key.id();
            match begun.get(&id).or_else(|| self.share_owners.get(&id)) {
                Some(owner) if owner.is(&row.account) => {}
                None if key.begins() => {
                    begun.insert(id, Owner::Account(row.account));
                }
                Some(_) | None => return Err(StoreError::NotItsShare),
            }
        }
        Ok(())
    }

    /// Checks that no map key in `changes` has the number of another one.
    fn validate_map_keys(&self, changes: &[Change]) -> Result<(), StoreError> {
        let mut added: BTreeMap<u32, &KeyRow> = BTreeMap::new();
        for change in changes {
            let Change::AddMapKey(row) = change else {
                continue;
            };
            let held = self.map_keys.get(&row.gen);
            if adds_map_key(held.or_else(|| added.get(&row.gen).copied()), row)? {
                added.insert(row.gen, row);
            }
        }
        Ok(())
    }

    fn put_device(&mut self, row: &DeviceRow) {
        if let Some(old) = self.devices.get(&row.device) {
            self.devices_by_account.remove(&(old.account, old.device));
            self.devices_by_member
                .remove(&(old.account, old.member, old.device));
        }
        self.devices_by_account.insert((row.account, row.device));
        self.devices_by_member
            .insert((row.account, row.member, row.device));
        self.devices.insert(row.device, row.clone());
    }

    fn put_group_member(&mut self, row: &GroupMemberRow) {
        self.group_members_by_member
            .insert((row.account, row.member, row.group));
        self.group_members
            .insert((row.account, row.group, row.member), row.clone());
    }

    fn delete_group_member(&mut self, account: &AccountId, group: &UserGroupId, member: &MemberId) {
        self.group_members_by_member
            .remove(&(*account, *member, *group));
        self.group_members.remove(&(*account, *group, *member));
    }

    fn append_log(&mut self, line: &LogLine) {
        let book = self.logs.entry(line.account).or_default();
        let seq = LogSeq::new(book.next);
        // a log that has taken 2^64 lines cannot exist: the counter saturates instead of wrapping
        book.next = book.next.saturating_add(1);
        book.lines.push_back(LoggedLine {
            seq,
            line: line.clone(),
        });
        while book.lines.len() > LOG_LINES_KEPT {
            book.lines.pop_front();
        }
    }

    /// Takes rows of an erased account out. Whose a space, a link or a request is stays written down.
    fn take_out(&mut self, out: &TakeOut) {
        let account = out.account();
        match out.what() {
            Taken::Account => {
                self.accounts.remove(&account);
                self.stored.remove(&account);
            }
            Taken::AccountLog => {
                self.logs.remove(&account);
            }
            Taken::Member(member) => {
                self.members.remove(&(account, *member));
            }
            Taken::Device(device) => {
                let row = self.devices.get(device);
                if let Some(member) = row
                    .filter(|row| row.account == account)
                    .map(|row| row.member)
                {
                    self.devices.remove(device);
                    self.devices_by_account.remove(&(account, *device));
                    self.devices_by_member.remove(&(account, member, *device));
                }
            }
            Taken::Group(group) => {
                self.groups.remove(&(account, *group));
            }
            Taken::SpaceRow(key) => {
                self.space_rows.remove(&(account, *key));
                self.space_owners.extend(ends_space(key));
                self.guests.put(as_guest::taken(key));
            }
            Taken::ShareRow(key) => {
                if let Some(rows) = self.share_rows.get_mut(&account) {
                    rows.remove(key);
                }
                self.share_owners.extend(ends_share(key));
            }
            Taken::Entries { space, through } => {
                take_list(&mut self.entries, account, *space, *through);
            }
            Taken::Mark(space) => {
                self.log_marks.remove(&(account, LogOf::Space(*space)));
            }
        }
    }

    /// Writes one change (the checks of `commit` have been made).
    fn apply(&mut self, change: &Change) {
        match change {
            Change::PutAccount(row) => {
                self.accounts.insert(row.account, row.clone());
            }
            Change::PutMember(row) => {
                self.members.insert((row.account, row.member), row.clone());
            }
            Change::PutDevice(row) => self.put_device(row),
            Change::PutRevocation(row) => {
                self.revocations.insert(row.subject, row.clone());
            }
            Change::DeleteRevocation(subject) => {
                self.revocations.remove(subject);
            }
            Change::PutInvitation(row) => {
                self.invitations.insert(row.secret_hash, row.clone());
            }
            Change::DeleteInvitation(secret_hash) => {
                self.invitations.remove(secret_hash);
            }
            Change::AppendLog(line) => self.append_log(line),
            Change::PutAnchors(anchors) => self.anchors = anchors.clone(),
            Change::PutVoters(voters) => self.voters = voters.clone(),
            Change::PutIssuer(issuer) => self.issuer = Some(*issuer),
            Change::PutTakenMap(taken) => self.taken_map = Some(taken.clone()),
            Change::AddMapKey(row) => add_map_key(&mut self.map_keys, row),
            Change::PutKeyEpoch(row) => {
                self.key_epochs.insert(KeyEpochKey::of(row), row.clone());
            }
            Change::DeleteKeyEpoch(key) => {
                self.key_epochs.remove(key);
            }
            Change::PutGroup(row) => {
                self.groups.insert((row.account, row.group), row.clone());
            }
            Change::PutGroupMember(row) => self.put_group_member(row),
            Change::DeleteGroupMember {
                account,
                group,
                member,
            } => self.delete_group_member(account, group, member),
            Change::PutGroupPolicy(row) => {
                self.group_policies
                    .insert((row.account, row.group), row.clone());
            }
            Change::DeleteGroupPolicy { account, group } => {
                self.group_policies.remove(&(*account, *group));
            }
            Change::AddEntry(row) => {
                self.entries.insert((row.account, row.key), row.clone());
            }
            Change::PutLogMark(mark) => {
                self.log_marks
                    .insert((mark.account, mark.log), mark.clone());
            }
            Change::PutSpaceRow(row) => {
                self.space_owners.extend(begins_space(row));
                self.guests.put(as_guest::said_by(row));
                self.space_rows
                    .insert((row.account, row.key()), row.clone());
            }
            Change::DropSpaceRow {
                account,
                space,
                which,
            } => {
                self.space_rows.remove(&(*account, which.of(*space)));
            }
            Change::PutShareRow(row) => {
                self.share_owners.extend(begins_share(row));
                self.share_rows
                    .entry(row.account)
                    .or_default()
                    .insert(row.key(), row.clone());
            }
            Change::DropShareRow {
                account,
                request,
                drop,
            } => {
                if let Some(rows) = self.share_rows.get_mut(account) {
                    rows.remove(&here(*request, *drop));
                }
            }
            Change::PutTeamRow(row) => {
                self.team_rows.insert((row.account, row.key()), row.clone());
            }
            Change::DropTeamRow { account, key } => {
                self.team_rows.remove(&(*account, *key));
            }
            Change::PutSyncRow(row) => self.sync.put(row),
            Change::DropSyncRow { account, key } => self.sync.drop_row(account, key),
            Change::ChangeObject(change) => self.sync.change(change),
            Change::PutEraseRow(row) => {
                self.erase.insert(row.key(), row.clone());
            }
            Change::DropEraseRow { account, which } => {
                self.erase.remove(&which.of(*account));
            }
            Change::TakeOut(out) => self.take_out(out),
        }
    }

    /// Writes changes WITHOUT the checks of `commit` and without a failure to report: for building
    /// a registry in a test (the test kit's fixtures and the golden registry); a production writer
    /// commits.
    ///
    /// Seam: `Fixture`, `golden_registry` and the tests that arrange a state.
    pub fn seed(&mut self, changes: &[Change]) {
        for change in changes {
            self.apply(change);
        }
    }

    /// The row an index entry points at: a missing row is damage, not absence.
    fn indexed<'a, K: Ord, V>(
        map: &'a BTreeMap<K, V>,
        key: &K,
        what: &'static str,
    ) -> Result<&'a V, StoreError> {
        map.get(key).ok_or(StoreError::Corrupt(what))
    }
}

impl RegistryRead for MemRegistry {
    fn account(&self, id: &AccountId) -> Result<Option<AccountRow>, StoreError> {
        Ok(self.accounts.get(id).cloned())
    }

    fn stored(&self, account: &AccountId) -> Result<ByteCount, StoreError> {
        // no objects is a number that is known, and it is none
        Ok(self.stored.get(account).copied().unwrap_or(ByteCount::ZERO))
    }

    fn member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Option<MemberRow>, StoreError> {
        Ok(self.members.get(&(*account, *member)).cloned())
    }

    fn device(&self, id: &DeviceId) -> Result<Option<DeviceRow>, StoreError> {
        Ok(self.devices.get(id).cloned())
    }

    fn revocation(&self, subject: &RevocationSubject) -> Result<Option<RevocationRow>, StoreError> {
        Ok(self.revocations.get(subject).cloned())
    }

    fn invitation(&self, secret_hash: &Hash48) -> Result<Option<InvitationRow>, StoreError> {
        Ok(self.invitations.get(secret_hash).cloned())
    }

    fn devices_of_member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Vec<DeviceRow>, StoreError> {
        let start = (*account, *member, min_device());
        let mut rows = Vec::new();
        for (_, _, device) in self
            .devices_by_member
            .range((Bound::Included(start), Bound::Unbounded))
            .take_while(|(a, m, _)| a == account && m == member)
        {
            if rows.len() >= MEMBER_DEVICES_MAX {
                return Err(StoreError::TooLarge("devices of a member"));
            }
            rows.push(MemRegistry::indexed(&self.devices, device, "device index")?.clone());
        }
        Ok(rows)
    }

    fn members_page(
        &self,
        account: &AccountId,
        after: Option<&MemberId>,
        limit: PageLimit,
    ) -> Result<Vec<MemberRow>, StoreError> {
        let start = match after {
            Some(member) => Bound::Excluded((*account, *member)),
            None => Bound::Included((*account, min_member())),
        };
        Ok(self
            .members
            .range((start, Bound::Unbounded))
            .take_while(|((a, _), _)| a == account)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn devices_page(
        &self,
        account: &AccountId,
        after: Option<&DeviceId>,
        limit: PageLimit,
    ) -> Result<Vec<DeviceRow>, StoreError> {
        let start = match after {
            Some(device) => Bound::Excluded((*account, *device)),
            None => Bound::Included((*account, min_device())),
        };
        let mut rows = Vec::new();
        for (_, device) in self
            .devices_by_account
            .range((start, Bound::Unbounded))
            .take_while(|(a, _)| a == account)
            .take(limit.get())
        {
            rows.push(MemRegistry::indexed(&self.devices, device, "device index")?.clone());
        }
        Ok(rows)
    }

    fn accounts_page(
        &self,
        after: Option<&AccountId>,
        limit: PageLimit,
    ) -> Result<Vec<AccountRow>, StoreError> {
        let start = match after {
            Some(account) => Bound::Excluded(*account),
            None => Bound::Unbounded,
        };
        Ok(self
            .accounts
            .range((start, Bound::Unbounded))
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn log_page(
        &self,
        account: &AccountId,
        after: Option<LogSeq>,
        limit: PageLimit,
    ) -> Result<Vec<LoggedLine>, StoreError> {
        let Some(book) = self.logs.get(account) else {
            return Ok(Vec::new());
        };
        Ok(book
            .lines
            .iter()
            .filter(|line| after.is_none_or(|seq| line.seq > seq))
            .take(limit.get())
            .cloned()
            .collect())
    }

    fn revocations_page(
        &self,
        after: Option<&RevocationSubject>,
        limit: PageLimit,
    ) -> Result<Vec<RevocationRow>, StoreError> {
        let start = match after {
            Some(subject) => Bound::Excluded(*subject),
            None => Bound::Unbounded,
        };
        Ok(self
            .revocations
            .range((start, Bound::Unbounded))
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn invitations_page(
        &self,
        after: Option<&Hash48>,
        limit: PageLimit,
    ) -> Result<Vec<InvitationRow>, StoreError> {
        let start = match after {
            Some(secret_hash) => Bound::Excluded(*secret_hash),
            None => Bound::Unbounded,
        };
        let rows = self.invitations.range((start, Bound::Unbounded));
        Ok(rows.take(limit.get()).map(|(_, row)| row.clone()).collect())
    }

    fn anchors(&self) -> Result<AnchorSet, StoreError> {
        Ok(self.anchors.clone())
    }

    fn voters(&self) -> Result<VoterSet, StoreError> {
        Ok(self.voters.clone())
    }

    fn issuer(&self) -> Result<Option<Issuer>, StoreError> {
        Ok(self.issuer)
    }

    fn taken_map(&self) -> Result<Option<TakenMap>, StoreError> {
        Ok(self.taken_map.clone())
    }

    fn map_keys(&self) -> Result<Vec<KeyRow>, StoreError> {
        Ok(self.map_keys.values().cloned().collect())
    }

    fn agreed_time(&self) -> Result<LeaderTime, StoreError> {
        Ok(self.agreed_time.unwrap_or(ALWAYS))
    }

    fn key_epochs(&self, group: MetaGroupId) -> Result<Vec<KeyEpochRow>, StoreError> {
        let rows: Vec<KeyEpochRow> = self
            .key_epochs
            .values()
            .filter(|row| row.group == group)
            .cloned()
            .collect();
        if rows.len() > KEY_EPOCHS_PER_GROUP_MAX {
            return Err(StoreError::TooLarge("key epochs of a group"));
        }
        Ok(rows)
    }

    fn key_epochs_page(
        &self,
        after: Option<&KeyEpochKey>,
        limit: PageLimit,
    ) -> Result<Vec<KeyEpochRow>, StoreError> {
        let start = match after {
            Some(key) => Bound::Excluded(*key),
            None => Bound::Unbounded,
        };
        Ok(self
            .key_epochs
            .range((start, Bound::Unbounded))
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn group(
        &self,
        account: &AccountId,
        group: &UserGroupId,
    ) -> Result<Option<GroupRow>, StoreError> {
        Ok(self.groups.get(&(*account, *group)).cloned())
    }

    fn groups_page(
        &self,
        account: &AccountId,
        after: Option<&UserGroupId>,
        limit: PageLimit,
    ) -> Result<Vec<GroupRow>, StoreError> {
        let start = match after {
            Some(group) => Bound::Excluded((*account, *group)),
            None => Bound::Included((*account, min_group())),
        };
        Ok(self
            .groups
            .range((start, Bound::Unbounded))
            .take_while(|((a, _), _)| a == account)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn group_member(
        &self,
        account: &AccountId,
        group: &UserGroupId,
        member: &MemberId,
    ) -> Result<Option<GroupMemberRow>, StoreError> {
        Ok(self
            .group_members
            .get(&(*account, *group, *member))
            .cloned())
    }

    fn groups_of_member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Vec<GroupMemberRow>, StoreError> {
        let start = (*account, *member, min_group());
        let mut rows = Vec::new();
        for (_, _, group) in self
            .group_members_by_member
            .range((Bound::Included(start), Bound::Unbounded))
            .take_while(|(a, m, _)| a == account && m == member)
        {
            if rows.len() >= GROUPS_OF_MEMBER_MAX {
                return Err(StoreError::TooLarge("groups of a member"));
            }
            let key = (*account, *group, *member);
            rows.push(
                MemRegistry::indexed(&self.group_members, &key, "group member index")?.clone(),
            );
        }
        Ok(rows)
    }

    fn group_members_page(
        &self,
        account: &AccountId,
        after: Option<&GroupMemberKey>,
        limit: PageLimit,
    ) -> Result<Vec<GroupMemberRow>, StoreError> {
        let start = match after {
            Some(key) => Bound::Excluded((*account, key.group, key.member)),
            None => Bound::Included((*account, min_group(), min_member())),
        };
        Ok(self
            .group_members
            .range((start, Bound::Unbounded))
            .take_while(|((a, _, _), _)| a == account)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn group_policy(
        &self,
        account: &AccountId,
        group: &UserGroupId,
    ) -> Result<Option<GroupPolicyRow>, StoreError> {
        Ok(self.group_policies.get(&(*account, *group)).cloned())
    }

    fn group_policies_page(
        &self,
        account: &AccountId,
        after: Option<&UserGroupId>,
        limit: PageLimit,
    ) -> Result<Vec<GroupPolicyRow>, StoreError> {
        let start = match after {
            Some(group) => Bound::Excluded((*account, *group)),
            None => Bound::Included((*account, min_group())),
        };
        Ok(self
            .group_policies
            .range((start, Bound::Unbounded))
            .take_while(|((a, _), _)| a == account)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn log_entry(
        &self,
        account: &AccountId,
        key: &EntryKey,
    ) -> Result<Option<EntryRow>, StoreError> {
        Ok(self.entries.get(&(*account, *key)).cloned())
    }

    fn log_end(&self, account: &AccountId, log: &LogOf) -> Result<Option<EntryRow>, StoreError> {
        Ok(last_entry(&self.entries, account, log).cloned())
    }

    fn entries_page(
        &self,
        account: &AccountId,
        from: &EntryKey,
        limit: EntriesLimit,
    ) -> Result<Vec<EntryRow>, StoreError> {
        Ok(entries_from(&self.entries, account, from)
            .take(limit.get())
            .cloned()
            .collect())
    }

    fn log_mark(&self, account: &AccountId, log: &LogOf) -> Result<Option<LogMark>, StoreError> {
        Ok(self.log_marks.get(&(*account, *log)).cloned())
    }

    fn logs_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, LogOf)>, StoreError> {
        let due: BTreeSet<(LeaderTime, AccountId, LogOf)> = self
            .log_marks
            .values()
            .filter_map(|mark| log_due_key(mark, now))
            .collect();
        Ok(due
            .into_iter()
            .take(limit.get())
            .map(|(_, account, log)| (account, log))
            .collect())
    }

    fn space_row(
        &self,
        account: &AccountId,
        key: &SpaceRowKey,
    ) -> Result<Option<SpaceRowOf>, StoreError> {
        Ok(self.space_rows.get(&(*account, *key)).cloned())
    }

    fn space_rows_page(
        &self,
        account: &AccountId,
        from: &SpaceRowKey,
        limit: EntriesLimit,
    ) -> Result<Vec<SpaceRowOf>, StoreError> {
        Ok(space_rows_from(&self.space_rows, account, from)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn space_owner(&self, space: &SpaceId) -> Result<Option<Owner>, StoreError> {
        Ok(self.space_owners.get(space).copied())
    }

    fn spaces_as_guest(
        &self,
        account: &AccountId,
        member: &MemberId,
        after: Option<&SpaceId>,
        limit: PageLimit,
    ) -> Result<Vec<SpaceId>, StoreError> {
        Ok(self.guests.page((account, member), after, limit))
    }

    fn team_row(
        &self,
        account: &AccountId,
        key: &TeamRowKey,
    ) -> Result<Option<TeamRowOf>, StoreError> {
        Ok(self.team_rows.get(&(*account, *key)).cloned())
    }

    fn team_rows_page(
        &self,
        account: &AccountId,
        from: &TeamRowKey,
        limit: EntriesLimit,
    ) -> Result<Vec<TeamRowOf>, StoreError> {
        Ok(team_rows_from(&self.team_rows, account, from)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn share_row(
        &self,
        account: &AccountId,
        key: &ShareRowKey,
    ) -> Result<Option<ShareRowOf>, StoreError> {
        Ok(self
            .share_rows
            .get(account)
            .and_then(|rows| rows.get(key))
            .cloned())
    }

    fn share_rows_page(
        &self,
        account: &AccountId,
        from: Bound<&ShareRowKey>,
        limit: EntriesLimit,
    ) -> Result<Vec<ShareRowOf>, StoreError> {
        Ok(share_rows_from(&self.share_rows, account, from)
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn share_owner(&self, id: &SharedId) -> Result<Option<Owner>, StoreError> {
        Ok(self.share_owners.get(id).copied())
    }

    fn sync_row(
        &self,
        account: &AccountId,
        key: &SyncRowKey,
    ) -> Result<Option<SyncRow>, StoreError> {
        Ok(self.sync.row(account, key))
    }

    fn sync_rows_page(
        &self,
        account: &AccountId,
        from: &SyncRowKey,
        limit: PageLimit,
    ) -> Result<Vec<SyncRow>, StoreError> {
        Ok(self.sync.page(account, from, limit))
    }

    fn sync_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, SyncRowKey)>, StoreError> {
        Ok(self.sync.due(now, limit))
    }

    fn object(&self, at: &ObjectAt) -> Result<Option<ObjectFact>, StoreError> {
        Ok(self.sync.object(at))
    }

    fn objects_page(
        &self,
        account: &AccountId,
        space: &SpaceId,
        after: Option<&ObjectName>,
        limit: PageLimit,
    ) -> Result<Vec<(ObjectName, ObjectFact)>, StoreError> {
        Ok(self.sync.objects(account, space, after, limit))
    }

    fn erase_row(&self, key: &EraseRowKey) -> Result<Option<EraseRow>, StoreError> {
        Ok(self.erase.get(key).cloned())
    }

    fn erase_rows_page(
        &self,
        from: Bound<&EraseRowKey>,
        limit: PageLimit,
    ) -> Result<Vec<EraseRow>, StoreError> {
        Ok(self
            .erase
            .range((from, Bound::Unbounded))
            .take(limit.get())
            .map(|(_, row)| row.clone())
            .collect())
    }

    fn devices_unapproved_before(
        &self,
        day: DayStart,
        limit: PageLimit,
    ) -> Result<Vec<DeviceId>, StoreError> {
        let stale: BTreeMap<(DayStart, DeviceId), DeviceId> = self
            .devices
            .values()
            .filter_map(|row| unapproved_key(row, day).map(|key| (key, row.device)))
            .collect();
        Ok(stale.into_values().take(limit.get()).collect())
    }

    fn accounts_step_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<AccountId>, StoreError> {
        let due: BTreeMap<(DayStart, AccountId), AccountId> = self
            .accounts
            .values()
            .filter_map(|row| step_due_key(row, now).map(|key| (key, row.account)))
            .collect();
        Ok(due.into_values().take(limit.get()).collect())
    }

    fn revocations_prunable(
        &self,
        day: DayStart,
        limit: PageLimit,
    ) -> Result<Vec<RevocationSubject>, StoreError> {
        let due: BTreeMap<(DayStart, RevocationSubject), RevocationSubject> = self
            .revocations
            .values()
            .filter_map(|row| prunable_key(row, day).map(|key| (key, row.subject)))
            .collect();
        Ok(due.into_values().take(limit.get()).collect())
    }

    fn invitations_over(&self, day: DayStart, limit: PageLimit) -> Result<Vec<Hash48>, StoreError> {
        let rows = self.invitations.values();
        let over: BTreeSet<_> = rows.filter_map(|row| over_key(row, day)).collect();
        Ok(over
            .into_iter()
            .take(limit.get())
            .map(|key| key.1)
            .collect())
    }
}

impl RegistryStore for MemRegistry {
    fn commit(&mut self, changes: &[Change]) -> Result<(), StoreError> {
        // all or none: what a commit can refuse is checked before the first write
        for change in changes {
            MemRegistry::validate(change)?;
        }
        self.validate_entries(changes)?;
        self.validate_spaces(changes)?;
        self.validate_shares(changes)?;
        self.validate_map_keys(changes)?;
        check_taken(changes, |account| {
            Ok(self.erase.contains_key(&EraseRowKey::Under(*account)))
        })?;
        self.sync
            .check(changes.iter().filter_map(|change| match change {
                Change::ChangeObject(change) => Some(change),
                _ => None,
            }))?;
        self.seed(changes);
        Ok(())
    }
}

// ---- Overlay -------------------------------------------------------------------------------------------

/// The rows of a merged page: the base's page, each row replaced or removed by the overlay's entry
/// of the same key, and the overlay's other entries in key order. `overlay` maps a key to its
/// row, or to `None` for a row the overlay removed.
fn merge_page<K, V>(
    after: Option<&K>,
    limit: PageLimit,
    overlay: &BTreeMap<K, Option<V>>,
    mut base_page: impl FnMut(Option<&K>, PageLimit) -> Result<Vec<V>, StoreError>,
    key_of: impl Fn(&V) -> K,
) -> Result<Vec<V>, StoreError>
where
    K: Ord + Clone,
    V: Clone,
{
    let wanted = limit.get();
    let mut out: Vec<V> = Vec::new();
    let mut cursor: Option<K> = after.cloned();
    let lower = match &cursor {
        Some(key) => Bound::Excluded(key.clone()),
        None => Bound::Unbounded,
    };
    let mut pending = overlay.range((lower, Bound::Unbounded)).peekable();
    loop {
        let page = base_page(cursor.as_ref(), limit)?;
        let exhausted = page.len() < wanted;
        let last_key = page.last().map(&key_of);
        for row in page {
            let key = key_of(&row);
            // the overlay's entries below this key come first
            while matches!(pending.peek(), Some((overlay_key, _)) if **overlay_key < key) {
                if let Some((_, Some(value))) = pending.next() {
                    out.push(value.clone());
                    if out.len() >= wanted {
                        return Ok(out);
                    }
                }
            }
            // the overlay's entry for the same key replaces (or removes) the base row
            if matches!(pending.peek(), Some((overlay_key, _)) if **overlay_key == key) {
                if let Some((_, Some(value))) = pending.next() {
                    out.push(value.clone());
                }
            } else {
                out.push(row);
            }
            if out.len() >= wanted {
                return Ok(out);
            }
        }
        if exhausted {
            break;
        }
        cursor = last_key;
    }
    // the base has no more rows: the rest of the overlay
    for (_, entry) in pending {
        if let Some(value) = entry {
            out.push(value.clone());
            if out.len() >= wanted {
                break;
            }
        }
    }
    Ok(out)
}

/// A scratch view over a base registry: the leader's dry run of a batch (planning/architecture.md
/// section 2.4: "the leader first applies each batch in a scratch transaction") and the way a
/// batch's later entries see its earlier ones. Reads answer the pending changes first, then the
/// base; the base is never written; dropping the overlay discards everything; `into_changes` gives
/// the changes to commit.
///
/// Implements planning/architecture.md section 2.4 and section 1.4 rule 11.
///
/// Caller: S40a (the dry run, `azlin-metasafety`), S9i (`apply_batch`).
pub struct Overlay<'a, R: RegistryRead> {
    base: &'a R,
    changes: Vec<Change>,
    accounts: BTreeMap<AccountId, Option<AccountRow>>,
    members: BTreeMap<(AccountId, MemberId), Option<MemberRow>>,
    devices: BTreeMap<DeviceId, Option<DeviceRow>>,
    revocations: BTreeMap<RevocationSubject, Option<RevocationRow>>,
    invitations: BTreeMap<Hash48, Option<InvitationRow>>,
    logs: BTreeMap<AccountId, Vec<LogLine>>,
    /// The accounts whose lines in the base are gone.
    logs_taken: BTreeSet<AccountId>,
    anchors: Option<AnchorSet>,
    voters: Option<VoterSet>,
    issuer: Option<Issuer>,
    taken_map: Option<TakenMap>,
    map_keys: BTreeMap<u32, KeyRow>,
    key_epochs: BTreeMap<KeyEpochKey, Option<KeyEpochRow>>,
    groups: BTreeMap<(AccountId, UserGroupId), Option<GroupRow>>,
    group_members: BTreeMap<(AccountId, UserGroupId, MemberId), Option<GroupMemberRow>>,
    group_policies: BTreeMap<(AccountId, UserGroupId), Option<GroupPolicyRow>>,
    entries: BTreeMap<(AccountId, EntryKey), EntryRow>,
    /// Up to which entry the member lists in the base are gone.
    lists_taken: BTreeMap<(AccountId, SpaceId), ChainSeq>,
    log_marks: BTreeMap<(AccountId, LogOf), Option<LogMark>>,
    space_rows: BTreeMap<(AccountId, SpaceRowKey), Option<SpaceRowOf>>,
    share_rows: BTreeMap<AccountId, BTreeMap<ShareRowKey, Option<ShareRowOf>>>,
    space_owners: BTreeMap<SpaceId, Owner>,
    guests: ChangedGuests,
    share_owners: BTreeMap<SharedId, Owner>,
    team_rows: BTreeMap<(AccountId, TeamRowKey), Option<TeamRowOf>>,
    sync: SyncOver,
    erase: BTreeMap<EraseRowKey, Option<EraseRow>>,
}

impl<'a, R: RegistryRead> Overlay<'a, R> {
    /// An overlay with no pending change over `base`.
    pub fn new(base: &'a R) -> Overlay<'a, R> {
        Overlay {
            base,
            changes: Vec::new(),
            accounts: BTreeMap::new(),
            members: BTreeMap::new(),
            devices: BTreeMap::new(),
            revocations: BTreeMap::new(),
            invitations: BTreeMap::new(),
            logs: BTreeMap::new(),
            logs_taken: BTreeSet::new(),
            anchors: None,
            voters: None,
            issuer: None,
            taken_map: None,
            map_keys: BTreeMap::new(),
            key_epochs: BTreeMap::new(),
            groups: BTreeMap::new(),
            group_members: BTreeMap::new(),
            group_policies: BTreeMap::new(),
            entries: BTreeMap::new(),
            lists_taken: BTreeMap::new(),
            log_marks: BTreeMap::new(),
            space_rows: BTreeMap::new(),
            space_owners: BTreeMap::new(),
            guests: ChangedGuests::default(),
            share_rows: BTreeMap::new(),
            share_owners: BTreeMap::new(),
            team_rows: BTreeMap::new(),
            sync: SyncOver::default(),
            erase: BTreeMap::new(),
        }
    }

    /// Takes rows of an erased account out of what later reads see.
    fn take_out(&mut self, out: &TakeOut) {
        let account = out.account();
        match out.what() {
            Taken::Account => {
                self.accounts.insert(account, None);
            }
            Taken::AccountLog => {
                self.logs.remove(&account);
                self.logs_taken.insert(account);
            }
            Taken::Member(member) => {
                self.members.insert((account, *member), None);
            }
            Taken::Device(device) => {
                self.devices.insert(*device, None);
            }
            Taken::Group(group) => {
                self.groups.insert((account, *group), None);
            }
            Taken::SpaceRow(key) => {
                self.space_rows.insert((account, *key), None);
                self.space_owners.extend(ends_space(key));
                self.guests.put(as_guest::taken(key));
            }
            Taken::ShareRow(key) => {
                self.share_rows
                    .entry(account)
                    .or_default()
                    .insert(key.clone(), None);
                self.share_owners.extend(ends_share(key));
            }
            Taken::Entries { space, through } => {
                take_list(&mut self.entries, account, *space, *through);
                let taken = self
                    .lists_taken
                    .entry((account, *space))
                    .or_insert(*through);
                *taken = (*taken).max(*through);
            }
            Taken::Mark(space) => {
                self.log_marks.insert((account, LogOf::Space(*space)), None);
            }
        }
    }

    /// Whether this entry of the base went with the member list of its space.
    fn is_taken(&self, account: &AccountId, key: &EntryKey) -> bool {
        match key.log {
            LogOf::Team => false,
            LogOf::Space(space) => self
                .lists_taken
                .get(&(*account, space))
                .is_some_and(|through| key.seq <= *through),
        }
    }

    /// Adds changes, in order: later reads see them (the last write of a key wins).
    pub fn push(&mut self, changes: &[Change]) {
        for change in changes {
            match change {
                Change::PutAccount(row) => {
                    self.accounts.insert(row.account, Some(row.clone()));
                }
                Change::PutMember(row) => {
                    self.members
                        .insert((row.account, row.member), Some(row.clone()));
                }
                Change::PutDevice(row) => {
                    self.devices.insert(row.device, Some(row.clone()));
                }
                Change::PutRevocation(row) => {
                    self.revocations.insert(row.subject, Some(row.clone()));
                }
                Change::DeleteRevocation(subject) => {
                    self.revocations.insert(*subject, None);
                }
                Change::PutInvitation(row) => {
                    self.invitations.insert(row.secret_hash, Some(row.clone()));
                }
                Change::DeleteInvitation(secret_hash) => {
                    self.invitations.insert(*secret_hash, None);
                }
                Change::AppendLog(line) => {
                    self.logs
                        .entry(line.account)
                        .or_default()
                        .push(line.clone());
                }
                Change::PutAnchors(anchors) => self.anchors = Some(anchors.clone()),
                Change::PutVoters(voters) => self.voters = Some(voters.clone()),
                Change::PutIssuer(issuer) => self.issuer = Some(*issuer),
                Change::PutTakenMap(taken) => self.taken_map = Some(taken.clone()),
                Change::AddMapKey(row) => add_map_key(&mut self.map_keys, row),
                Change::PutKeyEpoch(row) => {
                    self.key_epochs
                        .insert(KeyEpochKey::of(row), Some(row.clone()));
                }
                Change::DeleteKeyEpoch(key) => {
                    self.key_epochs.insert(*key, None);
                }
                Change::PutGroup(row) => {
                    self.groups
                        .insert((row.account, row.group), Some(row.clone()));
                }
                Change::PutGroupMember(row) => {
                    self.group_members
                        .insert((row.account, row.group, row.member), Some(row.clone()));
                }
                Change::DeleteGroupMember {
                    account,
                    group,
                    member,
                } => {
                    self.group_members.insert((*account, *group, *member), None);
                }
                Change::PutGroupPolicy(row) => {
                    self.group_policies
                        .insert((row.account, row.group), Some(row.clone()));
                }
                Change::DeleteGroupPolicy { account, group } => {
                    self.group_policies.insert((*account, *group), None);
                }
                Change::AddEntry(row) => {
                    self.entries.insert((row.account, row.key), row.clone());
                }
                Change::PutLogMark(mark) => {
                    self.log_marks
                        .insert((mark.account, mark.log), Some(mark.clone()));
                }
                Change::PutSpaceRow(row) => {
                    self.space_owners.extend(begins_space(row));
                    self.guests.put(as_guest::said_by(row));
                    self.space_rows
                        .insert((row.account, row.key()), Some(row.clone()));
                }
                Change::DropSpaceRow {
                    account,
                    space,
                    which,
                } => {
                    self.space_rows.insert((*account, which.of(*space)), None);
                }
                Change::PutShareRow(row) => {
                    self.share_owners.extend(begins_share(row));
                    self.share_rows
                        .entry(row.account)
                        .or_default()
                        .insert(row.key(), Some(row.clone()));
                }
                Change::DropShareRow {
                    account,
                    request,
                    drop,
                } => {
                    self.share_rows
                        .entry(*account)
                        .or_default()
                        .insert(here(*request, *drop), None);
                }
                Change::PutTeamRow(row) => {
                    self.team_rows
                        .insert((row.account, row.key()), Some(row.clone()));
                }
                Change::DropTeamRow { account, key } => {
                    self.team_rows.insert((*account, *key), None);
                }
                Change::PutSyncRow(row) => self.sync.put(row),
                Change::DropSyncRow { account, key } => self.sync.drop_row(account, key),
                Change::ChangeObject(change) => self.sync.change(change),
                Change::PutEraseRow(row) => {
                    self.erase.insert(row.key(), Some(row.clone()));
                }
                Change::DropEraseRow { account, which } => {
                    self.erase.insert(which.of(*account), None);
                }
                Change::TakeOut(out) => self.take_out(out),
            }
            self.changes.push(change.clone());
        }
    }

    /// The changes pushed so far, in order.
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// The pushed changes, by value: what to commit to the base.
    pub fn into_changes(self) -> Vec<Change> {
        self.changes
    }

    /// How many extra rows a work list must fetch from the base so that rows the overlay removed
    /// from the list do not leave it short (clamped to a page).
    fn margin(&self, limit: PageLimit, overlay_rows: usize) -> Result<PageLimit, StoreError> {
        PageLimit::new(limit.get().saturating_add(overlay_rows))
    }
}

impl<R: RegistryRead> RegistryRead for Overlay<'_, R> {
    fn account(&self, id: &AccountId) -> Result<Option<AccountRow>, StoreError> {
        match self.accounts.get(id) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.account(id),
        }
    }

    /// What the base says, without the objects that these changes hide and with those that they show again. An object that is hidden counts
    /// for nobody, so its bytes were taken off already when they go.
    ///
    /// Example: two orders to delete stand in one batch, 100 GB each, and 400 GB are stored. The second one sees 300 GB. So it comes to the same
    /// result as on a server that applies the two one by one.
    fn stored(&self, account: &AccountId) -> Result<ByteCount, StoreError> {
        let counts = |fact: ObjectFact| match fact.seen {
            ObjectSeen::There => fact.length.get(),
            ObjectSeen::Hidden { .. } => 0,
        };
        let (mut gone, mut back) = (0_u64, 0_u64);
        for change in &self.changes {
            if let Change::ChangeObject(change) = change {
                if change.at.account == *account {
                    gone = gone.saturating_add(counts(change.was));
                    back = back.saturating_add(change.after().map_or(0, counts));
                }
            }
        }
        let stored = self.base.stored(account)?.get();
        Ok(ByteCount::new(
            stored.saturating_add(back).saturating_sub(gone),
        ))
    }

    fn member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Option<MemberRow>, StoreError> {
        match self.members.get(&(*account, *member)) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.member(account, member),
        }
    }

    fn device(&self, id: &DeviceId) -> Result<Option<DeviceRow>, StoreError> {
        match self.devices.get(id) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.device(id),
        }
    }

    fn revocation(&self, subject: &RevocationSubject) -> Result<Option<RevocationRow>, StoreError> {
        match self.revocations.get(subject) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.revocation(subject),
        }
    }

    fn invitation(&self, secret_hash: &Hash48) -> Result<Option<InvitationRow>, StoreError> {
        match self.invitations.get(secret_hash) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.invitation(secret_hash),
        }
    }

    fn devices_of_member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Vec<DeviceRow>, StoreError> {
        let mut rows: BTreeMap<DeviceId, DeviceRow> = BTreeMap::new();
        for row in self.base.devices_of_member(account, member)? {
            rows.insert(row.device, row);
        }
        for (id, entry) in &self.devices {
            match entry {
                Some(row) => {
                    rows.insert(*id, row.clone());
                }
                None => {
                    rows.remove(id);
                }
            }
        }
        let rows: Vec<DeviceRow> = rows
            .into_values()
            .filter(|row| row.account == *account && row.member == *member)
            .collect();
        if rows.len() > MEMBER_DEVICES_MAX {
            return Err(StoreError::TooLarge("devices of a member"));
        }
        Ok(rows)
    }

    fn members_page(
        &self,
        account: &AccountId,
        after: Option<&MemberId>,
        limit: PageLimit,
    ) -> Result<Vec<MemberRow>, StoreError> {
        let overlay: BTreeMap<MemberId, Option<MemberRow>> = self
            .members
            .iter()
            .filter(|((a, _), _)| a == account)
            .map(|((_, member), entry)| (*member, entry.clone()))
            .collect();
        merge_page(
            after,
            limit,
            &overlay,
            |cursor, l| self.base.members_page(account, cursor, l),
            |row| row.member,
        )
    }

    fn devices_page(
        &self,
        account: &AccountId,
        after: Option<&DeviceId>,
        limit: PageLimit,
    ) -> Result<Vec<DeviceRow>, StoreError> {
        let overlay: BTreeMap<DeviceId, Option<DeviceRow>> = self
            .devices
            .iter()
            .filter(|(_, entry)| entry.as_ref().is_none_or(|row| row.account == *account))
            .map(|(id, entry)| (*id, entry.clone()))
            .collect();
        merge_page(
            after,
            limit,
            &overlay,
            |cursor, l| self.base.devices_page(account, cursor, l),
            |row| row.device,
        )
    }

    fn accounts_page(
        &self,
        after: Option<&AccountId>,
        limit: PageLimit,
    ) -> Result<Vec<AccountRow>, StoreError> {
        merge_page(
            after,
            limit,
            &self.accounts,
            |cursor, l| self.base.accounts_page(cursor, l),
            |row| row.account,
        )
    }

    fn log_page(
        &self,
        account: &AccountId,
        after: Option<LogSeq>,
        limit: PageLimit,
    ) -> Result<Vec<LoggedLine>, StoreError> {
        // the base's whole log (it is bounded by LOG_LINES_KEPT), then the pushed lines with the
        // positions a commit would give them
        let mut lines: Vec<LoggedLine> = Vec::new();
        let mut cursor: Option<LogSeq> = None;
        while !self.logs_taken.contains(account) {
            let page = self.base.log_page(account, cursor, PageLimit::MAX)?;
            let exhausted = page.len() < PAGE_MAX;
            cursor = page.last().map(|line| line.seq);
            lines.extend(page);
            if exhausted {
                break;
            }
        }
        let mut next = match lines.last() {
            Some(last) => last
                .seq
                .next()
                .ok_or(StoreError::TooLarge("log sequence"))?,
            None => LogSeq::new(0),
        };
        for line in self.logs.get(account).into_iter().flatten() {
            lines.push(LoggedLine {
                seq: next,
                line: line.clone(),
            });
            next = next.next().ok_or(StoreError::TooLarge("log sequence"))?;
        }
        let excess = lines.len().saturating_sub(LOG_LINES_KEPT);
        lines.drain(..excess);
        Ok(lines
            .into_iter()
            .filter(|line| after.is_none_or(|seq| line.seq > seq))
            .take(limit.get())
            .collect())
    }

    fn revocations_page(
        &self,
        after: Option<&RevocationSubject>,
        limit: PageLimit,
    ) -> Result<Vec<RevocationRow>, StoreError> {
        merge_page(
            after,
            limit,
            &self.revocations,
            |cursor, l| self.base.revocations_page(cursor, l),
            |row| row.subject,
        )
    }

    fn invitations_page(
        &self,
        after: Option<&Hash48>,
        limit: PageLimit,
    ) -> Result<Vec<InvitationRow>, StoreError> {
        merge_page(
            after,
            limit,
            &self.invitations,
            |cursor, l| self.base.invitations_page(cursor, l),
            |row| row.secret_hash,
        )
    }

    fn anchors(&self) -> Result<AnchorSet, StoreError> {
        match &self.anchors {
            Some(anchors) => Ok(anchors.clone()),
            None => self.base.anchors(),
        }
    }

    fn voters(&self) -> Result<VoterSet, StoreError> {
        match &self.voters {
            Some(voters) => Ok(voters.clone()),
            None => self.base.voters(),
        }
    }

    fn issuer(&self) -> Result<Option<Issuer>, StoreError> {
        match self.issuer {
            Some(issuer) => Ok(Some(issuer)),
            None => self.base.issuer(),
        }
    }

    fn taken_map(&self) -> Result<Option<TakenMap>, StoreError> {
        match &self.taken_map {
            Some(taken) => Ok(Some(taken.clone())),
            None => self.base.taken_map(),
        }
    }

    fn map_keys(&self) -> Result<Vec<KeyRow>, StoreError> {
        let mut rows = self.map_keys.clone();
        // one that stands is never replaced
        rows.extend(self.base.map_keys()?.into_iter().map(|row| (row.gen, row)));
        Ok(rows.into_values().collect())
    }

    fn agreed_time(&self) -> Result<LeaderTime, StoreError> {
        self.base.agreed_time()
    }

    fn key_epochs(&self, group: MetaGroupId) -> Result<Vec<KeyEpochRow>, StoreError> {
        let mut rows: BTreeMap<KeyEpochKey, KeyEpochRow> = BTreeMap::new();
        for row in self.base.key_epochs(group)? {
            rows.insert(KeyEpochKey::of(&row), row);
        }
        for (key, row) in &self.key_epochs {
            if key.group != group {
                continue;
            }
            match row {
                Some(row) => {
                    rows.insert(*key, row.clone());
                }
                None => {
                    rows.remove(key);
                }
            }
        }
        if rows.len() > KEY_EPOCHS_PER_GROUP_MAX {
            return Err(StoreError::TooLarge("key epochs of a group"));
        }
        Ok(rows.into_values().collect())
    }

    fn key_epochs_page(
        &self,
        after: Option<&KeyEpochKey>,
        limit: PageLimit,
    ) -> Result<Vec<KeyEpochRow>, StoreError> {
        merge_page(
            after,
            limit,
            &self.key_epochs,
            |cursor, l| self.base.key_epochs_page(cursor, l),
            KeyEpochKey::of,
        )
    }

    fn group(
        &self,
        account: &AccountId,
        group: &UserGroupId,
    ) -> Result<Option<GroupRow>, StoreError> {
        match self.groups.get(&(*account, *group)) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.group(account, group),
        }
    }

    fn groups_page(
        &self,
        account: &AccountId,
        after: Option<&UserGroupId>,
        limit: PageLimit,
    ) -> Result<Vec<GroupRow>, StoreError> {
        let overlay: BTreeMap<UserGroupId, Option<GroupRow>> = self
            .groups
            .iter()
            .filter(|((a, _), _)| a == account)
            .map(|((_, group), entry)| (*group, entry.clone()))
            .collect();
        merge_page(
            after,
            limit,
            &overlay,
            |cursor, l| self.base.groups_page(account, cursor, l),
            |row| row.group,
        )
    }

    fn group_member(
        &self,
        account: &AccountId,
        group: &UserGroupId,
        member: &MemberId,
    ) -> Result<Option<GroupMemberRow>, StoreError> {
        match self.group_members.get(&(*account, *group, *member)) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.group_member(account, group, member),
        }
    }

    fn groups_of_member(
        &self,
        account: &AccountId,
        member: &MemberId,
    ) -> Result<Vec<GroupMemberRow>, StoreError> {
        let mut rows: BTreeMap<UserGroupId, GroupMemberRow> = BTreeMap::new();
        for row in self.base.groups_of_member(account, member)? {
            rows.insert(row.group, row);
        }
        for ((a, group, m), entry) in &self.group_members {
            if a != account || m != member {
                continue;
            }
            match entry {
                Some(row) => {
                    rows.insert(*group, row.clone());
                }
                None => {
                    rows.remove(group);
                }
            }
        }
        if rows.len() > GROUPS_OF_MEMBER_MAX {
            return Err(StoreError::TooLarge("groups of a member"));
        }
        Ok(rows.into_values().collect())
    }

    fn group_members_page(
        &self,
        account: &AccountId,
        after: Option<&GroupMemberKey>,
        limit: PageLimit,
    ) -> Result<Vec<GroupMemberRow>, StoreError> {
        let overlay: BTreeMap<GroupMemberKey, Option<GroupMemberRow>> = self
            .group_members
            .iter()
            .filter(|((a, _, _), _)| a == account)
            .map(|((_, group, member), entry)| {
                (
                    GroupMemberKey {
                        group: *group,
                        member: *member,
                    },
                    entry.clone(),
                )
            })
            .collect();
        merge_page(
            after,
            limit,
            &overlay,
            |cursor, l| self.base.group_members_page(account, cursor, l),
            GroupMemberKey::of,
        )
    }

    fn group_policy(
        &self,
        account: &AccountId,
        group: &UserGroupId,
    ) -> Result<Option<GroupPolicyRow>, StoreError> {
        match self.group_policies.get(&(*account, *group)) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.group_policy(account, group),
        }
    }

    fn group_policies_page(
        &self,
        account: &AccountId,
        after: Option<&UserGroupId>,
        limit: PageLimit,
    ) -> Result<Vec<GroupPolicyRow>, StoreError> {
        let overlay: BTreeMap<UserGroupId, Option<GroupPolicyRow>> = self
            .group_policies
            .iter()
            .filter(|((a, _), _)| a == account)
            .map(|((_, group), entry)| (*group, entry.clone()))
            .collect();
        merge_page(
            after,
            limit,
            &overlay,
            |cursor, l| self.base.group_policies_page(account, cursor, l),
            |row| row.group,
        )
    }

    fn log_entry(
        &self,
        account: &AccountId,
        key: &EntryKey,
    ) -> Result<Option<EntryRow>, StoreError> {
        match self.entries.get(&(*account, *key)) {
            Some(row) => Ok(Some(row.clone())),
            None if self.is_taken(account, key) => Ok(None),
            None => self.base.log_entry(account, key),
        }
    }

    fn log_end(&self, account: &AccountId, log: &LogOf) -> Result<Option<EntryRow>, StoreError> {
        match last_entry(&self.entries, account, log) {
            Some(row) => Ok(Some(row.clone())),
            // a list loses its oldest entries first, so when the newest one is gone, all of them are
            None => Ok(self
                .base
                .log_end(account, log)?
                .filter(|row| !self.is_taken(account, &row.key))),
        }
    }

    fn entries_page(
        &self,
        account: &AccountId,
        from: &EntryKey,
        limit: EntriesLimit,
    ) -> Result<Vec<EntryRow>, StoreError> {
        // the first rows of both together are the page, without those of the lists that went
        let mut rows: BTreeMap<EntryKey, EntryRow> = BTreeMap::new();
        let mut start = *from;
        loop {
            let page = self.base.entries_page(account, &start, limit)?;
            let full = page.len() == limit.get();
            let last = page.last().map(|row| row.key);
            for row in page {
                if !self.is_taken(account, &row.key) {
                    rows.insert(row.key, row);
                }
            }
            match last.and_then(EntryKey::next) {
                Some(next) if full && rows.len() < limit.get() && next > start => start = next,
                Some(_) | None => break,
            }
        }
        for row in entries_from(&self.entries, account, from).take(limit.get()) {
            rows.insert(row.key, row.clone());
        }
        Ok(rows.into_values().take(limit.get()).collect())
    }

    fn log_mark(&self, account: &AccountId, log: &LogOf) -> Result<Option<LogMark>, StoreError> {
        match self.log_marks.get(&(*account, *log)) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.log_mark(account, log),
        }
    }

    fn logs_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, LogOf)>, StoreError> {
        let fetch = self.margin(limit, self.log_marks.len())?;
        let mut due: BTreeSet<(LeaderTime, AccountId, LogOf)> = BTreeSet::new();
        for (account, log) in self.base.logs_due(now, fetch)? {
            // the overlay's mark decides for a log it has
            if let Some(mark) = self.log_mark(&account, &log)? {
                due.extend(log_due_key(&mark, now));
            }
        }
        due.extend(
            self.log_marks
                .values()
                .flatten()
                .filter_map(|mark| log_due_key(mark, now)),
        );
        Ok(due
            .into_iter()
            .take(limit.get())
            .map(|(_, account, log)| (account, log))
            .collect())
    }

    fn space_row(
        &self,
        account: &AccountId,
        key: &SpaceRowKey,
    ) -> Result<Option<SpaceRowOf>, StoreError> {
        match self.space_rows.get(&(*account, *key)) {
            Some(row) => Ok(row.clone()),
            None => self.base.space_row(account, key),
        }
    }

    fn space_rows_page(
        &self,
        account: &AccountId,
        from: &SpaceRowKey,
        limit: EntriesLimit,
    ) -> Result<Vec<SpaceRowOf>, StoreError> {
        let mut out: Vec<SpaceRowOf> = Vec::new();
        let mut pending = space_rows_from(&self.space_rows, account, from).peekable();
        let mut start = *from;
        let mut last: Option<SpaceRowKey> = None;
        while out.len() < limit.get() {
            // always the largest page: it holds more than one row, so the page behind it brings a new one
            let page = self
                .base
                .space_rows_page(account, &start, EntriesLimit::MAX)?;
            let full = page.len() == EntriesLimit::MAX.get();
            for row in page {
                let key = row.key();
                // this page begins with the last row of the page before
                if last == Some(key) {
                    continue;
                }
                while let Some((_, ours)) = pending.next_if(|(ours, _)| **ours < key) {
                    out.extend(ours.clone());
                }
                match pending.next_if(|(ours, _)| **ours == key) {
                    Some((_, ours)) => out.extend(ours.clone()),
                    None => out.push(row),
                }
                last = Some(key);
            }
            match last {
                Some(last) if full && last > start => start = last,
                Some(_) if full => {
                    return Err(StoreError::Corrupt("a page of space rows did not advance"))
                }
                Some(_) | None => {
                    out.extend(pending.filter_map(|(_, ours)| ours.clone()));
                    break;
                }
            }
        }
        out.truncate(limit.get());
        Ok(out)
    }

    fn space_owner(&self, space: &SpaceId) -> Result<Option<Owner>, StoreError> {
        match self.space_owners.get(space) {
            Some(account) => Ok(Some(*account)),
            None => self.base.space_owner(space),
        }
    }

    fn spaces_as_guest(
        &self,
        account: &AccountId,
        member: &MemberId,
        after: Option<&SpaceId>,
        limit: PageLimit,
    ) -> Result<Vec<SpaceId>, StoreError> {
        self.guests.page((account, member), after, limit, |from| {
            self.base
                .spaces_as_guest(account, member, from, PageLimit::MAX)
        })
    }

    fn team_row(
        &self,
        account: &AccountId,
        key: &TeamRowKey,
    ) -> Result<Option<TeamRowOf>, StoreError> {
        match self.team_rows.get(&(*account, *key)) {
            Some(row) => Ok(row.clone()),
            None => self.base.team_row(account, key),
        }
    }

    fn team_rows_page(
        &self,
        account: &AccountId,
        from: &TeamRowKey,
        limit: EntriesLimit,
    ) -> Result<Vec<TeamRowOf>, StoreError> {
        let mut out: Vec<TeamRowOf> = Vec::new();
        let mut pending = team_rows_from(&self.team_rows, account, from).peekable();
        let mut start = *from;
        let mut last: Option<TeamRowKey> = None;
        while out.len() < limit.get() {
            // always the largest page: it holds more than one row, so the page behind it brings a new one
            let page = self
                .base
                .team_rows_page(account, &start, EntriesLimit::MAX)?;
            let full = page.len() == EntriesLimit::MAX.get();
            for row in page {
                let key = row.key();
                // this page begins with the last row of the page before
                if last == Some(key) {
                    continue;
                }
                while let Some((_, ours)) = pending.next_if(|(ours, _)| **ours < key) {
                    out.extend(ours.clone());
                }
                match pending.next_if(|(ours, _)| **ours == key) {
                    Some((_, ours)) => out.extend(ours.clone()),
                    None => out.push(row),
                }
                last = Some(key);
            }
            match last {
                Some(last) if full && last > start => start = last,
                Some(_) if full => {
                    return Err(StoreError::Corrupt("a page of team rows did not advance"))
                }
                Some(_) | None => {
                    out.extend(pending.filter_map(|(_, ours)| ours.clone()));
                    break;
                }
            }
        }
        out.truncate(limit.get());
        Ok(out)
    }

    fn share_row(
        &self,
        account: &AccountId,
        key: &ShareRowKey,
    ) -> Result<Option<ShareRowOf>, StoreError> {
        match self.share_rows.get(account).and_then(|rows| rows.get(key)) {
            Some(row) => Ok(row.clone()),
            None => self.base.share_row(account, key),
        }
    }

    fn share_rows_page(
        &self,
        account: &AccountId,
        from: Bound<&ShareRowKey>,
        limit: EntriesLimit,
    ) -> Result<Vec<ShareRowOf>, StoreError> {
        let mut out: Vec<ShareRowOf> = Vec::new();
        let mut pending = share_rows_from(&self.share_rows, account, from).peekable();
        let mut last: Option<ShareRowKey> = None;
        while out.len() < limit.get() {
            let from = last.as_ref().map_or(from, Bound::Excluded);
            let page = self
                .base
                .share_rows_page(account, from, EntriesLimit::MAX)?;
            let full = page.len() == EntriesLimit::MAX.get();
            let end = page.last().map(ShareRowOf::key);
            if end.is_some() && end <= last {
                return Err(StoreError::Corrupt("a page of share rows did not advance"));
            }
            for row in page {
                let key = row.key();
                while let Some((_, ours)) = pending.next_if(|(ours, _)| **ours < key) {
                    out.extend(ours.clone());
                }
                match pending.next_if(|(ours, _)| **ours == key) {
                    Some((_, ours)) => out.extend(ours.clone()),
                    None => out.push(row),
                }
            }
            if !full {
                out.extend(pending.filter_map(|(_, ours)| ours.clone()));
                break;
            }
            last = end;
        }
        out.truncate(limit.get());
        Ok(out)
    }

    fn share_owner(&self, id: &SharedId) -> Result<Option<Owner>, StoreError> {
        match self.share_owners.get(id) {
            Some(account) => Ok(Some(*account)),
            None => self.base.share_owner(id),
        }
    }

    fn sync_row(
        &self,
        account: &AccountId,
        key: &SyncRowKey,
    ) -> Result<Option<SyncRow>, StoreError> {
        self.sync.row(self.base, account, key)
    }

    fn sync_rows_page(
        &self,
        account: &AccountId,
        from: &SyncRowKey,
        limit: PageLimit,
    ) -> Result<Vec<SyncRow>, StoreError> {
        self.sync.page(self.base, account, from, limit)
    }

    fn sync_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<(AccountId, SyncRowKey)>, StoreError> {
        self.sync.due(self.base, now, limit)
    }

    fn object(&self, at: &ObjectAt) -> Result<Option<ObjectFact>, StoreError> {
        self.sync.object(self.base, at)
    }

    fn objects_page(
        &self,
        account: &AccountId,
        space: &SpaceId,
        after: Option<&ObjectName>,
        limit: PageLimit,
    ) -> Result<Vec<(ObjectName, ObjectFact)>, StoreError> {
        self.sync.objects(self.base, account, space, after, limit)
    }

    fn erase_row(&self, key: &EraseRowKey) -> Result<Option<EraseRow>, StoreError> {
        match self.erase.get(key) {
            Some(entry) => Ok(entry.clone()),
            None => self.base.erase_row(key),
        }
    }

    fn erase_rows_page(
        &self,
        from: Bound<&EraseRowKey>,
        limit: PageLimit,
    ) -> Result<Vec<EraseRow>, StoreError> {
        page_over(self.base, &self.erase, from, limit)
    }

    fn devices_unapproved_before(
        &self,
        day: DayStart,
        limit: PageLimit,
    ) -> Result<Vec<DeviceId>, StoreError> {
        let fetch = self.margin(limit, self.devices.len())?;
        let mut stale: BTreeMap<(DayStart, DeviceId), DeviceId> = BTreeMap::new();
        for id in self.base.devices_unapproved_before(day, fetch)? {
            // the overlay's row decides for a device it has
            if let Some(row) = self.device(&id)? {
                if let Some(key) = unapproved_key(&row, day) {
                    stale.insert(key, id);
                }
            }
        }
        for row in self.devices.values().flatten() {
            if let Some(key) = unapproved_key(row, day) {
                stale.insert(key, row.device);
            }
        }
        Ok(stale.into_values().take(limit.get()).collect())
    }

    fn accounts_step_due(
        &self,
        now: LeaderTime,
        limit: PageLimit,
    ) -> Result<Vec<AccountId>, StoreError> {
        let fetch = self.margin(limit, self.accounts.len())?;
        let mut due: BTreeMap<(DayStart, AccountId), AccountId> = BTreeMap::new();
        for id in self.base.accounts_step_due(now, fetch)? {
            if let Some(row) = self.account(&id)? {
                if let Some(key) = step_due_key(&row, now) {
                    due.insert(key, id);
                }
            }
        }
        for row in self.accounts.values().flatten() {
            if let Some(key) = step_due_key(row, now) {
                due.insert(key, row.account);
            }
        }
        Ok(due.into_values().take(limit.get()).collect())
    }

    fn revocations_prunable(
        &self,
        day: DayStart,
        limit: PageLimit,
    ) -> Result<Vec<RevocationSubject>, StoreError> {
        let fetch = self.margin(limit, self.revocations.len())?;
        let mut due: BTreeMap<(DayStart, RevocationSubject), RevocationSubject> = BTreeMap::new();
        for subject in self.base.revocations_prunable(day, fetch)? {
            if let Some(row) = self.revocation(&subject)? {
                if let Some(key) = prunable_key(&row, day) {
                    due.insert(key, subject);
                }
            }
        }
        for row in self.revocations.values().flatten() {
            if let Some(key) = prunable_key(row, day) {
                due.insert(key, row.subject);
            }
        }
        Ok(due.into_values().take(limit.get()).collect())
    }

    fn invitations_over(&self, day: DayStart, limit: PageLimit) -> Result<Vec<Hash48>, StoreError> {
        let fetch = self.margin(limit, self.invitations.len())?;
        let mut over = BTreeSet::new();
        for secret_hash in self.base.invitations_over(day, fetch)? {
            let row = self.invitation(&secret_hash)?;
            over.extend(row.and_then(|row| over_key(&row, day)));
        }
        let pending = self.invitations.values().flatten();
        over.extend(pending.filter_map(|row| over_key(row, day)));
        Ok(over
            .into_iter()
            .take(limit.get())
            .map(|key| key.1)
            .collect())
    }
}
