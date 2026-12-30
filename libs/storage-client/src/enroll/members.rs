//! What an owner or an administrator decides about somebody else in the account: his role, and whether he stays.
//!
//! *Example.* Bob leaves the company. An administrator takes him out ([`remove_member`]). His devices are out with the same entry,
//! and the groups and spaces that he was in need new keys, which the devices of the others make
//! ([`keep_groups`](crate::new_keys::keep_groups), [`keep_space`](crate::new_keys::keep_space)). His shared files stay where they
//! are, because they belong to the spaces and not to him.
//!
//! Who may decide what, and from when on it counts, is decided in `azlin_teamlog::admit`. In short:
//!
//! - About somebody who is neither an owner nor an administrator it counts at once.
//! - Making somebody an owner or an administrator, and everything about an administrator, counts at once with a passkey, and a day
//!   later without one.
//! - Taking something away from an owner needs a passkey and waits for two days: he can say no ([`stop()`](super::stop())).
//! - Nobody changes his own role, and the last owner stays one.
//!
//! In a company it can take two people. So each of these gives an [`AdminOrder`], and [`AdminOrder::needs`] says what is missing.

use azlin_seams::{Entropy, GroupId, MemberId};
use azlin_teamlog::{Op, Role};

use super::{
    entry::{Inside, NoEntry},
    rules::AdminOrder,
};

/// The role that somebody gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenRole {
    /// Everything, also what concerns the other owners and the payment.
    Owner,
    /// Everybody and everything but the owners.
    Admin,
    /// The people of this group and of the groups in it.
    GroupAdmin {
        of: GroupId,
    },
    /// Suspends people of this group and lets their devices in together with others. Nothing alone.
    Helpdesk {
        of: GroupId,
    },
    Member,
    /// Sees what somebody shares with him, and nothing else of the account.
    Guest,
}

impl GivenRole {
    /// The role and its group, as the log has them.
    const fn columns(self) -> (Role, Option<GroupId>) {
        match self {
            GivenRole::Owner => (Role::Owner, None),
            GivenRole::Admin => (Role::Admin, None),
            GivenRole::GroupAdmin { of } => (Role::GroupAdmin, Some(of)),
            GivenRole::Helpdesk { of } => (Role::Helpdesk, Some(of)),
            GivenRole::Member => (Role::Member, None),
            GivenRole::Guest => (Role::Guest, None),
        }
    }
}

/// The order that gives somebody a role.
///
/// # Errors
///
/// The rules of the log refuse it, or this device is not in the account.
pub fn set_role(
    member: &MemberId,
    role: GivenRole,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let (role, admin_scope) = role.columns();
    let order = Op::MemberRole {
        member: *member,
        role,
        admin_scope,
    };
    AdminOrder::make(inside, order, ent)
}

/// The order that stops everything that somebody's devices sign, and leaves him in the list with his groups and his spaces. It is
/// the first step when somebody leaves. [`resume_member`] ends it.
///
/// # Errors
///
/// As for [`set_role`].
pub fn suspend_member(
    member: &MemberId,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let order = Op::MemberSuspend { member: *member };
    AdminOrder::make(inside, order, ent)
}

/// The order that ends a suspension. The person has all devices, groups and roles as before. An owner or an admin of the whole account
/// gives it, and for an owner another owner. It counts at once with a passkey, and otherwise after a day ([`AdminOrder::needs`]).
///
/// *Example.* The help desk has suspended Ben, because his laptop was reported as stolen, and it was only in the other office. Anna lets
/// him go on. What his devices have signed in between counts for nobody, and what he had begun before has ended: he does that again.
///
/// # Errors
///
/// As for [`set_role`]. The person is not suspended.
pub fn resume_member(
    member: &MemberId,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let order = Op::MemberResume { member: *member };
    AdminOrder::make(inside, order, ent)
}

/// The order that takes a person out of the account, with all devices, groups and roles. To take back an invitation that nobody
/// has answered is [`withdraw`](super::withdraw), and a program with a key goes with [`take_app_out`](super::take_app_out).
///
/// # Errors
///
/// As for [`set_role`].
pub fn remove_member(
    member: &MemberId,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let order = Op::MemberRemove { member: *member };
    AdminOrder::make(inside, order, ent)
}

/// The order with which the company gives up that it can open the files of this person. The next key of the person is sealed to the
/// company no longer. What the company could open until then it still can.
///
/// The other direction has no function yet: there a device of the person herself signs the same entry, and seals her key to the
/// company with it.
///
/// # Errors
///
/// As for [`set_role`].
pub fn make_private(
    member: &MemberId,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let order = Op::MemberManaged {
        member: *member,
        managed: false,
    };
    AdminOrder::make(inside, order, ent)
}

/// The order that deletes the account with everything in it, 14 days later. Until then every owner and every administrator can stop
/// it, with a device or with the paper.
///
/// It takes a passkey of everybody who signs it ([`Needs::Passkeys`](super::Needs::Passkeys)).
///
/// # Errors
///
/// As for [`set_role`].
pub fn delete_account(inside: &Inside<'_>, ent: &mut dyn Entropy) -> Result<AdminOrder, NoEntry> {
    AdminOrder::make(inside, Op::AccountDelete, ent)
}
