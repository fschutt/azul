use std::path::PathBuf;

use azworkspace_core::{
    group_policy::PolicyPatch,
    groups::{day_of, Closure, GroupCtx},
    groups_ops::sample_with_groups,
    limits::Limits,
};

use super::*;
use crate::{has_id, ws::Services};

fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_groups(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws
}

fn address(ws: &Ws, local: &str) -> String {
    ws.workspace.people.iter().find(|p| p.local_part == local).map(azworkspace_core::admin_model::Person::address).expect("a person")
}

fn group(ws: &Ws, name: &str) -> Group {
    ws.workspace.groups.groups.iter().find(|g| g.name == name).cloned().expect("a group")
}

fn app() -> RefAny {
    RefAny::new(())
}

/// Every sheet there is, on the sample.
fn every_sheet(ws: &Ws) -> Vec<GroupSheet> {
    let docs = group(ws, "Docs team").id;
    vec![
        GroupSheet::Detail { group: docs.clone() },
        GroupSheet::Person { address: address(ws, "ben") },
        GroupSheet::Add { group: docs.clone() },
        GroupSheet::New { parent: Some(docs.clone()), rename: None },
        GroupSheet::New { parent: None, rename: Some(docs.clone()) },
        GroupSheet::Move { group: docs.clone() },
        GroupSheet::Delete { group: docs.clone() },
        GroupSheet::Rules { group: docs.clone(), edit: false },
        GroupSheet::Rules { group: docs, edit: true },
        GroupSheet::Offboard { address: address(ws, "dora") },
    ]
}

// ---- the names and the titles ----

#[test]
fn every_sheet_has_a_name_of_its_own_for_the_state_op() {
    let ws = window();
    let mut names: Vec<&str> = every_sheet(&ws).iter().map(name).collect();
    let all = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all);
}

#[test]
fn every_sheet_builds_with_a_title_that_has_words() {
    let _words = crate::l10n::in_english();
    let ws = window();
    for one in every_sheet(&ws) {
        let (title, _dom) = sheet(&ws, &app(), &one);
        assert!(title.starts_with("azworkspace-groups-sheet-"), "{one:?}");
        assert_ne!(t(title), title, "{one:?}: the title has no words");
    }
}

#[test]
fn a_sheet_of_a_group_that_is_gone_says_so_and_has_no_form() {
    let _words = crate::l10n::in_english();
    let ws = window();
    for one in [
        GroupSheet::Add { group: "grp-gone".to_string() },
        GroupSheet::Move { group: "grp-gone".to_string() },
        GroupSheet::Rules { group: "grp-gone".to_string(), edit: true },
    ] {
        let (_title, dom) = sheet(&ws, &app(), &one);
        assert!(!has_id(&dom, "workspace-group-pick-list"), "{one:?}");
        assert!(!has_id(&dom, "workspace-group-move-go"), "{one:?}");
        assert!(!has_id(&dom, "workspace-group-rules-save"), "{one:?}");
    }
}

// ---- put a person into a group ----

#[test]
fn what_was_typed_finds_a_person_by_name_or_by_address() {
    let ws = window();
    let ben = address(&ws, "ben");
    assert!(matches(&ws, &ben, ""));
    assert!(matches(&ws, &ben, "ben"));
    assert!(matches(&ws, &ben, "ben example"));
    assert!(matches(&ws, &ben, "ben@"));
    assert!(!matches(&ws, &ben, "dora"));
}

#[test]
fn the_add_sheet_lists_every_person_and_what_was_typed_narrows_the_list() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team").id;
    let (_title, all) = sheet(&ws, &app(), &GroupSheet::Add { group: docs.clone() });
    for id in ["workspace-group-query", "workspace-group-pick-list", "workspace-group-pick-4", "workspace-group-add-go", "workspace-group-role-member", "workspace-group-role-admin", "workspace-group-role-owner", "workspace-group-until-none", "workspace-group-until-7", "workspace-group-until-365"] {
        assert!(has_id(&all, id), "{id}");
    }
    assert!(!has_id(&all, "workspace-group-pick-5"), "the sample has five people");
    ws.drafts.group_query = "  DORA ".to_string();
    let (_title, narrowed) = sheet(&ws, &app(), &GroupSheet::Add { group: docs });
    assert!(has_id(&narrowed, "workspace-group-pick-0"));
    assert!(!has_id(&narrowed, "workspace-group-pick-1"));
}

#[test]
fn a_long_list_shows_a_dozen_people_and_says_how_many_more_there_are() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team").id;
    let domain = ws.workspace.people[0].domain.clone();
    for i in 0..20 {
        ws.workspace.add_person(&format!("Person {i}"), &format!("p{i}"), &domain, Role::Member, &Limits::default()).expect("a person");
    }
    let (_title, dom) = sheet(&ws, &app(), &GroupSheet::Add { group: docs });
    assert!(has_id(&dom, &format!("workspace-group-pick-{}", SHOWN - 1)));
    assert!(!has_id(&dom, &format!("workspace-group-pick-{SHOWN}")));
}

#[test]
fn the_end_of_a_membership_is_a_week_a_month_a_quarter_a_year_or_none() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team").id;
    ws.groups_ui.until = Some(30);
    let (_title, dom) = sheet(&ws, &app(), &GroupSheet::Add { group: docs });
    for days in ["none", "7", "30", "90", "365"] {
        assert!(has_id(&dom, &format!("workspace-group-until-{days}")), "{days}");
    }
    assert_eq!(ws_groups::date_words(ws.today() + 30), "14 Feb", "the day that is written under the chips");
}

// ---- make a group, move a group ----

#[test]
fn the_name_sheet_has_a_field_and_a_button_for_a_new_group_and_for_a_rename() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let docs = group(&ws, "Docs team").id;
    for one in [GroupSheet::New { parent: Some(docs.clone()), rename: None }, GroupSheet::New { parent: None, rename: Some(docs) }] {
        let (_title, dom) = sheet(&ws, &app(), &one);
        assert!(has_id(&dom, "workspace-group-name"), "{one:?}");
        assert!(has_id(&dom, "workspace-group-save"), "{one:?}");
    }
}

#[test]
fn the_groups_come_from_the_top_down_without_everyone_and_every_child_follows_its_parent() {
    let ws = window();
    let mut all = Vec::new();
    flat(&ws, None, 0, &mut all);
    assert!(all.iter().all(|(g, _)| g.kind != GroupKind::Everyone));
    let mut listed: Vec<(String, usize)> = all.iter().map(|(g, depth)| (g.name.clone(), *depth)).collect();
    for (at, (_, depth)) in listed.iter().enumerate() {
        assert!(*depth == 0 || listed[..at].iter().rev().any(|(_, above)| *above + 1 == *depth), "a group is listed before the one it is in");
    }
    listed.sort();
    let wanted: Vec<(String, usize)> = [("Docs team", 1), ("EMEA", 1), ("Engineering", 0), ("Old pilot", 0), ("Release 2.0", 2), ("Sales", 0)].iter().map(|(name, depth)| ((*name).to_string(), *depth)).collect();
    assert_eq!(listed, wanted);
}

#[test]
fn a_group_cannot_go_into_itself_a_group_that_does_not_take_its_kind_or_one_that_is_archived() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let sales = group(&ws, "Sales");
    let mut reasons = Vec::new();
    for place in ["EMEA", "Docs team", "Release 2.0", "Old pilot"] {
        reasons.push(no_place(&ws, &sales, &group(&ws, place)).unwrap_or_else(|| panic!("{place} takes no department")));
    }
    reasons.push(no_place(&ws, &group(&ws, "Docs team"), &group(&ws, "Engineering")).expect("it is in it already"));
    let all = reasons.len();
    reasons.sort();
    reasons.dedup();
    assert_eq!(reasons.len(), all, "each reason reads differently: {reasons:?}");
    assert_eq!(no_place(&ws, &group(&ws, "Docs team"), &group(&ws, "Sales")), None);
    assert_eq!(no_place(&ws, &sales, &group(&ws, "Engineering")), None);
}

#[test]
fn the_move_sheet_offers_the_top_level_and_marks_the_place_that_was_picked() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    let eng = group(&ws, "Engineering");
    let (_title, plain_list) = sheet(&ws, &app(), &GroupSheet::Move { group: docs.id.clone() });
    assert!(has_id(&plain_list, "workspace-group-place-top"));
    assert!(has_id(&plain_list, "workspace-group-move-go"));
    assert!(has_id(&plain_list, &format!("workspace-group-place-{}", eng.id)));
    ws.groups_ui.target = Some(Some(eng.id));
    let (_title, picked) = sheet(&ws, &app(), &GroupSheet::Move { group: docs.id });
    assert!(has_id(&picked, "workspace-group-move-go"));
}

#[test]
fn a_move_that_would_loosen_rules_says_so_before_it_is_made() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    let sales = group(&ws, "Sales");
    let eng = group(&ws, "Engineering");
    let one = |ws: &Ws, id: &str| sheet(ws, &app(), &GroupSheet::Move { group: id.to_string() }).1;
    assert!(!has_id(&one(&ws, &docs.id), "workspace-group-move-preview"), "no place picked yet");
    ws.groups_ui.target = Some(None);
    assert!(has_id(&one(&ws, &docs.id), "workspace-group-move-preview"), "out of Engineering the Docs team loses the rules Engineering holds");
    ws.groups_ui.target = Some(Some(eng.id));
    assert!(!has_id(&one(&ws, &sales.id), "workspace-group-move-preview"), "into a group that holds stricter rules nothing loosens");
}

#[test]
fn the_delete_sheet_asks_once_with_a_button_that_is_red() {
    let ws = window();
    let (title, dom) = sheet(&ws, &app(), &GroupSheet::Delete { group: group(&ws, "Old pilot").id });
    assert_eq!(title, "azworkspace-groups-sheet-delete");
    assert!(has_id(&dom, "workspace-group-delete-go"));
    assert!(has_id(&dom, "workspace-sheet-cancel"));
}

// ---- the rules ----

#[test]
fn a_group_inherits_the_rules_of_the_group_above_and_a_top_group_those_of_the_workspace() {
    let ws = window();
    let above = inherited(&ws, &group(&ws, "Docs team"));
    assert_eq!(above.max_devices, 5, "Engineering sets five devices");
    assert!(above.sso_required, "and the sign-in of the workspace");
    let top = group(&ws, "Engineering");
    assert_eq!(inherited(&ws, &top), ws.workspace.groups.account_policy);
}

#[test]
fn the_rules_sheet_in_edit_form_has_a_row_of_choices_per_rule_and_the_buttons() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team").id;
    ws.groups_ui.rules = ws.workspace.groups.get(&docs).map(|g| g.policy.clone()).unwrap_or_default();
    let (_title, dom) = sheet(&ws, &app(), &GroupSheet::Rules { group: docs.clone(), edit: true });
    for i in 0..POLICY_FIELDS.len() {
        assert!(has_id(&dom, &format!("workspace-rule-{i}-unset")), "{i}");
        assert!(has_id(&dom, &format!("workspace-rule-{i}-0")), "{i}");
    }
    for id in ["workspace-group-rules-clear", "workspace-group-rules-save", "workspace-sheet-cancel"] {
        assert!(has_id(&dom, id), "{id}");
    }
    let (_title, read) = sheet(&ws, &app(), &GroupSheet::Rules { group: docs, edit: false });
    assert!(has_id(&read, "workspace-group-rules-edit"));
    assert!(!has_id(&read, "workspace-group-rules-save"));
}

#[test]
fn a_rule_that_is_looser_than_the_group_above_is_marked_and_a_stricter_one_is_not() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team").id;
    ws.groups_ui.rules = PolicyPatch { max_devices: Some(10), ..PolicyPatch::default() };
    let (_title, looser) = sheet(&ws, &app(), &GroupSheet::Rules { group: docs.clone(), edit: true });
    assert!(has_id(&looser, "workspace-rule-0-looser"), "ten devices where Engineering allows five");
    ws.groups_ui.rules = PolicyPatch { max_devices: Some(3), ..PolicyPatch::default() };
    let (_title, stricter) = sheet(&ws, &app(), &GroupSheet::Rules { group: docs, edit: true });
    assert!(!has_id(&stricter, "workspace-rule-0-looser"));
}

// ---- remove a person ----

#[test]
fn the_steps_of_a_removal_name_the_groups_that_are_left_and_who_takes_over() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let dora = address(&ws, "dora");
    let plan = ws.workspace.offboard_plan(&dora, ws.today()).expect("a plan");
    let left = step_detail(&ws, "azworkspace-groups-offboard-leave", &plan);
    assert!(left.len() == 1 && left[0].contains("Sales") && left[0].contains("EMEA"), "{left:?}");
    let handed = step_detail(&ws, "azworkspace-groups-offboard-handover", &plan);
    assert!(handed.len() == 1 && handed[0].contains("Sales"), "{handed:?}");
    let rekeyed = step_detail(&ws, "azworkspace-groups-offboard-rekey", &plan);
    assert!(rekeyed.len() == 1 && rekeyed[0].contains("Sales"), "{rekeyed:?}");
    assert!(step_detail(&ws, "azworkspace-groups-offboard-stop", &plan).is_empty());
}

#[test]
fn a_group_with_an_owner_above_it_is_handed_to_that_owner_and_a_top_group_to_the_admins() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team").id;
    let anna = address(&ws, "anna");
    let dora = address(&ws, "dora");
    let today = ws.today();
    let limits = Limits::default();
    let c = GroupCtx { actor: &anna, today, limits: &limits };
    ws.workspace.add_member(&c, &docs, &dora, GroupRole::Owner, None).expect("a member");
    let plan = ws.workspace.offboard_plan(&dora, today).expect("a plan");
    assert_eq!(plan.handed_over.len(), 2, "{plan:?}");
    assert!(plan.handed_over.iter().any(|(group, to)| *group == docs && to.as_deref() == Some(anna.as_str())), "Engineering above the team has an owner: {plan:?}");
    let handed = step_detail(&ws, "azworkspace-groups-offboard-handover", &plan);
    assert!(handed.iter().any(|line| line.contains("Docs team") && line.contains("Anna Example")), "{handed:?}");
    assert!(handed.iter().any(|line| line.contains("Sales") && line.contains("admins")), "{handed:?}");
}

#[test]
fn the_sheet_of_a_removal_lists_every_step_and_a_warning_and_a_red_button() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (title, dom) = sheet(&ws, &app(), &GroupSheet::Offboard { address: address(&ws, "dora") });
    assert_eq!(title, "azworkspace-groups-sheet-offboard");
    for id in ["workspace-offboard-step-0", "workspace-offboard-step-4", "workspace-offboard-warning", "workspace-offboard-go", "workspace-sheet-cancel"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-offboard-step-5"), "stop, leave, hand over, new keys, files stay");
}

#[test]
fn a_removal_of_somebody_who_is_not_there_shows_the_reason_and_only_a_close_button() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (_title, dom) = sheet(&ws, &app(), &GroupSheet::Offboard { address: "gone@nowhere.example".to_string() });
    assert!(has_id(&dom, "workspace-sheet-close"));
    assert!(!has_id(&dom, "workspace-offboard-go"));
}

#[test]
fn a_person_with_no_group_has_a_removal_with_nothing_to_leave() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let domain = ws.workspace.people[0].domain.clone();
    ws.workspace.add_person("Fay Example", "fay", &domain, Role::Member, &Limits::default()).expect("a person");
    let fay = address(&ws, "fay");
    assert!(ws.workspace.groups_of(&fay, Closure::Direct, ws.today()).is_empty());
    let plan = ws.workspace.offboard_plan(&fay, ws.today()).expect("a plan");
    assert!(plan.left.is_empty() && plan.handed_over.is_empty());
    assert_eq!(step_detail(&ws, "azworkspace-groups-offboard-leave", &plan), vec![String::new()]);
}

// ---- what the model said ----

#[test]
fn a_refusal_of_the_model_shows_inside_the_sheet() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let docs = group(&ws, "Docs team").id;
    let one = GroupSheet::Add { group: docs };
    let (_title, quiet) = sheet(&ws, &app(), &one);
    assert!(!has_id(&quiet, "workspace-sheet-notice"));
    ws.notice = Some(azworkspace_core::words::Words::new("azworkspace-groups-pick-person"));
    let (_title, said) = sheet(&ws, &app(), &one);
    assert!(has_id(&said, "workspace-sheet-notice"));
}
