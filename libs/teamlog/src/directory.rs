//! The company directory of `azlin-directory`, read from the team log: the people with their roles and
//! their active device keys, the groups with their kind and state, and the direct memberships that count
//! at the time asked. The directory then answers the nested questions (`expand`, `groups_of`, `is_member`)
//! and keeps the feed of what changed.
//!
//! The log keeps display names sealed, so the caller opens them and passes them in [`DisplayNames`]. A
//! name that is not there is empty, and the app shows the id. A membership whose end has passed is left
//! out, so the directory is the directory of that time.
//!
//! The directory and `TeamState::effective_groups`, `is_effective_member` and `expand_group` answer the
//! same questions in the same way (a test holds them to it). The assertion issuer and the `is_member`
//! verb read the state; the apps read the directory.
//!
//! Implements planning/architecture.md section 5.3 (`reg_member`, `reg_group`, `reg_group_member`) and
//! section 5.11 (the member assertion's groups); the read-only trait is `azlin-directory`'s.

use std::collections::BTreeMap;

use azlin_seams::{GroupId, MemberId, MemberKind, Stamp};
use azul_directory as dir;

use crate::members::MemberState;
use crate::ops::{GroupKind, GroupState};
use crate::roles::Role;
use crate::state::TeamState;

/// The display names of members and groups, opened by the caller from the sealed fields of the log.
///
/// Implements planning/architecture.md section 5.9 (names are `sealed`).
///
/// Caller: `TeamState::directory`, `TeamState::update_directory`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayNames {
    /// The name of each member that has one.
    pub members: BTreeMap<MemberId, String>,
    /// The name of each group that has one.
    pub groups: BTreeMap<GroupId, String>,
}

fn role_of(role: Role) -> dir::Role {
    match role {
        Role::Owner => dir::Role::Owner,
        Role::Admin => dir::Role::Admin,
        Role::GroupAdmin => dir::Role::GroupAdmin,
        Role::Helpdesk => dir::Role::Helpdesk,
        Role::Member => dir::Role::Member,
        Role::Guest => dir::Role::Guest,
    }
}

fn group_kind_of(kind: GroupKind) -> dir::GroupKind {
    match kind {
        GroupKind::Team => dir::GroupKind::Team,
        GroupKind::Department => dir::GroupKind::Department,
        GroupKind::Project => dir::GroupKind::Project,
        GroupKind::Everyone => dir::GroupKind::Everyone,
    }
}

/// The rows of the directory at `now`.
type Rows = (
    Vec<dir::Member>,
    Vec<dir::Group>,
    Vec<(dir::GroupId, dir::MemberId)>,
);

impl TeamState {
    fn directory_rows(&self, now: Stamp, names: &DisplayNames) -> Rows {
        let members = self
            .members()
            .map(|member| {
                let devices = self
                    .devices_of(&member.id)
                    .filter(|device| self.device_is_active_at(&device.id, now))
                    .map(|device| dir::DeviceKeys {
                        id: device.id.to_string(),
                        sign: device.keys.signer().to_bytes(),
                        seal: device.keys.columns().kem_pub().to_vec(),
                    })
                    .collect();
                let name = match names.members.get(&member.id) {
                    Some(name) => name.clone(),
                    None => String::new(),
                };
                dir::Member {
                    id: member.id.to_string(),
                    display_name: name,
                    role: role_of(member.role),
                    kind: match member.kind {
                        MemberKind::Person => dir::MemberKind::Person,
                        MemberKind::App => dir::MemberKind::App,
                    },
                    managed: Some(member.managed),
                    active: member.state == MemberState::Active,
                    devices,
                }
            })
            .collect();
        let groups_of_log = self.groups();
        let groups = groups_of_log
            .iter()
            .map(|group| {
                let facts = groups_of_log.facts_of(&group.id);
                let name = match names.groups.get(&group.id) {
                    Some(name) => name.clone(),
                    None => String::new(),
                };
                dir::Group {
                    id: group.id.to_string(),
                    parent: group.parent.map(|parent| parent.to_string()),
                    name,
                    kind: group_kind_of(facts.kind),
                    archived: facts.state == GroupState::Archived,
                }
            })
            .collect();
        let mut memberships = Vec::new();
        for group in groups_of_log.iter() {
            let Some(direct) = groups_of_log.members_of(&group.id) else {
                continue;
            };
            for id in direct {
                if groups_of_log.role_in(&group.id, id, now).is_some() {
                    memberships.push((group.id.to_string(), id.to_string()));
                }
            }
        }
        (members, groups, memberships)
    }

    /// The directory of the log at `now`, at version 1 (version 0 when there is nothing).
    ///
    /// # Errors
    ///
    /// A cap of the directory was hit (`MAX_MEMBERS`, `MAX_GROUPS`, `MAX_MEMBERSHIPS`).
    ///
    /// Implements planning/architecture.md section 5.3 and section 5.11.
    ///
    /// Caller: the apps' glue (AzChat, AzDrive, AzMail, AzMeet).
    pub fn directory(
        &self,
        now: Stamp,
        names: &DisplayNames,
    ) -> Result<dir::ListDirectory, dir::DirectoryError> {
        let (members, groups, memberships) = self.directory_rows(now, names);
        dir::ListDirectory::new(members, groups, memberships)
    }

    /// Brings a running directory up to the log at `now`. When something changed, the version goes up by
    /// one and the feed gets the changes. Returns the version.
    ///
    /// # Errors
    ///
    /// A cap of the directory was hit. Nothing was changed.
    ///
    /// Implements planning/architecture.md section 5.3 and section 5.9 (notices tell the devices to read
    /// the log again).
    ///
    /// Caller: the apps' glue.
    pub fn update_directory(
        &self,
        directory: &mut dir::ListDirectory,
        now: Stamp,
        names: &DisplayNames,
    ) -> Result<u64, dir::DirectoryError> {
        let (members, groups, memberships) = self.directory_rows(now, names);
        directory.update(members, groups, memberships)
    }
}
