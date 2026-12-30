//! The registry's side of the team log's group entries (planning/architecture.md section 5.3
//! `reg_group`, `reg_group_member`, `reg_group_policy`; section 5.9 "the metadata group applies each
//! entry once, as it arrives, into the registry's tables"; build unit S9-int, PG-4).
//!
//! The team log's effects say what changed (`RegistryDelta::Group`, `GroupFacts`, `GroupMember`,
//! `GroupRole`, `GroupPolicy`, `GroupKey`). `dispatch::team_log` turns each into one [`GroupWrite`], in
//! the registry's own words, and [`group_changes`] turns that into the changes to commit. What the
//! registry decides (which row is kept, which is invalid) is here and has tests.
//!
//! The rules:
//! - A group made by `group_create` is a department and is active until a `group_kind` or
//!   `group_state` entry says otherwise. A `Group` write of a group that exists (a move or a rename)
//!   keeps the kind, the state, the end day and the key of the row it holds. A new group has no key: the
//!   first `group_rekey` gives it one.
//! - A write that changes a part of a row the registry does not hold is a broken invariant, not a
//!   no-op: the dry run answers `bad_request` for that entry.
//! - Putting a member into a group it is already in changes nothing. Taking out one that is not in
//!   it changes nothing. Neither can come from a log that was admitted, so neither stops the group.
//! - A group is never deleted: the log has no delete.

use azlin_keys::Epoch;
use azlin_regbase::{
    AccountId, DayStart, LeaderTime, MemberId, SealPublic, SealedBlob, UserGroupId,
};

use crate::error::{ApplyError, Invariant};
use crate::policy::PolicyRest;
use crate::rows::{GroupKind, GroupMemberRow, GroupPolicyRow, GroupRole, GroupRow, GroupState};
use crate::store::{Change, RegistryRead};

/// One change of the user groups that an applied team-log entry makes, in the registry's words.
///
/// Implements planning/architecture.md section 5.3 and section 5.9.
///
/// Caller: the team-log glue of S9-int (one for each `RegistryDelta` of a group); `group_changes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupWrite {
    /// A `group_create`, `group_move` or `group_rename` entry: the group as the log holds it. For a
    /// group the registry already holds, only the parent, the name and the log position change.
    Group {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
        /// The group it is nested in; `None` on the top level.
        parent: Option<UserGroupId>,
        /// The sealed name; `None` when the entry gave none.
        name_sealed: Option<SealedBlob>,
        /// The position of the entry.
        log_seq: u64,
    },
    /// A `group_rekey` entry: the group has another key from now on.
    Key {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
        /// The new public key.
        key: SealPublic,
        /// Its number.
        key_epoch: Epoch,
        /// The position of the entry.
        log_seq: u64,
    },
    /// A `group_kind` or `group_state` entry: the facts of a group after it.
    Facts {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
        /// What the group is for.
        kind: GroupKind,
        /// Whether it takes members.
        state: GroupState,
        /// The first day on which the project is over; `None`: no end. See [`GroupRow::ends_at`].
        ends_at: Option<DayStart>,
        /// The position of the entry.
        log_seq: u64,
    },
    /// A `group_member` entry: a member is in the group now, or is not.
    Member {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
        /// The member.
        member: MemberId,
        /// Whether the member is in the group after the entry.
        present: bool,
        /// The member who signed the entry; kept when the member is put in.
        added_by: MemberId,
        /// The day of the entry; kept when the member is put in.
        added_at: DayStart,
        /// The position of the entry.
        log_seq: u64,
    },
    /// A `group_role` entry: the role and the end of a membership that exists.
    Role {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
        /// The member.
        member: MemberId,
        /// The role in the group.
        role: GroupRole,
        /// The first day on which the membership is over; `None`: no end. See
        /// [`GroupMemberRow::expires_at`].
        expires_at: Option<DayStart>,
        /// The position of the entry.
        log_seq: u64,
    },
    /// A `policy_set` entry on a group: its patch now, or none.
    Policy {
        /// The account.
        account: AccountId,
        /// The group.
        group: UserGroupId,
        /// The canonical bytes of the patch; `None` when the group sets no field any more.
        patch: Option<PolicyRest>,
        /// The position of the entry.
        log_seq: u64,
    },
}

/// The first day start at or after the stamp: the day a membership or a project that ends at the
/// stamp is written with. The row never says an end that is earlier than the log's (the log ends it
/// at the second; a day column cannot). `None` only when the day would not fit in the time type.
///
/// Implements planning/architecture.md section 5.3 (`expires_at`, `ends_at` are days).
///
/// Caller: the team-log glue of S9-int, for `ends` of `GroupFacts` and `GroupRole`.
pub fn day_not_before(stamp: LeaderTime) -> Option<DayStart> {
    let day = DayStart::of(stamp);
    if day.start() == stamp {
        Some(day)
    } else {
        day.next()
    }
}

/// The group row the registry holds, or the invariant that names why a write needs one.
fn held_group(
    r: &impl RegistryRead,
    account: &AccountId,
    group: &UserGroupId,
    invariant: &'static str,
) -> Result<GroupRow, ApplyError> {
    match r.group(account, group)? {
        Some(row) => Ok(row),
        None => Err(Invariant::new(invariant).into()),
    }
}

/// The changes one group write makes, read against the registry as it stands (and, in a batch,
/// against an `Overlay` that holds the earlier writes of the batch). Nothing is written here.
///
/// Implements planning/architecture.md section 5.3 and section 5.9.
///
/// Caller: the team-log glue of S9-int; `Overlay`-based dry runs of a batch.
pub fn group_changes(r: &impl RegistryRead, write: &GroupWrite) -> Result<Vec<Change>, ApplyError> {
    match write {
        GroupWrite::Group {
            account,
            group,
            parent,
            name_sealed,
            log_seq,
        } => {
            if r.account(account)?.is_none() {
                return Err(Invariant::new("group_without_account").into());
            }
            if let Some(above) = parent {
                if r.group(account, above)?.is_none() {
                    return Err(Invariant::new("group_parent_missing").into());
                }
            }
            let row = match r.group(account, group)? {
                Some(held) => GroupRow {
                    parent: *parent,
                    name_sealed: name_sealed.clone(),
                    log_seq: *log_seq,
                    ..held
                },
                None => GroupRow {
                    account: *account,
                    group: *group,
                    parent: *parent,
                    kind: GroupKind::Department,
                    state: GroupState::Active,
                    ends_at: None,
                    name_sealed: name_sealed.clone(),
                    key_epoch: Epoch::FIRST,
                    key: None,
                    log_seq: *log_seq,
                },
            };
            Ok(vec![Change::PutGroup(row)])
        }
        GroupWrite::Key {
            account,
            group,
            key,
            key_epoch,
            log_seq,
        } => {
            let held = held_group(r, account, group, "group_key_without_group")?;
            Ok(vec![Change::PutGroup(GroupRow {
                key: Some(key.clone()),
                key_epoch: *key_epoch,
                log_seq: *log_seq,
                ..held
            })])
        }
        GroupWrite::Facts {
            account,
            group,
            kind,
            state,
            ends_at,
            log_seq,
        } => {
            let held = held_group(r, account, group, "group_facts_without_group")?;
            Ok(vec![Change::PutGroup(GroupRow {
                kind: *kind,
                state: *state,
                ends_at: *ends_at,
                log_seq: *log_seq,
                ..held
            })])
        }
        GroupWrite::Member {
            account,
            group,
            member,
            present,
            added_by,
            added_at,
            log_seq,
        } => {
            let held = r.group_member(account, group, member)?;
            if !present {
                return Ok(match held {
                    Some(_) => vec![Change::DeleteGroupMember {
                        account: *account,
                        group: *group,
                        member: *member,
                    }],
                    None => Vec::new(),
                });
            }
            if held.is_some() {
                return Ok(Vec::new());
            }
            if r.group(account, group)?.is_none() {
                return Err(Invariant::new("group_member_without_group").into());
            }
            if r.member(account, member)?.is_none() {
                return Err(Invariant::new("group_member_without_member").into());
            }
            Ok(vec![Change::PutGroupMember(GroupMemberRow {
                account: *account,
                group: *group,
                member: *member,
                role: GroupRole::Member,
                added_by: *added_by,
                added_at: *added_at,
                expires_at: None,
                log_seq: *log_seq,
            })])
        }
        GroupWrite::Role {
            account,
            group,
            member,
            role,
            expires_at,
            log_seq,
        } => match r.group_member(account, group, member)? {
            Some(held) => Ok(vec![Change::PutGroupMember(GroupMemberRow {
                role: *role,
                expires_at: *expires_at,
                log_seq: *log_seq,
                ..held
            })]),
            None => Err(Invariant::new("group_role_without_member").into()),
        },
        GroupWrite::Policy {
            account,
            group,
            patch,
            log_seq,
        } => match patch {
            Some(bytes) => {
                if r.group(account, group)?.is_none() {
                    return Err(Invariant::new("group_policy_without_group").into());
                }
                Ok(vec![Change::PutGroupPolicy(GroupPolicyRow {
                    account: *account,
                    group: *group,
                    patch: bytes.clone(),
                    log_seq: *log_seq,
                })])
            }
            None => Ok(match r.group_policy(account, group)? {
                Some(_) => vec![Change::DeleteGroupPolicy {
                    account: *account,
                    group: *group,
                }],
                None => Vec::new(),
            }),
        },
    }
}
