//! The workspace as a company directory, for the apps that read people and groups (AzChat,
//! AzDrive, AzMail, AzMeet) through [`azul_directory::Directory`].
//!
//! Both functions only read the model. The model holds no device keys and does not know whether a
//! person is managed, so those two are empty here (`managed` is `None`, `devices` is empty): the
//! team log fills them when a workspace has one.
//!
//! The directory is as of one day. A membership that ended on or before that day is left out, and of a project that ended everybody but its owners.

use std::collections::BTreeMap;

use azul_directory::{Directory, DirectoryError, Group, GroupKind as DirKind, ListDirectory, Member, MemberKind, Role as DirRole};

use crate::{
    admin_model::{Role, Workspace},
    groups::{GroupKind, GroupState},
};

/// The English name of "everyone" in a directory, for a reader that does not know the kind.
pub const EVERYONE_NAME: &str = "Everyone";

impl Workspace {
    fn directory_parts(&self, today: u32) -> (Vec<Member>, Vec<Group>, Vec<(String, String)>) {
        let members: Vec<Member> = self
            .people
            .iter()
            .map(|p| {
                let role = match p.role {
                    Role::Owner => DirRole::Owner,
                    Role::Admin => DirRole::Admin,
                    Role::Guest => DirRole::Guest,
                    Role::Member if !self.administers(&p.id, today).is_empty() => DirRole::GroupAdmin,
                    Role::Member => DirRole::Member,
                };
                Member { id: p.id.clone(), display_name: p.name.clone(), role, kind: MemberKind::Person, managed: None, active: true, devices: Vec::new() }
            })
            .collect();
        let groups: Vec<Group> = self
            .groups
            .groups
            .iter()
            .map(|g| Group {
                id: g.id.clone(),
                parent: g.parent.clone(),
                name: if g.kind == GroupKind::Everyone { EVERYONE_NAME.to_string() } else { g.name.clone() },
                kind: match g.kind {
                    GroupKind::Team => DirKind::Team,
                    GroupKind::Department => DirKind::Department,
                    GroupKind::Project => DirKind::Project,
                    GroupKind::Everyone => DirKind::Everyone,
                },
                archived: g.state == GroupState::Archived,
            })
            .collect();
        // By the id: a company has 50 000 memberships.
        let by_id: BTreeMap<&str, &crate::groups::Group> = self.groups.groups.iter().map(|g| (g.id.as_str(), g)).collect();
        let pairs: Vec<(String, String)> = self
            .groups
            .memberships
            .iter()
            .filter(|m| m.counts_in(by_id.get(m.group.as_str()).copied(), today))
            .filter_map(|m| self.person(&m.person).map(|p| (m.group.clone(), p.id.clone())))
            .collect();
        (members, groups, pairs)
    }

    /// A directory of the workspace as of `today`. Its version is 1, or 0 when it is empty. An app
    /// that keeps a directory between changes calls [`Workspace::refresh_directory`] instead, so that
    /// the version goes up and the feed says what changed.
    ///
    /// # Errors
    ///
    /// A cap of the directory was hit. The workspace's own caps are lower, so this does not
    /// happen with a workspace that was made through its commands.
    pub fn directory(&self, today: u32) -> Result<ListDirectory, DirectoryError> {
        let (members, groups, pairs) = self.directory_parts(today);
        ListDirectory::new_with(members, groups, pairs, !self.groups.guest_membership_goes_up)
    }

    /// Brings a kept directory up to date with the workspace as of `today`. Returns its version.
    ///
    /// # Errors
    ///
    /// A cap of the directory was hit. The directory was not changed.
    pub fn refresh_directory(&self, today: u32, target: &mut ListDirectory) -> Result<u64, DirectoryError> {
        let (members, groups, pairs) = self.directory_parts(today);
        target.update_with(members, groups, pairs, !self.groups.guest_membership_goes_up)
    }

    /// Whether the directory built now reads the same as one the caller holds.
    #[must_use]
    pub fn directory_matches(&self, today: u32, other: &dyn Directory) -> bool {
        match self.directory(today) {
            Ok(mine) => mine.members() == other.members() && mine.groups() == other.groups(),
            Err(_) => false,
        }
    }
}
