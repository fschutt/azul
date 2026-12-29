//! Groups of the team log: the department tree, who is in which group, and the subtree queries a
//! scope is made of (planning/architecture.md section 7.2 "Groups nest (a department tree)", section
//! 5.3 `reg_group` and `reg_group_member`; build unit S17, lane W1-S17c1).
//!
//! A group has at most one parent; a group without a parent is a top-level group, and a top-level
//! group never moves (authority table v0). "In scope" is a question about this tree: a group admin's
//! scope is the SUBTREE of its `admin_scope` group, and a member is in scope when it belongs, directly
//! or through nesting, to a group of that subtree. Every walk up the tree is bounded by
//! `MAX_GROUP_DEPTH`; a chain that is longer (a state that no entry can have made) is read as "not in
//! the subtree", so a damaged tree grants no scope.

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{ChainSeq, GroupId, MemberId, Stamp};

use crate::ops::{GroupKind, GroupRole, GroupState};
use crate::state::MAX_GROUP_DEPTH;

/// One group, as the team log defines it: the columns of `reg_group` that the log writes (the
/// group key's epoch is the key lanes' own).
///
/// Implements planning/architecture.md section 5.3 (`reg_group`: `group_id`, `parent`, `name_sealed`,
/// `log_seq`).
///
/// Caller: `Groups`, `RegistryDelta::Group`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The id of the group.
    pub id: GroupId,
    /// The parent group; `None` for a top-level group.
    pub parent: Option<GroupId>,
    /// The group's name, sealed under the account's seal key: the `sealed` field of the
    /// `group_create` entry.
    pub name_sealed: Option<Vec<u8>>,
    /// The position of the newest entry that touched the group.
    pub log_seq: ChainSeq,
}

/// The groups of the account and their members: the tree, and both directions of the membership
/// relation, kept in step by the mutators (every one is `pub(crate)`: only `apply` changes them).
///
/// Implements planning/architecture.md section 7.2 (groups nest; admin roles are scoped to a group
/// subtree) and section 5.3 (`reg_group`, `reg_group_member`).
///
/// Caller: `TeamState::groups`, `admit.rs` (scope, cycles), `apply.rs` (`group_create`,
/// `group_member`, `group_move`, `member_remove`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Groups {
    groups: BTreeMap<GroupId, Group>,
    members: BTreeMap<GroupId, BTreeSet<MemberId>>,
    memberships: BTreeMap<MemberId, BTreeSet<GroupId>>,
    facts: BTreeMap<GroupId, GroupFacts>,
    roles: BTreeMap<(GroupId, MemberId), MemberFacts>,
}

/// How long something holds. A later end is greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Until {
    /// From this time on not any more.
    Time(Stamp),
    /// It has no end.
    Always,
}

impl Until {
    pub(crate) fn holds_at(self, now: Stamp) -> bool {
        match self {
            Until::Time(end) => now < end,
            Until::Always => true,
        }
    }
}

impl From<Option<Stamp>> for Until {
    fn from(ends: Option<Stamp>) -> Until {
        ends.map_or(Until::Always, Until::Time)
    }
}

/// What the log knows of a group besides its row: the kind, the state and the end of a project. A
/// group that no `group_kind` or `group_state` entry touched has the default: a department, active, no
/// end.
///
/// The end day alone says nothing about anybody: the owner of a project stays after it. Who is still in
/// the group is asked of [`Groups::role_in`].
///
/// Implements planning/architecture.md section 5.3 (`reg_group`: `kind`, `state`, `ends_at`) and
/// section 5.9 (`group_kind`, `group_state`).
///
/// Caller: `Groups::facts_of`, `RegistryDelta::GroupFacts`, `admit.rs`, `apply.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupFacts {
    /// What the group is for.
    pub kind: GroupKind,
    /// Whether it takes members.
    pub state: GroupState,
    ends: Option<Stamp>,
}

impl GroupFacts {
    /// `ends` is the leader's stamp from which a project is over; `None`: no end.
    pub(crate) fn new(kind: GroupKind, state: GroupState, ends: Option<Stamp>) -> GroupFacts {
        GroupFacts { kind, state, ends }
    }

    /// The first moment at which the project is over, to show it, to store it and to hash it. It is no
    /// answer to "may he still": that is [`Groups::role_in`].
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_group.ends_at`).
    ///
    /// Caller: `hash.rs`, `admit.rs`; the window that shows the project.
    pub fn end_to_show(&self) -> Option<Stamp> {
        self.ends
    }

    /// How long everybody is in the group who is not its owner.
    pub(crate) fn until(&self) -> Until {
        self.ends.into()
    }
}

impl Default for GroupFacts {
    fn default() -> Self {
        GroupFacts {
            kind: GroupKind::Department,
            state: GroupState::Active,
            ends: None,
        }
    }
}

/// What the log knows of one membership besides the pair: the role in the group and the end of the
/// membership. A membership that no `group_role` entry touched is a plain member with no end.
///
/// Its own end is half of the answer: a project can be over before that. Who is still in the group is
/// asked of [`Groups::role_in`].
///
/// Implements planning/architecture.md section 5.3 (`reg_group_member`: `role`, `expires_at`) and
/// section 5.9 (`group_role`).
///
/// Caller: `Groups::member_facts`, `RegistryDelta::GroupRole`, `admit.rs`, `apply.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberFacts {
    /// The role in the group.
    pub role: GroupRole,
    ends: Option<Stamp>,
}

impl MemberFacts {
    /// `ends` is the leader's stamp from which the membership is over; `None`: no end.
    pub(crate) fn new(role: GroupRole, ends: Option<Stamp>) -> MemberFacts {
        MemberFacts { role, ends }
    }

    /// The end that this membership was given for itself, to show it, to store it and to hash it. It is
    /// no answer to "may he still": that is [`Groups::role_in`].
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_group_member.expires_at`).
    ///
    /// Caller: `hash.rs`, `past.rs`; the window that shows the members of a group.
    pub fn end_to_show(&self) -> Option<Stamp> {
        self.ends
    }

    /// How long this membership counts in the group with these facts. **This is the only place that says
    /// when somebody's time in a group is over**, for the team as it is now and as it was at an earlier
    /// place of the log.
    ///
    /// Example: Bob is in the project "fair" until December, and the project is over at the end of
    /// November. So he is out at the end of November. Anna owns the project and stays, because somebody
    /// has to be able to put its files away or to give it another day.
    pub(crate) fn until(&self, group: &GroupFacts) -> Until {
        let own = Until::from(self.ends);
        match self.role {
            GroupRole::Owner => own,
            GroupRole::Member | GroupRole::Admin => own.min(group.until()),
        }
    }
}

impl Default for MemberFacts {
    fn default() -> Self {
        MemberFacts {
            role: GroupRole::Member,
            ends: None,
        }
    }
}

impl Groups {
    /// No groups.
    pub fn new() -> Groups {
        Groups::default()
    }

    /// How many groups there are.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// Whether there is no group.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// The group with this id.
    pub fn get(&self, group: &GroupId) -> Option<&Group> {
        self.groups.get(group)
    }

    /// Whether a group with this id exists.
    pub fn contains(&self, group: &GroupId) -> bool {
        self.groups.contains_key(group)
    }

    /// Every group, in the order of the ids.
    pub fn iter(&self) -> impl Iterator<Item = &Group> {
        self.groups.values()
    }

    /// The members of a group (directly, not through nesting); `None` for an unknown group.
    pub fn members_of(&self, group: &GroupId) -> Option<&BTreeSet<MemberId>> {
        self.members.get(group)
    }

    /// The groups a member belongs to directly; `None` when it belongs to none.
    pub fn groups_of(&self, member: &MemberId) -> Option<&BTreeSet<GroupId>> {
        self.memberships.get(member)
    }

    /// Every (group, member) pair, in order.
    pub fn membership_pairs(&self) -> Vec<(GroupId, MemberId)> {
        self.members
            .iter()
            .flat_map(|(group, members)| members.iter().map(move |member| (*group, *member)))
            .collect()
    }

    /// The number of ancestors of a group (a top-level group has 0); `None` for an unknown group and
    /// for a chain longer than `MAX_GROUP_DEPTH` (a damaged tree).
    pub fn depth_of(&self, group: &GroupId) -> Option<usize> {
        let mut current = *group;
        let mut depth = 0usize;
        loop {
            let parent = self.groups.get(&current)?.parent;
            match parent {
                None => return Some(depth),
                Some(parent) => {
                    depth = depth.checked_add(1)?;
                    if depth > MAX_GROUP_DEPTH {
                        return None;
                    }
                    current = parent;
                }
            }
        }
    }

    /// Whether `group` lies in the subtree of `root`: it is `root` or has `root` among its ancestors.
    /// False for an unknown `group`, and for a chain longer than `MAX_GROUP_DEPTH`.
    ///
    /// Implements planning/architecture.md section 7.2 (admin roles are scoped to a group subtree).
    ///
    /// Caller: `member_in_subtree`, `admit.rs` (`in_scope`, the cycle check of `group_move`).
    pub fn is_in_subtree(&self, group: &GroupId, root: &GroupId) -> bool {
        let mut current = *group;
        for _ in 0..=MAX_GROUP_DEPTH {
            let Some(found) = self.groups.get(&current) else {
                return false;
            };
            if current == *root {
                return true;
            }
            match found.parent {
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    }

    /// Whether the member belongs, directly or through nesting, to a group of the subtree of `root`.
    ///
    /// Implements planning/architecture.md section 7.2 ("In scope = the subject member belongs,
    /// directly or through nesting, to a group of the signer's subtree": the authority table v0).
    ///
    /// Caller: `admit.rs` (`in_scope`).
    pub fn member_in_subtree(&self, member: &MemberId, root: &GroupId) -> bool {
        match self.memberships.get(member) {
            Some(groups) => groups.iter().any(|group| self.is_in_subtree(group, root)),
            None => false,
        }
    }

    /// The groups from the top of the tree down to `group`, `group` last; `None` for an unknown group
    /// or a damaged tree. The patches of these groups, in this order, are what `azlin_policy::effective`
    /// walks.
    ///
    /// Implements planning/architecture.md section 5.10 ("groups inherit and may only tighten").
    ///
    /// Caller: `TeamState::effective_policy_of`, `admit.rs` and `apply.rs` (`policy_set`).
    pub fn path_from_top(&self, group: &GroupId) -> Option<Vec<GroupId>> {
        let mut path = vec![*group];
        let mut current = *group;
        loop {
            let parent = self.groups.get(&current)?.parent;
            match parent {
                None => break,
                Some(parent) => {
                    if path.len() > MAX_GROUP_DEPTH {
                        return None;
                    }
                    path.push(parent);
                    current = parent;
                }
            }
        }
        path.reverse();
        Some(path)
    }

    /// Every group of the subtree of `root`, `root` included (empty when `root` is unknown).
    ///
    /// Implements planning/architecture.md section 7.2 (the subtree of a scope group).
    ///
    /// Caller: the tests and the differential tests of S47a (`subtree_of_nested_groups_is_transitive`).
    pub fn subtree(&self, root: &GroupId) -> BTreeSet<GroupId> {
        self.groups
            .keys()
            .filter(|group| self.is_in_subtree(group, root))
            .copied()
            .collect()
    }

    /// The number of levels below `group` (0 for a group with no child): the depth a move adds.
    /// `None` for an unknown group.
    ///
    /// Implements planning/architecture.md section 1.4 rule 4 (the depth of the tree is bounded).
    ///
    /// Caller: `admit.rs` (`group_move` refuses a move that would make the tree deeper than
    /// `MAX_GROUP_DEPTH`).
    pub fn height_below(&self, group: &GroupId) -> Option<usize> {
        if !self.groups.contains_key(group) {
            return None;
        }
        let base = self.depth_of(group)?;
        let mut deepest = base;
        for other in self.groups.keys() {
            if other != group && self.is_in_subtree(other, group) {
                deepest = deepest.max(self.depth_of(other)?);
            }
        }
        deepest.checked_sub(base)
    }

    /// The kind, state and end of a group: the default for a group no entry has touched.
    pub fn facts_of(&self, group: &GroupId) -> GroupFacts {
        match self.facts.get(group) {
            Some(facts) => *facts,
            None => GroupFacts::default(),
        }
    }

    /// The kind of a group (a department when no `group_kind` entry named it).
    pub fn kind_of(&self, group: &GroupId) -> GroupKind {
        self.facts_of(group).kind
    }

    /// The groups whose facts differ from the default, in order, for the hash and the registry.
    pub fn facts_iter(&self) -> impl Iterator<Item = (&GroupId, &GroupFacts)> {
        self.facts.iter()
    }

    /// The role and the end of a membership: the default for one no `group_role` entry has touched.
    pub fn member_facts(&self, group: &GroupId, member: &MemberId) -> MemberFacts {
        match self.roles.get(&(*group, *member)) {
            Some(facts) => *facts,
            None => MemberFacts::default(),
        }
    }

    /// The memberships whose facts differ from the default, in order, for the hash and the registry.
    pub fn member_facts_iter(&self) -> impl Iterator<Item = (&(GroupId, MemberId), &MemberFacts)> {
        self.roles.iter()
    }

    /// Whether any group or membership has facts that differ from the default.
    pub fn has_facts(&self) -> bool {
        !self.facts.is_empty() || !self.roles.is_empty()
    }

    /// The role of a member in a group at the leader's stamp `now`: `None` when the member is not a
    /// direct member of the group, when its membership is over, or when the group is a project that is
    /// over and the member does not own it.
    pub fn role_in(&self, group: &GroupId, member: &MemberId, now: Stamp) -> Option<GroupRole> {
        let until = self.time_in(group, member)?;
        let role = self.member_facts(group, member).role;
        until.holds_at(now).then_some(role)
    }

    /// How long a direct member of the group is in it; `None` for one who is not.
    pub(crate) fn time_in(&self, group: &GroupId, member: &MemberId) -> Option<Until> {
        let is_in = self.members.get(group)?.contains(member);
        is_in.then(|| {
            self.member_facts(group, member)
                .until(&self.facts_of(group))
        })
    }

    /// The highest role the member holds in the group or in a group above it at `now` (a role acts on
    /// the group and every group below). `None` when the member holds none of them. A damaged tree
    /// (a chain longer than `MAX_GROUP_DEPTH`) gives `None`.
    pub fn best_role_on_path(
        &self,
        group: &GroupId,
        member: &MemberId,
        now: Stamp,
    ) -> Option<GroupRole> {
        let mut current = *group;
        let mut best: Option<GroupRole> = None;
        for _ in 0..=MAX_GROUP_DEPTH {
            let found = self.groups.get(&current)?;
            if let Some(role) = self.role_in(&current, member, now) {
                best = Some(best.map_or(role, |held| held.max(role)));
            }
            match found.parent {
                Some(parent) => current = parent,
                None => return best,
            }
        }
        None
    }

    /// Whether the member administers any group (is an admin or an owner of one) at `now`.
    pub fn administers_any(&self, member: &MemberId, now: Stamp) -> bool {
        match self.memberships.get(member) {
            Some(groups) => groups.iter().any(|group| {
                self.role_in(group, member, now)
                    .is_some_and(GroupRole::administers)
            }),
            None => false,
        }
    }

    /// Whether the member belongs, directly or through nesting, to a group of the subtree of a group
    /// that the other member administers at `now`.
    pub fn member_in_administered_subtree(
        &self,
        admin: &MemberId,
        member: &MemberId,
        now: Stamp,
    ) -> bool {
        let Some(admin_groups) = self.memberships.get(admin) else {
            return false;
        };
        admin_groups.iter().any(|root| {
            self.role_in(root, admin, now)
                .is_some_and(GroupRole::administers)
                && self.member_in_subtree(member, root)
        })
    }

    /// The groups directly under a group, in order.
    pub fn children_of<'a>(&'a self, group: &'a GroupId) -> impl Iterator<Item = &'a GroupId> + 'a {
        self.groups
            .values()
            .filter(move |found| found.parent.as_ref() == Some(group))
            .map(|found| &found.id)
    }

    /// A group, to change it in a test.
    #[cfg(test)]
    pub(crate) fn get_mut(&mut self, group: &GroupId) -> Option<&mut Group> {
        self.groups.get_mut(group)
    }

    /// Adds a group; `false` (and no change) when the id is taken.
    pub(crate) fn insert(&mut self, group: Group) -> bool {
        if self.groups.contains_key(&group.id) {
            return false;
        }
        self.members.insert(group.id, BTreeSet::new());
        self.groups.insert(group.id, group);
        true
    }

    /// Moves a group under a new parent; `false` (and no change) for an unknown group.
    pub(crate) fn set_parent(
        &mut self,
        group: &GroupId,
        parent: Option<GroupId>,
        log_seq: ChainSeq,
    ) -> bool {
        match self.groups.get_mut(group) {
            Some(found) => {
                found.parent = parent;
                found.log_seq = log_seq;
                true
            }
            None => false,
        }
    }

    /// Sets the facts of a group. A group whose facts are the default has none stored, so a state
    /// that was never touched hashes as it did before the group ops existed. `false` (and no change)
    /// for an unknown group.
    pub(crate) fn set_facts(
        &mut self,
        group: &GroupId,
        facts: GroupFacts,
        log_seq: ChainSeq,
    ) -> bool {
        let Some(found) = self.groups.get_mut(group) else {
            return false;
        };
        found.log_seq = log_seq;
        if facts == GroupFacts::default() {
            self.facts.remove(group);
        } else {
            self.facts.insert(*group, facts);
        }
        true
    }

    /// Sets the name of a group and the position of the entry; `false` (and no change) for an unknown
    /// group.
    pub(crate) fn set_name(
        &mut self,
        group: &GroupId,
        name_sealed: Option<Vec<u8>>,
        log_seq: ChainSeq,
    ) -> bool {
        match self.groups.get_mut(group) {
            Some(found) => {
                found.name_sealed = name_sealed;
                found.log_seq = log_seq;
                true
            }
            None => false,
        }
    }

    /// Sets the role and the end of a membership; `false` (and no change) when the member is not in
    /// the group. A plain membership has none stored.
    pub(crate) fn set_member_facts(
        &mut self,
        group: &GroupId,
        member: &MemberId,
        facts: MemberFacts,
    ) -> bool {
        let there = self
            .members
            .get(group)
            .is_some_and(|set| set.contains(member));
        if !there {
            return false;
        }
        if facts == MemberFacts::default() {
            self.roles.remove(&(*group, *member));
        } else {
            self.roles.insert((*group, *member), facts);
        }
        true
    }

    /// Puts a member into a group; `false` (and no change) for an unknown group.
    pub(crate) fn add_member(&mut self, group: &GroupId, member: MemberId) -> bool {
        match self.members.get_mut(group) {
            Some(members) => {
                members.insert(member);
                self.memberships.entry(member).or_default().insert(*group);
                true
            }
            None => false,
        }
    }

    /// Takes a member out of a group; `false` (and no change) for an unknown group.
    pub(crate) fn remove_member(&mut self, group: &GroupId, member: &MemberId) -> bool {
        match self.members.get_mut(group) {
            Some(members) => {
                members.remove(member);
                self.roles.remove(&(*group, *member));
                let now_empty = match self.memberships.get_mut(member) {
                    Some(groups) => {
                        groups.remove(group);
                        groups.is_empty()
                    }
                    None => false,
                };
                if now_empty {
                    self.memberships.remove(member);
                }
                true
            }
            None => false,
        }
    }

    /// Takes a member out of every group; the groups it was in, in order.
    pub(crate) fn remove_all_memberships(&mut self, member: &MemberId) -> Vec<GroupId> {
        let groups: Vec<GroupId> = match self.memberships.remove(member) {
            Some(groups) => groups.into_iter().collect(),
            None => Vec::new(),
        };
        for group in &groups {
            if let Some(members) = self.members.get_mut(group) {
                members.remove(member);
            }
            self.roles.remove(&(*group, *member));
        }
        groups
    }
}
