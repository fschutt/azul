//! The Runners screen inside the window: the buttons are pressed through the host, the answers are read in the window.

use std::path::PathBuf;

use azworkspace_core::{
    admin_model::ServerRole,
    groups::day_of,
    limits::Limits,
    runners::Duty,
    runners_sample::sample_with_runners,
    words::Words,
};

use super::*;
use crate::{
    ws::{Field, Services},
    ws_actions::Act,
    ws_host::{facts, Pre},
    ws_runners::{agent_name, runner_name, secret_name, RunnerField},
};

/// The sample with runners, on the day it was made.
fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws
}

fn runner(ws: &Ws, name: &str) -> String {
    ws.workspace.runner_servers().iter().find(|s| s.name == name).map(|s| s.id.clone()).expect("a runner")
}

fn secret(ws: &Ws, name: &str) -> String {
    ws.workspace.runners.secrets.iter().find(|s| s.name == name).map(|s| s.id.clone()).expect("a secret")
}

fn agent(ws: &Ws, name: &str) -> String {
    ws.workspace.runners.agents.iter().find(|a| a.name == name).map(|a| a.id.clone()).expect("an agent")
}

/// A press of a button: what the model said stays in the notice, the effects are returned.
fn go(ws: &mut Ws, act: RunnersAct) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    out
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

/// The runner a sheet was opened from, as the screen reads it from the window.
fn runner_behind(ws: &Ws) -> Option<String> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Runners);
    crate::ws_runners::runner_behind(&ws.runners_ui, &ws.workspace, &f)
}

/// The window with the sheet `sheet` open on the Runners section.
fn with_sheet(sheet: RunnerSheet) -> Ws {
    let mut ws = window();
    ws.open_section(crate::ws_nav::Section::Runners);
    go(&mut ws, RunnersAct::Sheet(sheet));
    ws
}

// ---- who acts, what is open ----

#[test]
fn the_page_shows_the_runner_chosen_and_else_the_first() {
    let mut ws = window();
    let (first, second) = (runner(&ws, "Build runner 1"), runner(&ws, "Build runner 2"));
    assert_eq!(open_runner(&ws), Some(first.clone()));
    ws.runners_ui.runner = Some(second.clone());
    assert_eq!(open_runner(&ws), Some(second));
    ws.runners_ui.runner = Some("srv-gone".to_string());
    assert_eq!(open_runner(&ws), Some(first), "a runner that is gone is not shown");
    ws.workspace.servers.clear();
    assert_eq!(open_runner(&ws), None);
}

#[test]
fn the_owner_may_change_the_runners_and_a_member_may_not() {
    let mut ws = window();
    assert!(ws.may_change_runners());
    ws.groups_ui.actor = Some("clara@example.org".to_string());
    assert!(!ws.may_change_runners());
    ws.groups_ui.actor = Some("nobody@example.org".to_string());
    assert!(!ws.may_change_runners(), "somebody who is not in the workspace may not");
}

#[test]
fn a_runner_that_is_pressed_is_open_and_a_phone_opens_it_as_a_sheet() {
    let mut ws = window();
    let second = runner(&ws, "Build runner 2");
    go(&mut ws, RunnersAct::OpenRunner(second.clone()));
    assert_eq!(ws.runners_ui.runner, Some(second.clone()));
    assert_eq!(ws.sheet, Sheet::None);
    ws.phone = true;
    go(&mut ws, RunnersAct::OpenRunner(second.clone()));
    assert_eq!(ws.sheet, Sheet::Runners(RunnerSheet::Runner { id: second }));
}

#[test]
fn the_names_of_what_is_gone_are_their_ids_and_never_empty() {
    let ws = window();
    assert_eq!(runner_name(&ws.workspace, "srv-gone"), "srv-gone");
    assert_eq!(secret_name(&ws.workspace, "sec-gone"), "sec-gone");
    assert_eq!(agent_name(&ws.workspace, "agt-gone"), "agt-gone");
    assert_eq!(runner_name(&ws.workspace, &runner(&ws, "Test runner")), "Test runner");
}

// ---- the switches of a runner ----

#[test]
fn a_duty_switched_changes_the_model_and_asks_for_a_save() {
    let mut ws = window();
    let third = runner(&ws, "Test runner");
    let out = go(&mut ws, RunnersAct::Duty { runner: third.clone(), duty: Duty::Build, on: true });
    assert_eq!(out, vec![Effect::Save]);
    assert_eq!(ws.workspace.runners.setting(&third).duties, vec![Duty::Build, Duty::Test]);
    assert_eq!(notice_key(&ws), None);
}

#[test]
fn a_member_presses_a_switch_and_it_does_nothing_but_say_why() {
    let mut ws = window();
    ws.groups_ui.actor = Some("clara@example.org".to_string());
    let before = ws.workspace.runners.clone();
    let first = runner(&ws, "Build runner 1");
    for act in [
        RunnersAct::Duty { runner: first.clone(), duty: Duty::Test, on: false },
        RunnersAct::Offload { runner: first.clone(), on: false },
        RunnersAct::ComputeOff(first.clone()),
    ] {
        let out = go(&mut ws, act);
        assert!(out.is_empty());
        assert_eq!(notice_key(&ws), Some("azworkspace-runners-not-allowed"));
    }
    assert_eq!(ws.workspace.runners, before);
}

#[test]
fn the_offload_switch_is_off_until_it_is_turned_on() {
    let mut ws = window();
    let second = runner(&ws, "Build runner 2");
    assert!(!ws.workspace.runners.setting(&second).team_offload);
    go(&mut ws, RunnersAct::Offload { runner: second.clone(), on: true });
    assert!(ws.workspace.runners.setting(&second).team_offload);
}

#[test]
fn a_secret_name_is_given_to_a_runner_and_taken_away_again() {
    let mut ws = window();
    let third = runner(&ws, "Test runner");
    let cert = secret(&ws, "Signing certificate");
    go(&mut ws, RunnersAct::Secret { runner: third.clone(), secret: cert.clone(), on: true });
    assert_eq!(ws.workspace.runners.setting(&third).secrets, vec![cert.clone()]);
    go(&mut ws, RunnersAct::Secret { runner: third.clone(), secret: cert, on: false });
    assert!(ws.workspace.runners.setting(&third).secrets.is_empty());
}

#[test]
fn a_runner_that_sees_the_most_secrets_it_may_gets_the_refusal_in_words() {
    let mut ws = window();
    ws.limits.secrets_per_runner = 2;
    let first = runner(&ws, "Build runner 1");
    let cert = secret(&ws, "Signing certificate");
    let out = go(&mut ws, RunnersAct::Secret { runner: first, secret: cert, on: true });
    assert!(out.is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-limit-secrets-runner"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("max")), Some("2"));
}

#[test]
fn an_agent_that_nobody_confirmed_is_refused_until_somebody_does() {
    let mut ws = window();
    let third = runner(&ws, "Test runner");
    let nightly = agent(&ws, "Nightly agent");
    go(&mut ws, RunnersAct::Agent { runner: third.clone(), agent: nightly.clone(), on: true });
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-agent-unconfirmed"));
    assert!(ws.workspace.runners.setting(&third).agents.is_empty());
    go(&mut ws, RunnersAct::ConfirmAgent(nightly.clone()));
    assert_eq!(notice_key(&ws), None);
    go(&mut ws, RunnersAct::Agent { runner: third.clone(), agent: nightly.clone(), on: true });
    assert_eq!(ws.workspace.runners.setting(&third).agents, vec![nightly]);
}

// ---- the names of the secrets ----

#[test]
fn a_secret_name_typed_is_put_into_the_list_and_the_sheet_closes() {
    let mut ws = with_sheet(RunnerSheet::Secret { rename: None });
    ws.runners_ui.drafts.secret = "Release signing key".to_string();
    let out = go(&mut ws, RunnersAct::SaveSecret);
    assert_eq!(out, vec![Effect::Save]);
    assert_eq!(ws.workspace.runners.secrets.len(), 5);
    assert!(ws.workspace.runners.secrets.iter().any(|s| s.name == "Release signing key"));
    assert_eq!(ws.sheet, Sheet::None);
    assert!(ws.runners_ui.drafts.secret.is_empty());
}

#[test]
fn a_name_that_is_in_the_list_is_refused_and_the_sheet_stays_open_with_what_was_typed() {
    let mut ws = with_sheet(RunnerSheet::Secret { rename: None });
    ws.runners_ui.drafts.secret = "pages DEPLOY key".to_string();
    let out = go(&mut ws, RunnersAct::SaveSecret);
    assert!(out.is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-secret-exists"));
    assert_eq!(ws.sheet, Sheet::Runners(RunnerSheet::Secret { rename: None }));
    assert_eq!(ws.runners_ui.drafts.secret, "pages DEPLOY key");
    assert_eq!(ws.workspace.runners.secrets.len(), 4);
}

#[test]
fn a_text_that_looks_like_a_secret_is_refused_cleared_and_never_reaches_the_file() {
    let token = "ghp_ExampleOnlyNotARealToken0123456789";
    let mut ws = with_sheet(RunnerSheet::Secret { rename: None });
    ws.runners_ui.drafts.secret = token.to_string();
    let out = go(&mut ws, RunnersAct::SaveSecret);
    assert!(out.is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-looks-like-value"));
    assert!(ws.runners_ui.drafts.secret.is_empty(), "the text does not stay in memory");
    let words = format!("{:?}", ws.notice);
    assert!(!words.contains(token), "the refusal does not repeat the text");
    let file = serde_json::to_string(&ws.workspace).expect("the file");
    assert!(!file.contains(token));
}

#[test]
fn the_rename_sheet_starts_with_the_name_and_changes_it() {
    let mut ws = window();
    let id = secret(&ws, "Chat webhook");
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Secret { rename: Some(id.clone()) }));
    assert_eq!(ws.runners_ui.drafts.secret, "Chat webhook");
    ws.runners_ui.drafts.secret = "Team chat webhook".to_string();
    go(&mut ws, RunnersAct::SaveSecret);
    assert_eq!(secret_name(&ws.workspace, &id), "Team chat webhook");
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn removing_a_name_takes_it_from_every_runner_and_says_how_many() {
    let mut ws = window();
    let id = secret(&ws, "Package registry token");
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::RemoveSecret { id: id.clone() }));
    let out = go(&mut ws, RunnersAct::RemoveSecret(id.clone()));
    assert_eq!(out, vec![Effect::Save]);
    assert!(ws.workspace.runners.secret(&id).is_none());
    assert!(ws.workspace.runners.settings.iter().all(|s| !s.secrets.contains(&id)));
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-secret-removed"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("count")), Some("2"));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_sheet_opened_again_starts_empty_and_without_the_last_words() {
    let mut ws = with_sheet(RunnerSheet::Secret { rename: None });
    ws.runners_ui.drafts.secret = "Half typed".to_string();
    ws.notice = Some(Words::new("azworkspace-runners-secret-exists").arg("name", "x"));
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Secret { rename: None }));
    assert!(ws.runners_ui.drafts.secret.is_empty());
    assert_eq!(ws.notice, None);
}

// ---- the agents ----

#[test]
fn a_new_agent_is_in_the_list_and_waits_for_somebody_to_confirm_it() {
    let mut ws = with_sheet(RunnerSheet::Agent);
    ws.runners_ui.drafts.agent = "Changelog agent".to_string();
    let out = go(&mut ws, RunnersAct::SaveAgent);
    assert_eq!(out, vec![Effect::Save]);
    let id = agent(&ws, "Changelog agent");
    assert!(!ws.workspace.runners.agent(&id).expect("an agent").confirmed);
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn an_agent_with_no_name_is_refused_in_words() {
    let mut ws = with_sheet(RunnerSheet::Agent);
    ws.runners_ui.drafts.agent = "   ".to_string();
    let out = go(&mut ws, RunnersAct::SaveAgent);
    assert!(out.is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-agent-name-empty"));
    assert_eq!(ws.sheet, Sheet::Runners(RunnerSheet::Agent));
}

#[test]
fn removing_an_agent_takes_it_from_every_runner() {
    let mut ws = window();
    let id = agent(&ws, "Docs agent");
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::RemoveAgent { id: id.clone() }));
    go(&mut ws, RunnersAct::RemoveAgent(id.clone()));
    assert!(ws.workspace.runners.agent(&id).is_none());
    assert!(ws.workspace.runners.settings.iter().all(|s| !s.agents.contains(&id)));
    assert_eq!(ws.sheet, Sheet::None);
}

// ---- compute ----

#[test]
fn compute_is_not_turned_on_until_the_person_says_they_understand() {
    let mut ws = window();
    let first = runner(&ws, "Build runner 1");
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Compute { runner: first.clone() }));
    let out = go(&mut ws, RunnersAct::ComputeOn(first.clone()));
    assert!(out.is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-compute-confirm"));
    assert!(!ws.workspace.runners.setting(&first).compute.on);
    go(&mut ws, RunnersAct::Understood(true));
    let out = go(&mut ws, RunnersAct::ComputeOn(first.clone()));
    assert_eq!(out, vec![Effect::Save]);
    let compute = ws.workspace.runners.setting(&first).compute;
    assert!(compute.on && compute.idle_only);
    assert_eq!(compute.since, Some(day_of(1_800_000_000)));
    assert_eq!(ws.sheet, Sheet::None);
    assert!(!ws.runners_ui.understood, "the next sheet asks again");
}

#[test]
fn a_sheet_that_opens_asks_again_even_when_the_last_one_was_ticked() {
    let mut ws = window();
    let first = runner(&ws, "Build runner 1");
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Compute { runner: first.clone() }));
    go(&mut ws, RunnersAct::Understood(true));
    assert!(ws.runners_ui.understood);
    go(&mut ws, RunnersAct::Back(None));
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Compute { runner: first }));
    assert!(!ws.runners_ui.understood);
}

#[test]
fn compute_is_turned_off_with_one_press_and_the_idle_choice_is_kept_apart() {
    let mut ws = window();
    let second = runner(&ws, "Build runner 2");
    go(&mut ws, RunnersAct::ComputeIdle { runner: second.clone(), idle_only: false });
    assert!(!ws.workspace.runners.setting(&second).compute.idle_only);
    go(&mut ws, RunnersAct::ComputeOff(second.clone()));
    let compute = ws.workspace.runners.setting(&second).compute;
    assert!(!compute.on);
    assert_eq!(compute.since, None);
}

// ---- adding a runner ----

#[test]
fn adding_a_runner_opens_the_form_of_a_server_for_a_runner() {
    let mut ws = window();
    let out = go(&mut ws, RunnersAct::AddRunner);
    assert!(out.is_empty());
    assert_eq!(ws.sheet, Sheet::AddServer);
    assert_eq!(ws.drafts.server_role, Some(ServerRole::Runner));
    assert_eq!((ws.drafts.server_port.as_str(), ws.drafts.server_user.as_str()), ("22", "root"));
}

#[test]
fn a_member_cannot_open_the_form_and_a_full_list_says_so() {
    let mut ws = window();
    ws.groups_ui.actor = Some("clara@example.org".to_string());
    go(&mut ws, RunnersAct::AddRunner);
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-not-allowed"));
    assert_eq!(ws.sheet, Sheet::None);
    let mut ws = window();
    ws.limits.runners = 3;
    go(&mut ws, RunnersAct::AddRunner);
    assert_eq!(notice_key(&ws), Some("azworkspace-limit-runners"));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.drafts.server_role, None);
}

#[test]
fn the_role_of_the_form_is_picked_and_goes_when_the_sheet_is_closed() {
    let mut ws = window();
    crate::ws_actions::reduce(&mut ws, Act::PickServerRole(ServerRole::Pages));
    assert_eq!(ws.drafts.server_role, Some(ServerRole::Pages));
    crate::ws_actions::reduce(&mut ws, Act::CloseSheet);
    assert_eq!(ws.drafts.server_role, None);
}

// ---- a phone goes back to the runner ----

#[test]
fn on_a_phone_a_secret_made_from_the_runner_sheet_goes_back_to_the_runner() {
    let mut ws = window();
    ws.phone = true;
    ws.open_section(crate::ws_nav::Section::Runners);
    let first = runner(&ws, "Build runner 1");
    go(&mut ws, RunnersAct::OpenRunner(first.clone()));
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Secret { rename: None }));
    ws.runners_ui.drafts.secret = "Release signing key".to_string();
    go(&mut ws, RunnersAct::SaveSecret);
    assert_eq!(ws.sheet, Sheet::Runners(RunnerSheet::Runner { id: first.clone() }));
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Agent));
    let behind = runner_behind(&ws);
    go(&mut ws, RunnersAct::Back(behind));
    assert_eq!(ws.sheet, Sheet::Runners(RunnerSheet::Runner { id: first }));
}

#[test]
fn a_secret_made_on_the_secrets_tab_closes_the_sheet_even_on_a_phone() {
    let mut ws = window();
    ws.phone = true;
    ws.open_section(crate::ws_nav::Section::Runners);
    ws.tab = 1;
    assert_eq!(runner_behind(&ws), None);
    go(&mut ws, RunnersAct::Sheet(RunnerSheet::Secret { rename: None }));
    ws.runners_ui.drafts.secret = "Release signing key".to_string();
    go(&mut ws, RunnersAct::SaveSecret);
    assert_eq!(ws.sheet, Sheet::None);
}

// ---- the fields ----

#[test]
fn the_save_button_is_reached_through_the_act_and_the_drafts_of_the_two_fields_are_kept_apart() {
    let mut ws = with_sheet(RunnerSheet::Secret { rename: None });
    ws.runners_ui.drafts.secret = "Release signing key".to_string();
    crate::ws_actions::reduce(&mut ws, Act::Runners(RunnersAct::SaveSecret));
    assert_eq!(ws.workspace.runners.secrets.len(), 5);
    let (agent_field, secret_field) = (Field::Runners(RunnerField::Agent), Field::Runners(RunnerField::Secret));
    ws.keep_draft(&agent_field, "Changelog agent");
    assert_eq!(ws.draft(&agent_field), "Changelog agent");
    ws.keep_draft(&secret_field, "Another name");
    assert_eq!(ws.draft(&secret_field), "Another name");
    assert_eq!(ws.draft(&agent_field), "Changelog agent", "the two texts do not touch each other");
}
