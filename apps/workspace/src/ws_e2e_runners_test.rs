use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::ws::Services;

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

#[test]
fn every_scene_of_the_runners_is_in_the_list_of_all_scenes_and_can_be_shown() {
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let mut ws = window();
        assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
        assert_eq!(ws.section, Section::Runners, "{name}");
    }
    assert!(!is_scene("groups"));
    assert!(scene(&mut window(), "groups").is_err());
}

#[test]
fn the_scenes_open_the_tab_their_names_say() {
    for (name, tab, view) in [("runners", 0, "runners"), ("runs", 1, "runs"), ("secrets", 2, "secrets"), ("agents", 3, "agents"), ("ci-jobs", 6, "ci-jobs")] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(ws.tab, tab, "{name}");
        let state = state(&ws);
        assert_eq!(state["view"], view, "{name}");
        assert_eq!(state["section"], "runners");
        assert_eq!(state["runners"], 3);
        assert_eq!(state["secrets"], 4);
    }
}

#[test]
fn the_scenes_of_a_runner_show_its_card_as_their_names_say() {
    let mut ws = window();
    scene(&mut ws, "runners").expect("a scene");
    assert_eq!((state(&ws)["runner_open"].as_str(), ws.runners_ui.advanced), (Some("build-server"), false));
    scene(&mut ws, "runner-changed").expect("a scene");
    assert_eq!((state(&ws)["runner_changes"].as_u64(), ws.runners_ui.advanced), (Some(3), true));
    scene(&mut ws, "runner-saved").expect("a scene");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-runner-saved"));
    assert_eq!(ws.mesh_ui.rules.as_ref().map(|list| list.version), Some(5));
}

#[test]
fn the_scenes_with_a_sheet_open_the_sheet_the_state_op_names() {
    for (name, sheet) in [
        ("runner-detail", "runner"),
        ("sheet-secret-new", "secret-new"),
        ("sheet-secret-remove", "secret-remove"),
        ("sheet-add-runner", "add-server"),
    ] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws)["sheet"], sheet, "{name}");
    }
}

#[test]
fn the_forms_are_filled_the_way_the_pictures_need_them() {
    let mut ws = window();
    scene(&mut ws, "sheet-secret-new").expect("a scene");
    assert_eq!(ws.runners_ui.drafts.secret, "RELEASE_SIGNING_KEY");
    scene(&mut ws, "sheet-add-runner").expect("a scene");
    assert_eq!(ws.drafts.server_role, Some(azworkspace_core::admin_model::ServerRole::Runner));
    assert_eq!(ws.drafts.server_host, "198.51.100.24");
}

#[test]
fn the_refused_text_is_gone_from_the_scene_and_the_refusal_is_in_the_sheet() {
    let mut ws = window();
    scene(&mut ws, "sheet-secret-refused").expect("a scene");
    assert!(ws.runners_ui.drafts.secret.is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-runners-looks-like-value"));
    assert_eq!(state(&ws)["sheet"], "secret-new");
    assert_eq!(ws.workspace.runners.secrets.len(), 4);
}

#[test]
fn the_limited_scene_has_a_member_who_acts_and_the_empty_one_has_no_runner() {
    let mut ws = window();
    scene(&mut ws, "runners-limited").expect("a scene");
    assert!(!ws.may_change_runners());
    assert_eq!(state(&ws)["actor"], ws.workspace.key_of("clara@example.org").as_str());
    scene(&mut ws, "runners-empty").expect("a scene");
    assert_eq!(state(&ws)["runners"], 0);
}
