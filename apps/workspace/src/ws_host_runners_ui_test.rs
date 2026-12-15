//! The pages of the Runners section inside the window.

use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{groups::day_of, limits::Limits, runners_sample::sample_with_runners};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_host::{facts, Pre},
    ws_nav::Section,
};

/// A window on the Runners section, tab `tab`, on the sample with runners.
fn manager(tab: usize) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws.open_section(Section::Runners);
    ws.tab = tab;
    m.ws = ws;
    m
}

fn app() -> RefAny {
    RefAny::new(())
}

/// The card of one runner, as the window hands it to the screen.
fn runner_card(ws: &Ws, app: &RefAny, id: &str) -> Dom {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Runners);
    ws_runners_ui::runner_card(&ws.workspace, &f, app, id)
}

fn first_runner(m: &Manager) -> String {
    m.ws.workspace.runner_servers()[0].id.clone()
}

// ---- the runners ----

#[test]
fn the_runners_page_lists_every_runner_and_shows_the_open_one_beside_the_list() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let dom = page(&m, &app());
    for id in ["workspace-page-runners", "workspace-runner-add", "workspace-runner-row-0", "workspace-runner-row-1", "workspace-runner-row-2", "workspace-runner-detail"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-runner-row-3"));
    assert!(!has_id(&dom, "workspace-runners-empty"));
}

#[test]
fn on_a_phone_the_list_is_the_page_and_the_runner_is_a_sheet() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    m.ws.phone = true;
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-runner-row-0"));
    assert!(!has_id(&dom, "workspace-runner-detail"));
}

#[test]
fn a_workspace_with_no_runner_says_so_and_still_offers_the_button() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    m.ws.workspace.servers.clear();
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-runners-empty"));
    assert!(has_id(&dom, "workspace-runner-add"));
    assert!(!has_id(&dom, "workspace-runner-detail"));
}

#[test]
fn the_card_of_a_runner_has_a_switch_for_each_duty_secret_and_agent_and_the_compute_line() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let card = runner_card(&m.ws, &app(), &first_runner(&m));
    for id in [
        "workspace-runner-detail",
        "workspace-runner-duty-build",
        "workspace-runner-duty-test",
        "workspace-runner-offload",
        "workspace-runner-secret-0",
        "workspace-runner-secret-3",
        "workspace-runner-agent-0",
        "workspace-runner-agent-2",
        "workspace-runner-compute",
    ] {
        assert!(has_id(&card, id), "{id}");
    }
    assert!(!has_id(&card, "workspace-runner-secret-4"));
    assert!(!has_id(&card, "workspace-runner-not-allowed"));
}

#[test]
fn the_card_of_a_runner_that_is_gone_says_nobody_is_open() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let card = runner_card(&m.ws, &app(), "srv-gone");
    assert!(has_id(&card, "workspace-runner-detail"));
    assert!(!has_id(&card, "workspace-runner-duty-build"));
}

#[test]
fn a_member_sees_the_card_with_the_reason_and_no_button_that_adds() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    m.ws.groups_ui.actor = Some("clara@example.org".to_string());
    let card = runner_card(&m.ws, &app(), &first_runner(&m));
    assert!(has_id(&card, "workspace-runner-not-allowed"));
    assert!(has_id(&card, "workspace-runner-duty-build"), "the switch is there, dim");
}

#[test]
fn a_card_with_no_secret_name_and_no_agent_offers_to_add_one() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    m.ws.workspace.runners.secrets.clear();
    m.ws.workspace.runners.agents.clear();
    let card = runner_card(&m.ws, &app(), &first_runner(&m));
    assert!(has_id(&card, "workspace-runner-secret-add"));
    assert!(has_id(&card, "workspace-runner-agent-add"));
}

#[test]
fn the_card_lists_the_agent_that_waits_for_somebody_too() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let card = runner_card(&m.ws, &app(), &first_runner(&m));
    assert!(has_id(&card, "workspace-runner-agent-2"), "the nightly agent is listed");
}

#[test]
fn the_compute_line_says_off_idle_or_always() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    let (first, second) = (m.ws.workspace.runner_servers()[0].id.clone(), m.ws.workspace.runner_servers()[1].id.clone());
    assert_eq!(ws_runners_ui::compute_line(&m.ws.workspace, &first), "Confidential compute is off for this runner.");
    assert_eq!(ws_runners_ui::compute_line(&m.ws.workspace, &second), "Confidential compute enabled when runner is idle.");
    let mut out = Vec::new();
    crate::ws_host_runners::reduce(&mut m.ws, RunnersAct::ComputeIdle { runner: second.clone(), idle_only: false }, &mut out);
    assert_eq!(ws_runners_ui::compute_line(&m.ws.workspace, &second), "Confidential compute is on for this runner, also while it works.");
}

// ---- the secrets ----

#[test]
fn the_secrets_page_has_a_row_with_two_buttons_for_each_name_and_who_sees_it() {
    let _words = crate::l10n::in_english();
    let m = manager(1);
    let dom = page(&m, &app());
    for id in ["workspace-page-secrets", "workspace-secret-add", "workspace-secrets-note", "workspace-secret-row-0", "workspace-secret-rename-0", "workspace-secret-remove-0", "workspace-secret-row-3"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-secret-row-4"));
}

#[test]
fn a_member_sees_the_names_and_no_button_that_changes_them() {
    let _words = crate::l10n::in_english();
    let mut m = manager(1);
    m.ws.groups_ui.actor = Some("clara@example.org".to_string());
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-secret-row-0"));
    assert!(!has_id(&dom, "workspace-secret-rename-0"));
    assert!(!has_id(&dom, "workspace-secret-remove-0"));
}

#[test]
fn no_name_in_the_list_says_so() {
    let _words = crate::l10n::in_english();
    let mut m = manager(1);
    m.ws.workspace.runners.secrets.clear();
    assert!(has_id(&page(&m, &app()), "workspace-secrets-empty"));
}

// ---- the agents ----

#[test]
fn the_agents_page_offers_confirm_only_for_the_agent_that_waits() {
    let _words = crate::l10n::in_english();
    let m = manager(2);
    let dom = page(&m, &app());
    for id in ["workspace-page-agents", "workspace-agent-add", "workspace-agents-note", "workspace-agent-row-0", "workspace-agent-row-2", "workspace-agent-remove-0", "workspace-agent-confirm-2"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-agent-confirm-0"));
    assert!(!has_id(&dom, "workspace-agent-confirm-1"));
}

#[test]
fn no_agent_in_the_list_says_so() {
    let _words = crate::l10n::in_english();
    let mut m = manager(2);
    m.ws.workspace.runners.agents.clear();
    assert!(has_id(&page(&m, &app()), "workspace-agents-empty"));
}

// ---- compute ----

#[test]
fn the_compute_page_says_what_it_means_and_has_a_row_for_each_runner() {
    let _words = crate::l10n::in_english();
    let m = manager(3);
    let dom = page(&m, &app());
    for id in ["workspace-page-compute", "workspace-compute-note", "workspace-compute-row-0", "workspace-compute-row-2", "workspace-compute-on-0", "workspace-compute-off-1", "workspace-compute-idle-1"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-compute-off-0"), "a runner that is off is offered to turn on");
    assert!(!has_id(&dom, "workspace-compute-idle-0"), "the idle choice is there only for a runner that takes part");
}

#[test]
fn with_no_runner_the_compute_page_points_to_the_runners_tab() {
    let _words = crate::l10n::in_english();
    let mut m = manager(3);
    m.ws.workspace.servers.clear();
    assert!(has_id(&page(&m, &app()), "workspace-compute-empty"));
}

// ---- the pieces ----

#[test]
fn a_switch_has_the_id_it_was_given_whether_it_may_be_pressed_or_not() {
    for enabled in [true, false] {
        let dom = ws_runners_ui::switch(&app(), "workspace-test-switch", "Builds the programs", true, ws_runners_ui::act(RunnersAct::Understood(true)), enabled);
        assert!(has_id(&dom, "workspace-test-switch"));
    }
}

#[test]
fn the_names_of_the_runners_of_a_secret_are_one_text() {
    assert_eq!(ws_runners_ui::names(&["Build runner 1".to_string(), "Test runner".to_string()]), "Build runner 1, Test runner");
    assert_eq!(ws_runners_ui::names(&[]), "");
}

#[test]
fn the_title_of_a_sheet_is_the_name_of_what_it_is_about() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let secret = m.ws.workspace.runners.secrets[0].id.clone();
    assert_eq!(ws_runners_ui::title_of(&m.ws.workspace, &RunnerSheet::RemoveSecret { id: secret }), "Pages deploy key");
    assert_eq!(ws_runners_ui::title_of(&m.ws.workspace, &RunnerSheet::Agent), "");
    assert_eq!(ws_runners_ui::title_of(&m.ws.workspace, &RunnerSheet::Secret { rename: None }), "");
    assert_eq!(ws_runners_ui::title_of(&m.ws.workspace, &RunnerSheet::Runner { id: first_runner(&m) }), "Build runner 1");
}
