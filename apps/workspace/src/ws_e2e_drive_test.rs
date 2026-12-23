use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{ws::Services, ws_drive::steps_of, ws_nav::Section};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

fn steps(ws: &Ws) -> Vec<(String, String)> {
    state(ws)["drive"]["steps"].as_array().map(|list| list.iter().map(|s| (s["step"].as_str().unwrap_or_default().to_string(), s["status"].as_str().unwrap_or_default().to_string())).collect()).unwrap_or_default()
}

#[test]
fn every_scene_of_the_copy_is_in_the_list_of_all_scenes_and_can_be_shown_on_the_sync_tab() {
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let mut ws = window();
        assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
        assert_eq!((ws.section, ws.tab), (Section::Mail, 3), "{name}");
        assert_eq!(state(&ws)["view"], "sync", "{name}");
    }
    assert!(!is_scene("pages"));
    assert!(scene(&mut window(), "pages").is_err());
}

#[test]
fn the_first_scene_has_nothing_given_and_the_second_has_the_inputs_with_the_steps_pending() {
    let mut ws = window();
    scene(&mut ws, "drive-need").expect("a scene");
    assert_eq!(state(&ws)["drive"]["complete"], false);
    assert!(steps(&ws).is_empty());
    scene(&mut ws, "drive-set").expect("a scene");
    let state = state(&ws);
    assert_eq!((state["drive"]["complete"].clone(), state["drive"]["key"].clone(), state["drive"]["bucket"].clone()), (true.into(), "01234567".into(), "mail-drops".into()));
    assert_eq!(steps(&ws).iter().map(|(_, status)| status.as_str()).collect::<Vec<_>>(), ["pending"; 4]);
}

#[test]
fn the_waiting_scene_stops_before_the_names_and_the_done_scene_has_all_four_steps_done() {
    let mut ws = window();
    scene(&mut ws, "drive-waiting").expect("a scene");
    assert_eq!(state(&ws)["drive"]["waiting"], true);
    assert_eq!(steps(&ws).iter().map(|(_, status)| status.as_str()).collect::<Vec<_>>(), ["done", "pending", "pending", "pending"]);
    scene(&mut ws, "drive-done").expect("a scene");
    assert_eq!(state(&ws)["drive"]["done"], true);
    assert_eq!(state(&ws)["drive"]["waiting"], false);
    assert_eq!(state(&ws)["notice"], "azworkspace-drive-done-no-key");
    assert!(state(&ws)["drive"]["upload_key"].is_null());
}

#[test]
fn the_failed_scene_has_a_step_that_stopped_with_its_reason() {
    let mut ws = window();
    scene(&mut ws, "drive-failed").expect("a scene");
    assert_eq!(steps(&ws).iter().map(|(_, status)| status.as_str()).collect::<Vec<_>>(), ["done", "done", "failed", "pending"]);
    assert_eq!(steps_of(&ws).len(), 4);
}

#[test]
fn the_limited_scene_is_a_member_who_acts() {
    let mut ws = window();
    scene(&mut ws, "drive-limited").expect("a scene");
    assert!(state(&ws)["actor"].as_str().is_some_and(|actor| actor.starts_with("ben@")));
    assert!(!ws.may_change_drive());
}

#[test]
fn the_scenes_with_a_sheet_open_the_sheet_the_state_op_names() {
    for (name, sheet) in [("sheet-drive", "drive-form"), ("sheet-drive-refused", "drive-form"), ("sheet-drive-change", "drive-form"), ("sheet-drive-remove", "drive-remove")] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws)["sheet"], sheet, "{name}");
    }
}

#[test]
fn the_refused_scene_shows_the_words_of_the_check_and_keeps_nothing() {
    let mut ws = window();
    scene(&mut ws, "sheet-drive-refused").expect("a scene");
    assert_eq!(state(&ws)["notice"], "azworkspace-drive-drop-bad");
    assert_eq!(state(&ws)["drive"]["complete"], false);
}

#[test]
fn the_key_the_scenes_type_is_made_up() {
    assert!(MADE_UP_KEY.contains("0123456789abcdef0123456789abcdef"));
    assert!(azworkspace_core::drive_setup::parse_drop_key(MADE_UP_KEY, "", &Limits::default()).is_ok(), "it is a valid record, of nobody");
}

#[test]
fn the_scenes_of_the_upload_key_show_it_given_refused_and_the_question_before_it_goes() {
    let mut ws = window();
    scene(&mut ws, "drive-key").expect("a scene");
    assert_eq!((state(&ws)["drive"]["upload_key"].clone(), state(&ws)["notice"].clone()), ("7Q4M".into(), "azworkspace-drive-key-given".into()));
    scene(&mut ws, "drive-key-wide").expect("a scene");
    assert!(state(&ws)["drive"]["upload_key"].is_null());
    assert_eq!(state(&ws)["notice"], "azworkspace-drive-key-wide");
    scene(&mut ws, "sheet-drive-take-key").expect("a scene");
    assert_eq!(state(&ws)["drive"]["upload_key"], "7Q4M");
    scene(&mut ws, "drive-back").expect("a scene");
    assert_eq!(state(&ws)["notice"], "azworkspace-back-done");
}
