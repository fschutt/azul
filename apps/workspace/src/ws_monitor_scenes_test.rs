use super::*;
use crate::ws_e2e::{scene, state_json};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), crate::ws::Services::sample(), None)
}

#[test]
fn every_scene_of_the_monitor_can_be_shown_through_the_scene_op() {
    for name in NAMES {
        let mut ws = window();
        assert_eq!(scene(&mut ws, name), Ok(()), "{name}");
    }
}

#[test]
fn a_scene_has_a_week_of_history_and_nothing_is_written_or_looked_at() {
    let mut ws = window();
    scene(&mut ws, "monitor-overview").expect("a scene");
    assert!(ws.monitor.invented && !ws.monitor.engine.is_kept());
    assert!(ws.dir.to_string_lossy().contains("azworkspace-scene-"));
    assert!(!crate::ws_monitor::due(&ws, now() + 1_000_000));
    let answer = ws.monitor.engine.answer(&Query::of("server.cpu.pct", Range::D7), now());
    assert_eq!(answer.lines.len(), 2, "one line per server");
    for line in &answer.lines {
        assert!(line.points.len() > 100, "{}", line.points.len());
    }
}

#[test]
fn the_scene_that_is_empty_has_no_numbers_at_all() {
    let mut ws = window();
    scene(&mut ws, "monitor-empty").expect("a scene");
    assert!(ws.monitor.engine.store().is_empty());
    assert!(ws.monitor.engine.alerts.active.is_empty());
    assert_eq!((ws.section, ws.view()), (Section::Overview, View::Graphs));
}

#[test]
fn each_scene_opens_the_tab_it_is_named_for() {
    for (name, section, view) in [
        ("monitor-overview", Section::Overview, View::Graphs),
        ("monitor-servers", Section::Overview, View::Graphs),
        ("monitor-mail", Section::Overview, View::Graphs),
        ("monitor-domains", Section::Overview, View::Graphs),
        ("monitor-alerts", Section::Overview, View::Alerts),
        ("monitor-server-down", Section::Overview, View::Alerts),
        ("monitor-editor", Section::Overview, View::Graphs),
        ("monitor-export", Section::Overview, View::Graphs),
        ("monitor-arrange", Section::Overview, View::Graphs),
        ("monitor-fresh", Section::Overview, View::Graphs),
    ] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!((ws.section, ws.view()), (section, view), "{name}");
    }
}

#[test]
fn the_editor_scene_has_the_form_open_on_a_dashboard_of_the_user() {
    let mut ws = window();
    scene(&mut ws, "monitor-editor").expect("a scene");
    let editor = ws.monitor.editor.as_ref().expect("the form");
    assert_eq!(editor.title, "Mail queue");
    assert!(ws.workspace.monitor.dashboard(&editor.dashboard).is_some_and(|d| !d.shipped));
    assert!(editor.build().is_ok());
}

#[test]
fn the_export_scene_shows_the_values_of_the_first_panel_as_csv() {
    let mut ws = window();
    scene(&mut ws, "monitor-export").expect("a scene");
    let shown = ws.monitor.export.as_ref().expect("the export");
    assert_eq!(shown.title, "azworkspace-graphs-export-csv");
    assert!(shown.text.lines().count() > 10, "{}", shown.text.lines().count());
}

#[test]
fn the_state_op_tells_what_the_monitor_holds() {
    let mut ws = window();
    scene(&mut ws, "monitor-alerts").expect("a scene");
    let state: serde_json::Value = serde_json::from_str(&state_json(&ws)).expect("the state is JSON");
    let monitor = &state["monitor"];
    assert_eq!(monitor["dashboard"], "overview");
    assert_eq!(monitor["firing"], 2);
    assert_eq!((&monitor["incidents"], &monitor["pane"]), (&serde_json::json!(2), &serde_json::json!("active")));
    assert!(monitor["series"].as_u64().unwrap_or(0) > 30);
    assert!(monitor["panels"].as_u64().unwrap_or(0) >= 6);
    assert_eq!(monitor["editor"], false);
    assert_eq!(monitor["kept"], false);
}
