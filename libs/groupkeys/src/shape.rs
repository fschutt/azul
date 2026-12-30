//! The shape of the groups: who is a direct member of which group, and which group is the child
//! of which. It comes from the team log (`KeysNow::receivers_of_group`) at the time of the leader: a
//! member whose time in a group is over is left out. The key tree reads the shape and makes the
//! keys and wraps that are missing.
//!
//! Membership goes up the tree. A member of a child group opens the key of the parent through
//! the child's key. So a group lists only its direct members here.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::{GroupId, MemberId};

use crate::error::TreeError;
use crate::limits::{cap, TreeLimits, MAX_DEPTH};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Node {
    parent: Option<GroupId>,
    members: BTreeSet<MemberId>,
    children: BTreeSet<GroupId>,
}

/// The groups of one account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    limits: TreeLimits,
    nodes: BTreeMap<GroupId, Node>,
}

impl Shape {
    /// No groups, the default limits.
    #[must_use]
    pub fn new() -> Shape {
        Shape::with_limits(TreeLimits::default())
    }

    /// No groups, these limits.
    #[must_use]
    pub fn with_limits(limits: TreeLimits) -> Shape {
        Shape {
            limits,
            nodes: BTreeMap::new(),
        }
    }

    /// The limits this shape keeps.
    #[must_use]
    pub fn limits(&self) -> &TreeLimits {
        &self.limits
    }

    /// How many groups there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether there is no group.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Whether the group is in the shape.
    #[must_use]
    pub fn contains(&self, group: &GroupId) -> bool {
        self.nodes.contains_key(group)
    }

    /// The groups, in the order of the ids.
    pub fn groups(&self) -> impl Iterator<Item = GroupId> + '_ {
        self.nodes.keys().copied()
    }

    /// The parent of a group. `None` for a top-level group and for a group that is not here.
    #[must_use]
    pub fn parent(&self, group: &GroupId) -> Option<GroupId> {
        self.nodes.get(group).and_then(|n| n.parent)
    }

    /// The direct members of a group.
    #[must_use]
    pub fn members(&self, group: &GroupId) -> Option<&BTreeSet<MemberId>> {
        self.nodes.get(group).map(|n| &n.members)
    }

    /// The child groups of a group, in the order of the ids. Empty for a group that is not here.
    pub fn children(&self, group: &GroupId) -> impl Iterator<Item = GroupId> + '_ {
        self.nodes
            .get(group)
            .into_iter()
            .flat_map(|n| n.children.iter().copied())
    }

    /// The group and its ancestors up to the top-level group, the group first. Never longer than
    /// the depth cap plus one.
    ///
    /// # Errors
    ///
    /// `UnknownGroup`, and `TooDeep` or `Cycle` for a chain that no mutator can have made.
    pub fn path_up(&self, group: &GroupId) -> Result<Vec<GroupId>, TreeError> {
        if !self.contains(group) {
            return Err(TreeError::UnknownGroup(*group));
        }
        let max = self.limits.max_depth.min(MAX_DEPTH);
        let mut path = vec![*group];
        let mut at = *group;
        while let Some(parent) = self.parent(&at) {
            if path.contains(&parent) {
                return Err(TreeError::Cycle(parent));
            }
            if path.len() > max {
                return Err(TreeError::TooDeep {
                    group: *group,
                    depth: path.len(),
                    max,
                });
            }
            path.push(parent);
            at = parent;
        }
        Ok(path)
    }

    /// The depth of a group: 0 for a top-level group.
    ///
    /// # Errors
    ///
    /// As [`Shape::path_up`].
    pub fn depth_of(&self, group: &GroupId) -> Result<usize, TreeError> {
        Ok(self.path_up(group)?.len() - 1)
    }

    /// The height of the subtree under a group: 0 for a group without children.
    fn height_of(&self, group: &GroupId) -> usize {
        let mut height = 0;
        let mut level: Vec<GroupId> = self.children(group).collect();
        while !level.is_empty() {
            height += 1;
            let mut next = Vec::new();
            for g in &level {
                next.extend(self.children(g));
            }
            level = next;
            if height > MAX_DEPTH + 1 {
                break;
            }
        }
        height
    }

    /// Adds a group. A parent must be in the shape already.
    ///
    /// # Errors
    ///
    /// `DuplicateGroup`, `UnknownParent`, `TooDeep`, `TooMany` (`groups`).
    pub fn add_group(&mut self, id: GroupId, parent: Option<GroupId>) -> Result<(), TreeError> {
        if self.nodes.contains_key(&id) {
            return Err(TreeError::DuplicateGroup(id));
        }
        cap("groups", self.nodes.len() + 1, self.limits.max_groups)?;
        if let Some(p) = parent {
            if !self.contains(&p) {
                return Err(TreeError::UnknownParent(p));
            }
            let depth = self.depth_of(&p)? + 1;
            if depth > self.limits.max_depth.min(MAX_DEPTH) {
                return Err(TreeError::TooDeep {
                    group: id,
                    depth,
                    max: self.limits.max_depth.min(MAX_DEPTH),
                });
            }
            if let Some(node) = self.nodes.get_mut(&p) {
                node.children.insert(id);
            }
        }
        self.nodes.insert(
            id,
            Node {
                parent,
                ..Node::default()
            },
        );
        Ok(())
    }

    /// Adds a direct member. `Ok(false)` when the member was there already.
    ///
    /// # Errors
    ///
    /// `UnknownGroup`, `TooMany` (`members-per-group`).
    pub fn add_member(&mut self, group: &GroupId, member: MemberId) -> Result<bool, TreeError> {
        let max = self.limits.max_members_per_group;
        let node = self
            .nodes
            .get_mut(group)
            .ok_or(TreeError::UnknownGroup(*group))?;
        if node.members.contains(&member) {
            return Ok(false);
        }
        cap("members-per-group", node.members.len() + 1, max)?;
        Ok(node.members.insert(member))
    }

    /// Removes a direct member. `Ok(false)` when the member was not there.
    ///
    /// # Errors
    ///
    /// `UnknownGroup`.
    pub fn remove_member(&mut self, group: &GroupId, member: &MemberId) -> Result<bool, TreeError> {
        let node = self
            .nodes
            .get_mut(group)
            .ok_or(TreeError::UnknownGroup(*group))?;
        Ok(node.members.remove(member))
    }

    /// Removes a group that has no child groups. Its members go with it.
    ///
    /// # Errors
    ///
    /// `UnknownGroup`, `HasChildren`.
    pub fn remove_group(&mut self, id: &GroupId) -> Result<(), TreeError> {
        let node = self.nodes.get(id).ok_or(TreeError::UnknownGroup(*id))?;
        if !node.children.is_empty() {
            return Err(TreeError::HasChildren(*id));
        }
        let parent = node.parent;
        self.nodes.remove(id);
        if let Some(node) = parent.and_then(|p| self.nodes.get_mut(&p)) {
            node.children.remove(id);
        }
        Ok(())
    }

    /// Moves a group, with its subtree, under another parent (or to the top).
    ///
    /// # Errors
    ///
    /// `UnknownGroup`, `UnknownParent`, `Cycle` (the new parent is the group or below it),
    /// `TooDeep`.
    pub fn move_group(
        &mut self,
        id: &GroupId,
        new_parent: Option<GroupId>,
    ) -> Result<(), TreeError> {
        if !self.contains(id) {
            return Err(TreeError::UnknownGroup(*id));
        }
        let max = self.limits.max_depth.min(MAX_DEPTH);
        if let Some(p) = new_parent {
            if !self.contains(&p) {
                return Err(TreeError::UnknownParent(p));
            }
            if self.path_up(&p)?.contains(id) {
                return Err(TreeError::Cycle(*id));
            }
            let depth = self.depth_of(&p)? + 1 + self.height_of(id);
            if depth > max {
                return Err(TreeError::TooDeep {
                    group: *id,
                    depth,
                    max,
                });
            }
        } else {
            let depth = self.height_of(id);
            if depth > max {
                return Err(TreeError::TooDeep {
                    group: *id,
                    depth,
                    max,
                });
            }
        }
        let old = self.parent(id);
        if let Some(node) = old.and_then(|o| self.nodes.get_mut(&o)) {
            node.children.remove(id);
        }
        if let Some(node) = new_parent.and_then(|p| self.nodes.get_mut(&p)) {
            node.children.insert(*id);
        }
        if let Some(node) = self.nodes.get_mut(id) {
            node.parent = new_parent;
        }
        Ok(())
    }

    /// The shape of these rows: every group with its parent, and every direct membership. The
    /// rows may come in any order. A member of a group that is not in the rows is an error.
    ///
    /// # Errors
    ///
    /// `DuplicateGroup`, `UnknownParent`, `Cycle`, `TooDeep`, `UnknownGroup` (a membership of a
    /// group that is not in the rows), `TooMany`.
    pub fn from_rows(
        groups: &[(GroupId, Option<GroupId>)],
        memberships: &[(GroupId, MemberId)],
        limits: TreeLimits,
    ) -> Result<Shape, TreeError> {
        cap("groups", groups.len(), limits.max_groups)?;
        let parents: BTreeMap<GroupId, Option<GroupId>> = groups.iter().copied().collect();
        if parents.len() != groups.len() {
            let mut seen = BTreeSet::new();
            for (id, _) in groups {
                if !seen.insert(*id) {
                    return Err(TreeError::DuplicateGroup(*id));
                }
            }
        }
        // The depth of each group, by a bounded walk up through the rows.
        let max = limits.max_depth.min(MAX_DEPTH);
        let mut ordered: Vec<(usize, GroupId)> = Vec::with_capacity(groups.len());
        for (id, _) in groups {
            let mut depth = 0;
            let mut at = *id;
            let mut seen = vec![*id];
            while let Some(Some(parent)) = parents.get(&at) {
                if !parents.contains_key(parent) {
                    return Err(TreeError::UnknownParent(*parent));
                }
                if seen.contains(parent) {
                    return Err(TreeError::Cycle(*parent));
                }
                depth += 1;
                if depth > max {
                    return Err(TreeError::TooDeep {
                        group: *id,
                        depth,
                        max,
                    });
                }
                seen.push(*parent);
                at = *parent;
            }
            ordered.push((depth, *id));
        }
        ordered.sort();
        let mut shape = Shape::with_limits(limits);
        for (_, id) in ordered {
            let parent = parents.get(&id).copied().flatten();
            shape.add_group(id, parent)?;
        }
        for (group, member) in memberships {
            shape.add_member(group, *member)?;
        }
        Ok(shape)
    }
}

#[cfg(test)]
#[path = "shape_test.rs"]
mod shape_test;
