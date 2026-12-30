//! A person or a group of the account gets into a space, or goes out of it.
//!
//! Both are one signed entry in the member list. Whoever comes in needs the key of the space as well, sealed to his own key, and the
//! servers take the entry only when it is there. So this module makes the two together ([`RightChange::gives`]).
//!
//! Example: Anna shares "Plans" with Bob, so that he can write in it. Her laptop signs the entry "Bob is an editor" and seals the newest
//! key of the space to Bob. His laptop reads the list, opens the key, and has every file of the space.
//!
//! | case | what the list says ([`RightStands`]) |
//! |---|---|
//! | Bob gets in as an editor | at once: [`RightStands::Counts`] |
//! | Bob becomes a manager, and Anna has used no passkey | tomorrow, and until then another manager can stop it: [`RightStands::Waits`] |
//! | Bob has no key that anybody may seal to, because his phone was stolen this morning | he is in, and gets the key of the space later from any device in it ([`keep_space`](crate::new_keys::keep_space)) |
//!
//! The end of a right counts at once, and the servers give him nothing more of the space. The space needs a new key then, because he has the
//! old one. It is made right after the entry, by [`keep_space`](crate::new_keys::keep_space) as well.
//!
//! Somebody of another account comes in by another way: his keys stand in the log of his own account.

use std::collections::BTreeMap;

use azlin_keys::strong::space::OlderKey;
use azlin_regbase::Place;
use azlin_seams::{Entropy, GroupId, MemberId, Stamp};
use azlin_spaces::{GrantRole, GrantTo, Grantee, HistoryMode, Payer, SpaceOp, SpaceState, Takes};
use azlin_teamlog::SealsTo;
use azlin_wire::verbs::WrappedKey;

use super::{
    orders::{needs, next_entry, NoOrder},
    MemberList, SpaceKeys,
};
use crate::new_keys::{sealed, signed, with, JustRead, NoNewKey};

/// With whom a space is shared. Both are of the account that has the space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SharedWith {
    Member(MemberId),
    /// Everybody in the group, and whoever comes into it later.
    Group(GroupId),
}

impl SharedWith {
    /// `None`: somebody of another account, or whoever has the secret of a right that is bound to no person.
    #[must_use]
    pub const fn of(grantee: Grantee) -> Option<SharedWith> {
        match grantee {
            Grantee::Member(member) => Some(SharedWith::Member(member)),
            Grantee::Group(group) => Some(SharedWith::Group(group)),
            Grantee::External { .. } | Grantee::Capability(_) => None,
        }
    }

    /// The row of the member list for it.
    #[must_use]
    pub const fn grantee(self) -> Grantee {
        match self {
            SharedWith::Member(member) => Grantee::Member(member),
            SharedWith::Group(group) => Grantee::Group(group),
        }
    }

    const fn to(self) -> GrantTo {
        match self {
            SharedWith::Member(member) => GrantTo::Member(member),
            SharedWith::Group(group) => GrantTo::Group(group),
        }
    }

    const fn seals_to(self) -> SealsTo {
        match self {
            SharedWith::Member(member) => SealsTo::Member(member),
            SharedWith::Group(group) => SealsTo::Group(group),
        }
    }
}

/// What somebody may do in a space that is shared with him.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedAs {
    /// Reads, writes, and says who else is in the space.
    Manager,
    /// Reads and writes.
    Editor,
    /// Reads.
    Viewer,
}

impl SharedAs {
    const fn role(self) -> GrantRole {
        match self {
            SharedAs::Manager => GrantRole::Manager,
            SharedAs::Editor => GrantRole::Editor,
            SharedAs::Viewer => GrantRole::Viewer,
        }
    }

    /// `None`: whoever has this role reads nothing here. He sends files to a file request.
    const fn of(role: GrantRole) -> Option<SharedAs> {
        match role {
            GrantRole::Manager => Some(SharedAs::Manager),
            GrantRole::Editor => Some(SharedAs::Editor),
            GrantRole::Viewer => Some(SharedAs::Viewer),
            GrantRole::Uploader { request: _ } => None,
        }
    }
}

/// How a right stands in the member list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightStands {
    /// He is in the space in this role.
    Counts(SharedAs),
    /// The entry is in the list and does not count yet. Until this time a manager can stop it. `now` is the role that he has until then.
    Waits {
        role: SharedAs,
        until: Stamp,
        now: Option<SharedAs>,
    },
    /// The space is not shared with him.
    NotThere,
}

impl RightStands {
    /// What the list says about `whom`.
    #[must_use]
    pub fn of(list: &SpaceState, whom: SharedWith) -> RightStands {
        let grant = list
            .grant(&whom.grantee())
            .filter(|grant| grant.is_active());
        let now = grant.and_then(|grant| SharedAs::of(grant.role));
        // The newest order of those that wait. The older ones end when it counts.
        match (waits_for(list, whom).last(), now) {
            (Some(Waits { role, until, .. }), now) if now != Some(role) => {
                RightStands::Waits { role, until, now }
            }
            (_, Some(role)) => RightStands::Counts(role),
            (_, None) => RightStands::NotThere,
        }
    }
}

/// Everybody of the account with whom the space is shared, or will be. A program shows it before it asks who else comes in.
#[must_use]
pub fn shared(list: &SpaceState) -> BTreeMap<SharedWith, RightStands> {
    let counts = list.active_grants().map(|grant| grant.grantee);
    let waits = list.waiting().filter_map(|waiting| {
        let entry = list.chain().get(waiting.place.seq)?;
        let SpaceOp::Grant { to, .. } = entry.op() else {
            return None;
        };
        Some(to.grantee())
    });
    counts
        .chain(waits)
        .filter_map(SharedWith::of)
        .map(|with| (with, RightStands::of(list, with)))
        .filter(|(_, stands)| *stands != RightStands::NotThere)
        .collect()
}

/// An order that gives somebody a right later.
struct Waits {
    place: Place,
    role: SharedAs,
    until: Stamp,
}

/// The orders that wait and would let `whom` read, the oldest first.
fn waits_for(list: &SpaceState, whom: SharedWith) -> impl Iterator<Item = Waits> + '_ {
    list.waiting().filter_map(move |waiting| {
        let entry = list.chain().get(waiting.place.seq)?;
        let SpaceOp::Grant { to, role, .. } = entry.op() else {
            return None;
        };
        let role = SharedAs::of(*role).filter(|_| to.grantee() == whom.grantee())?;
        Some(Waits {
            place: waiting.place,
            role,
            until: waiting.counts_from,
        })
    })
}

/// The order for the member list of a space, and the sealed keys that the servers want to have with it.
#[derive(Clone, Debug)]
pub struct RightChange {
    pub op: SpaceOp,
    pub keys: Vec<WrappedKey>,
    /// Whether it counts at once. The screen says it before the person gives the order.
    pub needs: Takes,
}

impl RightChange {
    /// Lets somebody in, or changes what he may do.
    ///
    /// The entry is judged here first, by the rules that the servers go by. What the list says afterwards decides whether he needs the key
    /// now: not when he had it before, not when the right waits, and not in a space where newcomers do not read what is older. There the
    /// space gets a new key for him, and that is a change of its own ([`JustRead::space_key_due`]).
    ///
    /// The change is made for an entry without a passkey. With one beside it a new manager counts at once, and he needs his key with it
    /// ([`RightChange::to_confirm`]).
    ///
    /// # Errors
    ///
    /// See [`NoOrder`].
    pub fn gives(
        lists: &JustRead<'_>,
        keys: &SpaceKeys,
        to: SharedWith,
        role: SharedAs,
        ent: &mut dyn Entropy,
    ) -> Result<RightChange, NoOrder> {
        let op = SpaceOp::Grant {
            to: to.to(),
            role: role.role(),
            cap_bytes: None,
            payer: Payer::Owner,
        };
        let after = tried(lists, &op, ent)?;
        Ok(RightChange {
            keys: keys_for(lists, &after, to, keys, ent)?,
            needs: needs(lists, &op)?,
            op,
        })
    }

    /// Takes the space away from somebody. Whatever would give him another right later ends with it.
    ///
    /// Somebody who has no right yet and would get one tomorrow has nothing that could be taken away. Then the order that waits is stopped,
    /// the oldest one first. Two orders can wait for one person, and one call ends one of them. So the button reads the list again when the
    /// servers have the entry, and asks again until [`RightStands::of`] says [`RightStands::NotThere`].
    ///
    /// # Errors
    ///
    /// See [`NoOrder`]. Example: he is the last manager of the space.
    pub fn ends(
        lists: &JustRead<'_>,
        whom: SharedWith,
        ent: &mut dyn Entropy,
    ) -> Result<RightChange, NoOrder> {
        let list = lists.who.list().state();
        let grantee = whom.grantee();
        let has_none = !list.grant(&grantee).is_some_and(|grant| grant.is_active());
        let op = match waits_for(list, whom).next() {
            Some(waits) if has_none => SpaceOp::Stop { entry: waits.place },
            Some(_) | None => SpaceOp::Revoke { grantee },
        };
        // Judged by the same rules as at the servers, so a person hears it before anything is sent.
        tried(lists, &op, ent)?;
        Ok(RightChange {
            keys: Vec::new(),
            needs: needs(lists, &op)?,
            op,
        })
    }
}

/// The key of the space for `to`, when the list `after` lets him read and he could not before.
pub(super) fn keys_for(
    lists: &JustRead<'_>,
    after: &MemberList,
    to: SharedWith,
    keys: &SpaceKeys,
    ent: &mut dyn Entropy,
) -> Result<Vec<WrappedKey>, NoNewKey> {
    // A device that has an older key only would not know what it shares.
    let newest = lists.newest(keys)?;
    let is_new = !reads(lists.who.list().state(), to) && reads(after.state(), to);
    let gets_the_key = match after.state().history() {
        Some(HistoryMode::Full) => is_new,
        Some(HistoryMode::Forward) | None => false,
    };
    let receivers = if gets_the_key {
        let team = lists.who.team().keys_now(lists.who.now());
        let team = team.map_err(|_| NoNewKey::ListsShort)?;
        // Nobody seals to a key that somebody else may have. Then a device of the space gives him the key when he has a new one.
        team.public_key(to.seals_to()).into_iter().collect()
    } else {
        Vec::new()
    };
    sealed(lists, newest, OlderKey::Stored, receivers, ent)
}

/// Whether he has a right of his own in the space with which he reads.
fn reads(list: &SpaceState, whom: SharedWith) -> bool {
    let grant = list.grant(&whom.grantee());
    grant.is_some_and(|grant| grant.is_active() && grant.reads())
}

/// The member list as it stands after this order.
fn tried(
    lists: &JustRead<'_>,
    op: &SpaceOp,
    ent: &mut dyn Entropy,
) -> Result<MemberList, NoNewKey> {
    let text = next_entry(lists, op.clone())?;
    with(lists, &text, &signed(&text, lists.me, ent)?)
}
