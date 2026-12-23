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
    for (name, tab, view) in [("runners", 0, "runners"), ("runs", 1, "runs"), ("secrets", 2, "secrets"), ("agents", 3, "agents"), ("compute", 4, "compute"), ("ci-jobs", 7, "ci-jobs")] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(ws.tab, tab, "{name}");
        let state = state(&ws);
        assert_eq!(state["view"], view, "{name}");
        assert_eq!(state["section"], "runners");
        assert_eq!(state["runners"], 3);
        assert_eq!(state["secrets"], 4);
        assert_eq!(state["agents"], 3);
    }
}

#[test]
fn the_runners_scene_has_the_first_runner_open() {
    let mut ws = window();
    scene(&mut ws, "runners").expect("a scene");
    assert_eq!(crate::ws_runners::runner_name(&ws.workspace, &crate::ws_host_runners::open_runner(&ws).expect("a runner")), "Build runner 1");
}

#[test]
fn the_scenes_with_a_sheet_open_the_sheet_the_state_op_names() {
    for (name, sheet) in [
        ("runner-detail", "runner"),
        ("sheet-secret-new", "secret-new"),
        ("sheet-secret-remove", "secret-remove"),
        ("sheet-agent-new", "agent-new"),
        ("sheet-agent-remove", "agent-remove"),
        ("sheet-compute-on", "compute"),
        ("sheet-compute-understood", "compute"),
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
    assert_eq!(ws.runners_ui.drafts.secret, "Release signing key");
    scene(&mut ws, "sheet-agent-new").expect("a scene");
    assert_eq!(ws.runners_ui.drafts.agent, "Changelog agent");
    scene(&mut ws, "sheet-add-runner").expect("a scene");
    assert_eq!(ws.drafts.server_role, Some(azworkspace_core::admin_model::ServerRole::Runner));
    assert_eq!(ws.drafts.server_host, "198.51.100.24");
    scene(&mut ws, "sheet-compute-on").expect("a scene");
    assert!(!ws.runners_ui.understood);
    scene(&mut ws, "sheet-compute-understood").expect("a scene");
    assert!(ws.runners_ui.understood);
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
    assert_eq!(state(&ws)["actor"], "clara@example.org");
    scene(&mut ws, "runners-empty").expect("a scene");
    assert_eq!(state(&ws)["runners"], 0);
}

#[test]
fn the_scenes_fix_the_day_so_that_the_date_of_the_pictures_stays() {
    let mut ws = window();
    scene(&mut ws, "compute").expect("a scene");
    assert_eq!(ws.today(), azworkspace_core::groups::day_of(1_800_000_000));
}

#[test]
fn the_publish_scenes_show_each_state_of_the_card() {
    for (name, folder, state_word, may) in [
        ("runners-publish-folder", false, "never", true),
        ("runners-publish", true, "never", true),
        ("runners-published", true, "current", true),
        ("runners-publish-changed", true, "changed", true),
        ("runners-publish-failed", true, "never", true),
        ("runners-publish-limited", true, "never", false),
    ] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        let state = state(&ws);
        assert_eq!(state["publish"]["state"], state_word, "{name}");
        assert_eq!(state["publish"]["may"], may, "{name}");
        assert_eq!(!state["publish"]["folder"].as_str().unwrap_or_default().is_empty(), folder, "{name}");
        assert_eq!(state["view"], "runners", "{name}");
    }
    let mut ws = window();
    scene(&mut ws, "runners-publish-failed").expect("a scene");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-runners-publish-folder-missing"));
    let mut ws = window();
    scene(&mut ws, "runners-published").expect("a scene");
    let folder = ws.publish_folder().expect("a folder");
    assert!(folder.join(azworkspace_core::runner_publish::SIGNED_FILE).is_file() && folder.join(azworkspace_core::runner_publish::KEY_FILE).is_file());
}
