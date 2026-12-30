//! Orders about the groups of a team: a new one, who is in it, its name, and where it lies.
//!
//! A group has a key, and what is shared with the group is sealed to it. So some of these orders bring a key along: a new
//! group with somebody in it gets its first one, and a group that somebody leaves gets the next one, which he does not have.
//! The order and the key go out together, and the servers take both or neither.
//!
//! *Example.* Carol administers a company.
//!
//! 1. She makes "Berlin" under "Sales" and puts Bob into it ([`make_group`]). Bob opens the key of "Berlin" at once.
//! 2. Dana comes to "Berlin" a week later ([`people_in`]). The key stays, and the next device in the group that is awake seals it
//!    to her ([`keep_groups`](crate::new_keys::keep_groups)).
//! 3. Bob leaves the project ([`people_out`]). With the order goes the next key, sealed to Dana and to nobody else.
//!
//! What each order needs before it counts:
//!
//! | order | who signs | when it counts |
//! |---|---|---|
//! | [`move_group`], when a rule gets looser for somebody | an admin of the account, and as many as the account asks for | after a day, or at once with passkeys |
//! | every other one | one person who administers the group or one above it, or an admin of the account | at once |
//!
//! That is why only [`move_group`] gives an [`AdminOrder`].

use azlin_seams::{Entropy, EntropyError, GroupId, MemberId};
use azlin_teamlog::{GroupKind, GroupRole, GroupState, Groups, Op, MOST_ENTRIES_OF_A_CHANGE};

use super::{
    entry::{Inside, NoEntry, Order},
    rules::{AdminOrder, Until},
};
use crate::new_keys::{
    names::{EntryNames, Name, Names, NoNames},
    NextGroupKeys, NoNewKey, TeamJustRead,
};

/// Why there is no such order. In every case nothing was sent.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoGroupOrder {
    /// Nobody has given this device the key of the names yet, so it cannot seal the name of the group. Without a name nobody
    /// could tell the group from another one. It tries again when somebody else's device was awake.
    #[error("this device cannot write the name of a group yet")]
    NoKeyOfNames,
    #[error(transparent)]
    Name(#[from] NoNames),
    /// All of these people are in the group already, or none of them is in it any more.
    #[error("this changes nobody in the group")]
    Nobody,
    /// The log has no such group.
    #[error("there is no such group in the account")]
    NoSuchGroup,
    /// The rules of the log do not take the order ([`NoEntry::Refused`]), or no key can be made now.
    #[error(transparent)]
    Key(#[from] NoNewKey),
    #[error(transparent)]
    Entropy(#[from] EntropyError),
}

impl From<NoEntry> for NoGroupOrder {
    fn from(why: NoEntry) -> NoGroupOrder {
        NoGroupOrder::Key(why.into())
    }
}

/// A group that does not exist yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewGroup {
    pub name: Name,
    /// The group in which it lies. `None`: it lies on the top level, and only an admin of the whole account makes such a one.
    pub within: Option<GroupId>,
    pub kind: GroupKind,
    /// Who is in it from the beginning.
    pub people: Vec<MemberId>,
}

/// Orders about one group, ready to be sent, with the keys that go along.
///
/// [`GroupChange::send`] says how it goes out and how the program sees whether it counts.
#[derive(Debug)]
pub struct GroupChange {
    group: GroupId,
    send: NextGroupKeys,
    left: Vec<MemberId>,
}

impl GroupChange {
    /// Which group. A new one has a number that this device has drawn.
    #[must_use]
    pub const fn group(&self) -> GroupId {
        self.group
    }

    /// The message with its question, the envelopes that follow it, and the test whether it counts.
    #[must_use]
    pub const fn send(&self) -> &NextGroupKeys {
        &self.send
    }

    /// The people for whom this change has no room. Once it counts, the log is read again, and they come with the next one.
    /// Empty: that was all.
    #[must_use]
    pub fn left(&self) -> &[MemberId] {
        &self.left
    }

    fn of(
        lists: &TeamJustRead<'_>,
        group: GroupId,
        order: impl Into<Order>,
        ent: &mut dyn Entropy,
    ) -> Result<GroupChange, NoGroupOrder> {
        Ok(GroupChange {
            group,
            send: NextGroupKeys::behind(lists, vec![order], ent)?,
            left: Vec::new(),
        })
    }
}

/// Makes a group and puts the first people into it (`group_create`, `group_kind`, `group_member`). With them goes the first key
/// of the group. A group with nobody in it has no key, and gets one together with the first person ([`people_in`]).
///
/// A change has room for four entries, and the key takes one. A department begins with up to two people, every other kind with
/// one, and [`GroupChange::left`] names the others.
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn make_group(
    lists: &TeamJustRead<'_>,
    names: &Names,
    new: &NewGroup,
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    let group = GroupId::generate(ent)?;
    let create = Op::GroupCreate {
        group,
        parent: new.within,
    };
    let mut orders = vec![named(lists, names, create, &new.name, ent)?];
    match new.kind {
        // A new group is a department.
        GroupKind::Department => {}
        kind @ (GroupKind::Team | GroupKind::Project | GroupKind::Everyone) => {
            orders.push(Order::from(Op::GroupKind { group, kind }));
        }
    }
    let room = MOST_ENTRIES_OF_A_CHANGE.saturating_sub(orders.len() + 1);
    let (first, left) = new.people.split_at(room.min(new.people.len()));
    let come = first.iter().map(|member| put(group, *member, true));
    orders.extend(come.map(Order::from));
    Ok(GroupChange {
        group,
        send: NextGroupKeys::behind(lists, orders, ent)?,
        left: left.to_vec(),
    })
}

/// Puts people into a group (`group_member`). Whoever is in it already is passed over. Somebody whose time in the group is over
/// comes back as a plain member without an end (`group_role`).
///
/// When the group has a key, the new ones get it from the next device in the group that is awake. When it has none, because
/// nobody was in it, the first one goes along.
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn people_in(
    lists: &TeamJustRead<'_>,
    group: GroupId,
    people: &[MemberId],
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    let groups = lists.team().groups();
    let is_over = |member: &MemberId| {
        let end = groups.member_facts(&group, member).end_to_show();
        end.is_some_and(|end| end <= lists.known())
    };
    let comes = |member: &MemberId| {
        if !is_listed(groups, &group, member) {
            Some(put(group, *member, true))
        } else if is_over(member) {
            Some(Op::GroupRole {
                group,
                member: *member,
                role: GroupRole::Member,
                ends: None,
            })
        } else {
            None
        }
    };
    let orders = people
        .iter()
        .filter_map(|member| Some((*member, comes(member)?)));
    let room = match lists.team().group_key(&group) {
        Some(_) => MOST_ENTRIES_OF_A_CHANGE,
        None => MOST_ENTRIES_OF_A_CHANGE - 1,
    };
    each_person(lists, group, orders.collect(), room, ent)
}

/// Takes people out of a group (`group_member`). The next key of the group goes along, and whoever is out has no envelope with
/// it. The groups above get theirs in the same change when there is room, and otherwise in the next minutes
/// ([`TeamJustRead::next_groups`]). What was shared with the group is refused to them from the moment on in which the servers take
/// the order, whatever key they have.
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn people_out(
    lists: &TeamJustRead<'_>,
    group: GroupId,
    people: &[MemberId],
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    let groups = lists.team().groups();
    let goes = people
        .iter()
        .filter(|member| is_listed(groups, &group, member));
    let orders = goes.map(|member| (*member, put(group, *member, false)));
    each_person(
        lists,
        group,
        orders.collect(),
        MOST_ENTRIES_OF_A_CHANGE - 1,
        ent,
    )
}

/// One order for each person, for as many as `room` says. The others are [`GroupChange::left`].
fn each_person(
    lists: &TeamJustRead<'_>,
    group: GroupId,
    mut orders: Vec<(MemberId, Op)>,
    room: usize,
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    if !lists.team().groups().contains(&group) {
        return Err(NoGroupOrder::NoSuchGroup);
    }
    if orders.is_empty() {
        return Err(NoGroupOrder::Nobody);
    }
    let left = orders.split_off(room.min(orders.len()));
    let now: Vec<Op> = orders.into_iter().map(|(_, order)| order).collect();
    Ok(GroupChange {
        group,
        send: NextGroupKeys::behind(lists, now, ent)?,
        left: left.into_iter().map(|(member, _)| member).collect(),
    })
}

const fn put(group: GroupId, member: MemberId, present: bool) -> Op {
    Op::GroupMember {
        group,
        member,
        present,
    }
}

/// Whether the log lists this person directly in the group, also when his time in it is over.
fn is_listed(groups: &Groups, group: &GroupId, member: &MemberId) -> bool {
    let members = groups.members_of(group);
    members.is_some_and(|members| members.contains(member))
}

/// Says what somebody does in a group, and how long he is in it (`group_role`). An admin of a group puts people in and takes them
/// out, and an owner also names other admins and archives the group.
///
/// *Example.* Eve helps with the project "Fair" until Friday. On Friday her time is over without another order, and the group
/// gets its next key.
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn set_group_role(
    lists: &TeamJustRead<'_>,
    group: GroupId,
    member: MemberId,
    role: GroupRole,
    until: Until,
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    let order = Op::GroupRole {
        group,
        member,
        role,
        ends: until.end(),
    };
    GroupChange::of(lists, group, order, ent)
}

/// Says what a group is for (`group_kind`).
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn set_group_kind(
    lists: &TeamJustRead<'_>,
    group: GroupId,
    kind: GroupKind,
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    GroupChange::of(lists, group, Op::GroupKind { group, kind }, ent)
}

/// Gives a group another name (`group_rename`).
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn rename_group(
    lists: &TeamJustRead<'_>,
    names: &Names,
    group: GroupId,
    name: &Name,
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    let order = named(lists, names, Op::GroupRename { group }, name, ent)?;
    GroupChange::of(lists, group, order, ent)
}

/// Puts a group away, or takes it out again (`group_state`). An archived group takes no new people, and whoever is in it keeps what
/// he has. A project keeps its last day.
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn set_group_state(
    lists: &TeamJustRead<'_>,
    group: GroupId,
    state: GroupState,
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    // The entry says both. Without the day in it a project that is over would be open again for everybody.
    let ends = lists.team().groups().facts_of(&group).end_to_show();
    let order = Op::GroupState { group, state, ends };
    GroupChange::of(lists, group, order, ent)
}

/// Says when a project is over (`group_state`). From then on only its owners are in it. [`Until::Revoked`] takes the day away, and
/// then everybody who is listed in the project is in it again.
///
/// # Errors
///
/// See [`NoGroupOrder`].
pub fn end_project(
    lists: &TeamJustRead<'_>,
    group: GroupId,
    until: Until,
    ent: &mut dyn Entropy,
) -> Result<GroupChange, NoGroupOrder> {
    let order = Op::GroupState {
        group,
        state: lists.team().groups().facts_of(&group).state,
        ends: until.end(),
    };
    GroupChange::of(lists, group, order, ent)
}

/// Moves a group with everything in it under another one (`group_move`).
///
/// The people in it are then in the groups above the new place, and no longer in those above the old one. When it counts, those get
/// their next key ([`TeamJustRead::next_groups`]).
///
/// The rules of the groups above count for a group too. When one of them gets looser by the move, the order needs what every looser
/// rule needs ([`AdminOrder::needs`]). *Example.* "Finance" lets nobody in with a browser. An admin moves "Payroll" out of
/// "Finance", and a day passes before it counts.
///
/// # Errors
///
/// The rules of the log do not take the order.
pub fn move_group(
    inside: &Inside<'_>,
    group: GroupId,
    to: GroupId,
    ent: &mut dyn Entropy,
) -> Result<AdminOrder, NoEntry> {
    let order = Op::GroupMove {
        group,
        new_parent: to,
    };
    AdminOrder::make(inside, order, ent)
}

/// The order with the sealed name of the group beside it.
fn named(
    lists: &TeamJustRead<'_>,
    names: &Names,
    order: Op,
    name: &Name,
    ent: &mut dyn Entropy,
) -> Result<Order, NoGroupOrder> {
    // With the key of another account the name could be read by nobody here.
    let of_this_log = lists.team().names_key();
    let key = names.key().filter(|key| Some(key.id()) == of_this_log);
    let key = key.ok_or(NoGroupOrder::NoKeyOfNames)?;
    let name = EntryNames::Group { name: name.clone() };
    Ok(Order::named(order, &name, key, ent)?)
}

#[cfg(test)]
#[path = "groups_test.rs"]
mod tests;
