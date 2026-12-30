//! The ten ops of a space's membership chain (planning/architecture.md section 5.9 "Space chains":
//! `space_create`, `space_grant`, `space_revoke`, `space_rekey`, `space_history`; section 5.5 "Epochs
//! must be authorized"; section 5.8 for `keep_set`, section 5.12 for `request_set` and `request_end`,
//! section 5.13 for `log_end_add`).
//!
//! An op is plain data: what the signed entry says. Whether the signer may sign it, and what it
//! changes, is `admit` and `apply`; its bytes are in `codec`. How far the author had read the log of the
//! team stands beside the op, in every entry (`SpaceEntry::team`).

use azlin_regbase::{LogName, Place, RecordPlace, RequestId};
use azlin_seams::{AccountId, ByteCount, Epoch, GroupId, Hash32, Hash48, KeyId, MemberId};
use azlin_space_log::UpTo;

use crate::grant::{Deletes, Grantee, Payer};
use crate::keep::Keep;
use crate::kind::{HistoryMode, SpaceKind};
use crate::request::FileRequest;
use crate::role::GrantRole;

/// Why a space's key was rotated. The order is the order of severity (`Removal` is the most severe):
/// a rekey that is already due for a lesser reason becomes due for the greater one, and one that is due
/// for the greater is not lowered.
///
/// Implements planning/architecture.md section 5.5 ("Rotation: a new epoch key, wrapped only to the
/// remaining members and groups") and section 5.4 (`history = forward`: rotate on add).
///
/// Caller: `SpaceOp::Rekey`, `SpaceState::rekey_due`, `Obligation::RekeyDue` (S15c2's rekey plans read
/// it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RekeyReason {
    /// An explicit "re-key space" (also the occasion to rotate `K_chunk`, section 5.5).
    Manual,
    /// A member joined a forward space: the key rotates on add.
    Joiner,
    /// Somebody who knows the key lost the right to read, or the right to write. Without the first he could
    /// go on reading. Without the second he could go on writing with the help of a server, under a place
    /// from before (section 5.6).
    Removal,
}

words!(
    RekeyReason,
    "rekey reason",
    [Manual => "manual", Joiner => "joiner", Removal => "removal"]
);

/// Whom a `space_grant` names. [`Grantee`] is the same without what only the entry has to say: it is the
/// name of the row, and a `space_revoke` needs no more.
///
/// Implements planning/architecture.md section 5.4 (`reg_grant`) and section 5.12 (external members).
///
/// Caller: `SpaceOp::Grant`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GrantTo {
    /// A member of the space's own account, a person or an app. An app is held to the limits for
    /// deleting that hold for people.
    Member(MemberId),
    /// An app of the space's own account that may delete without these limits (`may_clear`). Example: a
    /// job that empties the folder of yesterday's reports each night.
    ClearingApp(MemberId),
    /// A member of another account.
    Guest {
        /// His account.
        account: AccountId,
        /// The member in that account.
        member: MemberId,
        /// The hash of the first entry of the log of his account. So the account cannot be another one
        /// with the same id.
        first_entry: Hash48,
        /// How far the author of the grant had read the log of the guest's account. Somebody who was
        /// taken out of his own company before that gets nothing by this grant.
        log: Place,
    },
    /// A group of the space's own account.
    Group(GroupId),
    /// A bearer capability: the hash of its secret.
    Capability(Hash32),
}

impl GrantTo {
    /// The grantee whose row the grant makes.
    pub const fn grantee(&self) -> Grantee {
        match self {
            GrantTo::Member(member) | GrantTo::ClearingApp(member) => Grantee::Member(*member),
            GrantTo::Guest {
                account, member, ..
            } => Grantee::External {
                account: *account,
                member: *member,
            },
            GrantTo::Group(group) => Grantee::Group(*group),
            GrantTo::Capability(hash) => Grantee::Capability(*hash),
        }
    }

    /// Whether the limits for deleting hold for the grantee.
    pub const fn deletes(&self) -> Deletes {
        match self {
            GrantTo::ClearingApp(_) => Deletes::WithoutLimits,
            GrantTo::Member(_)
            | GrantTo::Guest { .. }
            | GrantTo::Group(_)
            | GrantTo::Capability(_) => Deletes::WithinTheLimits,
        }
    }
}

/// The name of a table that travels beside an entry and is too long to stand in it: its hash and its
/// length. The node keeps the table and gives it out again.
///
/// Example: a new key names the end of each log of the space. With 20,000 logs that is 1.4 MB, and every
/// device reads every entry of the member list.
///
/// Implements planning/architecture.md section 5.9 (short entries) and section 5.13 (logs).
///
/// Caller: `SpaceOp::Rekey`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TableName {
    /// The hash of its bytes ([`TableName::of`]).
    pub hash: Hash48,
    /// Its length.
    pub length: ByteCount,
}

/// One op of a space chain, with its arguments.
///
/// - `Create`: the first entry (position 0): the kind, the history mode, the member who becomes the
///   first manager, and the key id of the first epoch (the entry COMMITS the epoch's key id).
/// - `Grant`: gives a grantee a role, with the owner's per-share cap and the payer; a grant to a
///   grantee who already holds one replaces it.
/// - `Revoke`: ends a grantee's grant (a grantee revoking its own is leaving).
/// - `Rekey`: commits the next epoch's key id, and says how far its author had read the log of the
///   space and the logs inside it. Somebody who was taken out still has the old key, and an entry that he
///   writes with it after these places does not count.
/// - `History`: switches the history mode for the members who join later.
/// - `Keep`: how long old versions stay, or the lock of new objects.
/// - `RequestSet`, `RequestEnd`: makes, changes or ends a file request.
/// - `LogEndAdd`: names the end of a log that the table of a new key did not have.
/// - `Stop`: ends an entry of this list that still waits.
///
/// Implements planning/architecture.md section 5.9 ("Space chains ... `space_create`, `space_grant`,
/// `space_revoke`, `space_rekey`, `space_history`, signed by its managers"), section 5.5 (an epoch
/// counts only if a signed `space_rekey` (or `space_create`) entry commits to its key id), section 5.8 and
/// section 5.12.
///
/// Caller: `SpaceEntry::op`, `admit`, `apply`; `codec`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceOp {
    /// The first entry of a space chain.
    Create {
        /// The kind of the space.
        kind: SpaceKind,
        /// How the history is kept for later joiners.
        history: HistoryMode,
        /// The member who becomes the first manager.
        first_manager: MemberId,
        /// The key id of epoch 1.
        key_id: KeyId,
    },
    /// A grant (or the replacement of the grantee's grant).
    Grant {
        /// Who the grant is for.
        to: GrantTo,
        /// The role.
        role: GrantRole,
        /// The owner's per-share cap on what the grantee may write.
        cap_bytes: Option<ByteCount>,
        /// Whose quota the grantee's writes count against.
        payer: Payer,
    },
    /// The end of a grant.
    Revoke {
        /// Whose grant ends.
        grantee: Grantee,
    },
    /// The next epoch's key.
    Rekey {
        /// The new epoch: the current one plus one.
        epoch: Epoch,
        /// The key id of the new epoch's key.
        key_id: KeyId,
        /// Why the key rotates.
        reason: RekeyReason,
        /// The last entry of the log of the space that the author had seen. An entry after it counts
        /// only when whoever made it still had the right to write when the key changed. The space may
        /// have newer entries already: a busy space gets its new key too.
        after: UpTo,
        /// The table with the end of each log inside the space that has a record (`SignedEnds`), also of
        /// those that got none since the last key. So the newest table is enough for a reader, and a log that
        /// is not in it had no record at all. `None` when no log got a record since the last key; then the
        /// table of the last key still counts.
        ends: Option<TableName>,
        /// The table with the place up to which the author had read the log of each guest's account;
        /// `None` without guests.
        guests: Option<TableName>,
    },
    /// A switch of the history mode.
    History {
        /// The new mode.
        mode: HistoryMode,
    },
    /// How long old versions stay, or the lock of new objects.
    Keep(Keep),
    /// Makes a file request, or changes one.
    RequestSet(FileRequest),
    /// Ends a file request.
    RequestEnd {
        /// Which one.
        request: RequestId,
    },
    /// Names the end of a log for a key, when the table of that key did not have it.
    ///
    /// **The table counts always.** Example: the table of key 7 ends the log of Anna's laptop with record 40, and
    /// a manager names record 60 later. Record 40 stays the end. The node has the table and refuses such an
    /// entry. The list knows only the hash of the table, so whoever reads a log looks into the table first, and
    /// here only when the table does not have the log.
    LogEndAdd {
        /// The key that ended the log.
        epoch: Epoch,
        /// The log.
        log: LogName,
        /// Its last record that counts by the right of its author at that time.
        end: RecordPlace,
    },
    /// Ends an entry that still waits, so that it never counts.
    Stop {
        /// The entry of this list.
        entry: Place,
    },
}

/// The name of an op, as the plan spells it (`space_create` ...).
///
/// Implements planning/architecture.md section 5.9 (the ops of a space chain).
///
/// Caller: `SpaceOp::name`, `SpaceRefusal` (which op was refused), `SpaceNotice::LogAppended`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SpaceOpName {
    /// `space_create`.
    Create,
    /// `space_grant`.
    Grant,
    /// `space_revoke`.
    Revoke,
    /// `space_rekey`.
    Rekey,
    /// `space_history`.
    History,
    /// `keep_set`.
    Keep,
    /// `request_set`.
    RequestSet,
    /// `request_end`.
    RequestEnd,
    /// `log_end_add`.
    LogEndAdd,
    /// `stop`.
    Stop,
}

words!(
    SpaceOpName,
    "space op",
    [
        Create => "space_create",
        Grant => "space_grant",
        Revoke => "space_revoke",
        Rekey => "space_rekey",
        History => "space_history",
        Keep => "keep_set",
        RequestSet => "request_set",
        RequestEnd => "request_end",
        LogEndAdd => "log_end_add",
        Stop => "stop",
    ]
);

impl SpaceOp {
    /// The name of the op.
    pub fn name(&self) -> SpaceOpName {
        match self {
            SpaceOp::Create { .. } => SpaceOpName::Create,
            SpaceOp::Grant { .. } => SpaceOpName::Grant,
            SpaceOp::Revoke { .. } => SpaceOpName::Revoke,
            SpaceOp::Rekey { .. } => SpaceOpName::Rekey,
            SpaceOp::History { .. } => SpaceOpName::History,
            SpaceOp::Keep(_) => SpaceOpName::Keep,
            SpaceOp::RequestSet(_) => SpaceOpName::RequestSet,
            SpaceOp::RequestEnd { .. } => SpaceOpName::RequestEnd,
            SpaceOp::LogEndAdd { .. } => SpaceOpName::LogEndAdd,
            SpaceOp::Stop { .. } => SpaceOpName::Stop,
        }
    }
}
