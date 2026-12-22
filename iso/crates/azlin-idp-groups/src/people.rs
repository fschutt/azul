//! The people half: who the IdP puts into which group, as `join`, `move` and `leave` proposals.

use std::collections::{BTreeMap, BTreeSet};

use crate::{groups::ScimGroup, Kind, WorkspaceGroup};

/// A `scim_membership` row whose member is a person (`member_kind` = `user`), with the person already
/// mapped to the member of the workspace. A user that is no member yet is a joiner; the joiner's
/// proposal is made elsewhere and carries its groups.
///
/// Implements planning/tables.md 6.9 (`scim_membership`).
///
/// Caller: `plan_people`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScimUserMember {
    /// The IdP's id of the group.
    pub group_external_id: String,
    /// The member of the workspace (the text of the member id).
    pub person: String,
}

/// A membership the team log holds directly: the person was put into this very group, not into a
/// group below it.
///
/// Implements planning/architecture.md section 7.2 (membership above is computed).
///
/// Caller: `plan_people`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectMember {
    /// The group of the workspace.
    pub group_id: String,
    /// The member of the workspace.
    pub person: String,
}

/// One change of one person.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wish {
    /// Into a group.
    Join {
        /// The group of the workspace.
        group_id: String,
    },
    /// Out of a group.
    Leave {
        /// The group of the workspace.
        group_id: String,
    },
    /// Out of one group into another: what a person who changes the department is for the admin.
    Move {
        /// The group the person leaves.
        from: String,
        /// The group the person joins.
        to: String,
    },
}

/// What an admin is asked to approve for one person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonProposal {
    /// The member of the workspace.
    pub person: String,
    /// The changes, sorted: moves first, then joins, then leaves.
    pub wishes: Vec<Wish>,
}

fn rank(wish: &Wish) -> u8 {
    match wish {
        Wish::Move { .. } => 0,
        Wish::Join { .. } => 1,
        Wish::Leave { .. } => 2,
    }
}

/// What to propose for the people, given the IdP's memberships and the workspace's direct ones.
///
/// `provisioned` are the members of the workspace that the IdP provisions (a linked `scim_user`):
/// only they get a proposal, and one of them with no row at all is to leave every mirrored group.
/// Only the groups that mirror a group of the IdP (mapped by an admin) take part. A person is in the
/// IdP's group when a row says so, and is compared with the direct members of the workspace group:
/// membership of a group above is computed by the team log and is never mirrored, and a membership in
/// a group that no IdP group mirrors (a project made by hand) is never proposed to be left. The
/// everyone group holds no member rows. A person with both a group to leave and a group to join gets
/// a `move`, paired in the order of the group ids; what is left over is a `join` or a `leave`.
///
/// Implements planning/architecture.md section 5.11 ("A mover becomes a proposal for the group
/// changes. IdP group mirroring never grants keys on its own").
///
/// Caller: the identity service, after each SCIM push.
#[must_use]
pub fn plan_people(
    scim: &[ScimGroup],
    provisioned: &[String],
    rows: &[ScimUserMember],
    have: &[DirectMember],
    workspace: &[WorkspaceGroup],
) -> Vec<PersonProposal> {
    let kinds: BTreeMap<&str, Kind> = workspace.iter().map(|g| (g.id.as_str(), g.kind)).collect();
    // the groups that the IdP mirrors, as the IdP's id -> the workspace group; the everyone group is out
    let mirrored: BTreeMap<&str, &str> = scim
        .iter()
        .filter_map(|g| g.group_id.as_deref().map(|id| (g.external_id.as_str(), id)))
        .filter(|(_, id)| kinds.get(id).is_some_and(|kind| *kind != Kind::Everyone))
        .collect();
    let mirrored_ids: BTreeSet<&str> = mirrored.values().copied().collect();
    let mut wanted: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in rows {
        if let Some(id) = mirrored.get(row.group_external_id.as_str()) {
            wanted.entry(row.person.as_str()).or_default().insert(id);
        }
    }
    let mut held: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for row in have {
        if mirrored_ids.contains(row.group_id.as_str()) {
            held.entry(row.person.as_str())
                .or_default()
                .insert(row.group_id.as_str());
        }
    }
    let people: BTreeSet<&str> = provisioned.iter().map(String::as_str).collect();
    let none = BTreeSet::new();
    let mut out = Vec::new();
    for person in people {
        let want = wanted.get(person).unwrap_or(&none);
        let hold = held.get(person).unwrap_or(&none);
        let joins: Vec<&str> = want.difference(hold).copied().collect();
        let leaves: Vec<&str> = hold.difference(want).copied().collect();
        let mut wishes = Vec::new();
        for pair in 0..joins.len().max(leaves.len()) {
            match (leaves.get(pair), joins.get(pair)) {
                (Some(from), Some(to)) => wishes.push(Wish::Move {
                    from: (*from).to_string(),
                    to: (*to).to_string(),
                }),
                (None, Some(to)) => wishes.push(Wish::Join {
                    group_id: (*to).to_string(),
                }),
                (Some(from), None) => wishes.push(Wish::Leave {
                    group_id: (*from).to_string(),
                }),
                (None, None) => {}
            }
        }
        wishes.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
        if !wishes.is_empty() {
            out.push(PersonProposal {
                person: person.to_string(),
                wishes,
            });
        }
    }
    out
}
