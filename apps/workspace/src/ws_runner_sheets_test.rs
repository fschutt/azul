use std::path::PathBuf;

use azworkspace_core::{groups::day_of, limits::Limits, runners_sample::sample_with_runners};

use super::*;
use crate::{has_id, ws::Services, ws_nav::Section};

fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws.open_section(Section::Runners);
    ws
}

fn app() -> RefAny {
    RefAny::new(())
}

fn first_runner(ws: &Ws) -> String {
    ws.workspace.runner_servers()[0].id.clone()
}

fn every_sheet(ws: &Ws) -> Vec<RunnerSheet> {
    let (runner, secret, agent) = (first_runner(ws), ws.workspace.runners.secrets[0].id.clone(), ws.workspace.runners.agents[0].id.clone());
    vec![
        RunnerSheet::Runner { id: runner.clone() },
        RunnerSheet::Secret { rename: None },
        RunnerSheet::Secret { rename: Some(secret.clone()) },
        RunnerSheet::RemoveSecret { id: secret },
        RunnerSheet::Agent,
        RunnerSheet::RemoveAgent { id: agent },
        RunnerSheet::Compute { runner },
    ]
}

#[test]
fn every_sheet_has_a_name_of_its_own_for_the_state_op() {
    let ws = window();
    let mut names: Vec<&str> = every_sheet(&ws).iter().map(name).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before);
    assert_eq!(name(&RunnerSheet::Agent), "agent-new");
}

#[test]
fn every_sheet_has_a_title_that_is_a_key_and_a_content() {
    let _words = crate::l10n::in_english();
    let ws = window();
    for sheet_kind in every_sheet(&ws) {
        let (title, _dom) = sheet(&ws, &app(), &sheet_kind);
        assert!(title.starts_with("azworkspace-"), "{title}");
        assert!(!azul_appkit::l10n::t(title).starts_with("azworkspace-"), "{title} has words");
    }
}

#[test]
fn the_sheet_of_a_runner_has_the_card_and_the_close_button() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (_, dom) = sheet(&ws, &app(), &RunnerSheet::Runner { id: first_runner(&ws) });
    assert!(has_id(&dom, "workspace-runner-detail"));
    assert!(has_id(&dom, "workspace-sheet-close"));
}

#[test]
fn the_sheet_of_a_secret_name_has_one_field_and_no_place_for_a_value() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (_, dom) = sheet(&ws, &app(), &RunnerSheet::Secret { rename: None });
    for id in ["workspace-secret-name", "workspace-secret-save", "workspace-sheet-cancel"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-secret-value"));
}

#[test]
fn what_the_model_said_stays_inside_the_sheet() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let mut out = Vec::new();
    crate::ws_runners::reduce(&mut ws, RunnersAct::Sheet(RunnerSheet::Agent), &mut out);
    crate::ws_runners::reduce(&mut ws, RunnersAct::SaveAgent, &mut out);
    let (_, dom) = sheet(&ws, &app(), &RunnerSheet::Agent);
    assert!(has_id(&dom, "workspace-sheet-notice"));
    assert!(has_id(&dom, "workspace-agent-name"));
}

#[test]
fn the_questions_before_a_removal_have_a_red_button_and_a_cancel() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (secret, agent) = (ws.workspace.runners.secrets[0].id.clone(), ws.workspace.runners.agents[0].id.clone());
    let (_, dom) = sheet(&ws, &app(), &RunnerSheet::RemoveSecret { id: secret });
    assert!(has_id(&dom, "workspace-secret-remove-go") && has_id(&dom, "workspace-sheet-cancel"));
    let (_, dom) = sheet(&ws, &app(), &RunnerSheet::RemoveAgent { id: agent });
    assert!(has_id(&dom, "workspace-agent-remove-go") && has_id(&dom, "workspace-sheet-cancel"));
}

#[test]
fn the_compute_sheet_has_the_sentence_to_tick_and_the_button_before_and_after() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let runner = first_runner(&ws);
    for understood in [false, true] {
        ws.runners_ui.understood = understood;
        let (_, dom) = sheet(&ws, &app(), &RunnerSheet::Compute { runner: runner.clone() });
        for id in ["workspace-compute-understood", "workspace-compute-go", "workspace-sheet-cancel"] {
            assert!(has_id(&dom, id), "{id} ({understood})");
        }
    }
}
