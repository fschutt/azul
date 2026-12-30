//! What an owner or an administrator decides about somebody else in the account: his role, and whether he stays.
//!
//! *Example.* Bob leaves the company. An administrator takes him out ([`remove_member`]). His devices are out with the same entry,
//! and the groups and spaces that he was in need new keys, which the devices of the others make
//! ([`keep_groups`](crate::new_keys::keep_groups), [`keep_space`](crate::new_keys::keep_space)). His shared files stay where they
//! are, because they belong to the spaces and not to him.
//!
//! Who may decide what, and from when on it counts, is decided in `azlin_teamlog::admit`. In short:
//!
//! - Taking something away counts at once. About an owner it counts two days later, and needs a passkey: he can say no
//!   ([`stop`](super::stop)).
//! - Giving a role above the ones of a member counts at once with a passkey, and a day later without one.
//! - Nobody changes his own role, and the last owner stays one.
//!
//! So a program shows after each of these whether the order waits: it is in `TeamState::waiting` until it counts.

use azlin_seams::{Entropy, GroupId, MemberId};
use azlin_teamlog::{Op, Role};
use azlin_wire::verbs::TeamChange;

use super::{
    entry::{Inside, NoEntry},
    person::only_entries,
};

/// The role that somebody gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenRole {
    /// Everything, also what concerns the other owners and the payment.
    Owner,
    /// Everybody and everything but the owners.
    Admin,
    /// The people of this group and of the groups in it.
    GroupAdmin { of: GroupId },
    /// Suspends people of this group and lets their devices in together with others. Nothing alone.
    Helpdesk { of: GroupId },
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

/// The change that gives somebody a role.
///
/// # Errors
///
/// The rules of the log refuse it, or this device is not in the account.
pub fn set_role(
    member: &MemberId,
    role: GivenRole,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let (role, admin_scope) = role.columns();
    let order = Op::MemberRole {
        member: *member,
        role,
        admin_scope,
    };
    signed_by(inside, order, ent)
}

/// The change that stops everything that somebody's devices sign, and leaves him in the list with his groups and his spaces. It is
/// the first step when somebody leaves.
///
/// There is no order that ends it. Whoever was suspended can only be removed, so a program says that before it asks.
///
/// # Errors
///
/// As for [`set_role`].
pub fn suspend_member(
    member: &MemberId,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let order = Op::MemberSuspend { member: *member };
    signed_by(inside, order, ent)
}

/// The change that takes a person out of the account, with all devices, groups and roles. To take back an invitation that nobody
/// has answered is [`withdraw`](super::withdraw), and a program with a key goes with [`take_app_out`](super::take_app_out).
///
/// # Errors
///
/// As for [`set_role`].
pub fn remove_member(
    member: &MemberId,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let order = Op::MemberRemove { member: *member };
    signed_by(inside, order, ent)
}

/// The change with which the company gives up that it can open the files of this person. The next key of the person is sealed to the
/// company no longer. What the company could open until then it still can.
///
/// The other direction has no function yet: there a device of the person herself signs the same entry and seals her key to the
/// company, and no program hands an entry on that one of two has signed.
///
/// # Errors
///
/// As for [`set_role`].
pub fn make_private(
    member: &MemberId,
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    let order = Op::MemberManaged {
        member: *member,
        managed: false,
    };
    signed_by(inside, order, ent)
}

/// The change that deletes the account with everything in it, 14 days later. Until then every owner and every administrator can stop
/// it, with a device or with the paper.
///
/// The rules take it with a passkey only ([`Refusal::AssertionMissing`](azlin_teamlog::Refusal::AssertionMissing)).
///
/// # Errors
///
/// As for [`set_role`].
pub fn delete_account(
    inside: &Inside<'_>,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    signed_by(inside, Op::AccountDelete, ent)
}

fn signed_by(
    inside: &Inside<'_>,
    order: Op,
    ent: &mut dyn Entropy,
) -> Result<TeamChange, NoEntry> {
    inside.own()?;
    Ok(only_entries(inside.sign(vec![order], ent)?.entries)?)
}
