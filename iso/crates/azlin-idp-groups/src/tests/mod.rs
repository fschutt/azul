//! Tests of the IdP group mirror.

mod groups_tests;
mod people_tests;

use crate::{Kind, NestedMember, ScimGroup, WorkspaceGroup};

/// A SCIM group with a parent, not mapped.
pub(super) fn scim(id: &str, name: &str, parent: Option<&str>) -> ScimGroup {
    ScimGroup {
        external_id: id.to_string(),
        name: name.to_string(),
        parent_external_id: parent.map(str::to_string),
        group_id: None,
        as_everyone: false,
    }
}

/// The same group, mapped to a workspace group.
pub(super) fn mapped(mut group: ScimGroup, id: &str) -> ScimGroup {
    group.group_id = Some(id.to_string());
    group
}

pub(super) fn ws(id: &str, name: &str, parent: Option<&str>, kind: Kind) -> WorkspaceGroup {
    WorkspaceGroup {
        id: id.to_string(),
        parent: parent.map(str::to_string),
        kind,
        name: name.to_string(),
    }
}

pub(super) fn nested(parent: &str, member: &str) -> NestedMember {
    NestedMember {
        group_external_id: parent.to_string(),
        member_external_id: member.to_string(),
    }
}
