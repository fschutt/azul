//! Finds the entries that show who is in a group and who may order something about it.
//!
//! An answer to `member_get` has rows for that. A proof that a right ended has none, so each order about a group in it
//! brings along the ones that gave its signer the right to it. `by_orders.rs` checks them on the other side.
//!
//! Example: Carl looks after the department "sales" and puts Dora into the group "fair" below it. The proof has his entry,
//! the one that made him an administrator of "sales", and the one that put "fair" under "sales".

use std::collections::BTreeSet;

use azlin_seams::{ChainSeq, GroupId, MemberId};
use azlin_teamlog::authority::{row, Reach};
use azlin_teamlog::rows::RowId;
use azlin_teamlog::{GroupKind, GroupRole, Op, RawEntry, Signer, MAX_GROUP_DEPTH};
use azlin_wire::verbs::TeamEntry;

use crate::show::{earlier, Answer, Need, NotShown};

/// Entries, as they were sent and as they were read.
type Orders = Vec<(TeamEntry, RawEntry)>;

/// What an order says about where a group stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    /// Under this one, or under none.
    Under(Option<GroupId>),
    /// It is about something else of the group.
    NotSaid,
}

impl<E> Answer<'_, E> {
    /// Takes the entries that show why somebody may give an order about a group.
    pub(crate) fn why_he_may(
        &mut self,
        entry: &RawEntry,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        let order = entry.order_in_it();
        let groups = groups_in(order.op);
        let (Signer::Device(device), Some(first)) = (order.signer, groups.first()) else {
            return Ok(());
        };
        let not_there = || NotShown::NoEntry {
            what: RowId::Device(device),
        };
        let (team, before) = (self.team, entry.seq);
        let member = team.device(&device).ok_or_else(not_there)?.member;
        let then = earlier(before).and_then(|place| team.at_place(place).ok());
        let then = then.and_then(|then| then.member_at(&member, entry.at));
        let role = then.ok_or_else(not_there)?.role;
        let mut signers = row(order.op.name()).signers.iter();
        let grant = signers.find(|grant| grant.role == role);
        let reach = grant.map(|grant| grant.reach);
        if reach == Some(Reach::Account) {
            return Ok(());
        }
        if let Op::GroupRole { member: of, .. } = order.op {
            // Whether he had a higher role there before it.
            if let Some((sent, known, _)) = self.direct(*of, *first, before)? {
                self.take_each(vec![(sent, known)], open)?;
            }
        }
        match reach {
            Some(Reach::Account | Reach::InScope) => {
                let scope = self.scope_of(member, before, open)?;
                let mut groups = groups.into_iter();
                groups.try_for_each(|group| self.take_way(group, scope, before, open))
            }
            None => {
                let mut groups = groups.into_iter();
                groups.try_for_each(|group| self.his_role_above(member, group, before, open))
            }
        }
    }

    /// Takes the entries that show that a member was in a group before that place, himself or through one below it.
    pub(crate) fn why_in_group(
        &mut self,
        member: MemberId,
        group: GroupId,
        before: ChainSeq,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        let (orders, _) = self.group_was(group, before)?;
        let is_everyone = |(_, entry): &(TeamEntry, RawEntry)| {
            matches!(
                entry.op.order_in_it(),
                Op::GroupKind {
                    kind: GroupKind::Everyone,
                    ..
                }
            )
        };
        if orders.iter().any(is_everyone) {
            return self.take_each(orders, open);
        }
        let team = self.team;
        let others = team.groups().iter().map(|other| other.id);
        let others = others.filter(|other| *other != group);
        for direct in std::iter::once(group).chain(others) {
            let Some((sent, entry, _)) = self.direct(member, direct, before)? else {
                continue;
            };
            let Some(way) = self.way(direct, group, before)? else {
                continue;
            };
            // The group that he is in himself can have an end day.
            let (itself, _) = self.group_was(direct, before)?;
            self.take_each(itself, open)?;
            self.take_each(way, open)?;
            return self.take_each(vec![(sent, entry)], open);
        }
        Err(NotShown::NoEntry {
            what: RowId::InGroup { group, member },
        })
    }

    /// The group below which a member administrates, by the newest order about his role.
    fn scope_of(
        &mut self,
        member: MemberId,
        before: ChainSeq,
        open: &mut Vec<Need>,
    ) -> Result<GroupId, NotShown<E>> {
        let what = RowId::Member(member);
        let not_there = || NotShown::NoEntry { what };
        let place = earlier(before).ok_or_else(not_there)?;
        let scope = |entry: &RawEntry| {
            if let Op::MemberRole {
                member: of,
                admin_scope,
                ..
            } = entry.op.order_in_it()
            {
                (*of == member).then_some(*admin_scope)
            } else {
                None
            }
        };
        self.back_from(place, what, open, |entry| scope(entry).is_some())?;
        let mut taken = self.has.entries.range(..=place).rev();
        let found = taken.find_map(|(_, (_, entry))| scope(entry));
        found.flatten().ok_or_else(not_there)
    }

    /// Takes the entries that show that a member administrates a group by his role in it or in one above it.
    fn his_role_above(
        &mut self,
        member: MemberId,
        group: GroupId,
        before: ChainSeq,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        let mut best: Option<(GroupRole, GroupId, (TeamEntry, RawEntry))> = None;
        let mut next = Some(group);
        for _ in 0..=MAX_GROUP_DEPTH {
            let Some(at) = next else {
                break;
            };
            if let Some((sent, entry, role)) = self.direct(member, at, before)? {
                let is_better = best.as_ref().is_none_or(|(had, ..)| *had < role);
                if role.administers() && is_better {
                    best = Some((role, at, (sent, entry)));
                }
            }
            (_, next) = self.group_was(at, before)?;
        }
        let (_, above, gave_it) = best.ok_or(NotShown::NoEntry {
            what: RowId::InGroup { group, member },
        })?;
        let (itself, _) = self.group_was(above, before)?;
        self.take_each(itself, open)?;
        self.take_each(vec![gave_it], open)?;
        self.take_way(group, above, before, open)
    }

    fn take_way(
        &mut self,
        group: GroupId,
        above: GroupId,
        before: ChainSeq,
        open: &mut Vec<Need>,
    ) -> Result<(), NotShown<E>> {
        let way = self.way(group, above, before)?;
        let way = way.ok_or(NotShown::NoEntry {
            what: RowId::Group(group),
        })?;
        self.take_each(way, open)
    }

    /// The orders that say how the groups from `group` up to `above` stood. `None`: it did not stand below that one.
    fn way(
        &mut self,
        group: GroupId,
        above: GroupId,
        before: ChainSeq,
    ) -> Result<Option<Orders>, NotShown<E>> {
        let mut way = Vec::new();
        let mut at = group;
        for _ in 0..=MAX_GROUP_DEPTH {
            if at == above {
                return Ok(Some(way));
            }
            let (orders, next) = self.group_was(at, before)?;
            way.extend(orders);
            let Some(next) = next else {
                break;
            };
            at = next;
        }
        Ok(None)
    }

    /// The orders that say how a group itself was before that place, the newest of each kind, and the group above it.
    fn group_was(
        &mut self,
        group: GroupId,
        before: ChainSeq,
    ) -> Result<(Orders, Option<GroupId>), NotShown<E>> {
        let mut orders = Vec::new();
        let mut names = BTreeSet::new();
        let mut above = None;
        for place in self.team.places_of_group(&group).range(..before).rev() {
            let (sent, entry) = self.known(*place)?;
            let order = entry.op.order_in_it();
            let Some(stands) = says_of(order, group) else {
                continue;
            };
            if !names.insert(order.name()) {
                continue;
            }
            match stands {
                Stands::Under(parent) if above.is_none() => above = Some(parent),
                Stands::Under(_) | Stands::NotSaid => {}
            }
            orders.push((sent, entry));
        }
        let above = above.ok_or(NotShown::NoEntry {
            what: RowId::Group(group),
        })?;
        Ok((orders, above))
    }

    /// The newest order that put a member into a group himself, and his role there. `None`: he was not in it.
    fn direct(
        &mut self,
        member: MemberId,
        group: GroupId,
        before: ChainSeq,
    ) -> Result<Option<(TeamEntry, RawEntry, GroupRole)>, NotShown<E>> {
        let mut places = self.team.places_in_group(&member, &group);
        let Some(place) = places.rfind(|place| *place < before) else {
            return Ok(None);
        };
        let (sent, entry) = self.known(place)?;
        let order = entry.op.order_in_it();
        let role = if let Op::GroupRole { role, .. } = order {
            Some(*role)
        } else {
            // The invitation names the groups, and he is in them from the day on which he joins.
            let brings_him = matches!(
                order,
                Op::GroupMember { present: true, .. }
                    | Op::MemberInvite { .. }
                    | Op::MemberJoin { .. }
            );
            brings_him.then_some(GroupRole::Member)
        };
        Ok(role.map(|role| (sent, entry, role)))
    }

    fn known(&mut self, place: ChainSeq) -> Result<(TeamEntry, RawEntry), NotShown<E>> {
        match self.has.entries.get(&place) {
            Some(known) => Ok(known.clone()),
            None => self.entry(place),
        }
    }

    fn take_each(&mut self, orders: Orders, open: &mut Vec<Need>) -> Result<(), NotShown<E>> {
        for (sent, entry) in orders {
            if !self.has.entries.contains_key(&entry.seq) {
                self.take(sent, entry, open)?;
            }
        }
        Ok(())
    }
}

/// The groups over which somebody needs a right to sign this order.
fn groups_in(op: &Op) -> Vec<GroupId> {
    match op {
        Op::GroupCreate { parent, .. } => parent.iter().copied().collect(),
        Op::GroupMember { group, .. }
        | Op::GroupKind { group, .. }
        | Op::GroupState { group, .. }
        | Op::GroupRole { group, .. } => vec![*group],
        Op::GroupMove { group, new_parent } => vec![*group, *new_parent],
        Op::MemberInvite { groups, .. } => groups.iter().copied().collect(),
        Op::OrderCarry { order } => groups_in(&order.says().op),
        Op::Genesis { .. }
        | Op::DeviceAdd { .. }
        | Op::DeviceRemove { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberJoin { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::MemberManaged { .. }
        | Op::MemberRekey { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupRekey { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::EscrowOpen { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::Delegate { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::PasskeysSet { .. }
        | Op::RecoverySet { .. }
        | Op::AccountDelete
        | Op::Stop { .. } => Vec::new(),
    }
}

/// What an order says about this group. `None`: it is not about how the group itself is.
fn says_of(op: &Op, group: GroupId) -> Option<Stands> {
    if let Op::GroupCreate { group: id, parent } = op {
        return (*id == group).then_some(Stands::Under(*parent));
    }
    if let Op::GroupMove {
        group: id,
        new_parent,
    } = op
    {
        return (*id == group).then_some(Stands::Under(Some(*new_parent)));
    }
    let is_of_it = matches!(op, Op::GroupKind { group: id, .. } | Op::GroupState { group: id, .. } if *id == group);
    is_of_it.then_some(Stands::NotSaid)
}
