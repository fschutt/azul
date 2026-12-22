//! The people half: joins, leaves and moves, and what is never proposed.

use super::{mapped, scim, ws};
use crate::{
    plan_people, DirectMember, Kind, PersonProposal, ScimGroup, ScimUserMember, Wish,
    WorkspaceGroup,
};

fn row(group: &str, person: &str) -> ScimUserMember {
    ScimUserMember {
        group_external_id: group.to_string(),
        person: person.to_string(),
    }
}

fn have(group: &str, person: &str) -> DirectMember {
    DirectMember {
        group_id: group.to_string(),
        person: person.to_string(),
    }
}

fn everyone(people: &[&str]) -> Vec<String> {
    people.iter().map(|p| (*p).to_string()).collect()
}

/// Sales (g1), Ops (g2), Field (g3), all mirrored.
fn tree() -> (Vec<ScimGroup>, Vec<WorkspaceGroup>) {
    let groups = vec![
        mapped(scim("s1", "Sales", None), "g1"),
        mapped(scim("s2", "Ops", None), "g2"),
        mapped(scim("s3", "Field", None), "g3"),
    ];
    let workspace = vec![
        ws("g1", "Sales", None, Kind::Department),
        ws("g2", "Ops", None, Kind::Department),
        ws("g3", "Field", None, Kind::Team),
    ];
    (groups, workspace)
}

fn join(group: &str) -> Wish {
    Wish::Join {
        group_id: group.to_string(),
    }
}

fn leave(group: &str) -> Wish {
    Wish::Leave {
        group_id: group.to_string(),
    }
}

#[test]
fn a_person_the_idp_puts_in_a_group_is_proposed_to_join() {
    let (groups, workspace) = tree();
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s1", "ann")],
        &[],
        &workspace,
    );
    assert_eq!(
        out,
        vec![PersonProposal {
            person: "ann".into(),
            wishes: vec![join("g1")]
        }]
    );
}

#[test]
fn a_person_in_the_group_already_gets_no_proposal() {
    let (groups, workspace) = tree();
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s1", "ann")],
        &[have("g1", "ann")],
        &workspace,
    );
    assert!(out.is_empty());
}

#[test]
fn a_person_the_idp_took_out_is_proposed_to_leave() {
    let (groups, workspace) = tree();
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[],
        &[have("g1", "ann")],
        &workspace,
    );
    assert_eq!(
        out,
        vec![PersonProposal {
            person: "ann".into(),
            wishes: vec![leave("g1")]
        }]
    );
}

#[test]
fn a_person_who_leaves_one_group_and_joins_another_is_one_move() {
    let (groups, workspace) = tree();
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s2", "ann")],
        &[have("g1", "ann")],
        &workspace,
    );
    assert_eq!(
        out,
        vec![PersonProposal {
            person: "ann".into(),
            wishes: vec![Wish::Move {
                from: "g1".into(),
                to: "g2".into()
            }]
        }]
    );
}

#[test]
fn what_is_left_over_after_the_moves_is_a_join_or_a_leave() {
    let (groups, workspace) = tree();
    // leaves g1, joins g2 and g3: one move and one join
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s2", "ann"), row("s3", "ann")],
        &[have("g1", "ann")],
        &workspace,
    );
    assert_eq!(
        out[0].wishes,
        vec![
            Wish::Move {
                from: "g1".into(),
                to: "g2".into()
            },
            join("g3")
        ]
    );
    // leaves g1 and g2, joins g3: one move and one leave
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s3", "ann")],
        &[have("g1", "ann"), have("g2", "ann")],
        &workspace,
    );
    assert_eq!(
        out[0].wishes,
        vec![
            Wish::Move {
                from: "g1".into(),
                to: "g3".into()
            },
            leave("g2")
        ]
    );
}

#[test]
fn a_membership_in_a_group_no_idp_group_mirrors_is_never_proposed_to_end() {
    let (groups, mut workspace) = tree();
    workspace.push(ws("hand", "Made by hand", None, Kind::Project));
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[],
        &[have("hand", "ann")],
        &workspace,
    );
    assert!(out.is_empty());
}

#[test]
fn a_row_for_a_group_that_is_not_mapped_yet_proposes_nothing() {
    let (mut groups, workspace) = tree();
    groups.push(scim("s9", "Not mapped", None));
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s9", "ann")],
        &[],
        &workspace,
    );
    assert!(out.is_empty());
}

#[test]
fn the_everyone_group_holds_no_member_rows() {
    let (mut groups, mut workspace) = tree();
    groups.push(mapped(scim("se", "Everyone", None), "e"));
    workspace.push(ws("e", "Everyone", None, Kind::Everyone));
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("se", "ann")],
        &[],
        &workspace,
    );
    assert!(out.is_empty());
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[],
        &[have("e", "ann")],
        &workspace,
    );
    assert!(out.is_empty());
}

#[test]
fn only_the_provisioned_people_get_a_proposal() {
    let (groups, workspace) = tree();
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s1", "ann"), row("s1", "joiner")],
        &[have("g2", "owner")],
        &workspace,
    );
    assert_eq!(
        out.iter().map(|p| p.person.as_str()).collect::<Vec<_>>(),
        ["ann"]
    );
}

#[test]
fn a_provisioned_person_with_no_row_at_all_leaves_every_mirrored_group() {
    let (groups, workspace) = tree();
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[],
        &[have("g1", "ann"), have("g3", "ann")],
        &workspace,
    );
    assert_eq!(out[0].wishes, vec![leave("g1"), leave("g3")]);
}

#[test]
fn the_direct_rows_are_compared_as_sent_and_a_group_above_is_not_added_for_a_member_below() {
    // ann is in the child at the IdP; the parent gets no proposal for her, whatever the team log computes
    let groups = vec![
        mapped(scim("s1", "Sales", None), "g1"),
        mapped(scim("s2", "Inside", Some("s1")), "g2"),
    ];
    let workspace = vec![
        ws("g1", "Sales", None, Kind::Department),
        ws("g2", "Inside", Some("g1"), Kind::Team),
    ];
    let out = plan_people(
        &groups,
        &everyone(&["ann"]),
        &[row("s2", "ann")],
        &[],
        &workspace,
    );
    assert_eq!(
        out,
        vec![PersonProposal {
            person: "ann".into(),
            wishes: vec![join("g2")]
        }]
    );
}

#[test]
fn the_people_come_in_the_order_of_their_ids_and_the_input_order_does_not_matter() {
    let (groups, workspace) = tree();
    let rows = [row("s1", "cy"), row("s2", "ann"), row("s3", "bob")];
    let first = plan_people(
        &groups,
        &everyone(&["cy", "ann", "bob"]),
        &rows,
        &[],
        &workspace,
    );
    assert_eq!(
        first.iter().map(|p| p.person.as_str()).collect::<Vec<_>>(),
        ["ann", "bob", "cy"]
    );
    let mut rev = rows.to_vec();
    rev.reverse();
    let mut ids = everyone(&["bob", "cy", "ann"]);
    ids.reverse();
    assert_eq!(first, plan_people(&groups, &ids, &rev, &[], &workspace));
}
