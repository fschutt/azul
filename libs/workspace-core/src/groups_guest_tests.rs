//! The switch for guests: a guest of a project counts for the groups above it (the default) or only
//! for the groups it was put into. The closure, the people of a group, the policy of a person, the
//! offboarding plan, the directory the other apps read, and who may turn the switch.

use azul_directory::{Change, Directory};

use crate::{
    admin_model::Role,
    groups::{Closure, GroupRole},
    groups_ops::sample_with_groups,
    limits::Limits,
    words::Words,
};

const TODAY: u32 = 20_000;

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> crate::groups::GroupCtx<'a> {
    crate::groups::GroupCtx { actor, today: TODAY, limits }
}

fn address(ws: &crate::admin_model::Workspace, local: &str) -> String {
    ws.people.iter().find(|p| p.local_part == local).map(crate::admin_model::Person::address).expect("a person")
}

fn group(ws: &crate::admin_model::Workspace, name: &str) -> String {
    ws.groups.groups.iter().find(|g| g.name == name).map(|g| g.id.clone()).expect("a group")
}

/// The sample is made on the day of its own clock; the tests ask on that day.
fn today() -> u32 {
    crate::groups::day_of(1_800_000_000)
}

fn error(result: crate::words::Outcome<()>) -> Words {
    result.expect_err("a refusal")
}

#[test]
fn the_default_is_that_membership_goes_up_for_a_guest_too() {
    let ws = sample_with_groups();
    assert!(ws.groups.guest_membership_goes_up);
    let emil = address(&ws, "emil");
    let groups: Vec<String> = ws.groups_of(&emil, Closure::Effective, today()).into_iter().map(|g| g.group).collect();
    for name in ["Release 2.0", "Docs team", "Engineering"] {
        assert!(groups.contains(&group(&ws, name)), "{name}");
    }
    let people: Vec<String> = ws.members_of(&group(&ws, "Docs team"), Closure::Effective, today()).into_iter().map(|m| m.person).collect();
    assert!(people.contains(&emil), "the guest of the project is among the people of the team above it");
}

#[test]
fn a_guest_that_stays_is_in_the_group_it_was_put_into_and_in_none_above() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let anna = address(&ws, "anna");
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), false).expect("an owner may");
    let emil = address(&ws, "emil");
    let groups: Vec<String> = ws.groups_of(&emil, Closure::Effective, today()).into_iter().map(|g| g.group).collect();
    assert_eq!(groups, vec![group(&ws, "Release 2.0")]);
    assert!(ws.is_member(&emil, &group(&ws, "Release 2.0"), today()));
    assert!(!ws.is_member(&emil, &group(&ws, "Docs team"), today()));
    assert!(!ws.is_member(&emil, &group(&ws, "Engineering"), today()));
    // the people of the groups above do not list the guest, the project does
    let rel: Vec<String> = ws.members_of(&group(&ws, "Release 2.0"), Closure::Effective, today()).into_iter().map(|m| m.person).collect();
    let docs: Vec<String> = ws.members_of(&group(&ws, "Docs team"), Closure::Effective, today()).into_iter().map(|m| m.person).collect();
    assert!(rel.contains(&emil));
    assert!(!docs.contains(&emil));
    // a member of the same project still climbs
    let clara = address(&ws, "clara");
    assert!(ws.is_member(&clara, &group(&ws, "Engineering"), today()));
}

#[test]
fn a_guest_can_be_put_into_a_project_only_so_the_switch_decides_about_the_groups_above_it_alone() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let anna = address(&ws, "anna");
    let emil = address(&ws, "emil");
    for goes_up in [true, false] {
        ws.set_guest_membership_goes_up(&ctx(&anna, &limits), goes_up).expect("an owner may");
        for name in ["Docs team", "Engineering"] {
            let refused = error(ws.add_member(&ctx(&anna, &limits), &group(&ws, name), &emil, GroupRole::Member, None));
            assert_eq!(refused.key, "azworkspace-groups-guest-only-projects", "{name}, switch {goes_up}");
        }
    }
    // the guest is in the project it was put into, whatever the switch says
    assert!(ws.is_member(&emil, &group(&ws, "Release 2.0"), today()));
}

#[test]
fn the_rules_of_a_guest_are_the_same_either_way_because_rules_go_down_the_tree() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let anna = address(&ws, "anna");
    let emil = address(&ws, "emil");
    // the sample's Engineering holds a cap of 5 devices and the company login; the project below
    // inherits both, so the guest of the project holds them whether or not it counts for Engineering
    let before = ws.policy_of_person(&emil, today());
    assert_eq!((before.max_devices, before.sso_required), (5, true));
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), false).expect("an owner may");
    assert_eq!(ws.policy_of_person(&emil, today()), before);
}

#[test]
fn the_offboarding_plan_of_a_guest_that_stays_rekeys_only_the_groups_it_was_in() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let anna = address(&ws, "anna");
    let emil = address(&ws, "emil");
    let before = ws.offboard_plan(&emil, today()).expect("a plan");
    assert!(before.rekey.len() > 1, "the groups above the project are re-keyed too");
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), false).expect("an owner may");
    let after = ws.offboard_plan(&emil, today()).expect("a plan");
    assert_eq!(after.rekey, vec![group(&ws, "Release 2.0")]);
    assert_eq!(after.left, before.left);
}

#[test]
fn the_directory_follows_the_switch_and_the_kept_directory_names_what_changed() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let anna = address(&ws, "anna");
    let emil = address(&ws, "emil");
    let mut kept = ws.directory(today()).expect("a directory");
    assert!(kept.is_member(&emil, &group(&ws, "Engineering")));
    let version = kept.version();
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), false).expect("an owner may");
    let now = ws.refresh_directory(today(), &mut kept).expect("refreshed");
    assert!(now > version, "the version went up");
    assert!(!kept.is_member(&emil, &group(&ws, "Engineering")));
    assert!(kept.is_member(&emil, &group(&ws, "Release 2.0")));
    let changes = kept.changes_since(version).expect("a feed");
    assert!(changes.contains(&Change::MembersOf(group(&ws, "Docs team"))));
    // a directory made fresh agrees with the kept one
    let fresh = ws.directory(today()).expect("a directory");
    assert!(!fresh.is_member(&emil, &group(&ws, "Docs team")));
    assert!(ws.directory_matches(today(), &kept));
}

#[test]
fn only_an_owner_turns_the_switch_and_nothing_changes_when_it_is_refused() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let rev = ws.groups.rev;
    for local in ["ben", "clara", "emil"] {
        let who = address(&ws, local);
        assert_eq!(error(ws.set_guest_membership_goes_up(&ctx(&who, &limits), false)).key, "azworkspace-groups-not-allowed", "{local}");
    }
    assert_eq!(error(ws.set_guest_membership_goes_up(&ctx("nobody@example.org", &limits), false)).key, "azworkspace-model-unknown");
    assert!(ws.groups.guest_membership_goes_up);
    assert_eq!(ws.groups.rev, rev);
    // an admin of the workspace is not an owner
    let ben = address(&ws, "ben");
    if let Some(person) = ws.people.iter_mut().find(|p| p.local_part == "ben") {
        person.role = Role::Admin;
    }
    assert_eq!(error(ws.set_guest_membership_goes_up(&ctx(&ben, &limits), false)).key, "azworkspace-groups-not-allowed");
}

#[test]
fn turning_the_switch_to_what_it_is_changes_nothing_and_turning_it_changes_the_revision_once() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let anna = address(&ws, "anna");
    let rev = ws.groups.rev;
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), true).expect("already so");
    assert_eq!(ws.groups.rev, rev);
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), false).expect("turned");
    assert_eq!(ws.groups.rev, rev + 1);
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), false).expect("already so");
    assert_eq!(ws.groups.rev, rev + 1);
}

#[test]
fn the_switch_is_saved_with_the_groups_and_an_old_file_without_it_goes_up() {
    let mut ws = sample_with_groups();
    let limits = Limits::default();
    let anna = address(&ws, "anna");
    ws.set_guest_membership_goes_up(&ctx(&anna, &limits), false).expect("turned");
    let text = serde_json::to_string(&ws.groups).expect("saved");
    let again: crate::groups::Groups = serde_json::from_str(&text).expect("read");
    assert!(!again.guest_membership_goes_up);
    // a file written before the switch existed has no such member: membership goes up, as it did
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    value.as_object_mut().expect("an object").remove("guest_membership_goes_up");
    let old: crate::groups::Groups = serde_json::from_value(value).expect("an old file");
    assert!(old.guest_membership_goes_up);
}
