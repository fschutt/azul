//! The groups half: SCIM groups into `group_create` and `group_move` proposals and refusals.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Kind, WorkspaceGroup, MAX_LEVELS};

/// A group the IdP sent, with what the admins have mapped.
///
/// Implements planning/tables.md 6.9 (`scim_group`).
///
/// Caller: `plan_groups`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScimGroup {
    /// The IdP's id of the group.
    pub external_id: String,
    /// The name, opened by the admins' key.
    pub name: String,
    /// The IdP's parent group, when it sends one.
    pub parent_external_id: Option<String>,
    /// The workspace group this one mirrors, once an admin mapped it.
    pub group_id: Option<String>,
    /// The admin said that this group is the everyone group of the workspace.
    pub as_everyone: bool,
}

/// A `scim_membership` row whose member is a group: the same fact as `parent_external_id`, seen from
/// the parent.
///
/// Implements planning/tables.md 6.9 (`scim_membership`, `member_kind` = `group`).
///
/// Caller: `plan_groups`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NestedMember {
    /// The parent.
    pub group_external_id: String,
    /// The nested group.
    pub member_external_id: String,
}

/// What an admin is asked to approve for a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupProposal {
    /// Make the group. The admin picks the kind; it is a department until then.
    Create {
        /// The IdP's id of the group.
        external_id: String,
        /// The name.
        name: String,
        /// The workspace group it goes into; `None` on the top level.
        parent: Option<String>,
        /// The IdP's parent when it is not mapped yet, so that the admin sees what the group waits for.
        waiting_for: Option<String>,
        /// The admin marked the group as the everyone group.
        as_everyone: bool,
    },
    /// Move a mapped group under another.
    Move {
        /// The IdP's id of the group.
        external_id: String,
        /// The workspace group.
        group_id: String,
        /// The workspace group it goes into.
        parent: String,
    },
}

/// Why the rules refuse a group.
///
/// Implements planning/architecture.md section 5.11 ("a proposal the rules refuse is shown to the
/// admin with the reason").
///
/// Caller: `Refusal::reason`; the proposal list of AzWorkspace shows `word()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// The tree is deeper than [`MAX_LEVELS`], or the move would make it so.
    TooDeep,
    /// The group would sit in a project.
    InProject,
    /// The group would sit in the everyone group.
    InEveryone,
    /// A group of this kind does not fit in the parent (a team holds no department), or the everyone
    /// group would get a parent.
    KindDoesNotFit,
    /// The group is on a loop of parents, hangs off one, or would move into its own subtree.
    Cycle,
    /// The workspace has an everyone group already, or another group is marked as one.
    SecondEveryone,
    /// The IdP named a parent it never sent.
    UnknownParent,
    /// `parent_external_id` and a nested-member row name different parents.
    ParentConflict,
    /// Two nested-member rows name two parents: a tree has one.
    TwoParents,
    /// A group above this one is refused for one of the reasons above.
    ParentRefused,
    /// The group is mapped to a workspace group that is not there.
    MappedGroupGone,
    /// A sibling of the target has the name already.
    NameTaken,
    /// The team log moves a group only under another group: a top-level group stays on the top level,
    /// and a group does not move to it.
    TopLevel,
}

impl Reason {
    /// The stable machine word of the reason, for the proposal list.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Reason::TooDeep => "too_deep",
            Reason::InProject => "in_project",
            Reason::InEveryone => "in_everyone",
            Reason::KindDoesNotFit => "kind_does_not_fit",
            Reason::Cycle => "cycle",
            Reason::SecondEveryone => "second_everyone",
            Reason::UnknownParent => "unknown_parent",
            Reason::ParentConflict => "parent_conflict",
            Reason::TwoParents => "two_parents",
            Reason::ParentRefused => "parent_refused",
            Reason::MappedGroupGone => "mapped_group_gone",
            Reason::NameTaken => "name_taken",
            Reason::TopLevel => "top_level",
        }
    }
}

/// A group the rules refuse, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The IdP's id of the group.
    pub external_id: String,
    /// Why.
    pub reason: Reason,
}

/// A mapped group whose parent the IdP names and nobody mapped yet. Nothing is known about where it
/// belongs, so nothing is proposed. It is listed so that the admin sees what to map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The IdP's id of the group.
    pub external_id: String,
    /// The IdP's id of the parent that is not mapped.
    pub parent_external_id: String,
}

/// The proposals, the refusals and the waiting groups of one look at the IdP's groups.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct GroupPlan {
    /// The creates, parents before children, then the moves.
    pub proposals: Vec<GroupProposal>,
    /// By the IdP's id.
    pub refusals: Vec<Refusal>,
    /// By the IdP's id.
    pub waiting: Vec<Waiting>,
}

type Parents = BTreeMap<String, Result<Option<String>, Reason>>;

/// The parent of every SCIM group as the IdP gives it: from `parent_external_id`, from the
/// nested-member rows, or the reason why the two do not make one parent.
fn parents(groups: &BTreeMap<&str, &ScimGroup>, nested: &[NestedMember]) -> Parents {
    let mut from_rows: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in nested {
        from_rows
            .entry(row.member_external_id.as_str())
            .or_default()
            .insert(row.group_external_id.as_str());
    }
    let mut out = BTreeMap::new();
    for (id, group) in groups {
        let rows = from_rows.get(id);
        let first_row = rows.and_then(|rows| rows.iter().next().copied());
        let answer = match (&group.parent_external_id, rows) {
            (_, Some(rows)) if rows.len() > 1 => Err(Reason::TwoParents),
            (Some(parent), _) if first_row.is_some_and(|row| row != parent.as_str()) => {
                Err(Reason::ParentConflict)
            }
            (Some(parent), _) => Ok(Some(parent.clone())),
            (None, _) => Ok(first_row.map(str::to_string)),
        };
        out.insert((*id).to_string(), answer);
    }
    out
}

/// The levels of the chain of parents from `start` up, `start` included, or why there is none.
fn chain(start: &str, parent_of: &Parents) -> Result<usize, Reason> {
    let mut at = start;
    let mut levels = 1usize;
    loop {
        let own = at == start;
        match parent_of.get(at) {
            None => {
                return Err(if own {
                    Reason::UnknownParent
                } else {
                    Reason::ParentRefused
                })
            }
            Some(Err(reason)) => return Err(if own { *reason } else { Reason::ParentRefused }),
            Some(Ok(None)) => return Ok(levels),
            Some(Ok(Some(next))) => {
                if !parent_of.contains_key(next.as_str()) {
                    return Err(if own {
                        Reason::UnknownParent
                    } else {
                        Reason::ParentRefused
                    });
                }
                levels += 1;
                if levels > parent_of.len() + 1 {
                    return Err(Reason::Cycle);
                }
                at = next.as_str();
            }
        }
    }
}

/// The level of a group of the workspace: a top-level group is level 1. `None` when the chain loops
/// or leaves the list.
fn workspace_level(id: &str, by_id: &BTreeMap<&str, &WorkspaceGroup>) -> Option<usize> {
    let mut at = id;
    let mut levels = 1usize;
    while let Some(group) = by_id.get(at) {
        match &group.parent {
            None => return Some(levels),
            Some(parent) => {
                levels += 1;
                if levels > by_id.len() + 1 {
                    return None;
                }
                at = parent.as_str();
            }
        }
    }
    None
}

/// The levels below a group of the workspace: 0 for a group that holds none.
fn height_below(id: &str, workspace: &[WorkspaceGroup]) -> usize {
    let mut height = 0usize;
    let mut level: BTreeSet<&str> = BTreeSet::from([id]);
    for _ in 0..workspace.len() {
        let next: BTreeSet<&str> = workspace
            .iter()
            .filter(|g| g.parent.as_deref().is_some_and(|p| level.contains(p)))
            .map(|g| g.id.as_str())
            .collect();
        if next.is_empty() {
            break;
        }
        height += 1;
        level = next;
    }
    height
}

/// Whether `id` is `root` or lies below it in the workspace.
fn in_subtree(id: &str, root: &str, by_id: &BTreeMap<&str, &WorkspaceGroup>) -> bool {
    let mut at = id;
    for _ in 0..=by_id.len() {
        if at == root {
            return true;
        }
        match by_id.get(at).and_then(|g| g.parent.as_deref()) {
            Some(parent) => at = parent,
            None => return false,
        }
    }
    true
}

fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// What to propose for the IdP's groups, given the workspace's groups.
///
/// `scim` is every group the IdP sent, `nested` the `scim_membership` rows whose member is a group,
/// `workspace` the groups of the team log's state. The result does not depend on the order of the
/// input.
///
/// Implements planning/architecture.md section 5.11 ("Nested groups of the IdP keep their shape, as
/// proposals") and the rules of the team log's `group_create` and `group_move`.
///
/// Caller: the identity service, after each SCIM push.
#[must_use]
pub fn plan_groups(
    scim: &[ScimGroup],
    nested: &[NestedMember],
    workspace: &[WorkspaceGroup],
) -> GroupPlan {
    let by_ext: BTreeMap<&str, &ScimGroup> =
        scim.iter().map(|g| (g.external_id.as_str(), g)).collect();
    let by_id: BTreeMap<&str, &WorkspaceGroup> =
        workspace.iter().map(|g| (g.id.as_str(), g)).collect();
    let parent_of = parents(&by_ext, nested);
    let everyone: Option<&str> = workspace
        .iter()
        .find(|g| g.kind == Kind::Everyone)
        .map(|g| g.id.as_str());
    let mut plan = GroupPlan::default();
    // the order of the creates: by level, so that a parent comes before its children
    let mut order: Vec<(usize, &str)> = Vec::new();
    for id in by_ext.keys() {
        match chain(id, &parent_of) {
            Ok(levels) if levels > MAX_LEVELS => plan.refusals.push(Refusal {
                external_id: (*id).to_string(),
                reason: Reason::TooDeep,
            }),
            Ok(levels) => order.push((levels, id)),
            Err(reason) => plan.refusals.push(Refusal {
                external_id: (*id).to_string(),
                reason,
            }),
        }
    }
    order.sort_unstable();
    let mut taken: BTreeSet<(Option<String>, String)> = BTreeSet::new();
    let mut everyone_claimed = false;
    let mut moves: Vec<GroupProposal> = Vec::new();
    for (_, id) in order {
        let Some(group) = by_ext.get(id).copied() else {
            continue;
        };
        match one(
            group,
            id,
            &parent_of,
            &by_ext,
            &by_id,
            workspace,
            everyone,
            &mut taken,
            &mut everyone_claimed,
        ) {
            Ok(Step::Create(proposal)) => plan.proposals.push(proposal),
            Ok(Step::Move(proposal)) => moves.push(proposal),
            Ok(Step::Waiting(parent)) => plan.waiting.push(Waiting {
                external_id: id.to_string(),
                parent_external_id: parent,
            }),
            Ok(Step::Same) => {}
            Err(reason) => plan.refusals.push(Refusal {
                external_id: id.to_string(),
                reason,
            }),
        }
    }
    plan.proposals.append(&mut moves);
    plan.refusals
        .sort_by(|a, b| a.external_id.cmp(&b.external_id));
    plan.waiting
        .sort_by(|a, b| a.external_id.cmp(&b.external_id));
    plan
}

enum Step {
    Create(GroupProposal),
    Move(GroupProposal),
    Waiting(String),
    Same,
}

#[allow(clippy::too_many_arguments)]
fn one(
    group: &ScimGroup,
    id: &str,
    parent_of: &Parents,
    by_ext: &BTreeMap<&str, &ScimGroup>,
    by_id: &BTreeMap<&str, &WorkspaceGroup>,
    workspace: &[WorkspaceGroup],
    everyone: Option<&str>,
    taken: &mut BTreeSet<(Option<String>, String)>,
    everyone_claimed: &mut bool,
) -> Result<Step, Reason> {
    let mapped = match &group.group_id {
        Some(gid) => Some(*by_id.get(gid.as_str()).ok_or(Reason::MappedGroupGone)?),
        None => None,
    };
    let parent_ext: Option<String> = parent_of
        .get(id)
        .and_then(|p| p.as_ref().ok())
        .and_then(Clone::clone);
    let parent_id: Option<String> = parent_ext
        .as_deref()
        .and_then(|p| by_ext.get(p))
        .and_then(|p| p.group_id.clone());
    let waiting_for = parent_ext.clone().filter(|_| parent_id.is_none());
    if group.as_everyone {
        let is_the_one = mapped.is_some_and(|m| Some(m.id.as_str()) == everyone);
        if (everyone.is_some() && !is_the_one) || *everyone_claimed {
            return Err(Reason::SecondEveryone);
        }
        if parent_ext.is_some() {
            return Err(Reason::KindDoesNotFit);
        }
        *everyone_claimed = true;
    }
    if let Some(m) = mapped {
        if m.kind == Kind::Everyone && parent_ext.is_some() {
            return Err(Reason::KindDoesNotFit);
        }
    }
    let height = mapped.map_or(0, |m| height_below(&m.id, workspace));
    if let Some(pid) = &parent_id {
        let parent = by_id.get(pid.as_str()).ok_or(Reason::MappedGroupGone)?;
        match parent.kind {
            Kind::Project => return Err(Reason::InProject),
            Kind::Everyone => return Err(Reason::InEveryone),
            Kind::Team | Kind::Department => {}
        }
        if let Some(m) = mapped {
            if !m.kind.fits_in(parent.kind) {
                return Err(Reason::KindDoesNotFit);
            }
            if in_subtree(pid, &m.id, by_id) {
                return Err(Reason::Cycle);
            }
        }
        let level = workspace_level(pid, by_id).ok_or(Reason::TooDeep)?;
        if level + 1 + height > MAX_LEVELS {
            return Err(Reason::TooDeep);
        }
    }
    let target = parent_id.clone();
    let key = (target.clone(), name_key(&group.name));
    let name_is_free = |taken: &BTreeSet<(Option<String>, String)>| {
        let here = mapped.map(|m| m.id.as_str());
        let sibling = workspace.iter().any(|w| {
            w.parent == target && Some(w.id.as_str()) != here && name_key(&w.name) == key.1
        });
        !sibling && !taken.contains(&key)
    };
    match mapped {
        None => {
            if waiting_for.is_none() && !name_is_free(taken) {
                return Err(Reason::NameTaken);
            }
            taken.insert(key);
            Ok(Step::Create(GroupProposal::Create {
                external_id: id.to_string(),
                name: group.name.clone(),
                parent: parent_id,
                waiting_for,
                as_everyone: group.as_everyone,
            }))
        }
        Some(m) => {
            if let Some(parent) = waiting_for {
                return Ok(Step::Waiting(parent));
            }
            if m.parent == parent_id {
                return Ok(Step::Same);
            }
            // the team log moves a group under another group only
            let Some(new_parent) = parent_id else {
                return Err(Reason::TopLevel);
            };
            if m.parent.is_none() {
                return Err(Reason::TopLevel);
            }
            if !name_is_free(taken) {
                return Err(Reason::NameTaken);
            }
            taken.insert(key);
            Ok(Step::Move(GroupProposal::Move {
                external_id: id.to_string(),
                group_id: m.id.clone(),
                parent: new_parent,
            }))
        }
    }
}
