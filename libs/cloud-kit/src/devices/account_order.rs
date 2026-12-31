//! The orders about an account that go one way to the servers, whoever has to say yes to them: one person, a person with a passkey, or two
//! people. And what a signed order says, in the form in which a window shows it.
//!
//! *Example.* Anna, an owner, wants links to end after 30 days at the latest. Her program makes [`AccountOrder::Rules`] of it.
//!
//! 1. When she is the only administrator, [`ThisDevice::orders`](super::ThisDevice::orders) sends it, and her passkey makes it count at once.
//! 2. When two people have to sign, the same order goes to Bob as a text. His program reads the signed bytes and shows him what they say
//!    ([`About`]), before he signs.
//!
//! So a button makes an [`AccountOrder`], and nothing that a person says yes to is taken from it: that comes from the signed entry alone.
//!
//! Most orders about a group are not here. They count at once, need nobody else, and bring a key along.

use std::collections::BTreeSet;

use azlin_client::{
    enroll::{
        delegate, delete_account, end_delegation, make_private, move_group, open_escrow,
        remove_member, resume_member, set_admin_quorum, set_audit_key, set_escrow, set_role,
        set_rules, suspend_member, take_out_for, AdminOrder, GivenRole, Passkey, Theirs, ToSend,
        Until, Vouched, WithKey,
    },
    signed_in::{SharedAs, SharedWith, TeamLog},
};
use azlin_policy::{AdminQuorum, PolicyPatch};
use azlin_regbase::{PasskeyId, SealPublic, SignerPublic};
use azlin_seams::{DeviceId, GroupId, MemberId, OsEntropy, SpaceId, Stamp};
use azlin_spaces::{GrantRole, SpaceOp};
use azlin_teamlog::{EscrowReason, Op, OpName, PolicyScope, Role, Which, Wipe};
use azlin_wire::verbs::TeamChange;

use super::{change::Sends, fault::Fault, this_device::ThisDevice};

/// An order about the account that can need somebody else, or a passkey.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountOrder {
    RemovePerson(MemberId),
    SuspendPerson(MemberId),
    /// Somebody who was suspended goes on with everything that he had.
    ResumePerson(MemberId),
    Role {
        member: MemberId,
        role: GivenRole,
    },
    /// Another computer of this person comes in. She has compared the six words.
    LetIn(Vouched),
    /// A new computer of somebody else comes in, because none of hers is left. The two have met and compared the six words.
    LetInFor {
        member: MemberId,
        code: Vouched,
    },
    /// Computers of somebody else go. They are out at once. When their files are to be deleted, only that waits: a time in
    /// [`Needs::Time`](super::Needs::Time) or [`Decided::Waits`](super::Decided::Waits) is the one of the files.
    TakeOutFor {
        whom: Theirs,
        wipe: Wipe,
    },
    /// The company gives up that it can open the files of this person. What it could open until then it still can.
    MakePrivate(MemberId),
    AddPasskey(Passkey),
    TakePasskeyOut(PasskeyId),
    /// Rules of the account or of a group. Only those that `patch` names get another value.
    Rules {
        scope: PolicyScope,
        patch: PolicyPatch,
    },
    /// So many people sign an order that needs more than one.
    PeopleWhoSign(AdminQuorum),
    /// The company gets a key that opens the files of its people. The holders have the parts of the secret half already.
    RecoveryKey {
        key: SealPublic,
        holders: BTreeSet<MemberId>,
    },
    /// The recovery key is used for the files of this person.
    OpenFilesOf {
        member: MemberId,
        reason: EscrowReason,
    },
    /// Whoever has the secret half of this key reads what has happened in the account.
    EventsKey(SealPublic),
    /// A program gives some orders by itself. Example: the one of the personnel office suspends people.
    LetProgram {
        key: SignerPublic,
        gives: BTreeSet<OpName>,
        until: Until,
    },
    EndProgram(SignerPublic),
    MoveGroup {
        group: GroupId,
        to: GroupId,
    },
    /// The account goes with everything in it, two weeks later.
    DeleteAccount,
}

/// What a signed entry says, for the line beside the question and for the second person who signs.
///
/// It is read out of the entry and not out of what the button wanted. So the person confirms what the servers will do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum About {
    RemovesPerson(MemberId),
    SuspendsPerson(MemberId),
    ResumesPerson(MemberId),
    Role {
        member: MemberId,
        role: Role,
        /// The group for whose people an admin of a group or a helpdesk is there.
        of: Option<GroupId>,
    },
    LetsIn {
        device: DeviceId,
        of: MemberId,
    },
    /// Devices are out at once. What happens to the files on them can wait for a day.
    TakesOut {
        which: Which,
        wipe: Wipe,
    },
    /// The company can open the files of this person from now on, or it no longer can.
    FilesOf {
        member: MemberId,
        opens: CompanyOpens,
    },
    /// The passkeys of a person. `after` is how many she has then.
    Passkeys {
        of: MemberId,
        after: usize,
    },
    Rules {
        scope: PolicyScope,
        /// Every rule that gets another value. The window shows each of them on a line of its own.
        patch: PolicyPatch,
    },
    PeopleWhoSign(AdminQuorum),
    RecoveryKey {
        key: SealPublic,
        holders: BTreeSet<MemberId>,
    },
    OpensFilesOf {
        member: MemberId,
        reason: EscrowReason,
    },
    EventsKey(SealPublic),
    Program {
        key: SignerPublic,
        may: ProgramMay,
    },
    MovesGroup {
        group: GroupId,
        to: GroupId,
    },
    DeletesAccount,
    Shares {
        space: SpaceId,
        with: SharedWith,
        role: SharedAs,
    },
}

/// Whether the recovery key of the company opens the files of somebody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompanyOpens {
    /// Every key that she gets from now on is sealed to it too.
    Yes,
    /// None of the keys that she gets from now on is.
    NotFromNowOn,
}

/// What the key of a program may do after an order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProgramMay {
    Nothing,
    Give {
        orders: BTreeSet<OpName>,
        /// `None`: until somebody takes it away.
        until: Option<Stamp>,
    },
}

impl AccountOrder {
    /// Signs it on this computer, behind the log as it was just read.
    pub(super) fn signs(
        &self,
        device: &ThisDevice,
        inside: &WithKey<'_>,
        team: &TeamLog,
    ) -> Result<AdminOrder, Fault> {
        let ent = &mut OsEntropy;
        Ok(match self {
            AccountOrder::RemovePerson(member) => remove_member(member, inside, ent)?,
            AccountOrder::SuspendPerson(member) => suspend_member(member, inside, ent)?,
            AccountOrder::ResumePerson(member) => resume_member(member, inside, ent)?,
            AccountOrder::Role { member, role } => set_role(member, *role, inside, ent)?,
            AccountOrder::LetIn(code) => code.order(inside, &device.note(team)?, ent)?,
            AccountOrder::LetInFor { member, code } => code.let_in_for(member, inside, ent)?,
            AccountOrder::TakeOutFor { whom, wipe } => take_out_for(*whom, *wipe, inside, ent)?,
            AccountOrder::MakePrivate(member) => make_private(member, inside, ent)?,
            AccountOrder::AddPasskey(new) => new.add(inside, ent)?,
            AccountOrder::TakePasskeyOut(id) => Passkey::take_out(id, inside, ent)?,
            AccountOrder::Rules { scope, patch } => {
                set_rules(inside, *scope, patch.clone(), device.version(), ent)?
            }
            AccountOrder::PeopleWhoSign(people) => set_admin_quorum(inside, *people, ent)?,
            AccountOrder::RecoveryKey { key, holders } => {
                set_escrow(inside, key.clone(), holders.clone(), ent)?
            }
            AccountOrder::OpenFilesOf { member, reason } => {
                open_escrow(inside, *member, *reason, ent)?
            }
            AccountOrder::EventsKey(key) => set_audit_key(inside, key.clone(), ent)?,
            AccountOrder::LetProgram { key, gives, until } => {
                delegate(inside, key.clone(), gives.clone(), *until, ent)?
            }
            AccountOrder::EndProgram(key) => end_delegation(inside, key.clone(), ent)?,
            AccountOrder::MoveGroup { group, to } => move_group(inside, *group, *to, ent)?,
            AccountOrder::DeleteAccount => delete_account(inside, ent)?,
        })
    }

    /// The change for the servers. A new computer of this person that counts at once gets her key with it. `None`: the order is in the log already.
    pub(super) fn change(
        &self,
        order: &AdminOrder,
        inside: &WithKey<'_>,
    ) -> Result<Option<TeamChange>, Fault> {
        let to_send = match self {
            AccountOrder::LetIn(_) => order.to_send_with_her_key(inside, &mut OsEntropy),
            // The key of somebody else is not here. The new computer of hers makes the next one.
            AccountOrder::LetInFor { .. }
            | AccountOrder::RemovePerson(_)
            | AccountOrder::SuspendPerson(_)
            | AccountOrder::ResumePerson(_)
            | AccountOrder::Role { .. }
            | AccountOrder::TakeOutFor { .. }
            | AccountOrder::MakePrivate(_)
            | AccountOrder::AddPasskey(_)
            | AccountOrder::TakePasskeyOut(_)
            | AccountOrder::Rules { .. }
            | AccountOrder::PeopleWhoSign(_)
            | AccountOrder::RecoveryKey { .. }
            | AccountOrder::OpenFilesOf { .. }
            | AccountOrder::EventsKey(_)
            | AccountOrder::LetProgram { .. }
            | AccountOrder::EndProgram(_)
            | AccountOrder::MoveGroup { .. }
            | AccountOrder::DeleteAccount => order.to_send(inside, &mut OsEntropy),
        };
        Ok(match to_send? {
            ToSend::Change(change) => Some(change),
            ToSend::InTheLog { .. } => None,
        })
    }

    /// Which question carries it. The servers take one that locks devices out also when they are busy.
    pub(super) const fn sends(&self) -> Sends {
        match self {
            AccountOrder::TakeOutFor { .. } => Sends::Away,
            AccountOrder::RemovePerson(_)
            | AccountOrder::SuspendPerson(_)
            | AccountOrder::ResumePerson(_)
            | AccountOrder::Role { .. }
            | AccountOrder::LetIn(_)
            | AccountOrder::LetInFor { .. }
            | AccountOrder::MakePrivate(_)
            | AccountOrder::AddPasskey(_)
            | AccountOrder::TakePasskeyOut(_)
            | AccountOrder::Rules { .. }
            | AccountOrder::PeopleWhoSign(_)
            | AccountOrder::RecoveryKey { .. }
            | AccountOrder::OpenFilesOf { .. }
            | AccountOrder::EventsKey(_)
            | AccountOrder::LetProgram { .. }
            | AccountOrder::EndProgram(_)
            | AccountOrder::MoveGroup { .. }
            | AccountOrder::DeleteAccount => Sends::New,
        }
    }
}

impl About {
    /// What this entry does. `None`: no [`AccountOrder`] makes such an entry. A program that gets one from somebody else does not sign it, for it
    /// could not say to what the person says yes.
    pub(super) fn of(op: &Op) -> Option<About> {
        Some(match op {
            Op::MemberRemove { member } => About::RemovesPerson(*member),
            Op::MemberSuspend { member } => About::SuspendsPerson(*member),
            Op::MemberResume { member } => About::ResumesPerson(*member),
            Op::MemberRole {
                member,
                role,
                admin_scope,
            } => About::Role {
                member: *member,
                role: *role,
                of: *admin_scope,
            },
            Op::DeviceAdd { member, device, .. } => About::LetsIn {
                device: *device,
                of: *member,
            },
            Op::DeviceRemove { which, wipe } => About::TakesOut {
                which: *which,
                wipe: *wipe,
            },
            Op::MemberManaged { member, managed } => About::FilesOf {
                member: *member,
                opens: match managed {
                    true => CompanyOpens::Yes,
                    false => CompanyOpens::NotFromNowOn,
                },
            },
            Op::PasskeysSet { member, passkeys } => About::Passkeys {
                of: *member,
                after: passkeys.len(),
            },
            Op::PolicySet { scope, patch } => About::Rules {
                scope: *scope,
                patch: patch.clone(),
            },
            Op::AdminQuorumSet { quorum } => About::PeopleWhoSign(*quorum),
            Op::EscrowSet {
                escrow_pub,
                holders,
            } => About::RecoveryKey {
                key: escrow_pub.clone(),
                holders: holders.clone(),
            },
            Op::EscrowOpen { member, reason } => About::OpensFilesOf {
                member: *member,
                reason: *reason,
            },
            Op::AuditKeySet { audit_pub } => About::EventsKey(audit_pub.clone()),
            Op::Delegate { key, ops, expires } => About::Program {
                key: key.clone(),
                // In the log the empty set ends the right of the key.
                may: match ops.is_empty() {
                    true => ProgramMay::Nothing,
                    false => ProgramMay::Give {
                        orders: ops.clone(),
                        until: *expires,
                    },
                },
            },
            Op::GroupMove { group, new_parent } => About::MovesGroup {
                group: *group,
                to: *new_parent,
            },
            Op::AccountDelete => About::DeletesAccount,
            Op::Genesis { .. }
            | Op::MemberInvite { .. }
            | Op::MemberJoin { .. }
            | Op::GroupCreate { .. }
            | Op::GroupMember { .. }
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
            | Op::RecoverySet { .. }
            | Op::Stop { .. }
            | Op::OrderCarry { .. } => return None,
        })
    }

    pub(super) fn of_space(space: SpaceId, op: &SpaceOp) -> Option<About> {
        let SpaceOp::Grant { to, role, .. } = op else {
            return None;
        };
        let role = match role {
            GrantRole::Manager => SharedAs::Manager,
            GrantRole::Editor => SharedAs::Editor,
            GrantRole::Viewer => SharedAs::Viewer,
            GrantRole::Uploader { .. } => return None,
        };
        let with = SharedWith::of(to.grantee())?;
        Some(About::Shares { space, with, role })
    }
}

#[cfg(test)]
#[path = "account_order_test.rs"]
mod account_order_test;
