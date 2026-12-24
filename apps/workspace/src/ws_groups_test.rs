use std::path::PathBuf;

use azworkspace_core::{
    group_policy::POLICY_FIELDS,
    groups::{day_of, EVERYONE_ID},
    groups_ops::sample_with_groups,
    limits::Limits,
};

use super::*;
use crate::ws::Services;

/// The sample with groups, on the day it was made.
fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_groups(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws
}

fn person_id(ws: &Ws, local: &str) -> String {
    ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == local)).map(|p| p.id.clone()).expect("a person")
}

fn group(ws: &Ws, name: &str) -> String {
    ws.workspace.groups.groups.iter().find(|g| g.name == name).map(|g| g.id.clone()).expect("a group")
}

/// A press of a button: what the model said stays in the notice, the effects are returned.
fn go(ws: &mut Ws, act: PeopleAct) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    out
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

// ---- who acts, which day it is ----

#[test]
fn the_first_owner_acts_unless_a_scene_names_somebody_else() {
    let mut ws = window();
    assert_eq!(ws.actor(), person_id(&ws, "anna"));
    assert_eq!(ws.actor_role(), Some(Role::Owner));
    ws.groups_ui.actor = Some(person_id(&ws, "clara"));
    assert_eq!(ws.actor_role(), Some(Role::Member));
    // A sample without anybody is one that was just made: whoever made it is its owner. A list that lost its people has no owner.
    let mut nobody = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None);
    assert_eq!((nobody.actor().as_str(), nobody.actor_role()), ("account:sample", Some(Role::Owner)));
    nobody.workspace.maker = None;
    assert_eq!(nobody.actor_role(), None);
}

#[test]
fn an_admin_acts_when_the_workspace_has_no_owner() {
    let mut ws = window();
    for person in &mut ws.workspace.people {
        if person.role == Role::Owner {
            person.role = Role::Admin;
        }
    }
    assert_eq!(ws.actor_role(), Some(Role::Admin));
}

#[test]
fn today_is_the_fixed_day_of_a_scene_or_the_day_of_the_clock() {
    let mut ws = window();
    assert_eq!(ws.today(), day_of(1_800_000_000));
    ws.groups_ui.today = None;
    assert!(ws.today() >= day_of(1_700_000_000), "the clock is later than the end of 2023");
}

#[test]
fn a_person_who_may_not_gets_fewer_buttons_than_an_owner() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    let owner = ws.allowed(Some(&docs));
    assert!(owner.contains(&GroupAction::AddMember));
    ws.groups_ui.actor = Some(person_id(&ws, "clara"));
    let member = ws.allowed(Some(&docs));
    assert!(member.len() < owner.len());
    assert!(!member.contains(&GroupAction::DeleteGroup));
}

// ---- names and days ----

#[test]
fn a_day_is_written_as_the_day_and_the_month() {
    let _words = crate::l10n::in_english();
    let today = day_of(1_800_000_000);
    assert_eq!(date_words(today), "15 Jan");
    assert_eq!(date_words(today + 54), "10 Mar");
    assert_eq!(date_words(today + 80), "5 Apr");
    assert_eq!(date_words(0), "1 Jan");
}

#[test]
fn the_end_of_february_is_right_in_a_leap_year_and_in_a_year_that_is_none() {
    let _words = crate::l10n::in_english();
    assert_eq!(date_words(21_243), "29 Feb");
    assert_eq!(date_words(21_244), "1 Mar");
    assert_eq!(date_words(day_of(1_800_000_000) + 44), "28 Feb");
    assert_eq!(date_words(day_of(1_800_000_000) + 45), "1 Mar");
    assert_eq!(date_year_words(21_243), "29 Feb 2028");
}

#[test]
fn every_day_of_four_hundred_years_has_a_month_and_a_day_in_range() {
    for day in (0..146_097u32).step_by(7) {
        let (_, month, d) = civil(day);
        assert!(month < 12, "{day}");
        assert!((1..=31).contains(&d), "{day}");
    }
}

#[test]
fn everyone_has_a_word_and_a_person_without_a_name_is_shown_by_the_address() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let everyone = ws.workspace.groups.get(EVERYONE_ID).cloned().expect("the group of everyone");
    assert_eq!(group_name(&everyone), t("azworkspace-groups-everyone-name"));
    assert_ne!(group_name(&everyone), "azworkspace-groups-everyone-name");
    let ben = person_id(&ws, "ben");
    assert_eq!(person_name(&ws, &ben), "Ben Example");
    ws.workspace.people.iter_mut().find(|p| p.id == ben).expect("Ben").name.clear();
    assert_eq!(person_name(&ws, &ben), "ben@example.org");
    ws.workspace.people.iter_mut().find(|p| p.id == ben).expect("Ben").mail = None;
    assert_eq!(person_name(&ws, &ben), ben);
    assert_eq!(person_name(&ws, "nobody@nowhere.example"), "nobody@nowhere.example");
}

/// Two of one name are told apart by the address, else by the role, else by a number.
#[test]
fn two_people_of_one_name_are_told_apart() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let ben = person_id(&ws, "ben");
    let add = |ws: &mut Ws, role: Role| ws.workspace.add_person("Ben Example", role, &Limits::default()).expect("a person").id;
    let guest = add(&mut ws, Role::Guest);
    assert_eq!((person_name(&ws, &ben).as_str(), person_name(&ws, &guest).as_str()), ("Ben Example (ben@example.org)", "Ben Example (Guest)"));
    let second = add(&mut ws, Role::Guest);
    assert_eq!((person_name(&ws, &guest).as_str(), person_name(&ws, &second).as_str()), ("Ben Example (2)", "Ben Example (3)"));
}

// ---- the values of the rules ----

#[test]
fn every_rule_offers_values_that_read_differently_and_that_a_patch_keeps_and_gives_back() {
    let _words = crate::l10n::in_english();
    for field in POLICY_FIELDS {
        let offered = options(field);
        assert!(offered.len() >= 2, "{field:?}");
        let mut said: Vec<String> = offered.iter().map(|value| value_words(field, *value)).collect();
        assert!(said.iter().all(|text| !text.is_empty() && !text.starts_with("azworkspace-")), "{field:?}: {said:?}");
        said.sort();
        said.dedup();
        assert_eq!(said.len(), offered.len(), "{field:?}: two values read the same");
        for value in offered {
            let mut patch = PolicyPatch::default();
            assert_eq!(set_value(&patch, field), None);
            put_value(&mut patch, field, Some(value));
            assert_eq!(set_value(&patch, field), Some(value), "{field:?}");
            put_value(&mut patch, field, None);
            assert_eq!(patch, PolicyPatch::default(), "{field:?}: a rule taken away leaves nothing");
        }
    }
}

#[test]
fn a_value_of_another_rule_changes_nothing() {
    let mut patch = PolicyPatch::default();
    put_value(&mut patch, PolicyField::MaxDevices, Some(RuleValue::Hours(4)));
    assert_eq!(patch, PolicyPatch::default());
}

#[test]
fn a_group_takes_the_kinds_that_fit_in_the_one_above_it() {
    assert_eq!(kinds_in(None), vec![GroupKind::Team, GroupKind::Department, GroupKind::Project]);
    assert_eq!(kinds_in(Some(GroupKind::Department)), vec![GroupKind::Team, GroupKind::Department, GroupKind::Project]);
    assert_eq!(kinds_in(Some(GroupKind::Team)), vec![GroupKind::Team, GroupKind::Project]);
    assert!(kinds_in(Some(GroupKind::Project)).is_empty());
    let ws = window();
    assert_eq!(first_kind_in(&ws, None), GroupKind::Team);
    assert_eq!(first_kind_in(&ws, Some("no-such-group")), GroupKind::Team);
}

// ---- the people ----

/// The press on a role of the person whose card is open.
fn ask(ws: &Ws, role: Role) -> PeopleAct {
    PeopleAct::AskRole { person: ws.groups_ui.person.clone().expect("a person"), role }
}

fn asked(ws: &Ws) -> Option<Role> {
    ws.groups_ui.role_ask.as_ref().map(|(_, role)| *role)
}

#[test]
fn a_role_is_asked_once_and_changed_with_the_second_press() {
    let mut ws = window();
    let ben = person_id(&ws, "ben");
    go(&mut ws, PeopleAct::OpenPerson(ben.clone()));
    assert!({ let ask = ask(&ws, Role::Admin); go(&mut ws, ask) }.is_empty());
    assert_eq!(asked(&ws), Some(Role::Admin));
    assert_eq!(ws.workspace.person(&ben).map(|p| p.role), Some(Role::Member), "nothing changed yet");
    go(&mut ws, PeopleAct::CancelRole);
    assert_eq!(asked(&ws), None);
    { let ask = ask(&ws, Role::Admin); go(&mut ws, ask) };
    assert_eq!(go(&mut ws, PeopleAct::ConfirmRole), vec![Effect::Save]);
    assert_eq!(ws.workspace.person(&ben).map(|p| p.role), Some(Role::Admin));
    assert_eq!(asked(&ws), None);
}

#[test]
fn the_role_a_person_has_already_is_not_asked() {
    let mut ws = window();
    let ben = person_id(&ws, "ben");
    go(&mut ws, PeopleAct::OpenPerson(ben));
    { let ask = ask(&ws, Role::Member); go(&mut ws, ask) };
    assert_eq!(asked(&ws), None);
}

#[test]
fn the_last_owner_keeps_the_role_and_the_refusal_is_said() {
    let mut ws = window();
    let anna = person_id(&ws, "anna");
    go(&mut ws, PeopleAct::OpenPerson(anna.clone()));
    { let ask = ask(&ws, Role::Member); go(&mut ws, ask) };
    assert_eq!(asked(&ws), None, "what cannot be done is not asked");
    assert_eq!(notice_key(&ws), Some("azworkspace-model-last-owner"));
    assert!(go(&mut ws, PeopleAct::ConfirmRole).is_empty());
    assert_eq!(ws.workspace.person(&anna).map(|p| p.role), Some(Role::Owner));
}

#[test]
fn an_admin_may_name_members_but_not_an_owner_and_a_member_names_nobody() {
    let mut ws = window();
    let ben = person_id(&ws, "ben");
    let anna = person_id(&ws, "anna");
    ws.workspace.set_role(&ben, Role::Admin).expect("a role");
    ws.groups_ui.actor = Some(ben);
    go(&mut ws, PeopleAct::OpenPerson(anna));
    { let ask = ask(&ws, Role::Admin); go(&mut ws, ask) };
    assert_eq!(asked(&ws), None, "an admin does not touch an owner");
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-not-allowed"));
    ws.notice = None;
    let dora = person_id(&ws, "dora");
    go(&mut ws, PeopleAct::OpenPerson(dora));
    { let ask = ask(&ws, Role::Admin); go(&mut ws, ask) };
    assert_eq!(asked(&ws), Some(Role::Admin), "but a member may be made admin");
    { let ask = ask(&ws, Role::Owner); go(&mut ws, ask) };
    assert_eq!(asked(&ws), None, "and nobody may be made owner by an admin");
    ws.groups_ui.actor = Some(person_id(&ws, "clara"));
    { let ask = ask(&ws, Role::Guest); go(&mut ws, ask) };
    assert_eq!(asked(&ws), None);
}

/// The list can change between the press and the "Yes": the role goes to the person whose card was open, or to nobody.
#[test]
fn a_role_goes_to_the_person_who_was_asked_about_and_to_nobody_else() {
    let mut ws = window();
    let ben = person_id(&ws, "ben");
    // the page shows a person before anybody was chosen: the button of the card is about that one
    ws.groups_ui.person = None;
    go(&mut ws, PeopleAct::AskRole { person: ben.clone(), role: Role::Admin });
    assert_eq!(asked(&ws), Some(Role::Admin));
    let before: Vec<Role> = ws.workspace.people.iter().filter(|p| p.id != ben).map(|p| p.role).collect();
    ws.workspace.people.retain(|p| p.id != ben);
    assert!(go(&mut ws, PeopleAct::ConfirmRole).is_empty());
    assert_eq!(ws.workspace.people.iter().map(|p| p.role).collect::<Vec<_>>(), before);
}

#[test]
fn a_phone_opens_a_sheet_where_a_desktop_marks_a_row() {
    let mut ws = window();
    let ben = person_id(&ws, "ben");
    let docs = group(&ws, "Docs team");
    go(&mut ws, PeopleAct::OpenPerson(ben.clone()));
    go(&mut ws, PeopleAct::OpenGroup(docs.clone()));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.groups_ui.person.as_deref(), Some(ben.as_str()));
    assert_eq!(ws.groups_ui.group.as_deref(), Some(docs.as_str()));
    ws.phone = true;
    go(&mut ws, PeopleAct::OpenPerson(ben.clone()));
    assert_eq!(ws.sheet, Sheet::Groups(GroupSheet::Person { person: ben }));
    go(&mut ws, PeopleAct::OpenGroup(docs.clone()));
    assert_eq!(ws.sheet, Sheet::Groups(GroupSheet::Detail { group: docs.clone() }));
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Rules { group: docs.clone(), edit: false }));
    go(&mut ws, PeopleAct::Back(Some(docs.clone())));
    assert_eq!(ws.sheet, Sheet::Groups(GroupSheet::Detail { group: docs }), "a phone goes back to the group");
    ws.phone = false;
    go(&mut ws, PeopleAct::Back(None));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn the_tree_folds_and_unfolds_and_the_list_of_members_switches() {
    let mut ws = window();
    let eng = group(&ws, "Engineering");
    go(&mut ws, PeopleAct::Fold(eng.clone()));
    assert_eq!(ws.groups_ui.folded, vec![eng.clone()]);
    go(&mut ws, PeopleAct::Fold(eng));
    assert!(ws.groups_ui.folded.is_empty());
    go(&mut ws, PeopleAct::ToggleInside);
    assert!(ws.groups_ui.direct_only);
    go(&mut ws, PeopleAct::ToggleInside);
    assert!(!ws.groups_ui.direct_only);
}

// ---- put a person into a group ----

#[test]
fn a_person_is_put_into_a_group_with_the_end_counted_from_today() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    let dora = person_id(&ws, "dora");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Add { group: docs.clone() }));
    go(&mut ws, PeopleAct::PickPerson(dora.clone()));
    go(&mut ws, PeopleAct::PickUntil(Some(30)));
    go(&mut ws, PeopleAct::PickRole(GroupRole::Admin));
    assert_eq!(go(&mut ws, PeopleAct::AddMember(docs.clone())), vec![Effect::Save]);
    let made = ws.workspace.groups.membership(&docs, &dora).cloned().expect("a membership");
    assert_eq!(made.role, GroupRole::Admin);
    assert_eq!(made.expires_on, Some(day_of(1_800_000_000) + 30));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.groups_ui.pick, None);
}

#[test]
fn nobody_is_put_into_a_group_before_somebody_is_picked() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Add { group: docs.clone() }));
    assert!(go(&mut ws, PeopleAct::AddMember(docs)).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-pick-person"));
}

#[test]
fn a_person_who_is_in_already_shows_the_role_and_the_end_to_change() {
    let mut ws = window();
    let release = group(&ws, "Release 2.0");
    let emil = person_id(&ws, "emil");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Add { group: release }));
    go(&mut ws, PeopleAct::PickPerson(emil.clone()));
    assert_eq!(ws.groups_ui.role, Some(GroupRole::Member));
    assert_eq!(ws.groups_ui.until, Some(54));
    assert_eq!(ws.groups_ui.pick.as_deref(), Some(emil.as_str()));
}

#[test]
fn a_member_row_opens_the_add_sheet_with_the_person_picked() {
    let mut ws = window();
    let release = group(&ws, "Release 2.0");
    let clara = person_id(&ws, "clara");
    go(&mut ws, PeopleAct::ChangeMember { group: release.clone(), person: clara.clone() });
    assert_eq!(ws.sheet, Sheet::Groups(GroupSheet::Add { group: release }));
    assert_eq!(ws.groups_ui.pick.as_deref(), Some(clara.as_str()));
    assert_eq!(ws.groups_ui.role, Some(GroupRole::Admin));
}

#[test]
fn a_guest_is_refused_in_a_team_and_the_refusal_is_in_the_notice_without_a_save() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    let emil = person_id(&ws, "emil");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Add { group: docs.clone() }));
    go(&mut ws, PeopleAct::PickPerson(emil));
    assert!(go(&mut ws, PeopleAct::AddMember(docs.clone())).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-guest-only-projects"));
    assert!(matches!(ws.sheet, Sheet::Groups(GroupSheet::Add { .. })), "the sheet stays, so that the words are read");
}

#[test]
fn a_person_is_taken_out_of_a_group() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    let ben = person_id(&ws, "ben");
    assert_eq!(go(&mut ws, PeopleAct::RemoveMember { group: docs.clone(), person: ben.clone() }), vec![Effect::Save]);
    assert!(ws.workspace.groups.membership(&docs, &ben).is_none());
    assert!(go(&mut ws, PeopleAct::RemoveMember { group: docs, person: ben }).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-not-member"));
}

// ---- make, rename, move, archive ----

#[test]
fn a_group_is_made_in_the_group_that_is_open_and_the_tree_opens_to_it() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    ws.groups_ui.folded.push(docs.clone());
    go(&mut ws, PeopleAct::Sheet(GroupSheet::New { parent: Some(docs.clone()), rename: None }));
    ws.drafts.group_name = "Handbook".to_string();
    assert_eq!(go(&mut ws, PeopleAct::SaveGroup), vec![Effect::Save]);
    let made = ws.workspace.groups.groups.iter().find(|g| g.name == "Handbook").cloned().expect("a group");
    assert_eq!(made.parent.as_deref(), Some(docs.as_str()));
    assert_eq!(made.kind, GroupKind::Team, "the first kind that fits");
    assert_eq!(ws.groups_ui.group.as_deref(), Some(made.id.as_str()));
    assert!(ws.groups_ui.folded.is_empty());
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_group_is_made_of_the_kind_that_was_chosen() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::New { parent: Some(docs), rename: None }));
    ws.drafts.group_name = "Autumn push".to_string();
    go(&mut ws, PeopleAct::PickKind(GroupKind::Project));
    go(&mut ws, PeopleAct::SaveGroup);
    assert_eq!(ws.workspace.groups.groups.iter().find(|g| g.name == "Autumn push").map(|g| g.kind), Some(GroupKind::Project));
}

#[test]
fn a_group_without_a_name_or_with_a_name_in_use_is_refused_and_says_so() {
    let mut ws = window();
    let eng = group(&ws, "Engineering");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::New { parent: Some(eng.clone()), rename: None }));
    assert!(go(&mut ws, PeopleAct::SaveGroup).is_empty());
    assert!(ws.notice.is_some());
    ws.drafts.group_name = "Docs team".to_string();
    let before = ws.workspace.groups.groups.len();
    assert!(go(&mut ws, PeopleAct::SaveGroup).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-name-taken"));
    assert_eq!(ws.workspace.groups.groups.len(), before);
    assert!(matches!(ws.sheet, Sheet::Groups(GroupSheet::New { .. })));
}

#[test]
fn a_group_is_renamed_from_the_sheet_that_holds_its_name() {
    let mut ws = window();
    let sales = group(&ws, "Sales");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::New { parent: None, rename: Some(sales.clone()) }));
    assert_eq!(ws.drafts.group_name, "Sales");
    ws.drafts.group_name = "Revenue".to_string();
    assert_eq!(go(&mut ws, PeopleAct::SaveGroup), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&sales).map(|g| g.name.as_str()), Some("Revenue"));
}

#[test]
fn a_move_asks_for_a_place_first_and_the_model_refuses_a_loop_and_a_kind_that_does_not_fit() {
    let mut ws = window();
    let sales = group(&ws, "Sales");
    let emea = group(&ws, "EMEA");
    let docs = group(&ws, "Docs team");
    let eng = group(&ws, "Engineering");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Move { group: sales.clone() }));
    assert!(go(&mut ws, PeopleAct::MoveGroup(sales.clone())).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-pick-place"));
    go(&mut ws, PeopleAct::PickTarget(Some(emea)));
    assert!(go(&mut ws, PeopleAct::MoveGroup(sales.clone())).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-cycle"));
    go(&mut ws, PeopleAct::PickTarget(Some(docs)));
    assert!(go(&mut ws, PeopleAct::MoveGroup(sales.clone())).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-parent-kind"));
    go(&mut ws, PeopleAct::PickTarget(Some(eng.clone())));
    assert_eq!(go(&mut ws, PeopleAct::MoveGroup(sales.clone())), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&sales).and_then(|g| g.parent.clone()), Some(eng));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn the_top_level_is_a_place_too() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Move { group: docs.clone() }));
    go(&mut ws, PeopleAct::PickTarget(None));
    assert_eq!(ws.groups_ui.target, Some(None));
    assert_eq!(go(&mut ws, PeopleAct::MoveGroup(docs.clone())), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&docs).and_then(|g| g.parent.clone()), None);
}

#[test]
fn a_group_is_archived_and_brought_back() {
    let mut ws = window();
    let pilot = group(&ws, "Old pilot");
    assert_eq!(go(&mut ws, PeopleAct::Archive { group: pilot.clone(), archive: false }), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&pilot).map(|g| g.state), Some(GroupState::Active));
    assert_eq!(go(&mut ws, PeopleAct::Archive { group: pilot.clone(), archive: true }), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&pilot).map(|g| g.state), Some(GroupState::Archived));
}

#[test]
fn the_end_of_a_project_is_counted_from_today_and_a_team_has_none() {
    let mut ws = window();
    let release = group(&ws, "Release 2.0");
    let docs = group(&ws, "Docs team");
    let today = day_of(1_800_000_000);
    assert_eq!(go(&mut ws, PeopleAct::SetEnd { group: release.clone(), days: Some(10) }), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&release).and_then(|g| g.ends_on), Some(today + 10));
    assert_eq!(go(&mut ws, PeopleAct::SetEnd { group: release.clone(), days: None }), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&release).and_then(|g| g.ends_on), None);
    assert!(go(&mut ws, PeopleAct::SetEnd { group: docs, days: Some(10) }).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-project-only"));
}

// ---- the rules ----

#[test]
fn the_rules_sheet_starts_from_what_the_group_sets_and_saves_what_was_chosen() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Rules { group: docs.clone(), edit: true }));
    assert_eq!(ws.groups_ui.rules.max_devices, Some(8), "the rule the group sets already");
    go(&mut ws, PeopleAct::Rule(PolicyField::MaxDevices, Some(RuleValue::Devices(3))));
    go(&mut ws, PeopleAct::Rule(PolicyField::SsoRequired, Some(RuleValue::Flag(true))));
    assert_eq!(go(&mut ws, PeopleAct::SaveRules(docs.clone())), vec![Effect::Save]);
    let saved = ws.workspace.groups.get(&docs).map(|g| g.policy.clone()).expect("a group");
    assert_eq!(saved.max_devices, Some(3));
    assert_eq!(saved.sso_required, Some(true));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_rule_that_is_taken_away_or_cleared_is_not_set_any_more() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Rules { group: docs.clone(), edit: true }));
    go(&mut ws, PeopleAct::Rule(PolicyField::MaxDevices, None));
    assert_eq!(ws.groups_ui.rules.max_devices, None);
    go(&mut ws, PeopleAct::Rule(PolicyField::Audit, Some(RuleValue::Audit(Audit::Admin))));
    assert!(ws.groups_ui.rules.audit.is_some());
    go(&mut ws, PeopleAct::ClearRules);
    assert_eq!(ws.groups_ui.rules, PolicyPatch::default());
    assert_eq!(go(&mut ws, PeopleAct::SaveRules(docs.clone())), vec![Effect::Save]);
    assert_eq!(ws.workspace.groups.get(&docs).map(|g| g.policy.clone()), Some(PolicyPatch::default()));
}

#[test]
fn opening_a_sheet_empties_the_forms_of_the_one_before() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    ws.drafts.group_query = "dora".to_string();
    ws.drafts.group_name = "left over".to_string();
    ws.groups_ui.pick = Some("somebody".to_string());
    ws.groups_ui.role = Some(GroupRole::Owner);
    ws.groups_ui.until = Some(7);
    ws.groups_ui.kind = Some(GroupKind::Project);
    ws.groups_ui.target = Some(None);
    ws.notice = Some(Words::new("azworkspace-groups-not-allowed"));
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Add { group: docs }));
    assert!(ws.drafts.group_query.is_empty() && ws.drafts.group_name.is_empty());
    assert_eq!((ws.groups_ui.pick.clone(), ws.groups_ui.role, ws.groups_ui.until, ws.groups_ui.kind, ws.groups_ui.target.clone()), (None, None, None, None, None));
    assert!(ws.notice.is_none());
}

// ---- remove a person ----

#[test]
fn removing_a_person_takes_them_out_of_every_group_and_the_workspace() {
    let mut ws = window();
    let dora = person_id(&ws, "dora");
    let sales = group(&ws, "Sales");
    go(&mut ws, PeopleAct::OpenPerson(dora.clone()));
    go(&mut ws, PeopleAct::Sheet(GroupSheet::Offboard { person: dora.clone() }));
    // the places are still being asked what is theirs: the removal waits, whoever presses
    go(&mut ws, PeopleAct::Offboard(dora.clone()));
    assert_eq!(notice_key(&ws), Some("azworkspace-access-wait"));
    ws.access_ui.looking = 0;
    // somebody has to take over: the group Sales has no other owner
    go(&mut ws, PeopleAct::Offboard(dora.clone()));
    assert_eq!(notice_key(&ws), Some("azworkspace-access-successor-needed"));
    assert!(ws.workspace.person(&dora).is_some());
    let anna = person_id(&ws, "anna");
    ws.access_ui.successor = Some(anna.clone());
    let effects = go(&mut ws, PeopleAct::Offboard(dora.clone()));
    assert_eq!(effects, vec![Effect::Save], "the workspace is written before anything is taken away");
    assert!(ws.workspace.person(&dora).is_none());
    assert_eq!(ws.workspace.groups.membership(&sales, &anna).map(|m| m.role), Some(GroupRole::Owner));
    assert!(ws.workspace.groups.memberships.iter().all(|m| !m.person.eq_ignore_ascii_case(&dora)));
    assert!(ws.workspace.groups.get(&sales).is_some(), "the group stays");
    assert_eq!(notice_key(&ws), Some("azworkspace-people-removed"));
    assert_eq!(ws.notice.as_ref().and_then(|words| words.get("name")), Some("Dora Example"));
    assert_eq!(ws.groups_ui.person, None);
    assert!(matches!(ws.sheet, Sheet::Groups(GroupSheet::Access { .. })), "what is still open is shown");
}

#[test]
fn the_last_owner_is_not_removed_and_nothing_of_their_groups_is_lost() {
    let mut ws = window();
    let anna = person_id(&ws, "anna");
    let eng = group(&ws, "Engineering");
    assert!(go(&mut ws, PeopleAct::Offboard(anna.clone())).is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-access-last-admin"));
    assert!(ws.workspace.person(&anna).is_some());
    assert_eq!(ws.workspace.groups.membership(&eng, &anna).map(|m| m.role), Some(GroupRole::Owner));
}

#[test]
fn a_person_who_may_not_remove_people_removes_nobody() {
    let mut ws = window();
    ws.groups_ui.actor = Some(person_id(&ws, "clara"));
    let dora = person_id(&ws, "dora");
    assert!(go(&mut ws, PeopleAct::Offboard(dora.clone())).is_empty());
    assert!(ws.workspace.person(&dora).is_some());
    assert!(ws.notice.is_some());
}

#[test]
fn a_refresh_changes_nothing() {
    let mut ws = window();
    let before = ws.workspace.clone();
    assert!(go(&mut ws, PeopleAct::Refresh).is_empty());
    assert_eq!(ws.workspace, before);
}

#[test]
fn a_group_with_no_name_is_shown_with_words_and_never_as_nothing() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let mut docs = ws.workspace.groups.get(&group(&ws, "Docs team")).cloned().expect("a group");
    assert_eq!(group_name(&docs), "Docs team");
    for empty in ["", "   "] {
        docs.name = empty.to_string();
        assert_eq!(group_name(&docs), "Unnamed group", "{empty:?}");
    }
}
