//! The contract of the screens: what a screen is handed, how a command is made, and that no screen names the window.

use azworkspace_core::words::Words;

use super::*;

/// How strictly a source is read: the logic of a screen names nothing of the window; its look layer may name the
/// field keys (`ws::Field`) and the messages (`ws_actions::Act`) that the look helpers carry.
#[derive(Clone, Copy)]
enum Kind {
    Logic,
    Ui,
}

/// The words that no source of a screen may hold (whole words, comments too).
const NEVER: [&str; 5] = ["Ws", "Manager", "Services", "ws_jobs", "ws_nav"];

/// What only the logic of a screen may not hold besides: the window's action and field enums and its module path.
const NEVER_IN_LOGIC: [&str; 3] = ["ws_actions", "ws_host", "ws"];

/// The sources of the networks and the calls to the machines that serve a page.
fn networks_sources() -> Vec<(&'static str, &'static str, Kind)> {
    vec![
        ("ws_networks.rs", include_str!("ws_networks.rs"), Kind::Logic),
        ("ws_networks_ui.rs", include_str!("ws_networks_ui.rs"), Kind::Ui),
        ("ws_deploy.rs", include_str!("ws_deploy.rs"), Kind::Logic),
        ("ws_deploy_ui.rs", include_str!("ws_deploy_ui.rs"), Kind::Ui),
    ]
}

/// The sources of the pages: the screen, its views, and its sheets.
fn pages_sources() -> Vec<(&'static str, &'static str, Kind)> {
    vec![
        ("ws_pages.rs", include_str!("ws_pages.rs"), Kind::Logic),
        ("ws_pages_ui.rs", include_str!("ws_pages_ui.rs"), Kind::Ui),
        ("ws_page_sheets.rs", include_str!("ws_page_sheets.rs"), Kind::Ui),
    ]
}

/// The sources of the programs on a server.
fn programs_sources() -> Vec<(&'static str, &'static str, Kind)> {
    vec![("ws_programs.rs", include_str!("ws_programs.rs"), Kind::Logic), ("ws_programs_ui.rs", include_str!("ws_programs_ui.rs"), Kind::Ui)]
}

/// The sources of the runners and of the mesh of the runners: the screens, their views, and the sheets of the runners.
fn runners_sources() -> Vec<(&'static str, &'static str, Kind)> {
    vec![
        ("ws_runners.rs", include_str!("ws_runners.rs"), Kind::Logic),
        ("ws_runners_ui.rs", include_str!("ws_runners_ui.rs"), Kind::Ui),
        ("ws_runner_sheets.rs", include_str!("ws_runner_sheets.rs"), Kind::Ui),
        ("ws_mesh.rs", include_str!("ws_mesh.rs"), Kind::Logic),
        ("ws_mesh_ui.rs", include_str!("ws_mesh_ui.rs"), Kind::Ui),
    ]
}

/// The whole words of a source.
fn words_of(source: &str) -> Vec<&str> {
    source.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect()
}

fn sources() -> Vec<(&'static str, &'static str, Kind)> {
    let mut all = networks_sources();
    all.extend(pages_sources());
    all.extend(programs_sources());
    all.extend(runners_sources());
    all
}

#[test]
fn the_screens_name_nothing_of_the_window() {
    for (name, source, kind) in sources() {
        let words = words_of(source);
        for never in NEVER {
            assert!(!words.contains(&never), "{name} names `{never}`");
        }
        if matches!(kind, Kind::Logic) {
            for never in NEVER_IN_LOGIC {
                assert!(!words.contains(&never), "{name} names `{never}`");
            }
            assert!(!source.contains("crate::ws::"), "{name} names the window's module");
        }
    }
}

#[test]
fn a_command_that_worked_says_its_first_note_and_asks_for_a_save() {
    let mut cmds: Vec<Cmd<(), ()>> = Vec::new();
    assert!(done(Ok(7), |_| vec![Words::new("a-note"), Words::new("b-note")], &mut cmds));
    assert!(matches!(cmds.as_slice(), [Cmd::Notice(Some(words)), Cmd::Save] if words.key == "a-note"));
}

#[test]
fn a_command_that_worked_without_a_note_clears_the_notice() {
    let mut cmds: Vec<Cmd<(), ()>> = Vec::new();
    assert!(done(Ok(()), |()| Vec::new(), &mut cmds));
    assert!(matches!(cmds.as_slice(), [Cmd::Notice(None), Cmd::Save]));
}

#[test]
fn a_refusal_says_why_and_asks_for_no_save() {
    let mut cmds: Vec<Cmd<(), ()>> = Vec::new();
    assert!(!done(Err::<(), _>(Words::new("no-way")), |()| Vec::new(), &mut cmds));
    assert!(matches!(cmds.as_slice(), [Cmd::Notice(Some(words))] if words.key == "no-way"));
}

#[test]
fn the_person_who_acts_is_a_role_of_the_model() {
    let stage = Stage::new("anna@example.org");
    let (model, _machines) = azworkspace_core::networks_sample::sample_world();
    assert!(stage.facts().may_manage_servers(&model));
    let ben = Stage::new("ben@example.org");
    assert!(!ben.facts().may_manage_servers(&model));
    let nobody = Stage::new("nobody@example.org");
    assert!(nobody.facts().role(&model).is_none());
    assert!(!nobody.facts().may_manage_servers(&model));
}
