//! `admit`: THE PERMISSION CHECK of the team log (planning/architecture.md section 5.9 "The metadata
//! group rejects an entry with a reason for a wrong `prev`, a signer without the role or scope, a missing
//! quorum or a bad signature. The server enforces only what was signed"; section 7.2; section 12 E1 "no
//! entry is accepted unless its signer may sign it; a quorum counts distinct people, never one person's
//! devices"; build unit S17, lane W1-S17c2).
//!
//! `admit(state, proposal, now)` says whether an entry may enter the account's log. It is a pure
//! function of the state, the proposal (an entry whose signatures hold) and the leader's stamp `now`
//! (section 2.4): it changes nothing, reads no clock, and never needs the seal key. The metadata group
//! runs it before it proposes an entry to Raft ("No entry can stop the group") and again when it
//! applies; every device runs it on every entry it verifies.
//!
//! THE ORDER OF THE CHECKS (the first that fails is the reason; the matrix test fixes it):
//!
//! 1. the chain: the account, the position, `prev`, the leader's stamp, the restore epoch (below the
//!    floor: `Refusal::Chain`; above it: `Refusal::EpochNotAnnounced`, only an announced restore moves
//!    the floor); the first entry is a genesis and nothing but the first entry is; and the time that the
//!    signer gave does not lie ahead of the stamp (`Refusal::SignedAhead`), except for an order that only
//!    takes away: there it is asked last, and only when the order waits;
//! 2. the signer: its device exists and is Active (or Pending with its hold over) and its member is
//!    Active (`SignerUnknown`, `SignerNotActive`, `MemberNotActive`); a delegate key has a live
//!    delegation that names the op (`DelegationDoesNotCover`, `DelegationExpired`); the payments key
//!    signs an `entitlement` and nothing else;
//! 3. the op, in this order: the role gate (`RoleMaySignNo`), the subject (`SubjectUnknown`, a state the
//!    op cannot act on), the scope (`OutOfScope`), the rank rules (`RoleMaySignNo`), the conditions of
//!    the op (`LastOwner`, `GroupCycle`, `PolicyForbids`, `InviteInvalid`, `Invalid`), and then the
//!    quorum (`QuorumShort`), and whether the keys that it names are keys;
//! 4. the person (`AssertionMissing`), and with it when the order counts: at once, or after a wait in which
//!    it can be stopped (the column `person` of the table, `order.rs` for a device and the ways back in).
//!
//! Orders of earlier entries whose wait is over at the stamp count before the entry is checked (`settle`).
//!
//! The table of who may sign what is `authority.rs` (data); this file is the procedure that reads it and
//! the conditions no row can say. Every function below quotes the row of the table it implements.

use std::collections::BTreeSet;

use azlin_chain::{ChainRefusal, Placement, RefusalClass, StampedBeforeHead};
use azlin_policy::{
    apply as apply_patch, check_tightens, effective, next_epoch, quorum_met, AdminQuorum, Loosened,
    PolicyPatch, QuorumClass, Signatory,
};
use azlin_regbase::{CosignedBy, Place, SignerId, SignerPublic, Way};
use azlin_seams::{
    mutant, AccountId, ByteCount, ChainSeq, DeviceId, GroupId, Hash48, MemberId, MemberKind,
    RestoreEpoch, Span, Stamp,
};

use crate::account::account_number;
use crate::apply::{apply, Actor, Admitted, Bars, EntryMeta, Link, Seen};
use crate::authority::{
    role_assignable, role_touchable, row, Gives, Grant, Person, PersonFacts, QuorumFacts, Reach,
    Row,
};
use crate::carry::{first_signer, still_counts, CarriedOrder};
use crate::delegate::{is_delegable, live_delegation};
use crate::devices::{Device, DeviceState};
use crate::invite::{check_join, JoinArgs};
use crate::members::{Member, MemberState, MOST_AWAY};
use crate::ops::{
    names_hash, AppName, EntitlementVersion, EscrowReason, GroupKind, GroupRole, GroupState,
    NameOf, Op, OpName, PolicyScope, UnknownOp, Wipe, APP_BODY_MAX,
};
use crate::order::{
    counts_in_the_order, counts_in_the_order_from, has_the_role_above, since_when, whom_it_is_about,
};
use crate::passkeys::PasskeyRefusal;
use crate::proposal::{Comes, Proposal, RawEntry, VerifiedSigner};
use crate::roles::{at_most, is_admin_class, needs_scope, outranks, Role};
use crate::settle::settled_to;
use crate::state::{
    Delegation, Life, TeamState, MAX_DELEGATIONS, MAX_DEVICES, MAX_ESCROW_HOLDERS, MAX_GROUPS,
    MAX_GROUPS_PER_MEMBER, MAX_GROUP_DEPTH, MAX_MEMBERS, MAX_PENDING_ESCROW_OPENS,
};
use crate::waiting::{Waiting, When};

mod group_rekey;
mod orders;
mod person;
mod seal_keys;

/// The ids of the twelve mutation guards of this crate (`azlin_seams::mutant!`, the feature
/// `azlin-seams/mutants`), each at the one decision that a privilege escalation would turn off, with the
/// test of this crate that must fail when the guard is on. The independent tests of lane S47a must catch
/// the same twelve (`e1_catches_every_teamlog_mutant`); the coordinator registers them (GATES-REG).
/// `determinism_tests` reads the source and checks that these are exactly the guards in it.
///
/// | id | what the guard turns off | killer |
/// |---|---|---|
/// | `teamlog_quorum_counts_devices` | "a quorum counts distinct people, never one person's devices" | `quorum_of_two_devices_of_one_person_refused` |
/// | `teamlog_scope_ignores_subtree` | the scope of a group admin and of helpdesk (the subtree of `admin_scope`) | `group_admin_cannot_leave_its_subtree` |
/// | `teamlog_role_assign_unbounded` | who may assign which role, and whose role a signer may touch | `admin_cannot_make_or_touch_an_owner` |
/// | `teamlog_last_owner_check_off` | "at least one Active owner remains" | `last_owner_cannot_be_demoted_removed_or_suspended` |
/// | `teamlog_helpdesk_may_approve` | "never approve alone": helpdesk is no signer of `device_add` | `helpdesk_cannot_approve_a_device_alone` |
/// | `teamlog_delegate_any_op` | "the exact ops it may sign" of a delegation | `delegate_key_signs_only_its_ops` |
/// | `teamlog_pending_device_may_sign` | "a Pending device, one in its hold, signs nothing" | `pending_device_signs_nothing` |
/// | `teamlog_suspended_may_sign` | a suspended member's devices sign nothing | `suspended_member_signs_nothing` |
/// | `teamlog_group_cycle_check_off` | "no cycle" of `group_move` | `group_move_cycle_refused` |
/// | `teamlog_policy_loosen_allowed` | "groups inherit and may only tighten" at `policy_set` | `policy_set_loosening_a_group_refused` |
/// | `teamlog_prev_unchecked` | the `prev` of the chain | `wrong_prev_refused_with_reason` |
/// | `teamlog_cosig_hash_unchecked` | a cosignature counts only over THIS entry's hash | `cosig_over_another_hash_not_counted` |
///
/// Implements planning/architecture.md section 12 (E1) and section 1.4 rule 1 (the guard reads its
/// switch as a parameter of the process).
///
/// Seam: lane S47a (`e1_catches_every_teamlog_mutant`), the mutant hold of this lane, GATES-REG.
pub const MUTANT_IDS: [&str; 12] = [
    "teamlog_quorum_counts_devices",
    "teamlog_scope_ignores_subtree",
    "teamlog_role_assign_unbounded",
    "teamlog_last_owner_check_off",
    "teamlog_helpdesk_may_approve",
    "teamlog_delegate_any_op",
    "teamlog_pending_device_may_sign",
    "teamlog_suspended_may_sign",
    "teamlog_group_cycle_check_off",
    "teamlog_policy_loosen_allowed",
    "teamlog_prev_unchecked",
    "teamlog_cosig_hash_unchecked",
];

/// How far the time that a signer gives may lie ahead of the leader's stamp: the clock of a computer is
/// allowed to be ten minutes fast.
///
/// The hold of a new device is counted from the leader's stamp. With the stamp of the day before yesterday
/// a hacked server could end a hold of 48 hours at once. The signer wrote down the true time, so a device
/// that reads the entry notices it. An earlier time is always right: an entry that was signed without a
/// network arrives later.
///
/// An order that only takes away and counts at once is taken with any later time. Example: at eleven the servers lose
/// the time, and from then on every stamp is 11:59:59. A thief's phone waits until noon. At three Anna presses "Stop",
/// and her laptop writes down 15:00. With the ten minutes nobody could stop the phone. When the order waits, like the
/// removal of an owner, the ten minutes hold: with an old stamp he would be out before he can say no.
///
/// Implements planning/architecture.md section 5.9 and section 7.5.
///
/// Caller: `admit`; the second model of these rules (`azlin-escalate-e1`) compares its own number with it; a client,
/// for a head against the time that it knows.
pub const MAX_AHEAD: Span = Span::minutes(10);

/// Why the policy forbids an entry.
///
/// Implements planning/architecture.md section 5.10 (the account policy) and section 5.9 ("a missing
/// quorum").
///
/// Caller: `Refusal::PolicyForbids`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PolicyReason {
    /// A group's policy must tighten and these fields do not: a `policy_set` of a group that loosens what
    /// it inherits, or a `group_move` that makes the effective policy of a group of the moved subtree
    /// looser, signed by a group admin (X-DELTA-W1S47A-2).
    #[error("a group's policy must tighten: {} field(s) do not", .0.len())]
    Loosens(Vec<Loosened>),
    /// `device_approval` is `self`: a quorum of admins cannot enrol a device.
    #[error("device_approval is self: a quorum cannot enrol a device")]
    DeviceApprovalSelfOnly,
    /// The member has the most devices `max_devices_per_member` allows.
    #[error("the member has the most devices the policy allows ({max})")]
    MaxDevices {
        /// The policy's maximum.
        max: u8,
    },
    /// The policy epoch is at its largest number: no further change can be counted.
    #[error("the policy epoch is at its largest number")]
    EpochExhausted,
    /// The entitlement's version is not above the one the account holds.
    #[error("the entitlement is not newer than the one held")]
    EntitlementNotNewer,
    /// The member is not managed: there is no escrow to open.
    #[error("the member is not managed: there is no escrow to open")]
    NotManaged,
}

/// Why an entry is well-formed and signed and still cannot be applied: a structural or state reason
/// that no role or quorum can change.
///
/// Implements planning/architecture.md section 5.9 ("rejects an entry with a reason").
///
/// Caller: `Refusal::Invalid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Invalid {
    /// The id (member, device, group) is taken: ids are never reused.
    #[error("the id is taken (ids are never reused)")]
    IdTaken,
    /// The subject member is in a state the op cannot act on.
    #[error("the member is {0:?}, which the op cannot act on")]
    WrongMemberState(MemberState),
    /// The device is already revoked.
    #[error("the device is already revoked")]
    DeviceRevoked,
    /// A top-level group never moves.
    #[error("a top-level group never moves")]
    RootGroup,
    /// An argument of the op is malformed or inconsistent.
    #[error("{0}")]
    Args(&'static str),
    /// A limit of the log is reached.
    #[error("a limit of the log is reached: {0}")]
    Limit(&'static str),
    /// The app principal's `expires_at` has passed.
    #[error("the app principal has expired")]
    AppExpired,
    /// The state is not one the entries can have made: a bug or a corrupt snapshot.
    #[error("the state is damaged: {0}")]
    StateDamaged(&'static str),
}

/// The word of a signer's role for a message: a key that is no member has none.
fn role_word(role: &Option<Role>) -> &'static str {
    match role {
        Some(role) => role.as_str(),
        None => "a key that is no member",
    }
}

/// Why an entry is refused (planning/architecture.md section 5.9: "The metadata group rejects an entry
/// with a reason"). The variants of the brief are the first seventeen; `ConsentMissing` and `Invalid`
/// are added for the reasons the table gives no word for (drift row of lane W1-S17c), and
/// `EpochNotAnnounced` by lane W1-S17c3 (X-DELTA-W1S47A-3).
///
/// Implements planning/architecture.md section 5.9 and section 12 E1.
///
/// Caller: `admit`, `verify::verify_signatures`, `replay`; the registry glue maps it to a status (the
/// reason words of `azlin-regbase`) and reacts by `Refusal::class`; lane S47a maps it to its classes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The entry does not continue the chain (a wrong `prev`, a gap, a fork, a stamp that runs
    /// backwards, an entry of the lost timeline of a restore, a second genesis).
    #[error("the entry does not continue the chain: {0}")]
    Chain(ChainRefusal),
    /// The entry claims a restore epoch the chain does not stand in. Only a restore the metadata group
    /// announced (a verified restore record: `TeamState::raise_floor`) moves the epoch, and every entry
    /// carries exactly the floor, so no entry of a device can raise it: an entry that did would make
    /// every honest entry that still claims the old epoch a `BelowRestoreEpoch` alarm, and would use up
    /// the epochs for ever (`RestoreEpoch::next` of the largest is `None`: no later restore could be
    /// announced). An entry BELOW the floor is `Chain(BelowRestoreEpoch)`, the lost timeline of a
    /// restore. An alarm (X-DELTA-W1S47A-3).
    #[error(
        "the entry claims restore epoch {got} and the chain stands in {floor}: only an announced restore moves it"
    )]
    EpochNotAnnounced {
        /// The restore epoch the entry carries.
        got: RestoreEpoch,
        /// The restore epoch the chain stands in: the entry's must be exactly this.
        floor: RestoreEpoch,
    },
    /// The signer gave a time that lies more than [`MAX_AHEAD`] after the leader's stamp. The clock of
    /// the device runs ahead, or a server has put the stamp back. Both times are here, so that a program
    /// can say by how much.
    #[error(
        "the entry was signed at {} (seconds since 1970), and the clock of the server said {}",
        .signed.as_secs(),
        .stamp.as_secs()
    )]
    SignedAhead {
        /// The time that the signer gave.
        signed: Stamp,
        /// The leader's stamp.
        stamp: Stamp,
    },
    /// An entry has a later stamp than the signed head that covers it. The servers sign a head after its entries,
    /// so this one wants a wait to be over that is not. An alarm.
    #[error(
        "the server says that the entry came at {} (seconds since 1970), and the head that covers it was signed at {}",
        .stamp.as_secs(),
        .head.as_secs()
    )]
    StampedAhead {
        /// The leader's stamp of the entry.
        stamp: Stamp,
        /// The time of the head.
        head: Stamp,
    },
    /// An entry is older than a signed head that this device has seen, and that head does not cover it. Only a device
    /// that reads the log says it. An alarm.
    #[error("{0}")]
    StampedBeforeHead(StampedBeforeHead),
    /// A signature of the entry does not verify, or the entry is not what was signed: its preimage is
    /// not a team-log entry's bytes, or a typed field (the account, the position, the claimed time, the
    /// restore epoch, the signer, the op) differs from what the signed bytes say (X-DELTA-W1S47A-1).
    #[error("a signature of the entry does not verify, or the entry is not what was signed")]
    BadSignature,
    /// The signer is no device of this account.
    #[error("the signer is no device of this account")]
    SignerUnknown,
    /// The signer's device is in its hold or revoked: it signs nothing.
    #[error("the signer's device is {} and signs nothing", .state.word())]
    SignerNotActive {
        /// The device's state.
        state: DeviceState,
    },
    /// The signer's member is not Active: none of its devices signs anything.
    #[error("the signer's member is {} and signs nothing", .state.word())]
    MemberNotActive {
        /// The member's state.
        state: MemberState,
    },
    /// The signer's role (or kind of key) may not sign this op, or not with these arguments.
    #[error("{op} may not be signed by {}", role_word(.role))]
    RoleMaySignNo {
        /// The op.
        op: OpName,
        /// The signer's role; `None` for a key that is no member.
        role: Option<Role>,
    },
    /// The subject is out of the signer's scope.
    #[error("{op} is out of the signer's scope")]
    OutOfScope {
        /// The op.
        op: OpName,
    },
    /// Too few different people signed.
    #[error("quorum short: {have} different people signed, {need} are needed")]
    QuorumShort {
        /// The number of different people among the signatures.
        have: u8,
        /// The number the change needs.
        need: u8,
    },
    /// A passkey that came with the entry does not hold.
    #[error("{0}")]
    Passkey(PasskeyRefusal),
    /// Somebody who stands higher has stopped what this way back in had begun. Until this time it signs no order but
    /// `stop`.
    #[error("this way back in was stopped, and until {} it signs only a stop", .until.as_secs())]
    WayIsBarred {
        /// From when on it signs again.
        until: Stamp,
    },
    /// The first entry of an account names another account than its key and its random bytes give.
    /// Somebody else may have known the number of the account before it was opened.
    #[error("the number of the account does not belong to the key of its first device")]
    NotItsNumber,
    /// This order needs a passkey of everybody whose signature it needs. A person without one sets one up
    /// first.
    #[error("a passkey is missing: this order needs a finger, a face or a PIN")]
    AssertionMissing,
    /// An owner or admin has this role for less than 7 days. Until then he takes out nobody who had the role
    /// before him, and he does not stand above anybody's paper code.
    #[error("the signer has this role for less than 7 days, until {}", .until.as_secs())]
    TooNewInTheRole {
        /// From when on he may.
        until: Stamp,
    },
    /// The device signs itself out, no other device of the person is left, and no way back in is set up.
    #[error("this is the only device, and there is no way back in without it")]
    LastDevice,
    /// Somebody refused this key, and he stands as high as the one who lets it in now, or higher.
    #[error("this key was refused before")]
    KeyRefused,
    /// Another order of this kind waits already, and those who began it stand at least as high.
    #[error("another order of this kind waits already")]
    AnotherOneWaits,
    /// The order was signed before this entry, and the entry is about somebody who signed it, about whom it is about, or about
    /// the rules. For the end of a wait it is the entry with the order that waited. Everybody looks at the order once more and
    /// signs again.
    #[error("entry {} of the log came after the order was signed, and it changes what the order is about", .entry.seq)]
    ChangedSince {
        /// The entry.
        entry: Place,
    },
    /// The order was signed more than a day ago, or so many entries ago that nobody can say what happened since. Everybody
    /// signs again.
    #[error("the order was signed more than a day ago")]
    OrderTooOld,
    /// The order stands in the log. That is no fault: the devices of two people who signed it may bring it in at the same
    /// moment.
    #[error("the order stands in entry {} of the log already", .entry.seq)]
    CountedAlready {
        /// The entry.
        entry: Place,
    },
    /// The order names an entry that does not stand in this log, or the storage was restored since.
    #[error("the order was signed for another log, or before a restore of the storage")]
    NotOfThisLog,
    /// The owners have deleted this account.
    #[error("the account is deleted")]
    AccountDeleted,
    /// The policy forbids the entry.
    #[error("the policy forbids it: {0}")]
    PolicyForbids(PolicyReason),
    /// The entry would leave the account without an Active owner.
    #[error("the account would be left without an active owner")]
    LastOwner,
    /// The move would make a group its own ancestor.
    #[error("a group cannot move into its own subtree")]
    GroupCycle,
    /// The delegation does not cover the op (no delegation, or the op is not named, or no delegation
    /// may name it).
    #[error("no delegation covers {op}")]
    DelegationDoesNotCover {
        /// The op.
        op: OpName,
    },
    /// The delegation is over.
    #[error("the delegation is over")]
    DelegationExpired,
    /// The invitation does not hold (no invitation, a wrong secret, no confirmation by the inviter).
    #[error("the invitation does not hold")]
    InviteInvalid,
    /// Not an op of the team log.
    #[error("not an op of the team log")]
    UnknownOp,
    /// The subject (a member, a device, a group, a delegation) does not exist.
    #[error("the subject does not exist")]
    SubjectUnknown,
    /// A private member is made managed only with its own device's cosignature.
    #[error("the member's own device has not confirmed")]
    ConsentMissing,
    /// The entry cannot be applied for a reason no role or quorum changes.
    #[error("{0}")]
    Invalid(Invalid),
}

impl Refusal {
    /// What to do about the refusal, in the words of `azlin-chain`: refuse the entry and say why; refuse
    /// it and raise an alarm (a fork, a second genesis, the lost timeline of a restore, a restore epoch
    /// nobody announced); or fetch the entry again from another voter (a copy whose hash or signature
    /// does not hold, or that is not what was signed). Every variant is named: a new reason does not
    /// compile until it is classified.
    ///
    /// Implements planning/architecture.md section 5.9 ("refused; refused and alarmed; fetched again from
    /// another voter") and X-DELTA-W1S47A-3 ("a typed class, Alarm").
    ///
    /// Caller: the registry glue (the reaction to a refused entry), the sync client, lane S47a's
    /// classes, the tests.
    pub fn class(&self) -> RefusalClass {
        match self {
            Refusal::Chain(why) => why.class(),
            Refusal::EpochNotAnnounced { .. }
            | Refusal::StampedAhead { .. }
            | Refusal::StampedBeforeHead(_) => RefusalClass::Alarm,
            Refusal::BadSignature => RefusalClass::Refetch,
            Refusal::SignedAhead { .. }
            | Refusal::SignerUnknown
            | Refusal::SignerNotActive { .. }
            | Refusal::MemberNotActive { .. }
            | Refusal::RoleMaySignNo { .. }
            | Refusal::OutOfScope { .. }
            | Refusal::QuorumShort { .. }
            | Refusal::AssertionMissing
            | Refusal::Passkey(_)
            | Refusal::WayIsBarred { .. }
            | Refusal::NotItsNumber
            | Refusal::TooNewInTheRole { .. }
            | Refusal::LastDevice
            | Refusal::KeyRefused
            | Refusal::AnotherOneWaits
            | Refusal::ChangedSince { .. }
            | Refusal::OrderTooOld
            | Refusal::CountedAlready { .. }
            | Refusal::NotOfThisLog
            | Refusal::AccountDeleted
            | Refusal::PolicyForbids(_)
            | Refusal::LastOwner
            | Refusal::GroupCycle
            | Refusal::DelegationDoesNotCover { .. }
            | Refusal::DelegationExpired
            | Refusal::InviteInvalid
            | Refusal::UnknownOp
            | Refusal::SubjectUnknown
            | Refusal::ConsentMissing
            | Refusal::Invalid(_) => RefusalClass::Refuse,
        }
    }
}

impl From<UnknownOp> for Refusal {
    fn from(_: UnknownOp) -> Refusal {
        Refusal::UnknownOp
    }
}

/// Who signed, as `admit` resolved it against the state.
enum Who<'a> {
    /// An Active device of an Active member.
    Member {
        device: &'a Device,
        member: &'a Member,
    },
    /// The new device that signs its own `genesis` or `member_join`.
    NewDevice { device: DeviceId, member: MemberId },
    /// A delegate key with a live delegation that covers the op.
    Delegate(&'a Delegation),
    /// A member who has no device any more, with one of his ways back in.
    Recovery { member: &'a Member, way: Way },
    /// The payments key.
    Payments,
}

/// What an op is checked with: with its entry, and a second time when its wait is over.
struct Ctx<'a> {
    state: &'a TeamState,
    now: Stamp,
    account: AccountId,
    /// The place of the entry.
    seq: ChainSeq,
    op: &'a Op,
    names: Option<Hash48>,
    /// Whose signatures hold, beside the signer's.
    cosigners: &'a [CosignedBy],
    /// Who used a passkey for the entry.
    persons: &'a BTreeSet<MemberId>,
    who: Who<'a>,
}

impl<'a> Ctx<'a> {
    fn name(&self) -> OpName {
        self.op.name()
    }

    fn signer_member(&self) -> Option<&'a Member> {
        match &self.who {
            Who::Member { member, .. } => Some(*member),
            Who::NewDevice { .. } | Who::Delegate(_) | Who::Recovery { .. } | Who::Payments => None,
        }
    }

    fn signer_role(&self) -> Option<Role> {
        self.signer_member().map(|member| member.role)
    }

    fn has_person(&self, member: &MemberId) -> bool {
        self.persons.contains(member)
    }

    fn cosigning_devices(&self) -> impl Iterator<Item = &'a DeviceId> {
        self.cosigners.iter().filter_map(|by| match by {
            CosignedBy::Device { device } => Some(device),
            CosignedBy::Recovery { .. } => None,
        })
    }

    fn actor(&self) -> Actor {
        match &self.who {
            Who::Member { device, member } => Actor::Device {
                device: device.id,
                member: member.id,
            },
            Who::NewDevice { device, member } => Actor::Device {
                device: *device,
                member: *member,
            },
            Who::Delegate(delegation) => Actor::Delegate(delegation.key.id()),
            Who::Recovery { member, way } => Actor::Recovery {
                member: member.id,
                way: *way,
            },
            Who::Payments => Actor::Payments,
        }
    }

    /// The refusal of a signer whose role (or kind of key) may not sign the op.
    fn no_role(&self) -> Refusal {
        Refusal::RoleMaySignNo {
            op: self.name(),
            role: self.signer_role(),
        }
    }

    fn out_of_scope(&self) -> Refusal {
        Refusal::OutOfScope { op: self.name() }
    }

    /// The member with this id, or the refusal of an unknown subject.
    fn subject(&self, id: &MemberId) -> Result<&'a Member, Refusal> {
        self.state.member(id).ok_or(Refusal::SubjectUnknown)
    }

    fn group_known(&self, id: &GroupId) -> Result<(), Refusal> {
        if self.state.groups().contains(id) {
            Ok(())
        } else {
            Err(Refusal::SubjectUnknown)
        }
    }
}

/// How the signer may sign the op.
enum Gate {
    /// A role of the table, with its reach.
    Role(Grant),
    /// A role in a group: an admin or an owner of a group acts on the group and every group below it
    /// (`role_on_path`). Only the ops on groups (`is_signed_by_group_role`) come here.
    ByGroupRole,
    /// An Active device of the subject member itself.
    Own,
    /// A delegate key.
    Delegate,
}

/// The ops a member signs by a role in a group: those whose subject is a group.
const fn is_signed_by_group_role(op: OpName) -> bool {
    matches!(
        op,
        OpName::GroupCreate
            | OpName::GroupMember
            | OpName::GroupMove
            | OpName::GroupRekey
            | OpName::PolicySet
            | OpName::GroupKind
            | OpName::GroupRename
            | OpName::GroupState
            | OpName::GroupRole
    )
}

/// Whether a member signs a group op by a role in a group: it reaches the subtrees of the groups it is an
/// admin or an owner of (`group_role`). Only a person who is no guest does, and only when the account role
/// gave no grant already, so a state without group roles is checked exactly as before.
///
/// Implements planning/architecture.md section 5.9 (the group ops, signed by "an admin or an owner of the
/// group") and section 7.2 ("Rights go down": an admin of a group acts on it and every group below).
fn signs_by_group_role(c: &Ctx<'_>, member: &Member, op: OpName) -> bool {
    is_signed_by_group_role(op)
        && member.kind == MemberKind::Person
        && member.role != Role::Guest
        && c.state.groups().administers_any(&member.id, c.now)
}

/// The role gate: may the signer sign this op at all, and how? An Active device of the subject member
/// itself where the row allows it (`device_add`, `device_remove`); a role the row names; a delegate key
/// where the row is delegable. Anything else is `RoleMaySignNo`.
///
/// Implements planning/architecture.md section 5.9 (the table "Who may sign") and the authority table
/// v0.
fn gate(c: &Ctx<'_>, row: &Row, subject: Option<&MemberId>) -> Result<Gate, Refusal> {
    match &c.who {
        Who::Member { member, .. } => {
            if row.own_member && subject == Some(&member.id) {
                return Ok(Gate::Own);
            }
            if let Some(grant) = row.signers.iter().find(|grant| grant.role == member.role) {
                return Ok(Gate::Role(*grant));
            }
            if mutant!("teamlog_helpdesk_may_approve")
                && row.op == OpName::DeviceAdd
                && member.role == Role::Helpdesk
            {
                return Ok(Gate::Role(Grant {
                    role: Role::Helpdesk,
                    reach: Reach::Account,
                }));
            }
            if signs_by_group_role(c, member, row.op) {
                return Ok(Gate::ByGroupRole);
            }
            Err(c.no_role())
        }
        Who::Delegate(_) => {
            if row.delegable {
                Ok(Gate::Delegate)
            } else {
                Err(c.no_role())
            }
        }
        Who::NewDevice { .. } | Who::Recovery { .. } | Who::Payments => Err(c.no_role()),
    }
}

/// Whether the signer reaches the member `subject`: the whole account for owner and admin, the subtree of
/// `admin_scope` for a group admin and helpdesk (a member in no group of it, or a signer without a scope
/// group, is out of scope).
///
/// Implements planning/architecture.md section 7.2 ("Admin roles, scoped to a group subtree") and the
/// authority table v0 ("'In scope' = the subject member belongs, directly or through nesting, to a group
/// of the signer's subtree").
fn reach_member(c: &Ctx<'_>, gate: &Gate, subject: &MemberId) -> bool {
    match gate {
        Gate::Own | Gate::Delegate => true,
        Gate::Role(grant) => match grant.reach {
            Reach::Account => true,
            Reach::InScope => {
                if mutant!("teamlog_scope_ignores_subtree") {
                    return true;
                }
                match c.signer_member().and_then(|member| member.admin_scope) {
                    Some(root) => c.state.groups().member_in_subtree(subject, &root),
                    None => false,
                }
            }
        },
        Gate::ByGroupRole => match c.signer_member() {
            Some(signer) => c
                .state
                .groups()
                .member_in_administered_subtree(&signer.id, subject, c.now),
            None => false,
        },
    }
}

/// Whether the signer reaches the group `subject`: the group lies in the subtree of its `admin_scope`.
///
/// Implements planning/architecture.md section 7.2 and the authority table v0 ("for a group as subject,
/// the group lies in the subtree").
fn reach_group(c: &Ctx<'_>, gate: &Gate, subject: &GroupId) -> bool {
    match gate {
        Gate::Own | Gate::Delegate => true,
        Gate::Role(grant) => match grant.reach {
            Reach::Account => true,
            Reach::InScope => {
                if mutant!("teamlog_scope_ignores_subtree") {
                    return true;
                }
                match c.signer_member().and_then(|member| member.admin_scope) {
                    Some(root) => c.state.groups().is_in_subtree(subject, &root),
                    None => false,
                }
            }
        },
        Gate::ByGroupRole => role_on_path(c, subject).is_some_and(GroupRole::administers),
    }
}

/// The highest role the signer holds in the group or in a group above it, now. `None` for a signer that
/// is no member and for one that holds no role there.
fn role_on_path(c: &Ctx<'_>, group: &GroupId) -> Option<GroupRole> {
    let signer = c.signer_member()?;
    c.state.groups().best_role_on_path(group, &signer.id, c.now)
}

/// Whether the signer acts for the whole account or by its scope (owner, admin, group admin of a scope,
/// a delegate key), as against a signer that acts only by a role in a group.
fn acts_by_account_role(gate: &Gate) -> bool {
    !matches!(gate, Gate::ByGroupRole)
}

/// Whether the signer acts by an account role that reaches the whole account (owner and admin), not by a
/// scope, a role in a group, an own device or a delegate key.
fn acts_account_wide(gate: &Gate) -> bool {
    matches!(gate, Gate::Role(grant) if grant.reach == Reach::Account)
}

/// Whether the signer may act as an owner of the group: every signer that acts by its account role may
/// (the row of the table lets it in), and a signer that acts by a role in a group must be an owner of
/// the group or of one above it.
fn owner_level(c: &Ctx<'_>, gate: &Gate, group: &GroupId) -> bool {
    acts_by_account_role(gate) || role_on_path(c, group) == Some(GroupRole::Owner)
}

/// Whether the signer reaches the member, or the member belongs to no group at all (a member that is
/// nobody's yet may be taken into a department; one of another department may not: the v0 rule against
/// a group admin who widens its own scope by taking members out of other departments).
fn reach_member_or_unassigned(c: &Ctx<'_>, gate: &Gate, subject: &MemberId) -> bool {
    c.state.groups().groups_of(subject).is_none() || reach_member(c, gate, subject)
}

/// Whether the signer may act on a subject of this role: it has no higher rank; a delegate key never
/// acts on an owner.
///
/// Implements planning/architecture.md section 7.2 and the authority table v0 ("never an owner unless
/// by another owner with quorum", made general: drift row of lane W1-S17c).
fn may_touch(c: &Ctx<'_>, subject_role: Role) -> bool {
    match &c.who {
        Who::Member { member, .. } => at_most(subject_role, member.role),
        Who::Delegate(_) => subject_role != Role::Owner,
        Who::NewDevice { .. } | Who::Recovery { .. } | Who::Payments => false,
    }
}

/// The signatory a device makes: its member (a person counts, an app never does). With the guard on,
/// every device is its own person.
///
/// Implements planning/architecture.md section 12 E1 ("a quorum counts distinct people, never one
/// person's devices").
fn signatory(member: &Member, device: &Device) -> Signatory {
    if mutant!("teamlog_quorum_counts_devices") {
        return Signatory::person(MemberId::from_bytes(*device.id.as_bytes()));
    }
    match member.kind {
        MemberKind::Person => Signatory::person(member.id),
        MemberKind::App => Signatory::app(member.id),
    }
}

/// Whose signatures count for an order, and who could give one.
enum Circle<'a> {
    /// Every owner and admin.
    Admins,
    /// Every owner and admin besides the one whom it takes the role from. Whoever is new in his role takes
    /// out nobody who had it before him.
    Against(&'a Member),
    /// Those who stand above this member in the order: owners for an owner, owners and admins for everybody
    /// else, each of them after 7 days in the role.
    Above(&'a Member),
}

impl Circle<'_> {
    fn holds(&self, other: &Member, now: Stamp) -> bool {
        if other.state != MemberState::Active || !is_admin_class(other.role) {
            return false;
        }
        match self {
            Circle::Admins => true,
            Circle::Against(subject) => {
                other.id != subject.id && !is_too_new_against(other, subject, now)
            }
            Circle::Above(subject) => {
                has_the_role_above(other, subject) && counts_in_the_order(other, subject.role, now)
            }
        }
    }
}

/// Whether `signer` got his role later than `subject`, less than 7 days ago.
fn is_too_new_against(signer: &Member, subject: &Member, now: Stamp) -> bool {
    is_admin_class(subject.role)
        && since_when(signer, subject.role) > since_when(subject, subject.role)
        && !counts_in_the_order(signer, subject.role, now)
}

/// Refuses an owner or admin who takes out somebody who had such a role before him, in his first 7 days.
///
/// Example: a program on Anna's laptop makes a stranger an owner, and a second later the stranger takes
/// Anna out.
fn not_too_new(c: &Ctx<'_>, subject: &Member) -> Result<(), Refusal> {
    match c.signer_member() {
        Some(signer) if signer.id != subject.id && is_too_new_against(signer, subject, c.now) => {
            Err(too_new(signer, subject.role))
        }
        Some(_) | None => Ok(()),
    }
}

fn too_new(signer: &Member, against: Role) -> Refusal {
    match counts_in_the_order_from(signer, against) {
        Some(until) => Refusal::TooNewInTheRole { until },
        None => limit("the end of the first 7 days"),
    }
}

fn circle<'a>(c: &Ctx<'a>) -> Circle<'a> {
    // Whoever ends a wait stands where he would have to stand for the order that waits.
    let order: &Op = match c.op {
        Op::Stop { entry } => match c.state.waiting.get(&entry.seq) {
            Some(waiting) => &waiting.order,
            None => c.op,
        },
        order => order,
    };
    let about = whom_it_is_about(c.state, order).and_then(|id| c.state.member(&id));
    match (order.name(), about) {
        (OpName::DeviceAdd | OpName::DeviceRemove | OpName::RecoverySet, Some(subject)) => {
            Circle::Above(subject)
        }
        (OpName::MemberRole | OpName::MemberSuspend | OpName::MemberRemove, Some(subject)) => {
            Circle::Against(subject)
        }
        _ => Circle::Admins,
    }
}

/// The cosigners whose signature counts for a quorum: a cosigning device that exists and is Active, of a
/// member of the circle. (`verify_signatures` has already checked the signature itself, over this entry's
/// hash.)
///
/// Implements planning/architecture.md section 5.9 ("a missing quorum") and section 7.5.
fn counted_cosigners<'a>(c: &Ctx<'a>) -> Vec<(&'a Device, &'a Member)> {
    let circle = circle(c);
    let mut counted = Vec::new();
    for id in c.cosigning_devices() {
        let Some(device) = c.state.device(id) else {
            continue;
        };
        if !device.state.is_active_at(c.now) {
            continue;
        }
        let Some(member) = c.state.member(&device.member) else {
            continue;
        };
        if circle.holds(member, c.now) {
            counted.push((device, member));
        }
    }
    counted
}

/// How many people an order needs: the smaller of two numbers, the `admin_quorum` of the policy and how many
/// there are who could sign, and at least one.
///
/// Example: a company has two admins, and its rule says two. One of them is hacked. The other one takes him
/// out alone, because besides the one whom it is about there is only he.
fn needed(c: &Ctx<'_>) -> AdminQuorum {
    let rule = c.state.policy().admin_quorum;
    let circle = circle(c);
    let could = c
        .state
        .members()
        .filter(|member| member.kind == MemberKind::Person && circle.holds(member, c.now))
        .count();
    let fewer = u8::try_from(could.max(1)).unwrap_or(u8::MAX);
    match AdminQuorum::new(fewer) {
        Ok(fewer) if fewer.get() < rule.get() => fewer,
        Ok(_) | Err(_) => rule,
    }
}

/// Whether these are enough different people for an order of this class.
fn enough(
    c: &Ctx<'_>,
    class: QuorumClass,
    signers: &[Signatory],
) -> Result<(), azlin_policy::QuorumShort> {
    let mut rules = c.state.policy().clone();
    rules.admin_quorum = needed(c);
    quorum_met(&rules, class, signers)
}

/// The quorum of a class: "a quorum counts distinct people, never one person's devices". The signer counts,
/// each counted cosigner counts, an app never does. Returns the counted cosigners, sorted and without
/// duplicates.
///
/// Implements planning/architecture.md section 5.9 (the policy's quorum), section 5.10 (row
/// `admin_quorum`), section 7.5 and section 12 E1.
fn quorum(c: &Ctx<'_>, class: QuorumClass) -> Result<Vec<MemberId>, Refusal> {
    let mut everyone: Vec<Signatory> = Vec::new();
    let mut cosigners: Vec<MemberId> = Vec::new();
    if let Who::Member { device, member } = &c.who {
        everyone.push(signatory(member, device));
    }
    for (device, member) in counted_cosigners(c) {
        everyone.push(signatory(member, device));
        cosigners.push(member.id);
    }
    enough(c, class, &everyone).map_err(|short| Refusal::QuorumShort {
        have: short.have,
        need: short.need,
    })?;
    cosigners.sort();
    cosigners.dedup();
    Ok(cosigners)
}

/// The quorum of a row, when its rule asks for one in this case.
fn require(c: &Ctx<'_>, row: &Row, facts: QuorumFacts) -> Result<Vec<MemberId>, Refusal> {
    match row.quorum.class(facts) {
        Some(class) => quorum(c, class),
        None => Ok(Vec::new()),
    }
}

/// A refusal of a limit.
fn limit(what: &'static str) -> Refusal {
    Refusal::Invalid(Invalid::Limit(what))
}

/// A refusal of a malformed argument.
fn args(what: &'static str) -> Refusal {
    Refusal::Invalid(Invalid::Args(what))
}

/// The state the chain stands in against the entry: its place in the chain at the leader's stamp, and its
/// restore epoch. A position the chain already holds with the same hash is an entry applied before: it
/// does not extend the chain, so it is a gap. An entry of an epoch BELOW the floor is the lost timeline of
/// a restore (the chain refuses it); an entry of an epoch ABOVE it claims a restore nobody announced
/// (`EpochNotAnnounced`): only `TeamState::raise_floor`, driven by a verified restore record, moves the
/// epoch, never an entry (X-DELTA-W1S47A-3).
fn check_chain(state: &TeamState, meta: &EntryMeta, now: Stamp) -> Result<(), Refusal> {
    let link = Link { meta, stamp: now };
    match state.tip().check(&link) {
        Ok(Placement::Next) => {
            let floor = state.tip().epoch();
            if meta.epoch != floor {
                return Err(Refusal::EpochNotAnnounced {
                    got: meta.epoch,
                    floor,
                });
            }
            Ok(())
        }
        Ok(Placement::Held { .. }) => match state.tip().next_seq() {
            Some(expected) => Err(Refusal::Chain(ChainRefusal::Gap {
                expected,
                got: meta.seq,
            })),
            None => Err(Refusal::Chain(ChainRefusal::Full)),
        },
        Err(ChainRefusal::WrongPrev { .. }) if mutant!("teamlog_prev_unchecked") => Ok(()),
        Err(why) => Err(Refusal::Chain(why)),
    }
}

/// The first entry of a log is its genesis, and a genesis is nothing but the first entry.
///
/// Implements planning/architecture.md section 5.9 (`genesis`: "the first owner device"; the authority
/// table v0: "seq 0, prev zero, account empty; pins `genesis_hash`").
fn check_first_entry(state: &TeamState, e: &RawEntry) -> Result<(), Refusal> {
    let is_genesis = matches!(e.op, Op::Genesis { .. });
    match (state.is_empty(), is_genesis) {
        (true, true) | (false, false) => Ok(()),
        (true, false) => Err(Refusal::Chain(ChainRefusal::NotGenesis)),
        (false, true) => match state.genesis_hash() {
            Some(have) => Err(Refusal::Chain(ChainRefusal::GenesisAgain {
                have,
                got: e.hash,
            })),
            None => Err(Refusal::Invalid(Invalid::StateDamaged(
                "a log that has entries and no genesis hash",
            ))),
        },
    }
}

/// Whether an order only takes away. Such an order may come with any later time of its signer, as long as it counts at
/// once ([`MAX_AHEAD`]).
///
/// Implements planning/architecture.md section 7.5.
fn what_it_does(state: &TeamState, op: &Op) -> Gives {
    let takes = match op {
        Op::Stop { .. }
        | Op::DeviceRefuse { .. }
        | Op::DeviceRemove { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberRemove { .. } => true,
        Op::GroupMember { present, .. } => !*present,
        Op::MemberRole {
            member,
            role,
            admin_scope,
        } => state.member(member).is_some_and(|there| {
            // An admin of the group "Sales" who becomes the helpdesk of "Finance" gets something there.
            let nowhere_new = !needs_scope(*role)
                || is_admin_class(there.role)
                || there.admin_scope == *admin_scope;
            outranks(there.role, *role) && nowhere_new
        }),
        Op::Genesis { .. }
        | Op::DeviceAdd { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberResume { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMove { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::MemberRekey { .. }
        | Op::GroupRekey { .. }
        | Op::PasskeysSet { .. }
        | Op::RecoverySet { .. }
        | Op::AccountDelete => false,
        Op::OrderCarry { order } => return what_it_does(state, &order.says().op),
    };
    if takes {
        Gives::Takes
    } else {
        Gives::Gives
    }
}

/// The time that the signer gave does not lie ahead of the leader's stamp ([`MAX_AHEAD`]).
pub(crate) fn check_signed_time(signed: Stamp, now: Stamp) -> Result<(), Refusal> {
    match now.checked_add(MAX_AHEAD) {
        Some(latest) if signed > latest => Err(Refusal::SignedAhead { signed, stamp: now }),
        Some(_) | None => Ok(()),
    }
}

/// Whether a key may sign an order at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MaySign {
    Yes,
    No,
}

/// What somebody without a device may sign with a way back in: bring a device of his in, take his devices out,
/// and end what stands lower. Everything else is for the device that he brings in.
///
/// Implements planning/architecture.md section 7.5.
fn signs_with_a_way_back(op: OpName) -> MaySign {
    match op {
        OpName::DeviceAdd | OpName::DeviceRemove | OpName::Stop => MaySign::Yes,
        OpName::Genesis
        | OpName::MemberInvite
        | OpName::MemberJoin
        | OpName::MemberRole
        | OpName::MemberSuspend
        | OpName::MemberResume
        | OpName::MemberRemove
        | OpName::MemberManaged
        | OpName::GroupCreate
        | OpName::GroupMember
        | OpName::GroupMove
        | OpName::GroupKind
        | OpName::GroupRename
        | OpName::Rename
        | OpName::GroupState
        | OpName::GroupRole
        | OpName::GroupRekey
        | OpName::PolicySet
        | OpName::EscrowSet
        | OpName::AuditKeySet
        | OpName::AdminQuorumSet
        | OpName::EscrowOpen
        | OpName::Delegate
        | OpName::Entitlement
        | OpName::App
        | OpName::DeviceRefuse
        | OpName::MemberRekey
        | OpName::PasskeysSet
        | OpName::RecoverySet
        | OpName::AccountDelete
        | OpName::OrderCarry => MaySign::No,
    }
}

/// A device that signs: it is active, and so is its member.
fn acting_device<'a>(
    state: &'a TeamState,
    device: &DeviceId,
    now: Stamp,
) -> Result<Who<'a>, Refusal> {
    let found = state.device(device).ok_or(Refusal::SignerUnknown)?;
    match found.state {
        DeviceState::Revoked => {
            return Err(Refusal::SignerNotActive { state: found.state });
        }
        DeviceState::Pending { hold_until } => {
            if now < hold_until && !mutant!("teamlog_pending_device_may_sign") {
                return Err(Refusal::SignerNotActive { state: found.state });
            }
        }
        DeviceState::Active => {}
    }
    let member = state
        .member(&found.member)
        .ok_or(Refusal::Invalid(Invalid::StateDamaged(
            "a device whose member does not exist",
        )))?;
    match member.state {
        MemberState::Active => {}
        MemberState::Suspended if mutant!("teamlog_suspended_may_sign") => {}
        other => return Err(Refusal::MemberNotActive { state: other }),
    }
    if let Some(expires) = member.app.as_ref().and_then(|app| app.expires_at) {
        if now >= expires {
            return Err(Refusal::Invalid(Invalid::AppExpired));
        }
    }
    Ok(Who::Member {
        device: found,
        member,
    })
}

/// Resolves who signed: the preconditions of every entry except a genesis, a join and an entitlement
/// (planning/architecture.md section 5.9 and the authority table v0): the signer's device is Active (a
/// Pending device, one in its hold, signs nothing) and its member is Active (not Invited, Suspended or
/// Removed); a delegate key only for the ops its live delegation names; the payments key only for an
/// `entitlement`.
fn resolve_signer<'a>(
    state: &'a TeamState,
    p: &'a Proposal,
    now: Stamp,
) -> Result<Who<'a>, Refusal> {
    let op = p.entry().order_in_it().op;
    match p.signer() {
        VerifiedSigner::Payments => {
            if matches!(op, Op::Entitlement { .. }) {
                Ok(Who::Payments)
            } else {
                Err(Refusal::RoleMaySignNo {
                    op: op.name(),
                    role: None,
                })
            }
        }
        VerifiedSigner::Delegate(key) => {
            Ok(Who::Delegate(live_delegation(state, key, op.name(), now)?))
        }
        VerifiedSigner::Recovery { member, way, key } => {
            if signs_with_a_way_back(op.name()) == MaySign::No {
                return Err(Refusal::RoleMaySignNo {
                    op: op.name(),
                    role: None,
                });
            }
            let member = state.member(member).ok_or(Refusal::SignerUnknown)?;
            let listed = member
                .recovery
                .as_ref()
                .and_then(|set| set.ways.get(way))
                .map(|keys| keys.sign.id());
            if listed != Some(*key) {
                // The signature was verified against another state of the log.
                return Err(Refusal::BadSignature);
            }
            if member.state != MemberState::Active {
                return Err(Refusal::MemberNotActive {
                    state: member.state,
                });
            }
            let set = member.recovery.as_ref();
            match set.and_then(|set| set.barred_until(*way, now)) {
                Some(until) if op.name() != OpName::Stop => {
                    return Err(Refusal::WayIsBarred { until });
                }
                Some(_) | None => {}
            }
            Ok(Who::Recovery { member, way: *way })
        }
        VerifiedSigner::Device { device, key } => {
            // The new device signs its own genesis or join with the key the entry registers.
            if let Op::Genesis {
                owner,
                device: new,
                device_keys,
                ..
            } = op
            {
                return if new == device && device_keys.signer_id() == *key {
                    Ok(Who::NewDevice {
                        device: *device,
                        member: *owner,
                    })
                } else {
                    Err(Refusal::SignerUnknown)
                };
            }
            if let Op::MemberJoin {
                member,
                device: new,
                device_keys,
                ..
            } = op
            {
                return if new == device && device_keys.signer_id() == *key {
                    Ok(Who::NewDevice {
                        device: *device,
                        member: *member,
                    })
                } else {
                    Err(Refusal::SignerUnknown)
                };
            }
            if state.device(device).is_none() {
                return Err(Refusal::SignerUnknown);
            }
            if state.device_key(*device).map(SignerPublic::id) != Some(*key) {
                // The signature was verified against another state of the log.
                return Err(Refusal::BadSignature);
            }
            acting_device(state, device, now)
        }
    }
}

/// THE PERMISSION CHECK: whether the entry of `p` may enter the account's log at the leader's stamp
/// `now`, as the authority table says. Pure: it changes nothing. The `Admitted` it returns is the
/// witness `apply` takes.
///
/// Implements planning/architecture.md section 5.9 ("The metadata group rejects an entry with a reason
/// for a wrong `prev`, a signer without the role or scope, a missing quorum or a bad signature"),
/// section 7.2, section 7.3, section 7.5 and section 12 E1.
///
/// Caller: the registry glue (the leader's dry run before it proposes to Raft, and `MetaDb::apply`),
/// `replay::replay`, lane S47a.
pub fn admit(state: &TeamState, p: &Proposal, now: Stamp) -> Result<Admitted, Refusal> {
    let settled = settled_to(state, now);
    let state: &TeamState = &settled;
    let e = p.entry();
    let meta = meta_of(e);
    check_chain(state, &meta, now)?;
    check_first_entry(state, e)?;
    match (&e.op, p.comes()) {
        (Op::OrderCarry { order }, Comes::Carried { by, key }) => {
            still_counts(state, order, e.cosigs.iter().map(|(by, _)| by), now)?;
            if order.says().names != e.names {
                return Err(args("an entry has the names of the order that it carries"));
            }
            let admitted = ordered(state, p, meta, now)?;
            carried_by_a_signer(state, (by, key), &admitted, now)?;
            Ok(admitted)
        }
        (Op::OrderCarry { .. }, Comes::ByItself) | (_, Comes::Carried { .. }) => {
            Err(Refusal::Invalid(Invalid::StateDamaged(
                "a proposal that carries no order, or an order that nobody carries",
            )))
        }
        (_, Comes::ByItself) => ordered(state, p, meta, now),
    }
}

fn meta_of(e: &RawEntry) -> EntryMeta {
    EntryMeta {
        account: e.account,
        seq: e.seq,
        prev: e.prev,
        hash: e.hash,
        epoch: e.epoch,
        at: e.at,
        order: e.order_in_it().hash,
    }
}

/// Whether the device that brings an order in is active and belongs to somebody whose signature counts for it: the first signer,
/// or one of the others whom the order needs.
///
/// A signature that the order does not need gives no such right. Everybody who gets hold of the text can put his own beside it.
fn carried_by_a_signer(
    state: &TeamState,
    (device, key): (DeviceId, SignerId),
    order: &Admitted,
    now: Stamp,
) -> Result<(), Refusal> {
    if state.device_key(device).map(SignerPublic::id) != Some(key) {
        // The signature was verified against another state of the log.
        return Err(Refusal::BadSignature);
    }
    let Who::Member { member, .. } = acting_device(state, &device, now)? else {
        return Err(Refusal::SignerUnknown);
    };
    let is_first = order.actor().member() == Some(member.id);
    if is_first || order.counted().contains(&member.id) {
        Ok(())
    } else {
        Err(Refusal::RoleMaySignNo {
            op: OpName::OrderCarry,
            role: Some(member.role),
        })
    }
}

/// How an order goes to the servers.
///
/// Implements planning/architecture.md section 5.9 (`order_carry`).
///
/// Caller: `IfSent::goes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goes {
    /// It is the next entry of the log.
    ByItself,
    /// Others have written into the log since it was signed. The device of somebody who signed it puts it into an entry of its
    /// own (`order_carry`).
    Carried,
}

/// What would happen if an order went to the servers now.
///
/// Implements planning/architecture.md section 5.9 (`order_carry`).
///
/// Caller: the device on which somebody signs an order beside others.
#[derive(Clone, Debug)]
pub struct IfSent {
    /// How it has to go.
    pub goes: Goes,
    /// What it does; [`Gives::Gives`] also when it waits. See [`Admitted::gives`].
    pub gives: Gives,
    /// The team with it. An order that waits stands there under its own hash.
    pub after: TeamState,
}

/// Whether an order can still go to the servers, and how. It looks at the log only, and not at who has signed the order.
///
/// # Errors
///
/// The log has gone on, and the order cannot be carried ([`Refusal::Chain`]), or it does not count any more, for example
/// [`Refusal::ChangedSince`].
///
/// Implements planning/architecture.md section 5.9 (`order_carry`).
///
/// Caller: [`if_sent`]; a device before it looks at the signatures of an order.
pub fn how_it_goes(state: &TeamState, order: &RawEntry, now: Stamp) -> Result<Goes, Refusal> {
    let settled = settled_to(state, now);
    let Err(why) = check_chain(&settled, &meta_of(order), now) else {
        return Ok(Goes::ByItself);
    };
    // One that cannot be carried goes in by itself or not at all.
    let Ok(carried) = CarriedOrder::read(&order.preimage) else {
        return Err(why);
    };
    let first = first_signer(&order.signer);
    let beside = order.cosigs.iter().map(|(by, _)| by);
    still_counts(&settled, &carried, first.iter().chain(beside), now)?;
    Ok(Goes::Carried)
}

/// Asks the rules about an order that is still with the people who sign it. `p` is the order itself, checked against `state`.
///
/// A device asks this before anybody sends something, and also when it belongs to nobody who has signed yet. Example: Anna's
/// order comes to Bob at noon, and since then a trainee was invited. His program says "1 of 2 people have signed" and shows the
/// order to him. If Carol, whom it is about, had been suspended meanwhile, it would say that.
///
/// The answer is a copy of the team and nothing that a server could put into its log.
///
/// # Errors
///
/// What the servers would say, for example [`Refusal::QuorumShort`] or [`Refusal::ChangedSince`].
///
/// Implements planning/architecture.md section 5.9 (`order_carry`).
///
/// Caller: `azul-storage-client` (`AdminOrder`).
pub fn if_sent(state: &TeamState, p: &Proposal, now: Stamp) -> Result<IfSent, Refusal> {
    let e = p.entry();
    let goes = how_it_goes(state, e, now)?;
    let mut after = settled_to(state, now).into_owned();
    let admitted = match goes {
        Goes::ByItself => admit(&after, p, now)?,
        Goes::Carried => {
            let full = Refusal::Chain(ChainRefusal::Full);
            let last = after.head().ok_or(Refusal::NotOfThisLog)?;
            let next = EntryMeta {
                seq: last.seq.next().ok_or(full)?,
                prev: last.hash,
                epoch: after.tip().epoch(),
                ..meta_of(e)
            };
            ordered(&after, p, next, now)?
        }
    };
    let gives = admitted.gives();
    if apply(&mut after, admitted).applied {
        Ok(IfSent { goes, gives, after })
    } else {
        Err(Refusal::Invalid(Invalid::StateDamaged(
            "an admitted entry did not apply",
        )))
    }
}

/// What the rules say about the order of an entry whose place in the log is right. `meta` is that place.
fn ordered(
    state: &TeamState,
    p: &Proposal,
    meta: EntryMeta,
    now: Stamp,
) -> Result<Admitted, Refusal> {
    let e = p.entry();
    let op = e.order_in_it().op;
    let gives = what_it_does(state, op);
    match gives {
        Gives::Gives => check_signed_time(e.at, now)?,
        Gives::Takes => {}
    }
    match state.life() {
        Life::Open => {}
        Life::Deleted { .. } => return Err(Refusal::AccountDeleted),
    }
    let who = resolve_signer(state, p, now)?;
    let c = Ctx {
        state,
        now,
        account: e.account,
        seq: meta.seq,
        op,
        names: e.names,
        cosigners: p.cosigners(),
        persons: p.persons(),
        who,
    };
    let counted = authorize(&c)?;
    if c.names.is_some() && c.op.names_about().is_none() {
        return Err(args("an order that names nobody has no names"));
    }
    seal_keys::can_be_sealed_to(c.op)?;
    let when = person::when(&c, &counted)?;
    match when {
        When::From(_) => check_signed_time(e.at, now)?,
        When::AtOnce => {}
    }
    let helpers = person::helpers(&c, &counted);
    let bars = orders::bars(&c);
    let admitted = Admitted::new(meta, now, c.actor(), counted, op.clone(), e.names_here());
    Ok(admitted
        .counting(when, gives, helpers, person::seen(&c))
        .barring(bars))
}

/// Whether an order whose wait is over is still allowed. Its signers are judged again, and by the rules of
/// today. It waited as long as it had to when it came; when the roles of today ask for a passkey or for a longer
/// wait, it does not count.
///
/// Example: an owner makes Carl an admin, without a passkey. Before the 24 hours are over the owner is
/// removed. Carl becomes no admin.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `settle`.
pub(crate) fn still_allowed(
    state: &TeamState,
    waiting: &Waiting,
) -> Result<Vec<MemberId>, Refusal> {
    let now = waiting.counts_from;
    // The passkeys were asked with the entry.
    let persons = BTreeSet::new();
    let again = |who| Ctx {
        state,
        now,
        account: state.account(),
        seq: waiting.place.seq,
        op: &waiting.order,
        names: waiting.names.as_ref().map(|names| names.hash),
        cosigners: &waiting.helpers,
        persons: &persons,
        who,
    };
    match &waiting.order {
        Op::DeviceRemove { .. } => orders::still_erases(state, waiting, again),
        Op::RecoverySet { member, number, .. } => {
            orders::set_is_still_allowed(state, waiting, member, *number)
        }
        Op::DeviceAdd { member, device, .. } => {
            let who = signer_again(state, waiting, now)?;
            orders::still_lets_in(&again(who), member, device)
        }
        Op::Genesis { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupMove { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberRekey { .. }
        | Op::GroupRekey { .. }
        | Op::PasskeysSet { .. }
        | Op::Stop { .. }
        | Op::AccountDelete
        | Op::OrderCarry { .. } => {
            let c = again(signer_again(state, waiting, now)?);
            let counted = authorize(&c)?;
            person::waited_long_enough(&c, waiting)?;
            Ok(counted)
        }
    }
}

/// The signer of an order that waited, as he stands now.
fn signer_again<'a>(
    state: &'a TeamState,
    waiting: &Waiting,
    now: Stamp,
) -> Result<Who<'a>, Refusal> {
    match &waiting.by {
        Actor::Device { device, .. } => acting_device(state, device, now),
        Actor::Recovery { member, way } => {
            let member = state.member(member).ok_or(Refusal::SignerUnknown)?;
            let is_open = member
                .recovery
                .as_ref()
                .is_some_and(|set| set.ways.contains_key(way));
            if member.state != MemberState::Active || !is_open {
                return Err(Refusal::SignerUnknown);
            }
            Ok(Who::Recovery { member, way: *way })
        }
        Actor::Delegate(key) => Ok(Who::Delegate(live_delegation(
            state,
            key,
            waiting.order.name(),
            now,
        )?)),
        Actor::Payments => Err(Refusal::SignerUnknown),
    }
}

/// The conditions of the op: the table's row and what no row can say. The members whose cosignature
/// counted.
fn authorize(c: &Ctx<'_>) -> Result<Vec<MemberId>, Refusal> {
    match c.op {
        Op::Genesis {
            device_keys,
            random,
            ..
        } => {
            if account_number(device_keys.signer(), random) != c.account {
                return Err(Refusal::NotItsNumber);
            }
            Ok(Vec::new())
        }
        Op::DeviceAdd {
            member,
            device,
            keys,
            ..
        } => orders::device_add(c, member, device, keys),
        Op::DeviceRemove { which, .. } => orders::device_remove(c, which),
        Op::MemberInvite {
            member,
            kind,
            role,
            groups,
            app,
            ..
        } => member_invite(c, member, *kind, *role, groups, app.is_some()),
        Op::MemberJoin {
            member,
            device,
            secret,
            ..
        } => check_join(
            c.state,
            &JoinArgs {
                member,
                device,
                secret,
            },
            &c.cosigning_devices().collect::<Vec<&DeviceId>>(),
            c.now,
        ),
        Op::MemberRole {
            member,
            role,
            admin_scope,
        } => member_role(c, member, *role, admin_scope.as_ref()),
        Op::MemberSuspend { member } => member_suspend(c, member),
        Op::MemberRemove { member } => member_remove(c, member),
        Op::MemberResume { member } => member_resume(c, member),
        Op::MemberManaged { member, managed } => member_managed(c, member, *managed),
        Op::GroupCreate { group, parent } => group_create(c, group, parent.as_ref()),
        Op::GroupMember {
            group,
            member,
            present,
        } => group_member(c, group, member, *present),
        Op::GroupMove { group, new_parent } => group_move(c, group, new_parent),
        Op::GroupKind { group, kind } => group_kind(c, group, *kind),
        Op::GroupRename { group } => group_rename(c, group),
        Op::Rename { who } => rename(c, who),
        Op::GroupState { group, state, ends } => group_state(c, group, *state, *ends),
        Op::GroupRole {
            group,
            member,
            role,
            ends,
        } => group_role(c, group, member, *role, *ends),
        Op::PolicySet { scope, patch } => policy_set(c, scope, patch),
        Op::EscrowSet { holders, .. } => escrow_set(c, holders),
        Op::AuditKeySet { .. } => {
            gate(c, row(OpName::AuditKeySet), None)?;
            require(c, row(OpName::AuditKeySet), QuorumFacts::default())
        }
        Op::AdminQuorumSet { quorum: wanted } => admin_quorum_set(c, wanted),
        Op::EscrowOpen { member, reason } => escrow_open(c, member, *reason),
        Op::Delegate { key, ops, expires } => delegate(c, key, ops, *expires),
        Op::Entitlement { version, .. } => entitlement(c, *version),
        Op::App { name, body } => app_op(c, name, body),
        Op::DeviceRefuse { device, key } => orders::device_refuse(c, device, key),
        Op::MemberRekey { member, keys } => orders::member_rekey(c, member, keys),
        Op::GroupRekey { group, keys } => group_rekey::group_rekey(c, group, keys),
        Op::PasskeysSet { member, passkeys } => orders::passkeys_set(c, member, passkeys),
        Op::RecoverySet {
            member,
            number,
            ways,
        } => orders::recovery_set(c, member, *number, ways),
        Op::Stop { entry } => orders::stop(c, entry),
        Op::AccountDelete => orders::account_delete(c),
        Op::OrderCarry { .. } => Err(Refusal::Invalid(Invalid::StateDamaged(
            "the order was not taken out of the entry that carries it",
        ))),
    }
}

/// `member_invite` | admin in scope; group_admin in scope [plan] | creates an Invited member with role
/// member or guest only [v0]; carries the hash of the invite secret and the pseudonymous member id the
/// inviter chose [v0] | none. A delegate key (the identity service) may create one when its delegation
/// names the op.
fn member_invite(
    c: &Ctx<'_>,
    member: &MemberId,
    kind: MemberKind,
    role: Role,
    groups: &BTreeSet<GroupId>,
    has_app: bool,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::MemberInvite), None)?;
    if !matches!(role, Role::Member | Role::Guest) {
        return Err(c.no_role());
    }
    if c.state.member(member).is_some() {
        return Err(Refusal::Invalid(Invalid::IdTaken));
    }
    if c.state.members().count() >= MAX_MEMBERS {
        return Err(limit("members"));
    }
    if (kind == MemberKind::App) != has_app {
        return Err(args(
            "an app principal has app columns and a person has none",
        ));
    }
    if groups.len() > MAX_GROUPS_PER_MEMBER {
        return Err(limit("groups of one member"));
    }
    for id in groups {
        c.group_known(id)?;
    }
    if let Gate::Role(grant) = &g {
        if grant.reach == Reach::InScope
            && (groups.is_empty() || !groups.iter().all(|id| reach_group(c, &g, id)))
        {
            return Err(c.out_of_scope());
        }
    }
    Ok(Vec::new())
}

/// `member_role` | owner: any role incl. owner/admin; admin: group_admin, helpdesk, member, guest for
/// subjects in scope whose role is below admin; group_admin: member, guest in scope [v0] | never the
/// signer's own role; at least one Active owner remains; group_admin and helpdesk need an `admin_scope`
/// group, others none | AdminChange when the old or new role is admin or owner.
fn member_role(
    c: &Ctx<'_>,
    member: &MemberId,
    new_role: Role,
    admin_scope: Option<&GroupId>,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::MemberRole), None)?;
    let subject = c.subject(member)?;
    if subject.state == MemberState::Removed {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if c.signer_member().map(|signer| signer.id) == Some(subject.id) {
        return Err(c.no_role());
    }
    if !reach_member(c, &g, member) {
        return Err(c.out_of_scope());
    }
    if !mutant!("teamlog_role_assign_unbounded") {
        let signer = c.signer_role().ok_or_else(|| c.no_role())?;
        if !role_touchable(signer, subject.role) || !role_assignable(signer, new_role) {
            return Err(c.no_role());
        }
    }
    not_too_new(c, subject)?;
    match (needs_scope(new_role), admin_scope) {
        (true, Some(scope)) => {
            c.group_known(scope)?;
            if !reach_group(c, &g, scope) {
                return Err(c.out_of_scope());
            }
        }
        (true, None) => return Err(args("a group admin or helpdesk member needs a scope group")),
        (false, Some(_)) => {
            return Err(args(
                "only a group admin or a helpdesk member has a scope group",
            ));
        }
        (false, None) => {}
    }
    if subject.role == Role::Owner
        && subject.state == MemberState::Active
        && new_role != Role::Owner
        && c.state.active_owner_count(Some(&subject.id)) == 0
        && !mutant!("teamlog_last_owner_check_off")
    {
        return Err(Refusal::LastOwner);
    }
    let facts = QuorumFacts {
        role_change_is_admin_class: is_admin_class(subject.role) || is_admin_class(new_role),
        ..QuorumFacts::default()
    };
    require(c, row(OpName::MemberRole), facts)
}

/// Whether the member is an Active owner and no other Active owner is left.
fn is_last_owner(c: &Ctx<'_>, subject: &Member) -> bool {
    subject.role == Role::Owner
        && subject.state == MemberState::Active
        && c.state.active_owner_count(Some(&subject.id)) == 0
        && !mutant!("teamlog_last_owner_check_off")
}

/// `member_suspend` | admin, group_admin, helpdesk in scope [plan 7.2 'open device requests and
/// suspend']; the identity service's delegate key if its delegation names it [plan 7.3] | never an owner
/// unless by another owner with quorum | AdminChange for an admin or owner subject.
fn member_suspend(c: &Ctx<'_>, member: &MemberId) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::MemberSuspend), None)?;
    let subject = c.subject(member)?;
    if subject.state != MemberState::Active {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if !reach_member(c, &g, member) {
        return Err(c.out_of_scope());
    }
    let own_owner = subject.role == Role::Owner
        && c.signer_member().map(|signer| signer.id) == Some(subject.id);
    if !may_touch(c, subject.role) || own_owner {
        return Err(c.no_role());
    }
    not_too_new(c, subject)?;
    if is_last_owner(c, subject) {
        return Err(Refusal::LastOwner);
    }
    let facts = QuorumFacts {
        subject_is_admin_class: is_admin_class(subject.role),
        ..QuorumFacts::default()
    };
    require(c, row(OpName::MemberSuspend), facts)
}

/// `member_resume` | admin; no group_admin, no helpdesk, no key of a service | somebody who is suspended, and for the
/// 16th time at most; an owner only by another owner | AdminChange for an admin or owner subject.
///
/// Whoever is new in his role may do it: he brings back what was there, and the one who comes back begins his first 7
/// days anew.
fn member_resume(c: &Ctx<'_>, member: &MemberId) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::MemberResume), None)?;
    let subject = c.subject(member)?;
    if subject.state != MemberState::Suspended {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if subject.away.len() >= MOST_AWAY {
        return Err(limit("times that one person was suspended and came back"));
    }
    if !may_touch(c, subject.role) {
        return Err(c.no_role());
    }
    let facts = QuorumFacts {
        subject_is_admin_class: is_admin_class(subject.role),
        ..QuorumFacts::default()
    };
    require(c, row(OpName::MemberResume), facts)
}

/// `member_remove` | admin, group_admin in scope (helpdesk never) [v0] | not the last owner |
/// AdminChange for an admin or owner subject.
fn member_remove(c: &Ctx<'_>, member: &MemberId) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::MemberRemove), None)?;
    let subject = c.subject(member)?;
    if subject.state == MemberState::Removed {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if !reach_member(c, &g, member) {
        return Err(c.out_of_scope());
    }
    if !may_touch(c, subject.role) {
        return Err(c.no_role());
    }
    not_too_new(c, subject)?;
    if is_last_owner(c, subject) {
        return Err(Refusal::LastOwner);
    }
    let facts = QuorumFacts {
        subject_is_admin_class: is_admin_class(subject.role),
        ..QuorumFacts::default()
    };
    require(c, row(OpName::MemberRemove), facts)
}

/// `member_managed` | admin in scope [plan] | private to managed needs the member's own device as
/// cosigner [v0]; managed to private needs the quorum [v0] | EscrowChange (managed to private). An app
/// is never managed.
fn member_managed(c: &Ctx<'_>, member: &MemberId, managed: bool) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::MemberManaged), None)?;
    let subject = c.subject(member)?;
    if subject.kind != MemberKind::Person {
        return Err(args("an app principal is never managed"));
    }
    if subject.state == MemberState::Removed {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if !may_touch(c, subject.role) {
        return Err(c.no_role());
    }
    if managed == subject.managed {
        return Ok(Vec::new());
    }
    if managed {
        // Private to managed: the member's own Active device confirms.
        let consented = c.cosigning_devices().any(|id| {
            c.state.device(id).is_some_and(|device| {
                device.member == subject.id && device.state.is_active_at(c.now)
            })
        });
        if subject.state != MemberState::Active || !consented {
            return Err(Refusal::ConsentMissing);
        }
        Ok(vec![subject.id])
    } else {
        let facts = QuorumFacts {
            managed_to_private: true,
            ..QuorumFacts::default()
        };
        require(c, row(OpName::MemberManaged), facts)
    }
}

/// `group_create` | admin; group_admin under a group of its subtree [plan 'admin or group admin in
/// scope'] | parent exists; the entry signs the hash of the name | none.
fn group_create(
    c: &Ctx<'_>,
    group: &GroupId,
    parent: Option<&GroupId>,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupCreate), None)?;
    if c.state.groups().contains(group) {
        return Err(Refusal::Invalid(Invalid::IdTaken));
    }
    if c.state.groups().len() >= MAX_GROUPS {
        return Err(limit("groups"));
    }
    match parent {
        Some(parent) => {
            c.group_known(parent)?;
            if !reach_group(c, &g, parent) {
                return Err(c.out_of_scope());
            }
            let depth = c.state.groups().depth_of(parent).ok_or(Refusal::Invalid(
                Invalid::StateDamaged("a damaged group tree"),
            ))?;
            if depth >= MAX_GROUP_DEPTH {
                return Err(limit("the depth of the group tree"));
            }
            // A group made here is a department until a `group_kind` entry says otherwise, so a team
            // may hold it for that moment; a project and the everyone group never hold a group.
            if matches!(
                c.state.groups().kind_of(parent),
                GroupKind::Project | GroupKind::Everyone
            ) {
                return Err(args("a project and the everyone group hold no group"));
            }
        }
        None => {
            // A group admin makes no top-level group: it would lie in nobody's subtree. Nor does an admin
            // of a group by its role in it.
            if matches!(&g, Gate::Role(grant) if grant.reach == Reach::InScope)
                || matches!(&g, Gate::ByGroupRole)
            {
                return Err(c.out_of_scope());
            }
        }
    }
    Ok(Vec::new())
}

/// Who may put a person who belongs to another part of the company into a group. It matters only when the
/// signer is no owner or admin of the whole account.
///
/// Implements planning/architecture.md section 7.2 (admin roles are scoped to a group subtree).
///
/// Caller: `group_member`, the tests. The owner may flip it: it is the one place that says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossDepartmentAdd {
    /// In every group, a group admin takes only people who are in no group yet or in its own part.
    Never,
    /// That rule for departments only: a team or a project takes any person.
    OnlyForDepartments,
    /// No rule: a group admin takes any person into the groups it administers.
    Free,
}

/// The rule that holds now. Change it here and nowhere else.
pub const CROSS_DEPARTMENT_ADD: CrossDepartmentAdd = CrossDepartmentAdd::OnlyForDepartments;

/// `group_member` | admin; group_admin for a group of its subtree; an admin or an owner of the group or
/// of one above it [plan] | the member exists and is not Removed; an archived group, the everyone group
/// and (for a guest) a team take no new member | none. A group admin takes into a department nobody who
/// belongs to another department (`CROSS_DEPARTMENT_ADD`).
fn group_member(
    c: &Ctx<'_>,
    group: &GroupId,
    member: &MemberId,
    present: bool,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupMember), None)?;
    c.group_known(group)?;
    let subject = c.subject(member)?;
    if present && subject.state == MemberState::Removed {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if !reach_group(c, &g, group) {
        return Err(c.out_of_scope());
    }
    if present {
        let facts = c.state.groups().facts_of(group);
        if facts.state == GroupState::Archived {
            return Err(args("an archived group takes no new member"));
        }
        match facts.kind {
            GroupKind::Everyone => {
                return Err(args("the everyone group has no direct members"));
            }
            GroupKind::Team if subject.role == Role::Guest => {
                return Err(args("a team takes no guests"));
            }
            GroupKind::Team | GroupKind::Department | GroupKind::Project => {}
        }
        let other_part_rule = match CROSS_DEPARTMENT_ADD {
            CrossDepartmentAdd::Never => true,
            CrossDepartmentAdd::OnlyForDepartments => facts.kind == GroupKind::Department,
            CrossDepartmentAdd::Free => false,
        };
        if other_part_rule && !reach_member_or_unassigned(c, &g, member) {
            return Err(c.out_of_scope());
        }
        let held = match c.state.groups().groups_of(member) {
            Some(set) => set.len(),
            None => 0,
        };
        if held >= MAX_GROUPS_PER_MEMBER {
            return Err(limit("groups of one member"));
        }
    }
    Ok(Vec::new())
}

/// `group_kind` | admin; group_admin for a group of its subtree; an admin or an owner of the group or of
/// one above it [plan] | the kind fits the parent and every child (`GroupKind::fits_in`); a team has no
/// guest as a member; a project with an end day keeps its kind, because the day would go with it and only
/// an owner may move the day; the everyone group is made by an owner or an admin only, is one per account,
/// on the top level, with no group in it, no direct member and no policy patch, and keeps its kind | none.
fn group_kind(c: &Ctx<'_>, group: &GroupId, kind: GroupKind) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupKind), None)?;
    let found = c.state.groups().get(group).ok_or(Refusal::SubjectUnknown)?;
    if !reach_group(c, &g, group) {
        return Err(c.out_of_scope());
    }
    let groups = c.state.groups();
    let held = groups.kind_of(group);
    if held == GroupKind::Everyone && kind != GroupKind::Everyone {
        return Err(args("the everyone group keeps its kind"));
    }
    if kind != held && groups.facts_of(group).end_to_show().is_some() {
        return Err(args("a project with an end day keeps its kind"));
    }
    if kind == GroupKind::Everyone {
        if !acts_account_wide(&g) {
            return Err(c.out_of_scope());
        }
        if found.parent.is_some() {
            return Err(args("the everyone group is a top-level group"));
        }
        if groups.children_of(group).next().is_some() {
            return Err(args("the everyone group holds no group"));
        }
        if groups.members_of(group).is_some_and(|set| !set.is_empty()) {
            return Err(args("the everyone group has no direct members"));
        }
        if c.state.group_patch(group).is_some() {
            return Err(args("the everyone group has no policy patch"));
        }
        let another = groups
            .facts_iter()
            .any(|(id, facts)| facts.kind == GroupKind::Everyone && id != group);
        if another {
            return Err(args("there is one everyone group in an account"));
        }
        return Ok(Vec::new());
    }
    if let Some(parent) = &found.parent {
        if !kind.fits_in(groups.kind_of(parent)) {
            return Err(args("a group of this kind does not fit in its parent"));
        }
    }
    if groups
        .children_of(group)
        .any(|child| !groups.kind_of(child).fits_in(kind))
    {
        return Err(args("a group below does not fit in a group of this kind"));
    }
    if kind == GroupKind::Team {
        let guest_inside = groups.members_of(group).is_some_and(|set| {
            set.iter()
                .any(|id| c.state.member(id).is_some_and(|m| m.role == Role::Guest))
        });
        if guest_inside {
            return Err(args("a team takes no guests"));
        }
    }
    Ok(Vec::new())
}

/// `group_rename` | admin; group_admin for a group of its subtree; an admin or an owner of the group or of
/// one above it [plan] | the entry signs the hash of a new name; the everyone group is
/// never renamed | none.
fn group_rename(c: &Ctx<'_>, group: &GroupId) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupRename), None)?;
    c.group_known(group)?;
    if !reach_group(c, &g, group) {
        return Err(c.out_of_scope());
    }
    if c.state.groups().kind_of(group) == GroupKind::Everyone {
        return Err(args("the everyone group is never renamed"));
    }
    signs_a_new_name(c)?;
    Ok(Vec::new())
}

/// An order that changes a name and has none beside it would leave the old one there, and everybody would think that it is new.
fn signs_a_new_name(c: &Ctx<'_>) -> Result<(), Refusal> {
    if c.names.is_none_or(|name| name == names_hash(&[])) {
        Err(args("a rename signs a new name"))
    } else {
        Ok(())
    }
}

/// `rename` | a member: whoever may change his role, so an owner or admin, or a group admin for somebody of his subtree, and
/// for himself only an owner; the device of a person: that person; the device of an app: as for a member | the entry signs the
/// hash of a new name | none.
///
/// Example: an admin who names the devices of others could call his own phone "Anna's phone" and hers "old, please lock".
fn rename(c: &Ctx<'_>, who: &NameOf) -> Result<Vec<MemberId>, Refusal> {
    match who {
        NameOf::Member { member } => may_name(c, member)?,
        NameOf::Device { device } => {
            let found = c.state.device(device).ok_or(Refusal::SubjectUnknown)?;
            if found.state == DeviceState::Revoked {
                return Err(Refusal::Invalid(Invalid::DeviceRevoked));
            }
            match c.subject(&found.member)?.kind {
                MemberKind::App => may_name(c, &found.member)?,
                MemberKind::Person => match gate(c, row(OpName::Rename), Some(&found.member))? {
                    Gate::Own => {}
                    Gate::Role(_) | Gate::ByGroupRole | Gate::Delegate => return Err(c.no_role()),
                },
            }
        }
    }
    signs_a_new_name(c)?;
    Ok(Vec::new())
}

/// Whether the signer may say what this member is called.
fn may_name(c: &Ctx<'_>, member: &MemberId) -> Result<(), Refusal> {
    let g = gate(c, row(OpName::Rename), None)?;
    let subject = c.subject(member)?;
    if subject.state == MemberState::Removed {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if !reach_member(c, &g, member) {
        return Err(c.out_of_scope());
    }
    let signer = c.signer_role().ok_or_else(|| c.no_role())?;
    if !role_touchable(signer, subject.role) {
        return Err(c.no_role());
    }
    not_too_new(c, subject)
}

/// `group_state` | admin; group_admin for a group of its subtree; an owner of the group or of one above it
/// [plan] | the everyone group is never archived; only a project has an end, and a new one lies after the
/// stamp of the entry. The day that is there already may stand in the entry again, also when it has passed:
/// a project that is over can be archived without giving everybody the access back | none.
fn group_state(
    c: &Ctx<'_>,
    group: &GroupId,
    state: GroupState,
    ends: Option<Stamp>,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupState), None)?;
    c.group_known(group)?;
    if !reach_group(c, &g, group) {
        return Err(c.out_of_scope());
    }
    if !owner_level(c, &g, group) {
        return Err(c.no_role());
    }
    let facts = c.state.groups().facts_of(group);
    if facts.kind == GroupKind::Everyone && state == GroupState::Archived {
        return Err(args("the everyone group is never archived"));
    }
    if let Some(end) = ends {
        if facts.kind != GroupKind::Project {
            return Err(args("only a project has an end"));
        }
        if end <= c.now && facts.end_to_show() != Some(end) {
            return Err(args("the end of a project lies after the entry"));
        }
    }
    Ok(Vec::new())
}

/// `group_role` | admin; group_admin for a group of its subtree; an admin or an owner of the group or of
/// one above it, and an owner of it to touch an admin or an owner or to make one [plan 4.3] | the member
/// is a direct member of the group and not Removed; an app and a guest are no admin or owner; the end of
/// the membership lies after the stamp of the entry | none.
fn group_role(
    c: &Ctx<'_>,
    group: &GroupId,
    member: &MemberId,
    role: GroupRole,
    ends: Option<Stamp>,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupRole), None)?;
    c.group_known(group)?;
    let subject = c.subject(member)?;
    if subject.state == MemberState::Removed {
        return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
    }
    if !reach_group(c, &g, group) {
        return Err(c.out_of_scope());
    }
    let groups = c.state.groups();
    if !groups
        .members_of(group)
        .is_some_and(|set| set.contains(member))
    {
        return Err(Refusal::SubjectUnknown);
    }
    if role.administers() && (subject.kind != MemberKind::Person || subject.role == Role::Guest) {
        return Err(args("an app and a guest are no admin of a group"));
    }
    if let Some(end) = ends {
        if end <= c.now {
            return Err(args("the end of a membership lies after the entry"));
        }
    }
    let touches_power = role.administers() || groups.member_facts(group, member).role.administers();
    if touches_power && !owner_level(c, &g, group) {
        return Err(c.no_role());
    }
    Ok(Vec::new())
}

/// The patches of the groups of a path, from the top down.
fn patches_of<'a>(c: &Ctx<'a>, path: &[GroupId]) -> Vec<&'a PolicyPatch> {
    path.iter()
        .filter_map(|id| c.state.group_patch(id))
        .collect()
}

/// The fields that get looser for the first group of the subtree of `group` whose effective policy
/// would be looser if `group` were moved under `new_parent`: for each group of the subtree, the policy
/// it has now (`effective`: the account's policy under the patches of its path, each clamped to the
/// level above) against the policy it would have on the path of the new parent followed by the rest of
/// its own path (`azlin_policy::check_tightens`: the new one must be at least as tight as the old one).
/// `None` when no group of the subtree gets looser. A move changes what a group inherits without a
/// `policy_set`, so it is the one other op by which a policy can be loosened (X-DELTA-W1S47A-2).
///
/// Implements planning/architecture.md section 7.2 ("subgroups inherit and may tighten, never
/// loosen") and section 5.10 ("groups inherit and may only tighten").
fn move_loosens(
    c: &Ctx<'_>,
    group: &GroupId,
    new_parent: &GroupId,
) -> Result<Option<Vec<Loosened>>, Refusal> {
    let damaged = || Refusal::Invalid(Invalid::StateDamaged("a damaged group tree"));
    let groups = c.state.groups();
    let above = groups.path_from_top(new_parent).ok_or_else(damaged)?;
    for member in groups.subtree(group) {
        let old_path = groups.path_from_top(&member).ok_or_else(damaged)?;
        let at = old_path
            .iter()
            .position(|id| id == group)
            .ok_or_else(damaged)?;
        let below = old_path.get(at..).ok_or_else(damaged)?;
        let new_path: Vec<GroupId> = above.iter().chain(below.iter()).copied().collect();
        let before = effective(c.state.policy(), &patches_of(c, &old_path));
        let after = effective(c.state.policy(), &patches_of(c, &new_path));
        if let Err(fields) = check_tightens(&before, &after) {
            return Ok(Some(fields));
        }
    }
    Ok(None)
}

/// `group_move` | admin; group_admin with scope over BOTH the group and the new parent [v0] | no cycle;
/// the root group never moves; no group of the moved subtree may get a looser effective policy, except by
/// an owner or an admin [D-W1S17C3, X-DELTA-W1S47A-2: a move changes what a group inherits, and "subgroups
/// inherit and may tighten, never loosen"] | PolicyChange (a loosening move only).
fn group_move(
    c: &Ctx<'_>,
    group: &GroupId,
    new_parent: &GroupId,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupMove), None)?;
    let found = c.state.groups().get(group).ok_or(Refusal::SubjectUnknown)?;
    c.group_known(new_parent)?;
    if !reach_group(c, &g, group) || !reach_group(c, &g, new_parent) {
        return Err(c.out_of_scope());
    }
    if found.parent.is_none() {
        return Err(Refusal::Invalid(Invalid::RootGroup));
    }
    if !c
        .state
        .groups()
        .kind_of(group)
        .fits_in(c.state.groups().kind_of(new_parent))
    {
        return Err(args("a group of this kind does not fit in the new parent"));
    }
    if c.state.groups().is_in_subtree(new_parent, group)
        && !mutant!("teamlog_group_cycle_check_off")
    {
        return Err(Refusal::GroupCycle);
    }
    let below = c.state.groups().height_below(group);
    let above = c.state.groups().depth_of(new_parent);
    match (above, below) {
        (Some(above), Some(below)) => {
            if above.saturating_add(1).saturating_add(below) > MAX_GROUP_DEPTH {
                return Err(limit("the depth of the group tree"));
            }
        }
        _ => {
            return Err(Refusal::Invalid(Invalid::StateDamaged(
                "a damaged group tree",
            )))
        }
    }
    // A move that would loosen the effective policy of a group of the subtree is for an owner or an admin
    // with the quorum of a policy change: a group admin only tightens.
    let loosens = move_loosens(c, group, new_parent)?;
    let facts = QuorumFacts {
        move_loosens_policy: loosens.is_some(),
        ..QuorumFacts::default()
    };
    if let Some(fields) = loosens {
        if !matches!(&g, Gate::Role(grant) if grant.reach == Reach::Account) {
            return Err(Refusal::PolicyForbids(PolicyReason::Loosens(fields)));
        }
    }
    require(c, row(OpName::GroupMove), facts)
}

/// `policy_set` | admin; group_admin for a group of its subtree [plan 'policies in its scope'] | a
/// group's policy must tighten (`azlin_policy::check_tightens`); the account's may change anything;
/// bumps `policy_epoch` | PolicyChange.
///
/// One question is the caller's, here and at `genesis`: whether the program that asks fits a new `min_client` itself
/// (`azlin_policy::min_client_fits`). The log does not know the version of a program. A server that does not ask lets
/// a program shut out every program, also the one that would take the rule back.
fn policy_set(
    c: &Ctx<'_>,
    scope: &PolicyScope,
    patch: &PolicyPatch,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::PolicySet), None)?;
    match scope {
        PolicyScope::Account => {
            // Only owner and admin change the account's own policy.
            if matches!(&g, Gate::Role(grant) if grant.reach == Reach::InScope)
                || matches!(&g, Gate::ByGroupRole)
            {
                return Err(c.no_role());
            }
            let after = apply_patch(c.state.policy(), patch);
            if next_epoch(c.state.policy_epoch(), c.state.policy(), &after).is_err() {
                return Err(Refusal::PolicyForbids(PolicyReason::EpochExhausted));
            }
        }
        PolicyScope::Group(group) => {
            c.group_known(group)?;
            if !reach_group(c, &g, group) {
                return Err(c.out_of_scope());
            }
            if c.state.groups().kind_of(group) == GroupKind::Everyone {
                return Err(args("the everyone group has no policy patch"));
            }
            let damaged = || Refusal::Invalid(Invalid::StateDamaged("a damaged group tree"));
            let inherited = c.state.inherited_policy_of(group).ok_or_else(damaged)?;
            let child = apply_patch(&inherited, patch);
            if let Err(fields) = check_tightens(&inherited, &child) {
                if !mutant!("teamlog_policy_loosen_allowed") {
                    return Err(Refusal::PolicyForbids(PolicyReason::Loosens(fields)));
                }
            }
            let before = c.state.effective_policy_of(group).ok_or_else(damaged)?;
            let after = c
                .state
                .effective_with_patch(group, patch)
                .ok_or_else(damaged)?;
            if next_epoch(c.state.policy_epoch(), &before, &after).is_err() {
                return Err(Refusal::PolicyForbids(PolicyReason::EpochExhausted));
            }
        }
    }
    require(c, row(OpName::PolicySet), QuorumFacts::default())
}

/// `escrow_set` | admin [plan] | sets `escrow_pub` and the holder set | EscrowChange. Every holder is a
/// person who is a member.
fn escrow_set(c: &Ctx<'_>, holders: &BTreeSet<MemberId>) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::EscrowSet), None)?;
    if holders.len() > MAX_ESCROW_HOLDERS {
        return Err(limit("escrow holders"));
    }
    for id in holders {
        let holder = c.subject(id)?;
        if holder.kind != MemberKind::Person {
            return Err(args("an escrow holder is a person"));
        }
        if holder.state == MemberState::Removed {
            return Err(Refusal::Invalid(Invalid::WrongMemberState(holder.state)));
        }
    }
    require(c, row(OpName::EscrowSet), QuorumFacts::default())
}

/// `admin_quorum_set` | admin [plan] | lowering needs the CURRENT quorum | PolicyChange. (Every change
/// needs the current quorum, the policy of the state the entry is checked against.)
fn admin_quorum_set(
    c: &Ctx<'_>,
    wanted: &azlin_policy::AdminQuorum,
) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::AdminQuorumSet), None)?;
    let mut after = c.state.policy().clone();
    after.admin_quorum = *wanted;
    if next_epoch(c.state.policy_epoch(), c.state.policy(), &after).is_err() {
        return Err(Refusal::PolicyForbids(PolicyReason::EpochExhausted));
    }
    require(c, row(OpName::AdminQuorumSet), QuorumFacts::default())
}

/// `escrow_open` | quorum of admins [plan 7.5: two different admins, hardware-bound keys, each with a
/// passkey assertion with user verification] | a `reason`; the subject is managed; records `ready_at` =
/// stamp + `escrow_open_wait` for an Active subject, none for one already offboarded [plan] | EscrowOpen.
fn escrow_open(
    c: &Ctx<'_>,
    member: &MemberId,
    _reason: EscrowReason,
) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::EscrowOpen), None)?;
    let subject = c.subject(member)?;
    if subject.kind != MemberKind::Person {
        return Err(args("an app principal has no escrow"));
    }
    if !subject.managed {
        return Err(Refusal::PolicyForbids(PolicyReason::NotManaged));
    }
    match subject.state {
        MemberState::Active | MemberState::Suspended => {
            let wait = c.state.policy_for(member, c.now).escrow_open_wait;
            if c.now.checked_add(wait).is_none() {
                return Err(limit("the wait runs past the end of time"));
            }
        }
        MemberState::Removed => {}
        MemberState::Invited | MemberState::Pending => {
            return Err(Refusal::Invalid(Invalid::WrongMemberState(subject.state)));
        }
    }
    // An opening whose wait is over is asked again, and then its own row is among them.
    let others = c
        .state
        .pending_escrow_opens()
        .filter(|open| open.seq != c.seq);
    if others.count() >= MAX_PENDING_ESCROW_OPENS {
        return Err(limit("escrow openings that wait"));
    }
    require(c, row(OpName::EscrowOpen), QuorumFacts::default())
}

/// `delegate` | admin [plan] | names a key and the exact ops, from the delegable set [v0]; never a role,
/// grant, key wrap or another delegation [plan 7.3]; an empty op set revokes | AdminChange.
fn delegate(
    c: &Ctx<'_>,
    key: &SignerPublic,
    ops: &BTreeSet<OpName>,
    expires: Option<Stamp>,
) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::Delegate), None)?;
    for op in ops {
        if !is_delegable(*op) {
            return Err(Refusal::DelegationDoesNotCover { op: *op });
        }
    }
    if ops.is_empty() {
        if c.state.delegation(&key.id()).is_none() {
            return Err(Refusal::SubjectUnknown);
        }
    } else {
        if let Some(end) = expires {
            if end <= c.now {
                return Err(args("the expiry of a delegation is already over"));
            }
        }
        if c.state.delegation(&key.id()).is_none()
            && c.state.delegations().count() >= MAX_DELEGATIONS
        {
            return Err(limit("delegations"));
        }
    }
    require(c, row(OpName::Delegate), QuorumFacts::default())
}

/// `entitlement` | the payments key, not a device [plan 'replayed from the payments service's
/// submission'] | verified against the trusted payments key; can neither add a member nor change a role
/// [plan] | none. The version must be above the one held (the higher wins).
fn entitlement(c: &Ctx<'_>, version: EntitlementVersion) -> Result<Vec<MemberId>, Refusal> {
    if !matches!(c.who, Who::Payments) {
        // A device, a delegate key: the row names no role, so this is always the refusal.
        gate(c, row(OpName::Entitlement), None)?;
        return Err(c.no_role());
    }
    if let Some(held) = c.state.entitlement() {
        if version <= held.version {
            return Err(Refusal::PolicyForbids(PolicyReason::EntitlementNotNewer));
        }
    }
    Ok(Vec::new())
}

/// `app:<name>/...` | an Active device of an Active person; or an app principal whose `scopes` name
/// `app:<name>` [v0] | stored and served, never interpreted [plan]; size cap | none. A guest signs no app
/// op.
fn app_op(c: &Ctx<'_>, name: &AppName, body: &[u8]) -> Result<Vec<MemberId>, Refusal> {
    gate(c, row(OpName::App), None)?;
    if let Some(signer) = c.signer_member() {
        if signer.kind == MemberKind::App
            && !signer
                .app
                .as_ref()
                .is_some_and(|spec| spec.scopes.contains(name))
        {
            return Err(c.out_of_scope());
        }
    }
    if ByteCount::of_len(body.len()) > APP_BODY_MAX {
        return Err(limit("the body of an app op"));
    }
    Ok(Vec::new())
}
