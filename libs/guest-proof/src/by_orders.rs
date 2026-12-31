//! Who may order something about a group, and who is in one, by the signed orders alone.
//!
//! In an answer to `member_get` the rows under the signed root say that (`take.rs`). A proof that a right ended has no
//! rows. So here an order about a group counts only when the entries show that its signer may give it.
//!
//! Example: Bob is a plain member and works together with a server that somebody has taken over. He signs "Bob is in the
//! group of the managers". Nobody in the company takes that entry, and no row says it. Without this check a device
//! that sees no row would take Bob for a manager.

use std::collections::BTreeSet;

use azlin_seams::{ChainSeq, GroupId, MemberId, MemberKind, Stamp};
use azlin_teamlog::authority::{row, Reach};
use azlin_teamlog::{GroupKind, GroupRole, OpName, RawEntry, Role, MAX_GROUP_DEPTH};

use crate::account::{Account, Direct, GroupHeld};
use crate::entries::{By, Check, RolesBy};
use crate::line::Line;

/// What somebody needs for an order about a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asks {
    /// The right to the whole account. Example: a group that stands below no other one.
    Everything,
    /// He may take people into this group and out of it.
    People(GroupId),
    /// The same for both groups.
    Both(GroupId, GroupId),
    /// He may do everything with this group, also make somebody an administrator of it.
    Full(GroupId),
}

/// What somebody may do with a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Over {
    /// Everything.
    Full,
    /// He takes people in and out.
    People,
    /// Nothing, or nobody has shown it.
    Nothing,
}

/// The place of an entry, and its time.
pub(crate) type At = (ChainSeq, Stamp);

impl Account {
    /// The groups from this one up, by the entries before `place`. It stops at a group of which nobody has shown how it
    /// came.
    fn up_from(&self, group: GroupId, place: ChainSeq) -> Vec<(GroupId, GroupHeld)> {
        let mut way: Vec<(GroupId, GroupHeld)> = Vec::new();
        let mut next = Some(group);
        while let Some(id) = next.filter(|_| way.len() <= MAX_GROUP_DEPTH) {
            let Some(held) = self.groups.get(&id).and_then(|line| line.before(place)) else {
                break;
            };
            way.push((id, *held));
            next = held.parent;
        }
        way
    }

    /// Whether one group is the other one or stands somewhere below it.
    fn is_below(&self, group: GroupId, above: GroupId, place: ChainSeq) -> bool {
        let mut way = self.up_from(group, place).into_iter();
        group == above || way.any(|(_, held)| held.parent == Some(above))
    }

    /// The groups that a member is in himself, with his role there.
    fn direct_groups(&self, member: &MemberId, (place, time): At) -> Vec<(GroupId, GroupRole)> {
        let of_member = self.in_groups.get(member).into_iter().flatten();
        let still = |(group, line): (&GroupId, &Line<Direct>)| {
            let (role, ends) = match line.before(place)? {
                Direct::In { role, ends } => (*role, *ends),
                Direct::Out => return None,
            };
            let of_group = self.groups.get(group)?.before(place)?.ends;
            let is_over = |ends: Option<Stamp>| ends.is_some_and(|ends| time >= ends);
            // Whoever owns a project stays in it when it is over, and puts its files away.
            let ends_with_it = role != GroupRole::Owner && is_over(of_group);
            (!is_over(ends) && !ends_with_it).then_some((*group, role))
        };
        of_member.filter_map(still).collect()
    }

    /// Whether somebody with this role in the account is in a group, himself or through one below it.
    pub(crate) fn is_in_before(
        &self,
        (member, role): (&MemberId, Role),
        group: GroupId,
        at: At,
    ) -> bool {
        let held = self.groups.get(&group).and_then(|line| line.before(at.0));
        if held.is_some_and(|held| held.kind == GroupKind::Everyone) {
            return self.is_person(member) && role != Role::Guest;
        }
        let direct = self.direct_groups(member, at).into_iter();
        let mut direct = direct.map(|(direct, _)| direct);
        direct.any(|direct| {
            direct == group || (role != Role::Guest && self.is_below(direct, group, at.0))
        })
    }

    fn is_person(&self, member: &MemberId) -> bool {
        let person = self.members.get(member);
        person.is_some_and(|person| person.kind == MemberKind::Person)
    }

    /// What a member may do with a group: by his role in the account, or by one in this group or in one above it.
    fn over(&self, op: OpName, (member, role): (&MemberId, Role), group: GroupId, at: At) -> Over {
        let mut signers = row(op).signers.iter();
        match signers
            .find(|grant| grant.role == role)
            .map(|grant| grant.reach)
        {
            Some(Reach::Account) => return Over::Full,
            Some(Reach::InScope) => {
                let person = self.members.get(member);
                let scope = person.and_then(|person| person.scope_before(at.0));
                return match scope {
                    Some(scope) if self.is_below(group, scope, at.0) => Over::Full,
                    Some(_) | None => Over::Nothing,
                };
            }
            None => {}
        }
        if !self.is_person(member) || role == Role::Guest {
            return Over::Nothing;
        }
        let direct = self.direct_groups(member, at).into_iter();
        let above = direct.filter(|(direct, _)| self.is_below(group, *direct, at.0));
        match above.map(|(_, role)| role).max() {
            Some(GroupRole::Owner) => Over::Full,
            Some(GroupRole::Admin) => Over::People,
            Some(GroupRole::Member) | None => Over::Nothing,
        }
    }

    /// Whether a member may give this order, at that place and time.
    pub(crate) fn may_order(
        &self,
        (op, at): (OpName, At),
        who: (&MemberId, Role),
        asks: Asks,
    ) -> bool {
        let over = |group: GroupId| self.over(op, who, group, at);
        match asks {
            Asks::Everything => {
                let mut signers = row(op).signers.iter();
                signers.any(|grant| grant.role == who.1 && grant.reach == Reach::Account)
            }
            Asks::People(group) => over(group) != Over::Nothing,
            Asks::Both(one, other) => over(one) != Over::Nothing && over(other) != Over::Nothing,
            Asks::Full(group) => over(group) == Over::Full,
        }
    }

    /// What it takes to give a member of a group this role in it. Whoever makes an administrator, or takes that role from
    /// somebody, needs everything.
    pub(crate) fn asks_for_a_role(
        &self,
        place: ChainSeq,
        (group, member): (GroupId, MemberId),
        role: GroupRole,
    ) -> Asks {
        let of_member = self.in_groups.get(&member);
        let line = of_member.and_then(|groups| groups.get(&group));
        match line.and_then(|line| line.before(place)) {
            Some(Direct::In { role: had, .. }) if !had.administers() && !role.administers() => {
                Asks::People(group)
            }
            Some(Direct::In { .. } | Direct::Out) | None => Asks::Full(group),
        }
    }

    /// Whether somebody may invite a person into these groups. With rows it is not asked: they say who is in a group.
    pub(crate) fn may_bring_into(
        &self,
        groups: &BTreeSet<GroupId>,
        who: &By,
        entry: &RawEntry,
        check: &Check<'_>,
    ) -> bool {
        match (&check.roles, who) {
            (RolesBy::Orders(_), By::Member { member, role, .. }) => {
                let (order, who) = (
                    (entry.op.order_in_it().name(), check.at(entry)),
                    (member, *role),
                );
                let mut groups = groups.iter();
                groups.all(|group| self.may_order(order, who, Asks::People(*group)))
            }
            (RolesBy::Orders(_), By::Service | By::Way(..)) | (RolesBy::Rows(_), _) => true,
        }
    }
}
