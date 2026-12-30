//! azlin-directory: the company directory the Azlin apps read (AzChat, AzDrive, AzMail, AzMeet).
//!
//! One read-only trait, [`Directory`]. It answers who the people are, which groups there are, who
//! is in a group (with the subgroups), and what changed since a number the caller kept. The
//! implementations are elsewhere: AzWorkspace builds one from its saved file, the team log builds
//! one later. This crate has the two that need nothing: [`EmptyDirectory`] (no people, no groups:
//! an app with no workspace) and [`ListDirectory`] (in memory, built from lists, with the feed).
//!
//! Rules every implementation keeps:
//! - Ids are opaque strings. Never parse one.
//! - A member of a subgroup is a member of every group above it. [`Directory::expand`] returns
//!   the flat, deduplicated, sorted ids of the group and all its subgroups. A person who is not
//!   active is left out.
//! - The group of kind `Everyone` holds every active person who is not a guest. Nobody is listed
//!   for it directly.
//! - [`Directory::version`] only grows. [`Directory::changes_since`] returns `None` when the
//!   number is too old or from the future: the caller reloads.
//! - Every list is capped. A cap is a [`DirectoryError`], never a panic.
//!
//! Std only. No azul types. No secrets: a directory holds names, roles and public keys.

mod list;

pub use list::{
    ListDirectory, MAX_CHANGE_STEPS, MAX_DEPTH, MAX_GROUPS, MAX_MEMBERS, MAX_MEMBERSHIPS,
};

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;

/// The id of a member (a person or an app). Opaque.
pub type MemberId = String;
/// The id of a group. Opaque.
pub type GroupId = String;

/// What a member may do in the workspace. The six words of the account roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// Everything, billing and owners included.
    Owner,
    /// Members, devices, groups, spaces and policies.
    Admin,
    /// The same, limited to the groups the person is admin of.
    GroupAdmin,
    /// May open device requests and suspend. Never approves alone.
    Helpdesk,
    /// An ordinary member.
    Member,
    /// A guest: no "everyone", only the groups that take guests.
    Guest,
}

impl Role {
    /// The word of the role, as the logs and the registry write it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Admin => "admin",
            Role::GroupAdmin => "group_admin",
            Role::Helpdesk => "helpdesk",
            Role::Member => "member",
            Role::Guest => "guest",
        }
    }
}

/// A person, or an app that acts as a member (a CI job, the key agent).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberKind {
    /// A person.
    Person,
    /// An app principal.
    App,
}

/// The public keys of one device of a member, as bytes: this crate shows them and checks nothing with
/// them. Each is a bundle of suite 3, a classical key and a post-quantum key together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceKeys {
    /// The device id. Opaque.
    pub id: String,
    /// The bundle that checks the device's signatures.
    pub sign: Vec<u8>,
    /// The bundle that others seal to.
    pub seal: Vec<u8>,
}

/// A member of the directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The id. Opaque.
    pub id: MemberId,
    /// The name to show. May be empty: show the id then.
    pub display_name: String,
    /// The account role.
    pub role: Role,
    /// A person or an app.
    pub kind: MemberKind,
    /// Whether the company can recover this member's keys (escrow). `None`: not known by this
    /// source. A conversation is escrowed only if every member is `Some(true)`.
    pub managed: Option<bool>,
    /// `false` for a suspended or removed member. An inactive member is in no expansion.
    pub active: bool,
    /// The devices. Empty when the source holds no keys (the Workspace file holds none).
    pub devices: Vec<DeviceKeys>,
}

/// The kind of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupKind {
    /// A working group.
    Team,
    /// A department: the usual unit of a group admin.
    Department,
    /// A project: a leaf. May take guests.
    Project,
    /// Every active person who is not a guest. One per directory.
    Everyone,
}

impl GroupKind {
    /// The word of the kind.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            GroupKind::Team => "team",
            GroupKind::Department => "department",
            GroupKind::Project => "project",
            GroupKind::Everyone => "everyone",
        }
    }
}

/// A group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The id. Opaque.
    pub id: GroupId,
    /// The group above this one. `None` for a top-level group.
    pub parent: Option<GroupId>,
    /// The name to show.
    pub name: String,
    /// The kind.
    pub kind: GroupKind,
    /// An archived group takes no new member. It is still listed and still expands.
    pub archived: bool,
}

/// What changed. A caller that keeps keys per conversation rotates on [`Change::MembersOf`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Change {
    /// A member was added, removed, renamed, or got another role, state or key.
    MemberChanged(MemberId),
    /// A group was added, removed, renamed, moved or archived.
    GroupChanged(GroupId),
    /// The flat member set of this group changed. Groups above a changed one are named too.
    MembersOf(GroupId),
}

/// A cap was hit. The directory was not built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryError {
    /// More than `max` of `what` (`"members"`, `"groups"`, `"memberships"`).
    TooMany {
        /// What there are too many of.
        what: &'static str,
        /// The cap.
        max: usize,
    },
}

impl std::fmt::Display for DirectoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DirectoryError::TooMany { what, max } => write!(f, "more than {max} {what}"),
        }
    }
}

impl std::error::Error for DirectoryError {}

/// The company directory, read only.
pub trait Directory {
    /// A number that only grows. 0 for a directory that never had anything.
    fn version(&self) -> u64;
    /// Every member, sorted by id.
    fn members(&self) -> Vec<Member>;
    /// The member with this id.
    fn member(&self, id: &str) -> Option<Member>;
    /// Every group, sorted by id.
    fn groups(&self) -> Vec<Group>;
    /// The group with this id.
    fn group(&self, id: &str) -> Option<Group>;
    /// The flat, deduplicated, sorted ids of the active members of the group and of all its
    /// subgroups. Empty for an unknown group.
    fn expand(&self, group: &str) -> Vec<MemberId>;
    /// The ids of the groups the member is in, directly or through nesting: every group of the
    /// member and all the groups above them, `Everyone` included when the member counts for it.
    /// Sorted. Empty for an unknown or inactive member.
    fn groups_of(&self, member: &str) -> Vec<GroupId>;
    /// Whether the member is in the group, directly or through nesting.
    fn is_member(&self, member: &str, group: &str) -> bool;
    /// What changed after `version`, without repeats and sorted. `Some(empty)` when nothing did.
    /// `None` when `version` is too old to answer or newer than this directory: reload.
    fn changes_since(&self, version: u64) -> Option<Vec<Change>>;
}

/// A directory with no member and no group: an app that runs with no workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EmptyDirectory;

impl Directory for EmptyDirectory {
    fn version(&self) -> u64 {
        0
    }
    fn members(&self) -> Vec<Member> {
        Vec::new()
    }
    fn member(&self, _id: &str) -> Option<Member> {
        None
    }
    fn groups(&self) -> Vec<Group> {
        Vec::new()
    }
    fn group(&self, _id: &str) -> Option<Group> {
        None
    }
    fn expand(&self, _group: &str) -> Vec<MemberId> {
        Vec::new()
    }
    fn groups_of(&self, _member: &str) -> Vec<GroupId> {
        Vec::new()
    }
    fn is_member(&self, _member: &str, _group: &str) -> bool {
        false
    }
    fn changes_since(&self, version: u64) -> Option<Vec<Change>> {
        if version == 0 {
            Some(Vec::new())
        } else {
            None
        }
    }
}
