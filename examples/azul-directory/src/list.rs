//! An in-memory directory: built from lists, with the number and the feed of what changed.
//!
//! It is the reference implementation of [`Directory`]: AzWorkspace builds one from its saved file
//! and the tests of every app use one. `update` takes the whole new state and finds what changed
//! by comparing it with the old one, so a source that only knows its current state still gives a
//! feed.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::{
    Change, Directory, DirectoryError, Group, GroupId, GroupKind, Member, MemberId, MemberKind,
    Role,
};

/// The most members a directory holds (the team log's own cap).
pub const MAX_MEMBERS: usize = 100_000;
/// The most groups a directory holds (the team log's own cap).
pub const MAX_GROUPS: usize = 10_000;
/// The most direct memberships a directory holds.
pub const MAX_MEMBERSHIPS: usize = 1_000_000;
/// The deepest group tree a walk follows. A longer chain, or a loop, is cut here: the walk stops
/// and the directory stays usable.
pub const MAX_DEPTH: usize = 32;
/// How many updates the feed remembers. A caller further behind reloads.
pub const MAX_CHANGE_STEPS: usize = 256;

/// The in-memory directory. See the module documentation.
#[derive(Clone, Debug, Default)]
pub struct ListDirectory {
    version: u64,
    members: BTreeMap<MemberId, Member>,
    groups: BTreeMap<GroupId, Group>,
    /// Direct members of each group.
    direct: BTreeMap<GroupId, BTreeSet<MemberId>>,
    /// The groups directly below each group.
    children: BTreeMap<GroupId, Vec<GroupId>>,
    /// The feed: the version each update made, and what it changed. Oldest first.
    steps: VecDeque<(u64, Vec<Change>)>,
    /// The oldest version `changes_since` can answer from.
    floor: u64,
    /// A guest stays in the groups it was put into and does not count for the groups above them.
    /// Off: membership goes up for everybody, a guest included.
    guests_stay: bool,
}

impl ListDirectory {
    /// A directory with this content, at version 1 (version 0 when there is nothing).
    ///
    /// `memberships` are (group id, member id) pairs of direct membership. A pair that names an
    /// unknown group or member is left out. Members and groups with the same id as an earlier one
    /// replace it.
    ///
    /// # Errors
    ///
    /// A cap was hit ([`MAX_MEMBERS`], [`MAX_GROUPS`], [`MAX_MEMBERSHIPS`]).
    pub fn new(
        members: Vec<Member>,
        groups: Vec<Group>,
        memberships: Vec<(GroupId, MemberId)>,
    ) -> Result<ListDirectory, DirectoryError> {
        ListDirectory::new_with(members, groups, memberships, false)
    }

    /// As [`ListDirectory::new`], with the choice for guests: `guests_stay` keeps a guest in the
    /// groups it was put into and out of the groups above them.
    ///
    /// # Errors
    ///
    /// A cap was hit.
    pub fn new_with(
        members: Vec<Member>,
        groups: Vec<Group>,
        memberships: Vec<(GroupId, MemberId)>,
        guests_stay: bool,
    ) -> Result<ListDirectory, DirectoryError> {
        let mut directory = ListDirectory { guests_stay, ..ListDirectory::default() };
        directory.update(members, groups, memberships)?;
        Ok(directory)
    }

    /// Whether a guest stays in the groups it was put into and does not count for the groups above.
    #[must_use]
    pub fn guests_stay(&self) -> bool {
        self.guests_stay
    }

    /// Replaces the content. When something changed, the version goes up by one and the feed gets
    /// the changes. Returns the version.
    ///
    /// # Errors
    ///
    /// A cap was hit. Nothing was changed.
    pub fn update(
        &mut self,
        members: Vec<Member>,
        groups: Vec<Group>,
        memberships: Vec<(GroupId, MemberId)>,
    ) -> Result<u64, DirectoryError> {
        let guests_stay = self.guests_stay;
        self.update_with(members, groups, memberships, guests_stay)
    }

    /// As [`ListDirectory::update`], with the choice for guests. A change of the choice that
    /// changes who is in a group is a change like any other: the version goes up and the feed
    /// names the groups.
    ///
    /// # Errors
    ///
    /// A cap was hit. Nothing was changed.
    pub fn update_with(
        &mut self,
        members: Vec<Member>,
        groups: Vec<Group>,
        memberships: Vec<(GroupId, MemberId)>,
        guests_stay: bool,
    ) -> Result<u64, DirectoryError> {
        if members.len() > MAX_MEMBERS {
            return Err(DirectoryError::TooMany { what: "members", max: MAX_MEMBERS });
        }
        if groups.len() > MAX_GROUPS {
            return Err(DirectoryError::TooMany { what: "groups", max: MAX_GROUPS });
        }
        if memberships.len() > MAX_MEMBERSHIPS {
            return Err(DirectoryError::TooMany { what: "memberships", max: MAX_MEMBERSHIPS });
        }
        let next = ListDirectory::built(members, groups, memberships, guests_stay);
        let changes = self.diff(&next);
        if changes.is_empty() {
            self.guests_stay = guests_stay;
            return Ok(self.version);
        }
        let version = self.version.saturating_add(1);
        let mut steps = std::mem::take(&mut self.steps);
        let mut floor = self.floor;
        steps.push_back((version, changes));
        while steps.len() > MAX_CHANGE_STEPS {
            if let Some((dropped, _)) = steps.pop_front() {
                floor = dropped;
            }
        }
        *self = ListDirectory { version, steps, floor, ..next };
        Ok(version)
    }

    fn built(
        members: Vec<Member>,
        groups: Vec<Group>,
        memberships: Vec<(GroupId, MemberId)>,
        guests_stay: bool,
    ) -> ListDirectory {
        let members: BTreeMap<MemberId, Member> =
            members.into_iter().map(|m| (m.id.clone(), m)).collect();
        let groups: BTreeMap<GroupId, Group> =
            groups.into_iter().map(|g| (g.id.clone(), g)).collect();
        let mut direct: BTreeMap<GroupId, BTreeSet<MemberId>> = BTreeMap::new();
        for (group, member) in memberships {
            if groups.contains_key(&group) && members.contains_key(&member) {
                direct.entry(group).or_default().insert(member);
            }
        }
        let mut children: BTreeMap<GroupId, Vec<GroupId>> = BTreeMap::new();
        for group in groups.values() {
            if let Some(parent) = &group.parent {
                if groups.contains_key(parent) && parent != &group.id {
                    children.entry(parent.clone()).or_default().push(group.id.clone());
                }
            }
        }
        ListDirectory { members, groups, direct, children, guests_stay, ..ListDirectory::default() }
    }

    /// What differs between this directory and `next`.
    fn diff(&self, next: &ListDirectory) -> Vec<Change> {
        let mut changes: BTreeSet<Change> = BTreeSet::new();
        for id in self.members.keys().chain(next.members.keys()) {
            if self.members.get(id) != next.members.get(id) {
                changes.insert(Change::MemberChanged(id.clone()));
            }
        }
        for id in self.groups.keys().chain(next.groups.keys()) {
            if self.groups.get(id) != next.groups.get(id) {
                changes.insert(Change::GroupChanged(id.clone()));
            }
        }
        let before = self.all_sets();
        let after = next.all_sets();
        for id in before.keys().chain(after.keys()) {
            if before.get(id) != after.get(id) {
                changes.insert(Change::MembersOf(id.clone()));
            }
        }
        changes.into_iter().collect()
    }

    fn counts_for_everyone(member: &Member) -> bool {
        member.active && member.kind == MemberKind::Person && member.role != Role::Guest
    }

    /// Whether a member of a group counts for the groups above it: everybody does, and a guest
    /// does not when guests stay.
    fn climbs(&self, member: &str) -> bool {
        !self.guests_stay || self.members.get(member).is_none_or(|m| m.role != Role::Guest)
    }

    /// The depth of a group: how many groups lie above it, at most `MAX_DEPTH + 1`.
    fn depth_of(&self, group: &str) -> usize {
        let mut depth = 0usize;
        let mut current = group;
        while depth <= MAX_DEPTH {
            match self.groups.get(current).and_then(|g| g.parent.as_deref()) {
                Some(parent) if self.groups.contains_key(parent) && parent != current => {
                    depth += 1;
                    current = parent;
                }
                _ => break,
            }
        }
        depth
    }

    /// The flat member set of every group, computed from the leaves up (a second way to get what
    /// `expand` walks down to: the tests compare the two).
    fn all_sets(&self) -> BTreeMap<GroupId, BTreeSet<MemberId>> {
        let mut sets: BTreeMap<GroupId, BTreeSet<MemberId>> = BTreeMap::new();
        let mut order: Vec<(&GroupId, usize)> =
            self.groups.keys().map(|id| (id, self.depth_of(id))).collect();
        order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        for (id, _) in &order {
            let group = match self.groups.get(*id) {
                Some(group) => group,
                None => continue,
            };
            let mut own: BTreeSet<MemberId> = if group.kind == GroupKind::Everyone {
                self.members
                    .values()
                    .filter(|m| ListDirectory::counts_for_everyone(m))
                    .map(|m| m.id.clone())
                    .collect()
            } else {
                self.direct
                    .get(*id)
                    .map(|set| {
                        set.iter()
                            .filter(|m| self.members.get(*m).is_some_and(|m| m.active))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default()
            };
            if let Some(from_below) = sets.remove(*id) {
                own.extend(from_below);
            }
            if let Some(parent) = &group.parent {
                if parent != *id && self.groups.contains_key(parent) {
                    sets.entry(parent.clone()).or_default().extend(own.iter().filter(|m| self.climbs(m)).cloned());
                }
            }
            sets.insert((*id).clone(), own);
        }
        sets
    }

    /// The groups above `group`, nearest first, at most `MAX_DEPTH` of them, without a repeat.
    fn ancestors(&self, group: &str) -> Vec<&GroupId> {
        let mut found: Vec<&GroupId> = Vec::new();
        let mut current = group;
        while found.len() < MAX_DEPTH {
            let parent = match self.groups.get(current).and_then(|g| g.parent.as_ref()) {
                Some(parent) => parent,
                None => break,
            };
            if parent == group || found.contains(&parent) || !self.groups.contains_key(parent) {
                break;
            }
            found.push(parent);
            current = parent;
        }
        found
    }
}

impl Directory for ListDirectory {
    fn version(&self) -> u64 {
        self.version
    }

    fn members(&self) -> Vec<Member> {
        self.members.values().cloned().collect()
    }

    fn member(&self, id: &str) -> Option<Member> {
        self.members.get(id).cloned()
    }

    fn groups(&self) -> Vec<Group> {
        self.groups.values().cloned().collect()
    }

    fn group(&self, id: &str) -> Option<Group> {
        self.groups.get(id).cloned()
    }

    fn expand(&self, group: &str) -> Vec<MemberId> {
        let Some(top) = self.groups.get(group) else {
            return Vec::new();
        };
        if top.kind == GroupKind::Everyone {
            return self
                .members
                .values()
                .filter(|m| ListDirectory::counts_for_everyone(m))
                .map(|m| m.id.clone())
                .collect();
        }
        let mut found: BTreeSet<MemberId> = BTreeSet::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut level: Vec<&str> = vec![group];
        let mut depth = 0usize;
        while !level.is_empty() && depth <= MAX_DEPTH {
            let mut next: Vec<&str> = Vec::new();
            for id in level {
                if !seen.insert(id) {
                    continue;
                }
                if let Some(direct) = self.direct.get(id) {
                    for member in direct {
                        // a member of a group below counts here only when it climbs
                        if self.members.get(member).is_some_and(|m| m.active) && (depth == 0 || self.climbs(member)) {
                            found.insert(member.clone());
                        }
                    }
                }
                if let Some(below) = self.children.get(id) {
                    next.extend(below.iter().map(String::as_str));
                }
            }
            level = next;
            depth += 1;
        }
        found.into_iter().collect()
    }

    fn groups_of(&self, member: &str) -> Vec<GroupId> {
        let Some(found) = self.members.get(member) else {
            return Vec::new();
        };
        if !found.active {
            return Vec::new();
        }
        let mut out: BTreeSet<GroupId> = BTreeSet::new();
        for (group, members) in &self.direct {
            if members.contains(member) {
                out.insert(group.clone());
                if self.climbs(member) {
                    out.extend(self.ancestors(group).into_iter().cloned());
                }
            }
        }
        if ListDirectory::counts_for_everyone(found) {
            out.extend(
                self.groups
                    .values()
                    .filter(|g| g.kind == GroupKind::Everyone)
                    .map(|g| g.id.clone()),
            );
        }
        out.into_iter().collect()
    }

    fn is_member(&self, member: &str, group: &str) -> bool {
        self.groups_of(member).iter().any(|g| g == group)
    }

    fn changes_since(&self, version: u64) -> Option<Vec<Change>> {
        if version > self.version || version < self.floor {
            return None;
        }
        let mut changes: BTreeSet<Change> = BTreeSet::new();
        for (made, step) in &self.steps {
            if *made > version {
                changes.extend(step.iter().cloned());
            }
        }
        Some(changes.into_iter().collect())
    }
}

#[cfg(test)]
#[path = "list_test.rs"]
mod list_test;
