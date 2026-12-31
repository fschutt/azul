//! Who wins when two people say opposite things about one member's devices and ways back
//! (planning/architecture.md section 7.5).
//!
//! There is one order, and the higher one wins, always:
//!
//! 1. a second owner; for somebody who is no owner: an admin,
//! 2. the paper code,
//! 3. two contacts together,
//! 4. a single device of the person.
//!
//! Example: a thief has Anna's phone, Anna has her paper. The phone begins to bring in a laptop of his
//! friend's, and the paper ends that. The other way round the phone cannot end what the paper began.
//!
//! The waits stand here too. They are fixed: no policy of the account makes them shorter or longer, so a
//! thief who is admin for a minute cannot set them to zero.

use core::cmp::Ordering;
use std::collections::BTreeSet;

use azlin_regbase::{CosignedBy, Way};
use azlin_seams::{MemberId, Span, Stamp};

use crate::apply::Actor;
use crate::members::{InRole, Member, MemberState};
use crate::ops::Op;
use crate::roles::{is_admin_class, Role};
use crate::state::TeamState;
use crate::waiting::Waiting;

/// The wait of an order that gives or loosens something and came without a passkey.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `authority::Person`, `admit`.
pub const A_DAY: Span = Span::hours(24);

/// The wait of a device, or of a new set of ways, that the paper code brings.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `wait_of`.
pub const WITH_THE_PAPER: Span = Span::hours(48);

/// The wait of a device, or of a new set of ways, that two contacts bring.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `wait_of`.
pub const WITH_TWO_CONTACTS: Span = Span::days(14);

/// The wait of a new set of ways that one device of the person signs alone.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `wait_of`.
pub const ONE_DEVICE_ALONE: Span = Span::days(30);

/// For how long a way back in signs no order but `stop` after somebody who stands higher has stopped what it began.
///
/// Example: somebody has a copy of Anna's paper. Bob, the second owner, stops his laptop, and without this time the thief
/// would bring in the next one a second later. In these days Anna makes new ways back in, and Bob signs them along. They
/// count at once, and the old paper is worth no more. A set that only her laptop signs would wait for 30 days, and whoever
/// has the old paper could stop it.
///
/// The way does not end for good: its key may open files that only Anna has. And it goes on saying no, for example to
/// the removal of its owner. That is why it keeps its `stop`: when Bob is wrong, or his laptop is hacked, and somebody has
/// Anna's phone too, her good paper still ends the new set of the thief.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `apply` (`stop`).
pub const BARRED_AFTER_A_STOP: Span = ONE_DEVICE_ALONE;

/// The time in which an owner can say no to his removal.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: the table in `authority.rs`.
pub const AN_OWNER_CAN_SAY_NO: Span = Span::hours(48);

/// The time in which the deletion of the account can be called off.
///
/// Implements planning/architecture.md section 5.17.
///
/// Caller: the table in `authority.rs`.
pub const BEFORE_THE_ACCOUNT_IS_DELETED: Span = Span::days(14);

/// How long somebody has to be owner or admin before he counts in the order.
///
/// Example: the thief of a phone makes a friend an owner. Without this time the friend would stand above
/// Anna's paper a minute later.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `counts_in_the_order`.
pub const NEW_IN_THE_ROLE: Span = Span::days(7);

/// Where somebody stands who gives an order about the devices or the ways back of one member. A later
/// variant stands higher.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `who_wins`, `Waiting::standing`, `admit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Standing {
    /// Somebody who would not have to wait, whose order came without a passkey: a second owner, an admin, or a
    /// device of the person that lets another one in. A program may have sent it, so for the 24 hours that it
    /// waits everybody below may end it.
    NobodySeen,
    /// One device of the person.
    OneDevice,
    /// Two contacts of the person together.
    TwoContacts,
    /// The code on the paper.
    PaperCode,
    /// A second owner, or an admin for somebody who is no owner, as many as it takes to let somebody in.
    Above,
}

impl Standing {
    /// Where a way back in stands.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `admit`, `Waiting::standing`.
    pub const fn of_way(way: Way) -> Standing {
        match way {
            Way::Code => Standing::PaperCode,
            Way::Contacts => Standing::TwoContacts,
        }
    }
}

/// Where the signer of an order stands when it is about this member; `None` for a key that is no person, which
/// has no place in the order.
pub(crate) fn standing_of(by: &Actor, subject: &MemberId) -> Option<Standing> {
    match by {
        Actor::Device { member, .. } if member == subject => Some(Standing::OneDevice),
        Actor::Device { .. } => Some(Standing::Above),
        Actor::Recovery { member, way } if member == subject => Some(Standing::of_way(*way)),
        Actor::Recovery { .. } | Actor::Delegate(_) | Actor::Payments => None,
    }
}

/// Who wins.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `who_wins`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wins {
    /// The first one.
    First,
    /// The second one.
    Second,
    /// Both stand on the same step, and neither ends what the other began. Example: somebody has a copy
    /// of the paper. Who begins first is in first.
    Neither,
}

/// The one place that says who stands higher.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `admit` (a stop, a device that is taken out while it waits, a refused key), a program that
/// shows who can still say no.
pub fn who_wins(first: Standing, second: Standing) -> Wins {
    match first.cmp(&second) {
        Ordering::Greater => Wins::First,
        Ordering::Less => Wins::Second,
        Ordering::Equal => Wins::Neither,
    }
}

/// How long a way back in waits, for a device and for a new set of ways.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `admit`.
pub const fn wait_of(way: Way) -> Span {
    match way {
        Way::Code => WITH_THE_PAPER,
        Way::Contacts => WITH_TWO_CONTACTS,
    }
}

/// Since when somebody has the role that it takes against a member with the role `against`: for an owner he
/// has to be one, for everybody else owner or admin.
///
/// Example: Bob has been an admin for three years, and yesterday he became an owner. When Carl's laptop is
/// stolen today, Bob takes it out and brings in a new one.
pub(crate) fn since_when(member: &Member, against: Role) -> InRole {
    match against {
        Role::Owner => member.in_role,
        Role::Admin | Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => {
            member.admin_since
        }
    }
}

/// From when on somebody counts in the order against a member with this role.
pub(crate) fn counts_in_the_order_from(member: &Member, against: Role) -> Option<Stamp> {
    match since_when(member, against) {
        InRole::FromTheStart => Some(Stamp::from_secs(0)),
        InRole::Since(at) => at.checked_add(NEW_IN_THE_ROLE),
    }
}

/// Whether an owner or an admin has been in his role for long enough to count against somebody with the role `against`:
/// seven days.
///
/// Example: a thief makes a friend an admin on Monday. Until the next Monday the friend takes out nobody's laptop.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `admit`; the check of a proof that a right ended (`azlin-guest-proof`).
pub fn counts_in_the_order(member: &Member, against: Role, now: Stamp) -> bool {
    counts_in_the_order_from(member, against).is_some_and(|from| from <= now)
}

/// Whether `other` stands above `subject` in the order: an owner for an owner, an owner or an admin for
/// everybody else. How long he has the role is another question ([`counts_in_the_order`]).
pub(crate) fn has_the_role_above(other: &Member, subject: &Member) -> bool {
    let role = match subject.role {
        Role::Owner => other.role == Role::Owner,
        Role::Admin | Role::GroupAdmin | Role::Helpdesk | Role::Member | Role::Guest => {
            is_admin_class(other.role)
        }
    };
    role && other.id != subject.id && other.state == MemberState::Active
}

/// The member whom an order is about, when it is about one.
pub(crate) fn whom_it_is_about(state: &TeamState, op: &Op) -> Option<MemberId> {
    use crate::ops::{NameOf, Which};
    match op {
        Op::Genesis { owner, .. } => Some(*owner),
        Op::DeviceRemove { which, .. } => match which {
            Which::One { device } => state.device(device).map(|found| found.member),
            Which::AllBut { member, .. } | Which::All { member } => Some(*member),
        },
        Op::DeviceAdd { member, .. }
        | Op::MemberInvite { member, .. }
        | Op::MemberJoin { member, .. }
        | Op::MemberRole { member, .. }
        | Op::MemberSuspend { member }
        | Op::MemberResume { member }
        | Op::MemberRemove { member }
        | Op::MemberManaged { member, .. }
        | Op::EscrowOpen { member, .. }
        | Op::MemberRekey { member, .. }
        | Op::PasskeysSet { member, .. }
        | Op::RecoverySet { member, .. } => Some(*member),
        Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupMove { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::GroupRekey { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::DeviceRefuse { .. }
        | Op::Stop { .. }
        | Op::AccountDelete => None,
        Op::OrderCarry { order } => whom_it_is_about(state, &order.says().op),
        Op::Rename { who } => match who {
            NameOf::Member { member } => Some(*member),
            NameOf::Device { device } => state.device(device).map(|found| found.member),
        },
    }
}

impl Waiting {
    /// Where those stand who began this order, for an order about the devices or the ways back of one
    /// member. Everybody can work it out from the signatures.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `admit` (who may stop it), a program that shows who can still say no.
    pub fn standing(&self) -> Standing {
        let began = match (&self.by, &self.order) {
            (Actor::Recovery { way, .. }, _) => Standing::of_way(*way),
            // An admin, or a device of the person. With a passkey it would not wait.
            (Actor::Device { .. }, Op::DeviceAdd { .. }) => Standing::NobodySeen,
            (Actor::Device { .. }, _) => Standing::OneDevice,
            (Actor::Delegate(_) | Actor::Payments, _) => Standing::NobodySeen,
        };
        let helped = self.helpers.iter().map(|by| match by {
            CosignedBy::Recovery { way, .. } => Standing::of_way(*way),
            CosignedBy::Device { .. } => Standing::NobodySeen,
        });
        match helped.max() {
            // A set of ways that an admin signed along without a passkey waits a day, and in that day
            // every device of the person may end it.
            Some(helper) => helper.max(match began {
                Standing::OneDevice => Standing::NobodySeen,
                other => other,
            }),
            None => began,
        }
    }

    /// The ways back in whose signature it needed: the one that began it, and those that signed a set of ways along.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `apply` (`stop`); a program that shows which way a stop would end.
    pub fn ways(&self) -> BTreeSet<Way> {
        let began = match &self.by {
            Actor::Recovery { way, .. } => Some(*way),
            Actor::Device { .. } | Actor::Delegate(_) | Actor::Payments => None,
        };
        let helped = self.helpers.iter().filter_map(|by| match by {
            CosignedBy::Recovery { way, .. } => Some(*way),
            CosignedBy::Device { .. } => None,
        });
        began.into_iter().chain(helped).collect()
    }

    /// Whether one device began it and nobody signed along whose signature counts ([`Waiting::helpers`]). Such
    /// an order ends with its device.
    ///
    /// Example: a thief has Anna's phone. He lets his laptop in and makes new ways with both devices. Anna's
    /// own devices together stand no higher than one of them, so with the phone the new ways are gone.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `apply` (`device_remove`).
    pub fn began_alone(&self) -> bool {
        self.helpers.is_empty()
    }
}
