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
fn every_scene_of_the_move_is_in_the_list_of_all_scenes_and_shows_the_names_of_the_shop() {
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        let (ws, state) = shown_of(name);
        assert_eq!(ws.section, Section::Domains, "{name}");
        assert_eq!(state["view"], "names", "{name}");
        assert_eq!(ws.domain_open.as_deref(), Some(CASE_NO_TEMPLATE), "{name}");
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
fn the_scenes_are_on_the_page_their_names_say() {
    let table = [
        ("names-move", "idle", "none"),
        ("names-move-waiting", "waiting", "none"),
        ("sheet-move-intro", "intro", "move-dns"),
        ("sheet-move-failed", "intro", "move-dns"),
        ("sheet-move-review", "review", "move-dns"),
        ("sheet-move-paste", "review", "move-dns"),
        ("sheet-move-confirm-copy", "confirm-copy", "move-dns"),
        ("sheet-move-copied", "review", "move-dns"),
        ("sheet-move-dnssec", "review", "move-dns"),
        ("sheet-move-servers", "servers", "move-dns"),
        ("sheet-move-wait-old", "waiting", "move-dns"),
        ("sheet-move-wait-new", "waiting", "move-dns"),
        ("sheet-move-verify", "verify", "move-dns"),
        ("sheet-move-done", "done", "move-dns"),
        ("sheet-move-back-confirm", "confirm-back", "move-dns"),
        ("sheet-move-back-done", "back", "move-dns"),
        ("sheet-move-reopened", "waiting", "move-dns"),
    ];
    assert_eq!(table.len(), SCENES.len(), "every scene is in the table");
    for (name, phase, flow) in table {
        let (ws, state) = shown_of(name);
        assert_eq!(state["move_phase"], phase, "{name}");
        assert_eq!(ws.flows.shown().map_or("none", crate::ws_flow::Flow::name), flow, "{name}");
        assert_eq!(state["sheet"], "none", "{name}: the flow stands in the content, not in a sheet");
    }
}

#[test]
fn the_state_op_tells_what_the_scenes_found() {
    let (_, review) = shown_of("sheet-move-review");
    assert_eq!(review["move_rows"], 10);
    assert_eq!(review["move_rows_to_copy"], 6);
    assert_eq!(review["move_rows_copied"], 1);
    assert_eq!(review["move_rows_different"], 1);
    assert_eq!(review["move_rows_cannot"], 1);
    assert_eq!(review["move_dnssec"], "off");
    assert_eq!(review["move_step"], "copy");
    assert_eq!(review["move_key_kept"], true);
    assert_eq!(review["move_draft_key"], false, "the key left the field");
    let (_, copied) = shown_of("sheet-move-copied");
    assert_eq!(copied["move_rows_to_copy"], 0);
    let (_, dnssec) = shown_of("sheet-move-dnssec");
    assert_eq!(dnssec["move_dnssec"], "on");
    assert_eq!(dnssec["move_problem"], "azworkspace-move-dnssec-on");
    let (_, servers) = shown_of("sheet-move-servers");
    assert_eq!(servers["move_new_servers"], "matteo.ns.cloudflare.com,ruth.ns.cloudflare.com");
    assert_eq!(servers["move_old_servers"], "ns01.domaincontrol.com,ns02.domaincontrol.com");
    assert_eq!(servers["move_registry"], "ns01.domaincontrol.com,ns02.domaincontrol.com");
    assert_eq!(servers["move_step"], "name-servers");
}

#[test]
fn the_wait_scenes_tell_what_the_registry_showed() {
    let (_, old) = shown_of("sheet-move-wait-old");
    assert_eq!(old["move_wait"], "old");
    assert_eq!(old["move_step"], "wait");
    let (_, new) = shown_of("sheet-move-wait-new");
    assert_eq!(new["move_wait"], "new-asked");
    assert_eq!(new["move_registry"], "matteo.ns.cloudflare.com,ruth.ns.cloudflare.com");
    let (_, verify) = shown_of("sheet-move-verify");
    assert_eq!(verify["move_step"], "verify");
    assert_eq!((verify["move_checked"].as_u64(), verify["move_found"].as_u64()), (Some(8), Some(7)));
    let (_, done) = shown_of("sheet-move-done");
    assert_eq!(done["move_step"], "done");
    assert_eq!((done["move_checked"].as_u64(), done["move_found"].as_u64()), (Some(8), Some(8)));
    assert_eq!(done["move_known"], 1);
}

#[test]
fn the_scene_that_reopens_the_move_reads_only_the_saved_state() {
    let (ws, state) = shown_of("sheet-move-reopened");
    assert_eq!(state["move_step"], "wait");
    assert_eq!(state["move_key_kept"], true);
    assert_eq!(ws.mover.known.len(), 1);
}

#[test]
fn the_sample_shop_is_the_one_the_scene_files_name() {
    assert_eq!(CASE_NO_TEMPLATE, "shop.example", "the scenario files select the shop by this name");
    let (_, state) = shown_of("sheet-move-intro");
    assert_eq!(state["move_domain"], "shop.example");
}
