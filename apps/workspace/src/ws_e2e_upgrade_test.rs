use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::ws::Services;

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn shown_of(name: &str) -> (Ws, serde_json::Value) {
    let mut ws = window();
    crate::ws_e2e::scene(&mut ws, name).expect("a scene");
    let state: serde_json::Value = serde_json::from_str(&crate::ws_e2e::state_json(&ws)).expect("the state is JSON");
    (ws, state)
}

#[test]
fn every_scene_of_the_upgrade_is_in_the_list_of_all_scenes_and_shows_the_programs_of_the_server() {
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let (ws, state) = shown_of(name);
        assert_eq!((&state["view"], &state["server_tab"]), (&"servers".into(), &"programs".into()), "{name}");
        assert!(ws.notice.is_none(), "{name}: a scene starts without a notice");
        assert_eq!(ws.running, 0, "{name}");
    }
    assert!(!is_scene("groups"));
    assert!(scene(&mut window(), "groups").is_err());
}

#[test]
fn no_scene_name_is_in_the_list_of_all_scenes_twice() {
    for &name in SCENES {
        assert_eq!(crate::ws_e2e::SCENES.iter().filter(|known| **known == name).count(), 1, "{name}");
    }
}

#[test]
fn the_scenes_are_in_the_step_their_names_say() {
    let table = [
        ("upgrade", "idle", "none"),
        ("upgrade-pending", "idle", "none"),
        ("sheet-upgrade-list", "listed", "upgrade"),
        ("sheet-upgrade-space", "listed", "upgrade"),
        ("sheet-upgrade-failed", "failed", "upgrade"),
        ("sheet-upgrade-confirm", "confirm-upgrade", "upgrade"),
        ("sheet-upgrade-ticked", "confirm-upgrade", "upgrade"),
        ("sheet-upgrade-running", "running-upgrade", "upgrade"),
        ("sheet-upgrade-done", "ended-upgrade", "upgrade"),
        ("sheet-upgrade-rolled-back", "ended-upgrade", "upgrade"),
        ("sheet-upgrade-rollback-failed", "ended-upgrade", "upgrade"),
        ("sheet-upgrade-lost", "lost", "upgrade"),
        ("sheet-upgrade-unfinished", "listed", "upgrade"),
        ("sheet-upgrade-resume-confirm", "confirm-resume", "upgrade"),
        ("sheet-upgrade-back-confirm", "confirm-back", "upgrade"),
        ("sheet-upgrade-back-done", "ended-back", "upgrade"),
    ];
    assert_eq!(table.len(), SCENES.len(), "every scene is in the table");
    for (name, step, sheet) in table {
        let (_, state) = shown_of(name);
        assert_eq!(state["upgrade_step"], step, "{name}");
        assert_eq!(state["sheet"], sheet, "{name}");
    }
}

#[test]
fn the_scenes_show_what_the_look_found_and_how_the_work_ended() {
    let (_, list) = shown_of("sheet-upgrade-list");
    assert_eq!(list["upgrade_rows"], 7);
    assert_eq!(list["upgrade_rows_red"], 0);
    assert_eq!(list["upgrade_target"], "v1.4.0");
    assert_eq!(list["upgrade_card"], "available");
    let (_, space) = shown_of("sheet-upgrade-space");
    assert_eq!(space["upgrade_rows_red"], 1);
    let (_, confirm) = shown_of("sheet-upgrade-confirm");
    assert_eq!(confirm["upgrade_notes_first"], true);
    assert_eq!(confirm["upgrade_ticked"], false);
    let (_, ticked) = shown_of("sheet-upgrade-ticked");
    assert_eq!(ticked["upgrade_ticked"], true);
    let (_, running) = shown_of("sheet-upgrade-running");
    assert_eq!(running["upgrade_steps"], "preflight:done,mail-before:done,hold:done,stop:done,backup:running");
    let (_, done) = shown_of("sheet-upgrade-done");
    assert_eq!(done["upgrade_finish"], "upgraded");
    assert_eq!(done["upgrade_card"], "current");
    assert_eq!(done["upgrade_pending"], 0);
    let (_, rolled) = shown_of("sheet-upgrade-rolled-back");
    assert_eq!(rolled["upgrade_finish"], "rolled-back");
    assert_eq!(rolled["upgrade_pending"], 0);
    let (_, broken) = shown_of("sheet-upgrade-rollback-failed");
    assert_eq!(broken["upgrade_finish"], "rollback-failed");
    assert_eq!(broken["upgrade_pending"], 1);
    let (_, lost) = shown_of("sheet-upgrade-lost");
    assert_eq!(lost["upgrade_pending"], 1);
    let (_, unfinished) = shown_of("sheet-upgrade-unfinished");
    assert_eq!(unfinished["upgrade_marker"], "backed-up");
    let (_, back) = shown_of("sheet-upgrade-back-done");
    assert_eq!(back["upgrade_finish"], "rolled-back");
    assert_eq!(back["upgrade_pending"], 0);
    let (_, pending) = shown_of("upgrade-pending");
    assert_eq!(pending["upgrade_pending"], 1);
}

#[test]
fn a_scene_starts_over_what_an_earlier_scene_left() {
    let mut ws = window();
    scene(&mut ws, "sheet-upgrade-lost").expect("a scene");
    assert_eq!(ws.upgrade.pending.len(), 1);
    scene(&mut ws, "upgrade").expect("a scene");
    assert!(ws.upgrade.pending.is_empty());
    assert_eq!(ws.upgrade.step, ws_upgrade::Step::Idle);
    assert_eq!(ws.sheet, crate::ws::Sheet::None);
}

#[test]
fn the_server_of_the_scenes_is_the_one_the_scene_files_name() {
    let (ws, state) = shown_of("sheet-upgrade-list");
    let id = ws.workspace.servers.first().map(|server| server.id.clone()).unwrap_or_default();
    assert_eq!(id, "srv-1", "the scenario files look for the ids of this server");
    assert_eq!(state["upgrade_server"], "srv-1");
}

#[test]
fn the_card_scene_tells_the_state_of_the_card_of_the_first_server_before_any_sheet_was_opened() {
    let (ws, state) = shown_of("upgrade");
    assert!(ws.upgrade.server.is_empty(), "no sheet was opened");
    assert_eq!(state["upgrade_card"], "available");
}
