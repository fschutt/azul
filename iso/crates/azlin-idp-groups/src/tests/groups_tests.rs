//! The groups half: creates, moves, refusals and the order of it all.

use super::{mapped, nested, scim, ws};
use crate::{plan_groups, GroupProposal, Kind, Reason, ScimGroup, MAX_LEVELS};

fn reasons(plan: &crate::GroupPlan) -> Vec<(&str, Reason)> {
    plan.refusals
        .iter()
        .map(|r| (r.external_id.as_str(), r.reason))
        .collect()
}

fn create(id: &str, name: &str, parent: Option<&str>, waiting: Option<&str>) -> GroupProposal {
    GroupProposal::Create {
        external_id: id.to_string(),
        name: name.to_string(),
        parent: parent.map(str::to_string),
        waiting_for: waiting.map(str::to_string),
        as_everyone: false,
    }
}

#[test]
fn nothing_sent_nothing_proposed() {
    let plan = plan_groups(&[], &[], &[ws("g1", "Sales", None, Kind::Department)]);
    assert!(plan.proposals.is_empty() && plan.refusals.is_empty() && plan.waiting.is_empty());
}

#[test]
fn a_new_top_level_group_is_a_create_with_no_parent() {
    let plan = plan_groups(&[scim("s1", "Sales", None)], &[], &[]);
    assert_eq!(plan.proposals, vec![create("s1", "Sales", None, None)]);
}

#[test]
fn a_child_of_a_mapped_parent_names_the_group_of_the_workspace() {
    let sent = [
        mapped(scim("s1", "Sales", None), "g1"),
        scim("s2", "Inside sales", Some("s1")),
    ];
    let plan = plan_groups(&sent, &[], &[ws("g1", "Sales", None, Kind::Department)]);
    assert_eq!(
        plan.proposals,
        vec![create("s2", "Inside sales", Some("g1"), None)]
    );
}

#[test]
fn a_child_of_a_parent_that_is_not_mapped_yet_says_what_it_waits_for() {
    let sent = [
        scim("s1", "Sales", None),
        scim("s2", "Inside sales", Some("s1")),
    ];
    let plan = plan_groups(&sent, &[], &[]);
    assert_eq!(
        plan.proposals,
        vec![
            create("s1", "Sales", None, None),
            create("s2", "Inside sales", None, Some("s1"))
        ]
    );
}

#[test]
fn parents_come_before_children_whatever_the_order_of_the_input() {
    let a = scim("a", "A", None);
    let b = scim("b", "B", Some("a"));
    let c = scim("c", "C", Some("b"));
    let forward = plan_groups(&[a.clone(), b.clone(), c.clone()], &[], &[]);
    let backward = plan_groups(&[c, b, a], &[], &[]);
    assert_eq!(forward, backward);
    let ids: Vec<&str> = forward
        .proposals
        .iter()
        .map(|p| match p {
            GroupProposal::Create { external_id, .. } | GroupProposal::Move { external_id, .. } => {
                external_id.as_str()
            }
        })
        .collect();
    assert_eq!(ids, ["a", "b", "c"]);
}

#[test]
fn a_nested_member_row_is_the_same_fact_as_the_parent_field() {
    let by_field = plan_groups(
        &[scim("s1", "Sales", None), scim("s2", "Inside", Some("s1"))],
        &[],
        &[],
    );
    let by_row = plan_groups(
        &[scim("s1", "Sales", None), scim("s2", "Inside", None)],
        &[nested("s1", "s2")],
        &[],
    );
    assert_eq!(by_field, by_row);
}

#[test]
fn a_field_and_a_row_that_name_two_parents_refuse_the_group() {
    let sent = [
        scim("s1", "A", None),
        scim("s2", "B", None),
        scim("s3", "C", Some("s1")),
    ];
    let plan = plan_groups(&sent, &[nested("s2", "s3")], &[]);
    assert_eq!(reasons(&plan), [("s3", Reason::ParentConflict)]);
    assert_eq!(plan.proposals.len(), 2);
}

#[test]
fn two_rows_with_two_parents_refuse_the_group() {
    let sent = [
        scim("s1", "A", None),
        scim("s2", "B", None),
        scim("s3", "C", None),
    ];
    let plan = plan_groups(&sent, &[nested("s1", "s3"), nested("s2", "s3")], &[]);
    assert_eq!(reasons(&plan), [("s3", Reason::TwoParents)]);
}

#[test]
fn a_parent_the_idp_never_sent_is_refused_and_so_is_what_hangs_off_it() {
    let sent = [scim("s1", "A", Some("nobody")), scim("s2", "B", Some("s1"))];
    let plan = plan_groups(&sent, &[], &[]);
    assert_eq!(
        reasons(&plan),
        [("s1", Reason::UnknownParent), ("s2", Reason::ParentRefused)]
    );
    assert!(plan.proposals.is_empty());
}

#[test]
fn a_loop_of_parents_is_a_cycle_and_what_hangs_off_it_is_too() {
    let sent = [
        scim("a", "A", Some("c")),
        scim("b", "B", Some("a")),
        scim("c", "C", Some("b")),
        scim("d", "D", Some("a")),
        scim("e", "E", None),
    ];
    let plan = plan_groups(&sent, &[], &[]);
    assert_eq!(
        reasons(&plan),
        [
            ("a", Reason::Cycle),
            ("b", Reason::Cycle),
            ("c", Reason::Cycle),
            ("d", Reason::Cycle)
        ]
    );
    assert_eq!(plan.proposals, vec![create("e", "E", None, None)]);
}

#[test]
fn a_group_that_is_its_own_parent_is_a_cycle() {
    let plan = plan_groups(&[scim("a", "A", Some("a"))], &[], &[]);
    assert_eq!(reasons(&plan), [("a", Reason::Cycle)]);
}

fn chain_of(levels: usize) -> Vec<ScimGroup> {
    (1..=levels)
        .map(|n| {
            scim(
                &format!("s{n:02}"),
                &format!("Level {n}"),
                (n > 1).then(|| format!("s{:02}", n - 1)).as_deref(),
            )
        })
        .collect()
}

#[test]
fn seventeen_levels_are_fine_and_the_eighteenth_is_refused_with_its_reason() {
    let ok = plan_groups(&chain_of(MAX_LEVELS), &[], &[]);
    assert!(ok.refusals.is_empty());
    assert_eq!(ok.proposals.len(), MAX_LEVELS);
    let deep = plan_groups(&chain_of(MAX_LEVELS + 2), &[], &[]);
    assert_eq!(
        reasons(&deep),
        [("s18", Reason::TooDeep), ("s19", Reason::TooDeep)]
    );
    assert_eq!(deep.proposals.len(), MAX_LEVELS);
}

#[test]
fn a_new_group_below_a_mapped_group_on_level_17_of_the_workspace_is_too_deep() {
    let mut tree = vec![ws("w01", "L1", None, Kind::Department)];
    for n in 2..=MAX_LEVELS {
        let (id, parent) = (format!("w{n:02}"), format!("w{:02}", n - 1));
        tree.push(ws(&id, &format!("L{n}"), Some(&parent), Kind::Department));
    }
    // the IdP's chain is short (three groups), the workspace's is not: `a` is mapped to level 16, so the IdP's
    // top-level group sits deep in the workspace, which the team log cannot move to the top
    let sent = [
        mapped(scim("a", "L16", None), "w16"),
        mapped(scim("b", "L17", Some("a")), "w17"),
        scim("c", "Below", Some("b")),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(
        reasons(&plan),
        [("a", Reason::TopLevel), ("c", Reason::TooDeep)]
    );
    assert!(plan.proposals.is_empty());
}

#[test]
fn a_group_does_not_go_into_a_project_or_into_the_everyone_group() {
    let tree = [
        ws("p", "Launch", None, Kind::Project),
        ws("e", "Everyone", None, Kind::Everyone),
    ];
    let sent = [
        mapped(scim("sp", "Launch", None), "p"),
        mapped(scim("se", "Everyone", None), "e"),
        scim("x", "X", Some("sp")),
        scim("y", "Y", Some("se")),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(
        reasons(&plan),
        [("x", Reason::InProject), ("y", Reason::InEveryone)]
    );
    assert!(plan.proposals.is_empty());
}

#[test]
fn a_second_everyone_group_is_refused_when_the_workspace_has_one_or_when_two_are_marked() {
    let tree = [ws("e", "Everyone", None, Kind::Everyone)];
    let mut other = scim("s1", "All", None);
    other.as_everyone = true;
    let plan = plan_groups(&[other.clone()], &[], &tree);
    assert_eq!(reasons(&plan), [("s1", Reason::SecondEveryone)]);
    // the group that is the one already is fine
    let mut the_one = mapped(scim("s0", "Everyone", None), "e");
    the_one.as_everyone = true;
    assert!(plan_groups(&[the_one], &[], &tree).refusals.is_empty());
    // no everyone group yet, two marked
    let mut two = scim("s2", "Also all", None);
    two.as_everyone = true;
    let plan = plan_groups(&[other, two], &[], &[]);
    assert_eq!(reasons(&plan), [("s2", Reason::SecondEveryone)]);
    assert_eq!(plan.proposals.len(), 1);
}

#[test]
fn a_name_that_a_sibling_has_is_refused_whatever_the_case_and_the_spaces() {
    let tree = [
        ws("g1", "Sales", None, Kind::Department),
        ws("g2", "Support", Some("g1"), Kind::Team),
    ];
    let sent = [
        mapped(scim("s1", "Sales", None), "g1"),
        scim("s2", " support ", Some("s1")),
        scim("s3", "Field", Some("s1")),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(reasons(&plan), [("s2", Reason::NameTaken)]);
    assert_eq!(
        plan.proposals,
        vec![create("s3", "Field", Some("g1"), None)]
    );
}

#[test]
fn two_new_siblings_with_one_name_make_one_proposal_and_one_refusal() {
    let sent = [scim("s1", "Ops", None), scim("s2", "ops", None)];
    let plan = plan_groups(&sent, &[], &[]);
    assert_eq!(plan.proposals.len(), 1);
    assert_eq!(reasons(&plan), [("s2", Reason::NameTaken)]);
}

#[test]
fn the_same_name_under_two_parents_is_fine() {
    let sent = [
        scim("a", "A", None),
        scim("b", "B", None),
        scim("a1", "Ops", Some("a")),
        scim("b1", "Ops", Some("b")),
    ];
    let plan = plan_groups(&sent, &[], &[]);
    assert!(plan.refusals.is_empty());
    assert_eq!(plan.proposals.len(), 4);
}

#[test]
fn a_group_in_the_place_the_idp_says_makes_no_proposal() {
    let tree = [
        ws("g1", "Sales", None, Kind::Department),
        ws("g2", "Inside", Some("g1"), Kind::Team),
    ];
    let sent = [
        mapped(scim("s1", "Sales", None), "g1"),
        mapped(scim("s2", "Inside", Some("s1")), "g2"),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert!(plan.proposals.is_empty() && plan.refusals.is_empty() && plan.waiting.is_empty());
}

#[test]
fn a_changed_parent_is_a_move_after_the_creates() {
    let tree = [
        ws("g1", "Sales", None, Kind::Department),
        ws("g2", "Ops", None, Kind::Department),
        ws("g3", "Inside", Some("g1"), Kind::Team),
    ];
    let sent = [
        mapped(scim("s1", "Sales", None), "g1"),
        mapped(scim("s2", "Ops", None), "g2"),
        mapped(scim("s3", "Inside", Some("s2")), "g3"),
        scim("s4", "New", None),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(
        plan.proposals,
        vec![
            create("s4", "New", None, None),
            GroupProposal::Move {
                external_id: "s3".into(),
                group_id: "g3".into(),
                parent: "g2".into()
            }
        ]
    );
}

#[test]
fn a_mapped_group_whose_new_parent_is_not_mapped_waits_and_is_listed() {
    let tree = [
        ws("g1", "Sales", None, Kind::Department),
        ws("g3", "Inside", Some("g1"), Kind::Team),
    ];
    let sent = [
        mapped(scim("s3", "Inside", Some("s9")), "g3"),
        scim("s9", "Brand new", None),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(plan.waiting.len(), 1);
    assert_eq!(
        (
            plan.waiting[0].external_id.as_str(),
            plan.waiting[0].parent_external_id.as_str()
        ),
        ("s3", "s9")
    );
    assert!(plan
        .proposals
        .iter()
        .all(|p| !matches!(p, GroupProposal::Move { .. })));
}

#[test]
fn the_team_log_moves_no_group_to_or_from_the_top_level() {
    let tree = [
        ws("g1", "Sales", None, Kind::Department),
        ws("g2", "Ops", None, Kind::Department),
        ws("g3", "Inside", Some("g1"), Kind::Team),
    ];
    // a group that sat in a parent and is top-level at the IdP now
    let to_top = plan_groups(&[mapped(scim("s3", "Inside", None), "g3")], &[], &tree);
    assert_eq!(reasons(&to_top), [("s3", Reason::TopLevel)]);
    // a top-level group that has a parent at the IdP now
    let from_top = plan_groups(
        &[
            mapped(scim("s2", "Ops", Some("s1")), "g2"),
            mapped(scim("s1", "Sales", None), "g1"),
        ],
        &[],
        &tree,
    );
    assert_eq!(reasons(&from_top), [("s2", Reason::TopLevel)]);
}

#[test]
fn a_move_under_its_own_descendant_is_a_cycle() {
    // the workspace has g1 > g2, the IdP has made g2 the parent of g1 (and g3 above both so that g1 is not top-level)
    let tree = [
        ws("g0", "Root", None, Kind::Department),
        ws("g1", "A", Some("g0"), Kind::Department),
        ws("g2", "B", Some("g1"), Kind::Department),
    ];
    let sent = [
        mapped(scim("s2", "B", Some("s0")), "g2"),
        mapped(scim("s1", "A", Some("s2")), "g1"),
        mapped(scim("s0", "Root", None), "g0"),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(reasons(&plan), [("s1", Reason::Cycle)]);
}

#[test]
fn a_team_does_not_hold_a_department() {
    let tree = [
        ws("g0", "Root", None, Kind::Department),
        ws("t", "A team", Some("g0"), Kind::Team),
        ws("d", "A department", Some("g0"), Kind::Department),
    ];
    let sent = [
        mapped(scim("st", "A team", Some("s0")), "t"),
        mapped(scim("sd", "A department", Some("st")), "d"),
        mapped(scim("s0", "Root", None), "g0"),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(reasons(&plan), [("sd", Reason::KindDoesNotFit)]);
}

#[test]
fn a_move_that_would_make_the_subtree_too_deep_is_refused() {
    // c0 holds a chain of 15 groups below it (height 15); under a group on level 2 its bottom is on level 18
    let mut tree = vec![
        ws("r1", "R1", None, Kind::Department),
        ws("r2", "R2", Some("r1"), Kind::Department),
        ws("a", "A", None, Kind::Department),
    ];
    tree.push(ws("c0", "C0", Some("a"), Kind::Department));
    for n in 1..=15 {
        let (id, parent) = (format!("c{n}"), format!("c{}", n - 1));
        tree.push(ws(&id, &format!("C{n}"), Some(&parent), Kind::Department));
    }
    let sent = [
        mapped(scim("sr1", "R1", None), "r1"),
        mapped(scim("sr2", "R2", Some("sr1")), "r2"),
        mapped(scim("sc0", "C0", Some("sr2")), "c0"),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(reasons(&plan), [("sc0", Reason::TooDeep)]);
    // under a group on level 1 the bottom is on level 17, and the move is fine
    let sent = [
        mapped(scim("sc0", "C0", Some("sr1")), "c0"),
        mapped(scim("sr1", "R1", None), "r1"),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(plan.proposals.len(), 1);
}

#[test]
fn a_mapped_group_that_is_gone_is_refused() {
    let plan = plan_groups(&[mapped(scim("s1", "Sales", None), "gone")], &[], &[]);
    assert_eq!(reasons(&plan), [("s1", Reason::MappedGroupGone)]);
}

#[test]
fn the_everyone_group_gets_no_parent() {
    let tree = [
        ws("d", "Dept", None, Kind::Department),
        ws("e", "Everyone", None, Kind::Everyone),
    ];
    let sent = [
        mapped(scim("sd", "Dept", None), "d"),
        mapped(scim("se", "Everyone", Some("sd")), "e"),
    ];
    let plan = plan_groups(&sent, &[], &tree);
    assert_eq!(reasons(&plan), [("se", Reason::KindDoesNotFit)]);
}

#[test]
fn the_plan_does_not_depend_on_the_order_of_the_input() {
    let tree = [
        ws("g1", "Sales", None, Kind::Department),
        ws("g2", "Ops", None, Kind::Department),
        ws("g3", "Inside", Some("g1"), Kind::Team),
    ];
    let mut sent = vec![
        mapped(scim("s1", "Sales", None), "g1"),
        mapped(scim("s2", "Ops", None), "g2"),
        mapped(scim("s3", "Inside", Some("s2")), "g3"),
        scim("s4", "New", Some("s1")),
        scim("s5", "Loop", Some("s6")),
        scim("s6", "Loop2", Some("s5")),
    ];
    let first = plan_groups(&sent, &[], &tree);
    sent.reverse();
    let mut rev_tree = tree.to_vec();
    rev_tree.reverse();
    assert_eq!(first, plan_groups(&sent, &[], &rev_tree));
}

#[test]
fn every_reason_has_its_own_word() {
    let all = [
        Reason::TooDeep,
        Reason::InProject,
        Reason::InEveryone,
        Reason::KindDoesNotFit,
        Reason::Cycle,
        Reason::SecondEveryone,
        Reason::UnknownParent,
        Reason::ParentConflict,
        Reason::TwoParents,
        Reason::ParentRefused,
        Reason::MappedGroupGone,
        Reason::NameTaken,
        Reason::TopLevel,
    ];
    let words: std::collections::BTreeSet<&str> = all.iter().map(|r| r.word()).collect();
    assert_eq!(words.len(), all.len());
}
