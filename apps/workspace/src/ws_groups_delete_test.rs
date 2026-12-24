//! Deleting an empty group: the question, the model's refusals in words, and what the window does
//! after the group is gone.

use std::path::PathBuf;

use azul::prelude::*;
use azworkspace_core::{
    groups::{day_of, EVERYONE_ID},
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

fn group(ws: &Ws, name: &str) -> String {
    ws.workspace.groups.groups.iter().find(|g| g.name == name).map(|g| g.id.clone()).expect("a group")
}

fn go(ws: &mut Ws, act: PeopleAct) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    out
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

#[test]
fn the_button_opens_the_question_and_the_question_deletes_the_empty_group() {
    let mut ws = window();
    let pilot = group(&ws, "Old pilot");
    ws.groups_ui.group = Some(pilot.clone());
    let asked = go(&mut ws, PeopleAct::Sheet(GroupSheet::Delete { group: pilot.clone() }));
    assert!(asked.is_empty(), "asking changes nothing");
    assert_eq!(ws.sheet, Sheet::Groups(GroupSheet::Delete { group: pilot.clone() }));
    assert!(ws.workspace.groups.get(&pilot).is_some());
    let effects = go(&mut ws, PeopleAct::DeleteGroup(pilot.clone()));
    assert_eq!(effects, [Effect::Save]);
    assert!(ws.workspace.groups.get(&pilot).is_none(), "the group is gone");
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.groups_ui.group, None, "the page does not show a group that is gone");
    assert_eq!((notice_key(&ws), ws.notice.as_ref().and_then(|w| w.get("name"))), (Some("azworkspace-groups-deleted"), Some("Old pilot")));
}

#[test]
fn a_group_with_people_or_with_a_group_in_it_is_refused_in_the_models_words_and_stays() {
    for name in ["Docs team", "Release 2.0", "Engineering", "Sales"] {
        let mut ws = window();
        let id = group(&ws, name);
        let before = ws.workspace.groups.groups.len();
        let effects = go(&mut ws, PeopleAct::DeleteGroup(id.clone()));
        assert!(effects.is_empty(), "{name}: nothing is saved");
        assert_eq!(notice_key(&ws), Some("azworkspace-groups-not-empty"), "{name}");
        assert_eq!(ws.workspace.groups.groups.len(), before, "{name}");
        assert!(ws.workspace.groups.get(&id).is_some(), "{name}");
    }
}

#[test]
fn the_group_everyone_cannot_be_deleted() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let effects = go(&mut ws, PeopleAct::DeleteGroup(EVERYONE_ID.to_string()));
    assert!(effects.is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-everyone-fixed"));
    assert!(ws.workspace.groups.get(EVERYONE_ID).is_some());
}

#[test]
fn a_person_who_may_not_delete_gets_the_models_refusal_and_nothing_changes() {
    let mut ws = window();
    // Clara is admin of one project and a member of the team above it: she owns nothing and administers no workspace
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "clara")).map(|p| p.id.clone());
    let pilot = group(&ws, "Old pilot");
    let effects = go(&mut ws, PeopleAct::DeleteGroup(pilot.clone()));
    assert!(effects.is_empty());
    assert!(notice_key(&ws).is_some_and(|key| key.starts_with("azworkspace-groups-")), "{:?}", ws.notice);
    assert!(ws.workspace.groups.get(&pilot).is_some());
}

#[test]
fn deleting_another_group_leaves_the_open_group_and_the_folds_as_they_were() {
    let mut ws = window();
    let docs = group(&ws, "Docs team");
    let pilot = group(&ws, "Old pilot");
    ws.groups_ui.group = Some(docs.clone());
    ws.groups_ui.folded = vec![pilot.clone(), docs.clone()];
    let _effects = go(&mut ws, PeopleAct::DeleteGroup(pilot.clone()));
    assert_eq!(ws.groups_ui.group, Some(docs.clone()));
    assert_eq!(ws.groups_ui.folded, vec![docs], "the fold of the group that is gone is dropped");
}

#[test]
fn the_card_of_every_group_has_the_delete_button_and_the_question_has_cancel_the_warning_and_the_red_button() {
    let _words = crate::l10n::in_english();
    let ws = window();
    for name in ["Old pilot", "Docs team", "Engineering"] {
        let id = group(&ws, name);
        let dom = crate::ws_groups_ui::detail(&ws, &RefAny::new(()), &id);
        assert!(has_id(&dom, &format!("workspace-group-delete-{id}")), "{name}");
    }
    let pilot = group(&ws, "Old pilot");
    let (title, dom) = crate::ws_group_sheets::sheet(&ws, &RefAny::new(()), &GroupSheet::Delete { group: pilot });
    assert_eq!(title, "azworkspace-groups-sheet-delete");
    for id in ["workspace-sheet-cancel", "workspace-group-delete-warning", "workspace-group-delete-go"] {
        assert!(has_id(&dom, id), "{id}");
    }
}

#[test]
fn the_state_op_names_the_sheet() {
    let mut ws = window();
    let pilot = group(&ws, "Old pilot");
    ws.sheet = Sheet::Groups(GroupSheet::Delete { group: pilot });
    assert_eq!(crate::ws_group_sheets::name(&GroupSheet::Delete { group: String::new() }), "group-delete");
    let state: serde_json::Value = serde_json::from_str(&crate::ws_e2e::state_json(&ws)).expect("JSON");
    assert_eq!(state["sheet"], "group-delete");
}

#[test]
fn the_two_scenes_show_the_group_that_can_be_deleted_and_the_question_over_it() {
    let mut ws = window();
    crate::ws_e2e::scene(&mut ws, "groups-pilot").expect("a scene");
    let pilot = group(&ws, "Old pilot");
    assert_eq!(crate::ws_groups_ui::open_group(&ws), Some(pilot.clone()));
    assert_eq!(ws.sheet, Sheet::None);
    crate::ws_e2e::scene(&mut ws, "sheet-group-delete").expect("a scene");
    let pilot = group(&ws, "Old pilot");
    assert_eq!(ws.sheet, Sheet::Groups(GroupSheet::Delete { group: pilot }));
    assert_eq!(ws.tab, 1, "the Groups tab");
}
