//! Groups, subgroups, who is in them, and who may do what: the saved model and its queries.
//!
//! A workspace has people. People are put into groups. Groups nest like departments: a team
//! inside a department, a project inside a team. This module is the data of that and the questions
//! the screens ask. The commands that change it are in [`crate::groups_ops`], the rules that only
//! get stricter down the tree are in [`crate::group_policy`], the directory other apps read is in
//! [`crate::groups_directory`].
//!
//! The rules in one place:
//! - A group has a kind: department, team, project, or the one fixed group "everyone".
//!   A department sits in no group or in a department. A team sits in no group, a department or a
//!   team. A project sits in no group, a department or a team, and holds no group itself.
//!   "Everyone" sits in no group and holds none. Every active person who is not a guest is in it,
//!   with no row saved.
//! - Membership goes up. A person in a subgroup is also in every group above it. Rows hold only the
//!   direct memberships. One switch of the owner keeps a guest in the groups it was put into: then
//!   a guest counts for no group above (`Groups::guest_membership_goes_up`).
//! - Rights go down. An admin or owner of a group acts on that group and all below it. A member of
//!   a subgroup gets no right in a group above. Owners and admins of the workspace act everywhere.
//! - A membership may end on a day. From that day it counts as gone. So may a project: from its day on only its owners are in it
//!   ([`crate::groups_end`]).
//! - Every list has a cap. A cap is a refusal with words, never a crash. Loading keeps what fits
//!   and says what it dropped.
//!
//! The saved data has no clock and no secret. The caller passes today as a day number
//! ([`day_of`]). The same model maps one to one onto the team log's ops (`group_create`,
//! `group_member`, `group_move`, `policy_set` on a group), so a workspace that later gets a team log
//! is imported, not rebuilt.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Id, Person, Role, Workspace},
    group_policy::{resolve, EffectivePolicy, Policy, PolicyPatch},
    limits::Limits,
    words::{Outcome, Words},
};

/// The id of the one fixed group "everyone".
pub const EVERYONE_ID: &str = "grp-everyone";

/// The longest walk up or down the tree. A longer chain, or a loop, is a damaged file: the walk
/// stops, and loading repairs it.
pub const MAX_WALK: usize = 64;

/// The furthest end day a membership may have, counted from today: ten years.
pub const MAX_EXPIRY_DAYS: u32 = 3650;

/// Today as a day number: whole days since 1970-01-01, from the unix time in seconds.
#[must_use]
pub fn day_of(unix_seconds: u64) -> u32 {
    u32::try_from(unix_seconds / 86_400).unwrap_or(u32::MAX)
}

/// What a group is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroupKind {
    /// A working group.
    Team,
    /// A department: the usual place for an admin of a part of the company.
    Department,
    /// A project: holds no group, may take guests, may end.
    Project,
    /// Every active person who is not a guest. One, fixed.
    Everyone,
}

impl GroupKind {
    /// Whether a group of this kind may sit directly in a group of kind `parent`.
    #[must_use]
    pub fn fits_in(self, parent: GroupKind) -> bool {
        match (parent, self) {
            (GroupKind::Everyone, _) | (GroupKind::Project, _) | (_, GroupKind::Everyone) => false,
            (GroupKind::Department, _) => true,
            (GroupKind::Team, GroupKind::Department) => false,
            (GroupKind::Team, _) => true,
        }
    }
}

impl GroupKind {
    /// The name of the kind, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            GroupKind::Team => "azworkspace-groups-kind-team",
            GroupKind::Department => "azworkspace-groups-kind-department",
            GroupKind::Project => "azworkspace-groups-kind-project",
            GroupKind::Everyone => "azworkspace-groups-kind-everyone",
        })
    }
}

/// Whether a group takes members.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GroupState {
    /// Takes members.
    Active,
    /// Takes no new member. Still listed. Can be restored.
    Archived,
}

/// What a person is in one group. The order is the order of power.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GroupRole {
    /// Is in the group.
    Member,
    /// Also adds and removes people, makes groups inside, renames and moves them.
    Admin,
    /// Also names admins and owners, archives and deletes.
    Owner,
}

impl GroupState {
    /// The name of the state, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            GroupState::Active => "azworkspace-groups-state-active",
            GroupState::Archived => "azworkspace-groups-state-archived",
        })
    }
}

impl GroupRole {
    /// The name of the role in a group, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            GroupRole::Member => "azworkspace-groups-role-member",
            GroupRole::Admin => "azworkspace-groups-role-admin",
            GroupRole::Owner => "azworkspace-groups-role-owner",
        })
    }
}

/// A group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    /// The id, `grp-<n>`.
    pub id: Id,
    /// The group above. `None` for a group on the top level.
    pub parent: Option<Id>,
    /// The name. Empty for "everyone": the screens show their own word for it.
    pub name: String,
    /// The kind.
    pub kind: GroupKind,
    /// Whether it takes members.
    pub state: GroupState,
    /// A project ends on this day ([`crate::groups_end`]). `None`: no end.
    #[serde(default)]
    pub ends_on: Option<u32>,
    /// The rules this group makes stricter.
    #[serde(default)]
    pub policy: PolicyPatch,
}

/// One person in one group, directly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Membership {
    /// The group.
    pub group: Id,
    /// The person's id.
    pub person: String,
    /// The role in this group.
    pub role: GroupRole,
    /// The id of the person who added them.
    pub added_by: String,
    /// The day it was added.
    pub added_on: u32,
    /// The day it ends. `None`: no end.
    #[serde(default)]
    pub expires_on: Option<u32>,
}

impl Membership {
    /// Whether it has not ended itself by `today`. Whether it counts says [`Groups::counts`]: a project can end too.
    #[must_use]
    pub(crate) fn counts_on(&self, today: u32) -> bool {
        self.expires_on.is_none_or(|end| end > today)
    }
}

/// All groups of a workspace and who is in them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Groups {
    /// The groups. "Everyone" is always among them.
    #[serde(default)]
    pub groups: Vec<Group>,
    /// The direct memberships.
    #[serde(default)]
    pub memberships: Vec<Membership>,
    /// The next number for an id.
    #[serde(default = "first_number")]
    pub counter: u64,
    /// Goes up by one with every change. The directory's version is made from it.
    #[serde(default)]
    pub rev: u64,
    /// The workspace's own rules: what the groups make stricter.
    #[serde(default)]
    pub account_policy: Policy,
    /// Whether a guest, who was put into a project, counts for the groups above it. On (the
    /// default): membership goes up for everybody, a guest included, so a guest of one project
    /// shows up in the team that holds it. Off: a guest is only in the groups it was put into.
    #[serde(default = "yes")]
    pub guest_membership_goes_up: bool,
}

fn first_number() -> u64 {
    1
}

fn yes() -> bool {
    true
}

/// The group "everyone".
fn everyone() -> Group {
    Group { id: EVERYONE_ID.to_string(), parent: None, name: String::new(), kind: GroupKind::Everyone, state: GroupState::Active, ends_on: None, policy: PolicyPatch::default() }
}

impl Default for Groups {
    fn default() -> Groups {
        Groups { groups: vec![everyone()], memberships: Vec::new(), counter: 1, rev: 0, account_policy: Policy::default(), guest_membership_goes_up: true }
    }
}

/// Which members a list holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closure {
    /// Only the people put into this group.
    Direct,
    /// Also the people of every group below it.
    Effective,
}

/// One person in a group, for a list on a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberView {
    /// The person's id.
    pub person: String,
    /// The role in the group. A person that is in only through a subgroup is a member.
    pub role: GroupRole,
    /// The day the membership ends.
    pub expires_on: Option<u32>,
    /// The id of the person who added them. Empty for a person who is in through a subgroup.
    pub added_by: String,
    /// The day it was added.
    pub added_on: u32,
    /// The subgroup they are in through, when they are not put into this group itself.
    pub via: Option<Id>,
}

/// One group of a person, for a list on a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupOfPerson {
    /// The group.
    pub group: Id,
    /// The role there. `Member` when the person is in through a subgroup.
    pub role: GroupRole,
    /// The subgroup they are in through, when they are not put into this group itself.
    pub via: Option<Id>,
}

impl Groups {
    /// The group with this id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.id == id)
    }

    /// The groups directly below `id`, in the order they were made.
    #[must_use]
    pub fn children(&self, id: &str) -> Vec<&Group> {
        self.groups.iter().filter(|g| g.parent.as_deref() == Some(id) && g.id != id).collect()
    }

    /// The groups on the top level, in the order they were made.
    #[must_use]
    pub fn top_level(&self) -> Vec<&Group> {
        self.groups.iter().filter(|g| g.parent.is_none()).collect()
    }

    /// The groups from the top down to `id`, `id` last. Empty for an unknown group. A loop is cut.
    #[must_use]
    pub fn path_from_top(&self, id: &str) -> Vec<&Group> {
        let mut path: Vec<&Group> = Vec::new();
        let mut current = self.get(id);
        while let Some(group) = current {
            if path.len() >= MAX_WALK || path.iter().any(|g| g.id == group.id) {
                break;
            }
            path.push(group);
            current = group.parent.as_deref().and_then(|p| self.get(p));
        }
        path.reverse();
        path
    }

    /// How many groups lie above `id`. `None` for an unknown group or a damaged chain.
    #[must_use]
    pub fn depth_of(&self, id: &str) -> Option<usize> {
        let mut depth = 0usize;
        let mut current = self.get(id)?;
        while let Some(parent) = current.parent.as_deref() {
            depth += 1;
            if depth > MAX_WALK || parent == current.id {
                return None;
            }
            current = self.get(parent)?;
        }
        Some(depth)
    }

    /// Whether `id` is `root` or lies below it.
    #[must_use]
    pub fn is_in_subtree(&self, id: &str, root: &str) -> bool {
        self.path_from_top(id).iter().any(|g| g.id == root)
    }

    /// Every group below `id`, `id` not included, nearest first. A loop is cut.
    #[must_use]
    pub fn descendants(&self, id: &str) -> Vec<&Group> {
        let mut found: Vec<&Group> = Vec::new();
        let mut level: Vec<&str> = vec![id];
        let mut walked = 0usize;
        while !level.is_empty() && walked <= MAX_WALK {
            let mut next: Vec<&str> = Vec::new();
            for parent in level {
                for child in self.children(parent) {
                    if child.id != id && !found.iter().any(|g| g.id == child.id) {
                        found.push(child);
                        next.push(&child.id);
                    }
                }
            }
            level = next;
            walked += 1;
        }
        found
    }

    /// The levels below `id`: 0 for a group with no group in it.
    #[must_use]
    pub fn height_below(&self, id: &str) -> usize {
        let Some(base) = self.depth_of(id) else { return 0 };
        self.descendants(id).iter().filter_map(|g| self.depth_of(&g.id)).max().map_or(0, |deepest| deepest.saturating_sub(base))
    }

    /// The direct membership of `person` in `group`, whatever its end day.
    #[must_use]
    pub fn membership(&self, group: &str, person: &str) -> Option<&Membership> {
        self.memberships.iter().find(|m| m.group == group && m.person == person)
    }

    /// The direct memberships of a group that count on `today`.
    #[must_use]
    pub fn direct_members(&self, group: &str, today: u32) -> Vec<&Membership> {
        self.memberships.iter().filter(|m| m.group == group && self.counts(m, today)).collect()
    }

    /// The direct memberships of a person that count on `today`.
    #[must_use]
    pub fn direct_groups(&self, person: &str, today: u32) -> Vec<&Membership> {
        self.memberships.iter().filter(|m| m.person == person && self.counts(m, today)).collect()
    }

    /// The role `person` has in `group` or in a group above it: the highest. `None`: no role there.
    #[must_use]
    pub fn role_over(&self, group: &str, person: &str, today: u32) -> Option<GroupRole> {
        self.path_from_top(group).iter().filter_map(|g| self.membership(&g.id, person).filter(|m| self.counts(m, today)).map(|m| m.role)).max()
    }

    /// The rules that hold for a group. `None` for an unknown group.
    #[must_use]
    pub fn effective_policy(&self, id: &str) -> Option<EffectivePolicy> {
        let path = self.path_from_top(id);
        if path.is_empty() {
            return None;
        }
        let steps: Vec<(&str, &PolicyPatch)> = path.iter().map(|g| (g.id.as_str(), &g.policy)).collect();
        Some(resolve(&self.account_policy, &steps, id))
    }

    pub(crate) fn next_id(&mut self) -> Id {
        loop {
            let id = format!("grp-{}", self.counter);
            self.counter += 1;
            if self.get(&id).is_none() {
                return id;
            }
        }
    }
}

/// Who acts, when, and under which caps. Passed to every command.
#[derive(Clone, Copy, Debug)]
pub struct GroupCtx<'a> {
    /// The id of the person who acts, or `account:ID`.
    pub actor: &'a str,
    /// Today, as a day number ([`day_of`]).
    pub today: u32,
    /// The caps.
    pub limits: &'a Limits,
}

/// What a person may try to do with groups. The permission table lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupAction {
    /// Make a group inside another, or on the top level.
    CreateGroup,
    /// Rename a group.
    RenameGroup,
    /// Move a group, and what is in it, under another.
    MoveGroup,
    /// Archive or restore a group.
    ArchiveGroup,
    /// Delete an empty group.
    DeleteGroup,
    /// Put a person into a group.
    AddMember,
    /// Take a person out of a group.
    RemoveMember,
    /// Name an admin or an owner, or take that away.
    SetMemberRole,
    /// Make the rules of a group stricter.
    SetPolicy,
    /// Set the day on which a project ends, move it or take it away.
    EndProject,
}

/// Who may do each action: the least role in the group (or in a group above it) and the least
/// role in the workspace. A workspace admin or owner acts on every group. This is the permission
/// table of the group screen, read only in this version.
pub static GROUP_PERMISSIONS: [(GroupAction, GroupRole, Role); 10] = [
    (GroupAction::CreateGroup, GroupRole::Admin, Role::Admin),
    (GroupAction::RenameGroup, GroupRole::Admin, Role::Admin),
    (GroupAction::MoveGroup, GroupRole::Admin, Role::Admin),
    (GroupAction::ArchiveGroup, GroupRole::Owner, Role::Admin),
    (GroupAction::DeleteGroup, GroupRole::Owner, Role::Admin),
    (GroupAction::AddMember, GroupRole::Admin, Role::Admin),
    (GroupAction::RemoveMember, GroupRole::Admin, Role::Admin),
    (GroupAction::SetMemberRole, GroupRole::Owner, Role::Admin),
    (GroupAction::SetPolicy, GroupRole::Admin, Role::Admin),
    // The day takes the access of the admins too, so none of them may move it.
    (GroupAction::EndProject, GroupRole::Owner, Role::Admin),
];

impl GroupAction {
    /// The label of the action, as a localization key.
    #[must_use]
    pub fn label(self) -> Words {
        Words::new(match self {
            GroupAction::CreateGroup => "azworkspace-groups-act-create",
            GroupAction::RenameGroup => "azworkspace-groups-act-rename",
            GroupAction::MoveGroup => "azworkspace-groups-act-move",
            GroupAction::ArchiveGroup => "azworkspace-groups-act-archive",
            GroupAction::DeleteGroup => "azworkspace-groups-act-delete",
            GroupAction::AddMember => "azworkspace-groups-act-add",
            GroupAction::RemoveMember => "azworkspace-groups-act-remove",
            GroupAction::SetMemberRole => "azworkspace-groups-act-role",
            GroupAction::SetPolicy => "azworkspace-groups-act-policy",
            GroupAction::EndProject => "azworkspace-groups-act-end",
        })
    }

    /// The least role in a group that may do this, and the least role in the workspace.
    #[must_use]
    pub fn least(self) -> (GroupRole, Role) {
        GROUP_PERMISSIONS.iter().find(|(a, _, _)| *a == self).map_or((GroupRole::Owner, Role::Owner), |(_, g, r)| (*g, *r))
    }
}

/// One line of the permission table of groups, for the read-only screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionRow {
    /// What it is about.
    pub label: Words,
    /// The least role in the group.
    pub group_role: GroupRole,
    /// The least role in the workspace, who may do it in every group.
    pub workspace_role: Role,
}

/// The permission table of groups, one row per action.
#[must_use]
pub fn permission_rows() -> Vec<PermissionRow> {
    GROUP_PERMISSIONS.iter().map(|(a, g, r)| PermissionRow { label: a.label(), group_role: *g, workspace_role: *r }).collect()
}

/// Whether the person may do the action, and the one place that says it.
fn allowed(least_group: GroupRole, least_workspace: Role, role: Role, role_over_target: Option<GroupRole>) -> bool {
    if role == Role::Guest {
        return false;
    }
    role >= least_workspace || role_over_target.is_some_and(|r| r >= least_group)
}

impl Workspace {
    /// The role `actor` acts with: the one of the person with this id, or owner for the account that made the workspace and is none of
    /// the people (`account:ID`, [`Workspace::known_as`]). Nobody else has a role.
    #[must_use]
    pub fn acting_role(&self, actor: &str) -> Option<Role> {
        if let Some(account) = actor.strip_prefix(crate::admin_model::ACCOUNT) {
            return (self.maker.as_deref() == Some(account)).then_some(Role::Owner);
        }
        self.person(actor).map(|person| person.role)
    }

    /// The person with this id, or with this mail address: no id looks like an address.
    #[must_use]
    pub fn person(&self, named: &str) -> Option<&Person> {
        self.people.iter().find(|p| p.is(named))
    }

    /// The person a job or an invitation is about, when they are in the list: by the id, else whoever has the mail address now.
    #[must_use]
    pub fn person_who(&self, who: &crate::admin_model::Who) -> Option<&Person> {
        self.person(&who.id).or_else(|| self.person(who.address.as_deref()?))
    }

    /// The id of the person `named` by an id or a mail address; a name that is nobody's stays as it is, in lower case.
    #[must_use]
    pub fn key_of(&self, named: &str) -> String {
        self.person(named).map_or_else(|| named.to_ascii_lowercase(), |person| person.id.clone())
    }

    /// Whether `c.actor` may do `action` on `target` (the group acted on, or the group a new group
    /// is made in; `None` for the top level).
    ///
    /// # Errors
    ///
    /// The actor is not a person of this workspace (`azworkspace-model-unknown`), or may not do
    /// it (`azworkspace-groups-not-allowed`).
    pub fn can(&self, c: &GroupCtx<'_>, action: GroupAction, target: Option<&str>) -> Outcome<()> {
        let role = self.acting_role(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        let (least_group, least_workspace) = action.least();
        let over = target.and_then(|t| self.groups.role_over(t, &self.key_of(c.actor), c.today));
        if allowed(least_group, least_workspace, role, over) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-groups-not-allowed"))
        }
    }

    /// The actions the actor may do on this group, for the buttons of a screen.
    #[must_use]
    pub fn allowed_actions(&self, c: &GroupCtx<'_>, target: Option<&str>) -> Vec<GroupAction> {
        GROUP_PERMISSIONS.iter().map(|(a, _, _)| *a).filter(|a| self.can(c, *a, target).is_ok()).collect()
    }

    /// The people of a group. `Direct`: only those put into it. `Effective`: also those of every
    /// group below it. For "everyone": every active person who is not a guest.
    #[must_use]
    pub fn members_of(&self, group: &str, closure: Closure, today: u32) -> Vec<MemberView> {
        let Some(found) = self.groups.get(group) else { return Vec::new() };
        if found.kind == GroupKind::Everyone {
            return self
                .people
                .iter()
                .filter(|p| p.role != Role::Guest)
                .map(|p| MemberView { person: p.id.clone(), role: GroupRole::Member, expires_on: None, added_by: String::new(), added_on: 0, via: None })
                .collect();
        }
        let mut out: Vec<MemberView> = self
            .groups
            .direct_members(group, today)
            .into_iter()
            .filter(|m| self.person(&m.person).is_some())
            .map(|m| MemberView { person: m.person.clone(), role: m.role, expires_on: m.expires_on, added_by: m.added_by.clone(), added_on: m.added_on, via: None })
            .collect();
        if closure == Closure::Effective {
            for below in self.groups.descendants(group) {
                for m in self.groups.direct_members(&below.id, today) {
                    // a member of a group below counts here only when its membership goes up
                    let climbs = self.person(&m.person).is_some_and(|p| self.membership_climbs(p));
                    if climbs && !out.iter().any(|v| v.person == m.person) {
                        out.push(MemberView { person: m.person.clone(), role: GroupRole::Member, expires_on: m.expires_on, added_by: String::new(), added_on: 0, via: Some(below.id.clone()) });
                    }
                }
            }
        }
        out
    }

    /// Whether what a person is a member of counts for the groups above it: everybody's does, and a
    /// guest's does unless the owner turned that off ([`Groups::guest_membership_goes_up`]).
    #[must_use]
    pub fn membership_climbs(&self, person: &Person) -> bool {
        person.role != Role::Guest || self.groups.guest_membership_goes_up
    }

    /// The groups of a person. `Direct`: those they were put into. `Effective`: also every group
    /// above those, and "everyone" when it counts for them.
    #[must_use]
    pub fn groups_of(&self, person: &str, closure: Closure, today: u32) -> Vec<GroupOfPerson> {
        let Some(found) = self.person(person) else { return Vec::new() };
        let mut out: Vec<GroupOfPerson> =
            self.groups.direct_groups(&found.id, today).into_iter().filter(|m| self.groups.get(&m.group).is_some()).map(|m| GroupOfPerson { group: m.group.clone(), role: m.role, via: None }).collect();
        if closure == Closure::Effective {
            let direct: Vec<Id> = if self.membership_climbs(found) { out.iter().map(|g| g.group.clone()).collect() } else { Vec::new() };
            for start in direct {
                let path = self.groups.path_from_top(&start);
                for above in path.iter().filter(|g| g.id != start) {
                    if !out.iter().any(|g| g.group == above.id) {
                        out.push(GroupOfPerson { group: above.id.clone(), role: GroupRole::Member, via: Some(start.clone()) });
                    }
                }
            }
            if found.role != Role::Guest {
                if let Some(all) = self.groups.groups.iter().find(|g| g.kind == GroupKind::Everyone) {
                    out.push(GroupOfPerson { group: all.id.clone(), role: GroupRole::Member, via: None });
                }
            }
        }
        out
    }

    /// Whether the person is in the group, directly or through a group below it.
    #[must_use]
    pub fn is_member(&self, person: &str, group: &str, today: u32) -> bool {
        self.groups_of(person, Closure::Effective, today).iter().any(|g| g.group == group)
    }

    /// The rules that hold for one person: the workspace's rules, made stricter by every group the
    /// person is in, directly or through nesting.
    #[must_use]
    pub fn policy_of_person(&self, person: &str, today: u32) -> Policy {
        let mut policy = self.groups.account_policy.clone();
        for g in self.groups_of(person, Closure::Effective, today) {
            if let Some(effective) = self.groups.effective_policy(&g.group) {
                policy = policy.stricter_of(&effective.policy);
            }
        }
        policy
    }

    /// The groups the person is admin or owner of, directly. A person who is a member of the
    /// workspace and admin of a group is a "group admin" in the directory.
    #[must_use]
    pub fn administers(&self, person: &str, today: u32) -> Vec<Id> {
        self.groups.direct_groups(&self.key_of(person), today).into_iter().filter(|m| m.role >= GroupRole::Admin).map(|m| m.group.clone()).collect()
    }

    /// Repairs the groups after a load, and says what was repaired. It makes sure "everyone" is
    /// there once, drops memberships of people or groups that are gone, cuts a loop in the tree,
    /// and drops what is over a cap. Nothing here fails.
    pub fn heal_groups(&mut self, limits: &Limits) -> Vec<Words> {
        let mut notes: Vec<Words> = Vec::new();
        let g = &mut self.groups;
        // "everyone": exactly one, with the fixed id, in no group.
        let before = g.groups.len();
        let mut seen_everyone = false;
        g.groups.retain(|x| {
            if x.kind == GroupKind::Everyone {
                if seen_everyone {
                    return false;
                }
                seen_everyone = true;
            }
            true
        });
        if g.groups.len() != before {
            notes.push(Words::new("azworkspace-groups-heal-everyone"));
        }
        match g.groups.iter_mut().find(|x| x.kind == GroupKind::Everyone) {
            Some(all) => {
                all.id = EVERYONE_ID.to_string();
                all.parent = None;
                all.state = GroupState::Active;
                all.policy = PolicyPatch::default();
                all.name.clear();
            }
            None => g.groups.insert(0, everyone()),
        }
        // the same id twice: the first stays
        let mut ids: Vec<Id> = Vec::new();
        let before = g.groups.len();
        g.groups.retain(|x| {
            if ids.contains(&x.id) {
                false
            } else {
                ids.push(x.id.clone());
                true
            }
        });
        if g.groups.len() != before {
            notes.push(Words::new("azworkspace-groups-heal-duplicate"));
        }
        // over the cap: keep the first ones
        if g.groups.len() > limits.groups {
            let dropped = g.groups.len() - limits.groups;
            g.groups.truncate(limits.groups);
            notes.push(Words::new("azworkspace-groups-heal-cap").arg("count", dropped).arg("max", limits.groups));
        }
        // a parent that is gone: the group goes to the top level. A loop: cut at the group.
        let known: Vec<Id> = g.groups.iter().map(|x| x.id.clone()).collect();
        let mut moved = 0usize;
        for x in &mut g.groups {
            let bad = match &x.parent {
                Some(parent) => !known.contains(parent) || *parent == x.id,
                None => false,
            };
            if bad {
                x.parent = None;
                moved += 1;
            }
        }
        let ids: Vec<Id> = g.groups.iter().map(|x| x.id.clone()).collect();
        for id in ids {
            if g.depth_of(&id).is_none() {
                if let Some(at) = g.index_of(&id) {
                    g.groups[at].parent = None;
                    moved += 1;
                }
            }
        }
        if moved > 0 {
            notes.push(Words::new("azworkspace-groups-heal-parent").arg("count", moved));
        }
        // memberships of groups or people that are gone, of "everyone", and repeats
        let people: Vec<String> = self.people.iter().map(|p| p.id.clone()).collect();
        let g = &mut self.groups;
        let before = g.memberships.len();
        let mut kept: Vec<Membership> = Vec::new();
        for m in std::mem::take(&mut g.memberships) {
            let group_ok = g.groups.iter().any(|x| x.id == m.group && x.kind != GroupKind::Everyone);
            let person_ok = people.contains(&m.person);
            let repeat = kept.iter().any(|k| k.group == m.group && k.person == m.person);
            if group_ok && person_ok && !repeat {
                kept.push(m);
            }
        }
        g.memberships = kept;
        if g.memberships.len() != before {
            notes.push(Words::new("azworkspace-groups-heal-members").arg("count", before - g.memberships.len()));
        }
        if g.memberships.len() > limits.memberships {
            let dropped = g.memberships.len() - limits.memberships;
            g.memberships.truncate(limits.memberships);
            notes.push(Words::new("azworkspace-groups-heal-cap-members").arg("count", dropped).arg("max", limits.memberships));
        }
        if !notes.is_empty() {
            g.rev += 1;
        }
        notes
    }
}
