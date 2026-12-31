//! What `apply` produces: the registry's rows and the notices of section 5.9 (planning/architecture.md
//! section 5.9 "Notices come from the metadata group, not from the acting device. Every entry emits
//! `log_appended` (op, subject) over `watch` and push to every admin and to the subject's devices";
//! section 5.3 the rows; build unit S17, lane W1-S17c1).
//!
//! [`Effects`] is plain data. The registry's own types (`DeviceAddFacts`, `RevokeMember`, the rows of
//! `reg_member`, `reg_device`, `reg_group`) live in the iso crate `azlin-registry`, and an azul crate
//! never names an iso type (COMMON-W1R R5): the glue unit TEAMLOG-APPLY builds them from the
//! [`RegistryDelta`]s, in order. A delta carries the FULL row after the change (an upsert), so the
//! glue needs no knowledge of the state it came from.

use std::collections::BTreeMap;

use azlin_policy::{Policy, PolicyPatch};
use azlin_regbase::{Place, SealPublic, SignerId, SignerPublic, Way};
use azlin_seams::{ChainSeq, DeviceId, GroupId, Hash48, MemberId, PolicyEpoch, Stamp};

use crate::devices::Device;
use crate::groups::Group;
use crate::members::Member;
use crate::ops::{
    AppName, GroupKind, GroupRole, GroupState, NameOf, Names, NextGroupKey, Op, OpName,
    PolicyScope, Which, Wipe,
};
use crate::state::{Delegation, EntitlementFacts, PendingOpen, RefusedKey};
use crate::waiting::{WaitEnd, Waiting};

/// Whom a notice goes to: "every admin and the subject's devices" (planning/architecture.md section
/// 5.9; section 7.5: "every enrollment emits `log_appended` ... to every admin and to the person's
/// devices").
///
/// Implements planning/architecture.md section 5.9 (notices).
///
/// Caller: `Notice::audience`; S33 (derives the `log_appended` event from `Effects::notices` and may
/// narrow an audience).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Audience {
    /// Every admin of the account.
    AllAdmins,
    /// The devices of the subject only.
    SubjectDevices,
    /// Every admin and the subject's devices.
    Both,
    /// Every device of the account. Example: the account is deleted in 14 days, and Bob, who is no admin, has files there.
    Everybody,
}

/// What an entry is about, for the notice.
///
/// Implements planning/architecture.md section 5.9 (`log_appended` carries the op and the subject).
///
/// Caller: `Notice::subject`, `subject_of`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// The entry is about no one in particular (a policy, a key, an entitlement).
    None,
    /// A member.
    Member(MemberId),
    /// A device.
    Device(DeviceId),
    /// A group.
    Group(GroupId),
    /// A delegate key.
    Key(SignerId),
    /// An app.
    App(AppName),
    /// An order that waits, by the place of its entry.
    Entry(Place),
}

/// The `log_appended` notice of an entry: its op, its subject, and whom it goes to.
///
/// Implements planning/architecture.md section 5.9 ("Every entry emits `log_appended` (op, subject)
/// over `watch` and push to every admin and to the subject's devices").
///
/// Caller: `Effects::notices`; S33 derives the event from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The op of the entry.
    pub op: OpName,
    /// What the entry is about.
    pub subject: Subject,
    /// Whom the notice goes to.
    pub audience: Audience,
}

/// The subject of an op and the audience of its notice: a member or a device is a person with
/// devices, so the notice goes to every admin AND to those devices; every other subject has no
/// devices, so it goes to every admin. The end of the account concerns everybody.
///
/// Implements planning/architecture.md section 5.9 ("to every admin and to the subject's devices").
///
/// Caller: `apply.rs` (the notice of every applied entry).
pub fn subject_of(op: &Op) -> (Subject, Audience) {
    let subject = match op {
        Op::OrderCarry { order } => return subject_of(&order.says().op),
        Op::Rename { who } => match who {
            NameOf::Member { member } => Subject::Member(*member),
            NameOf::Device { device } => Subject::Device(*device),
        },
        Op::Genesis { owner, .. } => Subject::Member(*owner),
        Op::DeviceAdd { device, .. }
        | Op::DeviceRefuse { device, .. }
        | Op::DeviceRemove {
            which: Which::One { device },
            ..
        } => Subject::Device(*device),
        Op::DeviceRemove {
            which: Which::AllBut { member, .. } | Which::All { member },
            ..
        }
        | Op::MemberRekey { member, .. }
        | Op::PasskeysSet { member, .. }
        | Op::RecoverySet { member, .. } => Subject::Member(*member),
        Op::MemberInvite { member, .. }
        | Op::MemberJoin { member, .. }
        | Op::MemberRole { member, .. }
        | Op::MemberSuspend { member }
        | Op::MemberResume { member }
        | Op::MemberRemove { member }
        | Op::MemberManaged { member, .. }
        | Op::EscrowOpen { member, .. } => Subject::Member(*member),
        Op::GroupCreate { group, .. }
        | Op::GroupMember { group, .. }
        | Op::GroupMove { group, .. }
        | Op::GroupRekey { group, .. }
        | Op::GroupKind { group, .. }
        | Op::GroupRename { group }
        | Op::GroupState { group, .. }
        | Op::GroupRole { group, .. } => Subject::Group(*group),
        Op::PolicySet { scope, .. } => match scope {
            PolicyScope::Account => Subject::None,
            PolicyScope::Group(group) => Subject::Group(*group),
        },
        Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::Entitlement { .. }
        | Op::AccountDelete => Subject::None,
        Op::Stop { entry } => Subject::Entry(*entry),
        Op::Delegate { key, .. } => Subject::Key(key.id()),
        Op::App { name, .. } => Subject::App(name.clone()),
    };
    if matches!(op, Op::AccountDelete) {
        return (subject, Audience::Everybody);
    }
    let audience = match subject {
        Subject::Member(_) | Subject::Device(_) | Subject::Entry(_) => Audience::Both,
        Subject::None | Subject::Group(_) | Subject::Key(_) | Subject::App(_) => {
            Audience::AllAdmins
        }
    };
    (subject, audience)
}

/// Why a subject has a revocation row.
///
/// Implements planning/architecture.md section 5.3 (`reg_revocation`: `reason`).
///
/// Caller: `RegistryDelta::Revocation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RevocationReason {
    /// A `device_remove` entry revoked the device.
    DeviceRemoved,
    /// A `member_remove` entry removed the member (and so every one of its devices).
    MemberRemoved,
}

/// What a revocation row is about (planning/architecture.md section 5.3 `reg_revocation`: "subject
/// (family, device, member, credential nonce)"; the log knows devices and members).
///
/// Implements planning/architecture.md section 5.3.
///
/// Caller: `RegistryDelta::Revocation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RevocationSubject {
    /// A device.
    Device(DeviceId),
    /// A member.
    Member(MemberId),
}

/// One change of the registry that an applied entry makes. Every variant that carries a row carries
/// the whole row as it stands after the change.
///
/// Implements planning/architecture.md section 5.3 (`reg_account`, `reg_member`, `reg_device`,
/// `reg_group`, `reg_group_member`, `reg_revocation`) and section 5.9 ("the metadata group applies each
/// entry once, as it arrives, into the registry's tables").
///
/// Caller: `Effects::registry`; the registry glue (TEAMLOG-APPLY) turns each into a write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryDelta {
    /// `reg_account`: the genesis hash (the account's pin), at the genesis. The kind of the account is not
    /// in the log: a payment changes it.
    AccountGenesis {
        /// The hash of the genesis entry.
        genesis_hash: Hash48,
    },
    /// The wait of an `account_delete` is over. The registry erases everything of the account, with the
    /// proof from `TeamState::may_be_erased`.
    AccountDeleted {
        /// The `account_delete` entry.
        by: Place,
        /// From when on.
        at: Stamp,
    },
    /// `reg_account.policy` and `policy_epoch`: the account's policy after the change.
    AccountPolicy {
        /// The policy.
        policy: Policy,
        /// The policy epoch after the change.
        epoch: PolicyEpoch,
    },
    /// `reg_account.policy_epoch` alone: the epoch moved because a group's effective policy changed.
    PolicyEpoch(PolicyEpoch),
    /// The patch of one group's policy; `None` when the group no longer sets any field.
    GroupPolicy {
        /// The group.
        group: GroupId,
        /// The patch it sets now.
        patch: Option<PolicyPatch>,
    },
    /// `reg_account.escrow_pub` and the escrow holders.
    AccountEscrow {
        /// The escrow public key.
        escrow_pub: SealPublic,
        /// The holders, in order.
        holders: Vec<MemberId>,
    },
    /// `reg_account.audit_pub`.
    AccountAudit {
        /// The audit public key.
        audit_pub: SealPublic,
    },
    /// `reg_account.entitlement`, `quota_bytes` and `seats`.
    AccountEntitlement(EntitlementFacts),
    /// A `reg_member` row, whole.
    Member(Member),
    /// The ways back in of a member that count now, each with the key that checks its signatures. It comes when
    /// a set begins to count, never while it waits, and empty when the member is removed. Whoever signs in with
    /// the code on the paper is checked with this key.
    RecoveryWays {
        /// The member.
        member: MemberId,
        /// His ways.
        ways: BTreeMap<Way, SignerPublic>,
    },
    /// A `reg_device` row, whole.
    Device(Device),
    /// The name of a device, after a `rename`. The rest of its row stays as it was, also the entry that brought it.
    DeviceName {
        /// The device.
        device: DeviceId,
        /// The sealed name.
        name: Names,
    },
    /// A `reg_group` row, whole.
    Group(Group),
    /// `reg_group.kind`, `state` and `ends_at` of a group, and the position of the entry in `log_seq`:
    /// the facts of one group after a `group_kind` or `group_state` entry. The row itself (`Group`) is
    /// not sent again: the glue changes these columns of the row it holds.
    GroupFacts {
        /// The group.
        group: GroupId,
        /// What the group is for.
        kind: GroupKind,
        /// Whether it takes members.
        state: GroupState,
        /// The leader's stamp from which a project is over; `None`: no end.
        ends: Option<Stamp>,
        /// The position of the entry.
        log_seq: ChainSeq,
    },
    /// `reg_group_member.role` and `expires_at` of a membership that exists, after a `group_role` entry.
    GroupRole {
        /// The group.
        group: GroupId,
        /// The member.
        member: MemberId,
        /// The role in the group.
        role: GroupRole,
        /// The leader's stamp from which the membership is over; `None`: no end.
        ends: Option<Stamp>,
    },
    /// A `reg_group_member` row that exists (`present`) or no longer does.
    GroupMember {
        /// The group.
        group: GroupId,
        /// The member.
        member: MemberId,
        /// Whether the member is in the group now.
        present: bool,
    },
    /// A `reg_revocation` row.
    Revocation {
        /// What is revoked.
        subject: RevocationSubject,
        /// The leader's stamp of the entry.
        at: Stamp,
        /// Why.
        reason: RevocationReason,
        /// Whether the devices also erase what they have of the account.
        wipe: Wipe,
    },
    /// A delegation after the change; `None` when the key's delegation is gone.
    Delegation {
        /// The delegate key.
        key: SignerId,
        /// The delegation now.
        delegation: Option<Delegation>,
    },
    /// An escrow opening that now waits.
    EscrowOpen(PendingOpen),
    /// A `stop` entry ended an escrow opening that waited: the row is gone.
    EscrowOpenStopped(ChainSeq),
    /// The key of a group, after a `group_rekey`.
    GroupKey {
        /// The group.
        group: GroupId,
        /// Its key and the number of the key.
        key: NextGroupKey,
        /// The position of the entry.
        log_seq: ChainSeq,
    },
    /// A key that is refused for a new device.
    DeviceRefused(RefusedKey),
    /// An order that waits: a new row.
    Waiting(Waiting),
    /// The wait of the order at this position is over: the row is gone. When the order counts now, its
    /// own rows follow.
    WaitingOver {
        /// The position of the entry with the order.
        seq: ChainSeq,
        /// How it ended.
        how: WaitEnd,
    },
}

/// What happened to a person in a group: the notice that goes to the devices of that person, so that a
/// product that shows the person's groups (a chat, a drive) learns of it from the log head and does not
/// have to read every group.
///
/// Implements planning/architecture.md section 5.9 (`log_appended` carries the op and the subject; here
/// the member is the second subject).
///
/// Caller: `Effects::persons`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonChange {
    /// The person was put into the group.
    Added,
    /// The person was taken out of the group.
    Removed,
    /// The person's role in the group, or the end of the membership, changed.
    RoleChanged(GroupRole),
}

/// A notice to the devices of one person: what happened to the person in one group.
///
/// Implements planning/architecture.md section 5.9 (notices go to the subject's devices).
///
/// Caller: `Effects::persons`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersonNotice {
    /// The op of the entry.
    pub op: OpName,
    /// The group.
    pub group: GroupId,
    /// The person, whose devices get the notice.
    pub member: MemberId,
    /// What happened.
    pub change: PersonChange,
}

/// What `apply` produced for one entry.
///
/// `applied` is `false` only when the `Admitted` witness was made against another state of the chain
/// than the one it was applied to. Then the lists hold only what orders did whose wait was over at the
/// stamp of the entry (`settle`), and that did happen. A caller that runs `admit` and `apply` against the
/// same state in one step never sees it.
///
/// Implements planning/architecture.md section 5.9 (the metadata group applies each entry once into
/// the registry's tables; notices come from the metadata group) and section 5.11 (a policy change
/// invalidates older credentials).
///
/// Caller: the registry glue (TEAMLOG-APPLY: persists `registry`, derives the events from `notices`),
/// `replay.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Effects {
    /// The registry changes, in the order to apply them.
    pub registry: Vec<RegistryDelta>,
    /// The `log_appended` notices: one for each applied entry, and one for each order that began to count.
    pub notices: Vec<Notice>,
    /// Whether the policy epoch moved, so every credential of an older epoch is invalid.
    pub credentials_invalidated: bool,
    /// Whether the entry was applied.
    pub applied: bool,
    /// The notices to the devices of a person who was put into a group, taken out of it, or got
    /// another role in it. Empty for every other entry. It sits next to `notices`, which holds exactly
    /// one notice for each applied entry.
    pub persons: Vec<PersonNotice>,
}

impl Effects {
    /// The effects of an entry that was not applied: every list is empty.
    ///
    /// Implements planning/architecture.md section 5.9 (an entry is applied once, in order).
    ///
    /// Caller: `apply::apply`.
    pub(crate) fn not_applied() -> Effects {
        Effects {
            registry: Vec::new(),
            notices: Vec::new(),
            credentials_invalidated: false,
            applied: false,
            persons: Vec::new(),
        }
    }

    /// These effects, and after them the ones of `later`. Whether the entry was applied is what `later` says.
    pub(crate) fn and_then(mut self, later: Effects) -> Effects {
        self.registry.extend(later.registry);
        self.notices.extend(later.notices);
        self.persons.extend(later.persons);
        Effects {
            credentials_invalidated: self.credentials_invalidated || later.credentials_invalidated,
            applied: later.applied,
            ..self
        }
    }
}
