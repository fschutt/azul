use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::ws::Services;

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn shown_of(name: &str) -> (Ws, serde_json::Value) {
    let mut ws = window();
    crate::ws_e2e::scene(&mut ws, name).expect("a scene");
    let state = serde_json::from_str(&crate::ws_e2e::state_json(&ws)).expect("the state is JSON");
    (ws, state)
}

#[test]
fn the_dmarc_scene_shows_a_look_with_two_warnings_and_the_reports_the_server_read() {
    let (ws, state) = shown_of("mail-reputation-dmarc");
    let rep = &state["mail"]["reputation"];
    assert_eq!(rep["looked"], true);
    assert_eq!(rep["fails"], 0, "{rep}");
    assert_eq!(rep["warns"], 2, "{rep}");
    assert!(rep["domains"][0]["dmarc_reports"].as_u64().is_some_and(|n| n > 0), "{rep}");
    assert!(ws.mail_ui.rep.looks.iter().all(|(_, look)| look.dmarc.is_some()), "the server's reports were read");
}

#[test]
fn the_no_tls_scene_says_the_relay_does_not_protect_the_connection_and_changes_nothing() {
    let (ws, state) = shown_of("sheet-relay-no-tls");
    assert_eq!(state["sheet"], "mail-relay");
    assert_eq!(state["mail"]["relay"]["form"]["choice"], "own");
    assert_eq!(state["mail"]["relay"]["form"]["said"], "no-tls");
    assert!(ws.mail_ui.relay.settings.entries.is_empty(), "a test changes nothing");
}

#[test]
fn the_no_tls_scene_shows_no_key_in_its_state() {
    let mut ws = window();
    crate::ws_e2e::scene(&mut ws, "sheet-relay-no-tls").expect("a scene");
    assert!(!crate::ws_e2e::state_json(&ws).contains(SAMPLE_RELAY_KEY));
}
