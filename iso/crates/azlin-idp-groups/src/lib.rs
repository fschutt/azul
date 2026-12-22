//! The identity service's mirror of the IdP's groups (planning/architecture.md section 5.11
//! "Provisioning", "Nested groups"; tables `scim_group`, `scim_membership`, `proposal` in
//! planning/tables.md 6.9; PG-7).
//!
//! The IdP sends groups with a parent and members that are users or groups. This crate turns what it
//! sent, and what the workspace holds now, into **proposals** for the admins and **refusals** with
//! their reasons. It writes no group entry and grants no key: an admin approves a proposal in
//! AzWorkspace, picks the kind of a new group (a mirrored group is a department until then), and the
//! approval is the `group_create` or `group_move` entry of the team log.
//!
//! The rules, each with a test:
//!
//! - A SCIM group with a parent (`parent_external_id`) becomes a `group_create` proposal, and when
//!   its parent changes, a `group_move` proposal. The proposal names the mapped parent group, or
//!   none when the parent is not mapped yet. A mapped group whose parent is not mapped yet is not
//!   moved: nothing is known about where it belongs, and it is listed as waiting.
//! - A `scim_membership` row of kind `group` is the same fact seen from the parent. When it and
//!   `parent_external_id` disagree, or a group has two parents, the group is refused.
//! - A person is proposed only for the groups it is a direct member of. Membership above is
//!   computed by the team log and never mirrored. A person who leaves some groups and enters others
//!   is one `move` proposal, not two.
//! - A proposal the rules refuse is returned as a [`Refusal`] with its [`Reason`], never cut
//!   silently: a tree deeper than [`MAX_LEVELS`], a group that would sit in a project or in the
//!   everyone group, a cycle, a second everyone group, a parent the IdP never sent, a mapped group
//!   that is gone, a name that a sibling already has.
//!
//! Pure logic: no clock, no I/O, no randomness, no hash iteration order (every list is sorted).

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

mod groups;
mod people;

pub use groups::{
    plan_groups, GroupPlan, GroupProposal, NestedMember, Reason, Refusal, ScimGroup, Waiting,
};
pub use people::{plan_people, DirectMember, PersonProposal, ScimUserMember, Wish};

/// The most levels of a tree of groups: a top-level group is level 1. It is the team log's
/// `MAX_GROUP_DEPTH` (16, a top-level group has depth 0) plus one; `azlin-team-apply` has the test
/// that says so.
pub const MAX_LEVELS: usize = 17;

/// What a group of the workspace is for, as the team log says.
///
/// Implements planning/architecture.md section 5.3 (`reg_group.kind`).
///
/// Caller: `WorkspaceGroup::kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A working group.
    Team,
    /// A department.
    Department,
    /// A project: holds no group.
    Project,
    /// Every active member who is not a guest: holds no group, sits in none.
    Everyone,
}

impl Kind {
    /// Whether a group of this kind may sit directly in a group of kind `parent`: the rule of the team
    /// log's `GroupKind::fits_in`. A project and the everyone group hold no group, nothing makes a group
    /// of kind everyone a child, and a team holds no department.
    ///
    /// Caller: `plan_groups`.
    #[must_use]
    pub const fn fits_in(self, parent: Kind) -> bool {
        match (parent, self) {
            (Kind::Everyone | Kind::Project, _) | (_, Kind::Everyone) => false,
            (Kind::Department, _) => true,
            (Kind::Team, Kind::Department) => false,
            (Kind::Team, _) => true,
        }
    }
}

/// One group of the workspace, as the identity service reads it from the team log's state.
///
/// Caller: `plan_groups`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceGroup {
    /// The id of the group (the text of the group id).
    pub id: String,
    /// The group above; `None` on the top level.
    pub parent: Option<String>,
    /// What it is for.
    pub kind: Kind,
    /// The name (opened by the admins' key before it is given here).
    pub name: String,
}

#[cfg(test)]
mod tests;
