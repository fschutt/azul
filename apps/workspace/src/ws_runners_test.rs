//! The Runners screen on its own: no window, only the model, the facts of a stand-in world and the commands it answers with.

use azworkspace_core::{groups::day_of, runners_sample::sample_with_runners};

use super::*;
use crate::screen::Stage;

/// The sample with runners (three runners, four secret names, three agents) and its owner who acts.
fn world() -> (Workspace, Stage) {
    (sample_with_runners(), Stage::new("anna@example.org"))
}

fn runner(model: &Workspace, name: &str) -> String {
    model.runner_servers().iter().find(|s| s.name == name).map(|s| s.id.clone()).expect("a runner")
}

fn secret(model: &Workspace, name: &str) -> String {
    model.runners.secrets.iter().find(|s| s.name == name).map(|s| s.id.clone()).expect("a secret")
}

fn agent(model: &Workspace, name: &str) -> String {
    model.runners.agents.iter().find(|a| a.name == name).map(|a| a.id.clone()).expect("an agent")
}

/// What the commands are, in the order they came.
fn shape(cmds: &[Cmd]) -> Vec<&'static str> {
    cmds.iter()
        .map(|cmd| match cmd {
            Cmd::Open(_) => "open",
            Cmd::Close => "close",
            Cmd::Notice(None) => "quiet",
            Cmd::Notice(Some(_)) => "notice",
            Cmd::Save => "save",
            Cmd::Copy(_) => "copy",
            Cmd::Log(..) => "log",
            Cmd::Notify(_) => "notify",
            Cmd::Unfocus => "unfocus",
            Cmd::Out(Out::AddServer(_)) => "add-server",
        })
        .collect()
}

/// The key of the words the commands say.
fn said(cmds: &[Cmd]) -> Option<&str> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words.key.as_str()),
        _ => None,
    })
}

/// The words the commands say.
fn words_of(cmds: &[Cmd]) -> Option<&Words> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words),
        _ => None,
    })
}

/// A press of a button with the facts of the stage.
fn go(st: &mut RunnersUi, model: &mut Workspace, stage: &Stage, sheet: Option<&RunnerSheet>, act: RunnersAct) -> Vec<Cmd> {
    update(st, model, &stage.facts(), sheet, act)
}

// ---- who acts ----

#[test]
fn a_member_who_presses_a_switch_gets_words_and_nothing_changes() {
    let (mut model, mut stage) = world();
    stage.actor = "clara@example.org".to_string();
    let before = model.runners.clone();
    let first = runner(&model, "Build runner 1");
    let mut st = RunnersUi::default();
    for act in [
        RunnersAct::Duty { runner: first.clone(), duty: Duty::Test, on: false },
        RunnersAct::Offload { runner: first.clone(), on: false },
        RunnersAct::ComputeOff(first.clone()),
        RunnersAct::AddRunner,
    ] {
        let cmds = go(&mut st, &mut model, &stage, None, act);
        assert_eq!(shape(&cmds), ["notice"]);
        assert_eq!(said(&cmds), Some("azworkspace-runners-not-allowed"));
    }
    assert_eq!(model.runners, before);
}

#[test]
fn somebody_who_is_not_in_the_workspace_may_not_add_a_runner() {
    let (mut model, mut stage) = world();
    stage.actor = "nobody@example.org".to_string();
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::AddRunner);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-runners-not-allowed"));
}

#[test]
fn adding_a_runner_asks_the_host_for_the_form_of_a_server_for_a_runner() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::AddRunner);
    assert_eq!(shape(&cmds), ["add-server"]);
    assert!(matches!(cmds.as_slice(), [Cmd::Out(Out::AddServer(ServerRole::Runner))]));
}

#[test]
fn a_full_list_of_runners_says_so_and_asks_for_no_form() {
    let (mut model, mut stage) = world();
    stage.limits.runners = 3;
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::AddRunner);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-limit-runners"));
}

// ---- what is open ----

#[test]
fn the_page_shows_the_runner_chosen_and_else_the_first() {
    let (mut model, _) = world();
    let (first, second) = (runner(&model, "Build runner 1"), runner(&model, "Build runner 2"));
    let mut st = RunnersUi::default();
    assert_eq!(open_runner(&st, &model), Some(first.clone()));
    st.runner = Some(second.clone());
    assert_eq!(open_runner(&st, &model), Some(second));
    st.runner = Some("srv-gone".to_string());
    assert_eq!(open_runner(&st, &model), Some(first), "a runner that is gone is not shown");
    model.servers.clear();
    assert_eq!(open_runner(&st, &model), None);
}

#[test]
fn a_runner_that_is_pressed_is_open_and_a_phone_opens_it_as_a_sheet() {
    let (mut model, mut stage) = world();
    let second = runner(&model, "Build runner 2");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::OpenRunner(second.clone()));
    assert!(cmds.is_empty());
    assert_eq!(st.runner, Some(second.clone()));
    stage.phone = true;
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::OpenRunner(second.clone()));
    assert_eq!(shape(&cmds), ["open"]);
    assert!(matches!(cmds.as_slice(), [Cmd::Open(RunnerSheet::Runner { id })] if *id == second));
}

#[test]
fn the_names_of_what_is_gone_are_their_ids_and_never_empty() {
    let (model, _) = world();
    assert_eq!(runner_name(&model, "srv-gone"), "srv-gone");
    assert_eq!(secret_name(&model, "sec-gone"), "sec-gone");
    assert_eq!(agent_name(&model, "agt-gone"), "agt-gone");
    assert_eq!(runner_name(&model, &runner(&model, "Test runner")), "Test runner");
}

#[test]
fn every_sheet_has_a_name_of_its_own_for_the_state_op() {
    let sheets = [
        RunnerSheet::Runner { id: "r".into() },
        RunnerSheet::Secret { rename: None },
        RunnerSheet::Secret { rename: Some("s".into()) },
        RunnerSheet::RemoveSecret { id: "s".into() },
        RunnerSheet::Agent,
        RunnerSheet::RemoveAgent { id: "a".into() },
        RunnerSheet::Compute { runner: "r".into() },
    ];
    let mut names: Vec<&str> = sheets.iter().map(name).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before);
    assert_eq!(name(&RunnerSheet::Agent), "agent-new");
}

#[test]
fn a_sheet_opens_with_an_empty_form_the_cursor_nowhere_and_without_the_last_words() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.secret = "Half typed".to_string();
    st.drafts.agent = "Half typed too".to_string();
    st.understood = true;
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Sheet(RunnerSheet::Secret { rename: None }));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "open"]);
    assert!(st.drafts.secret.is_empty() && st.drafts.agent.is_empty());
    assert!(!st.understood, "the next sheet asks again");
    assert!(matches!(cmds.last(), Some(Cmd::Open(RunnerSheet::Secret { rename: None }))));
}

#[test]
fn the_rename_sheet_starts_with_the_name_and_changes_it() {
    let (mut model, stage) = world();
    let id = secret(&model, "Chat webhook");
    let mut st = RunnersUi::default();
    let sheet = RunnerSheet::Secret { rename: Some(id.clone()) };
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Sheet(sheet.clone()));
    assert_eq!(shape(&cmds), ["unfocus", "quiet", "open"]);
    assert_eq!(st.drafts.secret, "Chat webhook");
    st.drafts.secret = "Team chat webhook".to_string();
    let cmds = go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    assert_eq!(secret_name(&model, &id), "Team chat webhook");
    assert!(st.drafts.secret.is_empty());
}

// ---- the switches of a runner ----

#[test]
fn a_duty_switched_changes_the_model_and_asks_for_a_save() {
    let (mut model, stage) = world();
    let third = runner(&model, "Test runner");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Duty { runner: third.clone(), duty: Duty::Build, on: true });
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert_eq!(model.runners.setting(&third).duties, vec![Duty::Build, Duty::Test]);
}

#[test]
fn the_offload_switch_is_off_until_it_is_turned_on() {
    let (mut model, stage) = world();
    let second = runner(&model, "Build runner 2");
    let mut st = RunnersUi::default();
    assert!(!model.runners.setting(&second).team_offload);
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Offload { runner: second.clone(), on: true });
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert!(model.runners.setting(&second).team_offload);
}

#[test]
fn a_secret_name_is_given_to_a_runner_and_taken_away_again() {
    let (mut model, stage) = world();
    let third = runner(&model, "Test runner");
    let cert = secret(&model, "Signing certificate");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Secret { runner: third.clone(), secret: cert.clone(), on: true });
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert_eq!(model.runners.setting(&third).secrets, vec![cert.clone()]);
    go(&mut st, &mut model, &stage, None, RunnersAct::Secret { runner: third.clone(), secret: cert, on: false });
    assert!(model.runners.setting(&third).secrets.is_empty());
}

#[test]
fn a_runner_that_sees_the_most_secrets_it_may_gets_the_refusal_in_words() {
    let (mut model, mut stage) = world();
    stage.limits.secrets_per_runner = 2;
    let first = runner(&model, "Build runner 1");
    let cert = secret(&model, "Signing certificate");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Secret { runner: first, secret: cert, on: true });
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-runners-limit-secrets-runner"));
    assert_eq!(words_of(&cmds).and_then(|w| w.get("max")), Some("2"));
}

#[test]
fn an_agent_that_nobody_confirmed_is_refused_until_somebody_does() {
    let (mut model, stage) = world();
    let third = runner(&model, "Test runner");
    let nightly = agent(&model, "Nightly agent");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Agent { runner: third.clone(), agent: nightly.clone(), on: true });
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-runners-agent-unconfirmed"));
    assert!(model.runners.setting(&third).agents.is_empty());
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::ConfirmAgent(nightly.clone()));
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Agent { runner: third.clone(), agent: nightly.clone(), on: true });
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert_eq!(model.runners.setting(&third).agents, vec![nightly]);
}

// ---- the names of the secrets ----

#[test]
fn a_secret_name_typed_is_put_into_the_list_and_the_sheet_closes() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.secret = "Release signing key".to_string();
    let sheet = RunnerSheet::Secret { rename: None };
    let cmds = go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    assert_eq!(model.runners.secrets.len(), 5);
    assert!(model.runners.secrets.iter().any(|s| s.name == "Release signing key"));
    assert!(st.drafts.secret.is_empty());
}

#[test]
fn a_name_that_is_in_the_list_is_refused_and_what_was_typed_stays() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.secret = "pages DEPLOY key".to_string();
    let sheet = RunnerSheet::Secret { rename: None };
    let cmds = go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-runners-secret-exists"));
    assert_eq!(st.drafts.secret, "pages DEPLOY key");
    assert_eq!(model.runners.secrets.len(), 4);
}

#[test]
fn a_text_that_looks_like_a_secret_is_refused_cleared_and_never_repeated() {
    let token = "ghp_ExampleOnlyNotARealToken0123456789";
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.secret = token.to_string();
    let sheet = RunnerSheet::Secret { rename: None };
    let cmds = go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-runners-looks-like-value"));
    assert!(st.drafts.secret.is_empty(), "the text does not stay in memory");
    assert!(!format!("{:?}", words_of(&cmds)).contains(token), "the refusal does not repeat the text");
    let file = serde_json::to_string(&model).expect("the file");
    assert!(!file.contains(token));
}

#[test]
fn a_text_that_looks_like_a_secret_is_cleared_from_the_agent_form_too() {
    let token = "ghp_ExampleOnlyNotARealToken0123456789";
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.agent = token.to_string();
    let cmds = go(&mut st, &mut model, &stage, Some(&RunnerSheet::Agent), RunnersAct::SaveAgent);
    assert_eq!(said(&cmds), Some("azworkspace-runners-looks-like-value"));
    assert!(st.drafts.agent.is_empty());
    assert_eq!(model.runners.agents.len(), 3);
}

#[test]
fn the_state_never_prints_a_typed_text() {
    let mut st = RunnersUi::default();
    st.drafts.secret = "ghp_ExampleOnlyNotARealToken0123456789".to_string();
    st.drafts.agent = "Half typed".to_string();
    let printed = format!("{st:?}");
    assert!(!printed.contains("ghp_") && !printed.contains("Half typed"), "{printed}");
    assert!(printed.contains("***"));
}

#[test]
fn removing_a_name_takes_it_from_every_runner_and_says_how_many() {
    let (mut model, stage) = world();
    let id = secret(&model, "Package registry token");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::RemoveSecret(id.clone()));
    assert_eq!(shape(&cmds), ["notice", "save", "close"]);
    assert!(model.runners.secret(&id).is_none());
    assert!(model.runners.settings.iter().all(|s| !s.secrets.contains(&id)));
    assert_eq!(said(&cmds), Some("azworkspace-runners-secret-removed"));
    assert_eq!(words_of(&cmds).and_then(|w| w.get("count")), Some("2"));
}

#[test]
fn the_drafts_of_the_two_fields_are_kept_apart() {
    let mut drafts = RunnersDrafts::default();
    drafts.set(RunnerField::Secret, "Another name");
    drafts.set(RunnerField::Agent, "Changelog agent");
    assert_eq!(drafts.get(RunnerField::Secret), "Another name");
    assert_eq!(drafts.get(RunnerField::Agent), "Changelog agent");
}

// ---- the agents ----

#[test]
fn a_new_agent_is_in_the_list_and_waits_for_somebody_to_confirm_it() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.agent = "Changelog agent".to_string();
    let cmds = go(&mut st, &mut model, &stage, Some(&RunnerSheet::Agent), RunnersAct::SaveAgent);
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    let id = agent(&model, "Changelog agent");
    assert!(!model.runners.agent(&id).expect("an agent").confirmed);
    assert!(st.drafts.agent.is_empty());
}

#[test]
fn an_agent_with_no_name_is_refused_in_words_and_the_sheet_stays() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.agent = "   ".to_string();
    let cmds = go(&mut st, &mut model, &stage, Some(&RunnerSheet::Agent), RunnersAct::SaveAgent);
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-runners-agent-name-empty"));
}

#[test]
fn a_save_button_does_nothing_when_its_sheet_is_not_the_one_that_is_open() {
    let (mut model, stage) = world();
    let mut st = RunnersUi::default();
    st.drafts.secret = "Release signing key".to_string();
    st.drafts.agent = "Changelog agent".to_string();
    assert!(go(&mut st, &mut model, &stage, None, RunnersAct::SaveSecret).is_empty());
    assert!(go(&mut st, &mut model, &stage, Some(&RunnerSheet::Agent), RunnersAct::SaveSecret).is_empty());
    assert!(go(&mut st, &mut model, &stage, None, RunnersAct::SaveAgent).is_empty());
    assert!(go(&mut st, &mut model, &stage, Some(&RunnerSheet::Secret { rename: None }), RunnersAct::SaveAgent).is_empty());
    assert_eq!((model.runners.secrets.len(), model.runners.agents.len()), (4, 3));
}

#[test]
fn removing_an_agent_takes_it_from_every_runner() {
    let (mut model, stage) = world();
    let id = agent(&model, "Docs agent");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::RemoveAgent(id.clone()));
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    assert!(model.runners.agent(&id).is_none());
    assert!(model.runners.settings.iter().all(|s| !s.agents.contains(&id)));
}

// ---- compute ----

#[test]
fn compute_is_not_turned_on_until_the_person_says_they_understand() {
    let (mut model, stage) = world();
    let first = runner(&model, "Build runner 1");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::ComputeOn(first.clone()));
    assert_eq!(shape(&cmds), ["notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-runners-compute-confirm"));
    assert!(!model.runners.setting(&first).compute.on);
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Understood(true));
    assert!(cmds.is_empty());
    assert!(st.understood);
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::ComputeOn(first.clone()));
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
    let compute = model.runners.setting(&first).compute;
    assert!(compute.on && compute.idle_only);
    assert_eq!(compute.since, Some(day_of(Stage::NOW)));
    assert!(!st.understood, "the next sheet asks again");
}

#[test]
fn compute_is_turned_off_with_one_press_and_the_idle_choice_is_kept_apart() {
    let (mut model, stage) = world();
    let second = runner(&model, "Build runner 2");
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::ComputeIdle { runner: second.clone(), idle_only: false });
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    assert!(!model.runners.setting(&second).compute.idle_only);
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::ComputeOff(second.clone()));
    assert_eq!(shape(&cmds), ["quiet", "save"]);
    let compute = model.runners.setting(&second).compute;
    assert!(!compute.on);
    assert_eq!(compute.since, None);
}

// ---- a phone goes back to the runner ----

#[test]
fn back_goes_to_the_runner_on_a_phone_and_closes_on_a_desktop() {
    let (mut model, mut stage) = world();
    let mut st = RunnersUi::default();
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Back(Some("r1".to_string())));
    assert_eq!(shape(&cmds), ["close"]);
    stage.phone = true;
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Back(Some("r1".to_string())));
    assert!(matches!(cmds.as_slice(), [Cmd::Open(RunnerSheet::Runner { id })] if id == "r1"));
    let cmds = go(&mut st, &mut model, &stage, None, RunnersAct::Back(None));
    assert_eq!(shape(&cmds), ["close"]);
}

#[test]
fn on_a_phone_a_secret_made_from_the_runner_sheet_goes_back_to_the_runner() {
    let (mut model, mut stage) = world();
    stage.phone = true;
    let first = runner(&model, "Build runner 1");
    let mut st = RunnersUi { runner: Some(first.clone()), ..RunnersUi::default() };
    st.drafts.secret = "Release signing key".to_string();
    let sheet = RunnerSheet::Secret { rename: None };
    let cmds = go(&mut st, &mut model, &stage, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(shape(&cmds), ["quiet", "save", "open"]);
    assert!(matches!(cmds.last(), Some(Cmd::Open(RunnerSheet::Runner { id })) if *id == first));
    st.drafts.agent = "Changelog agent".to_string();
    let cmds = go(&mut st, &mut model, &stage, Some(&RunnerSheet::Agent), RunnersAct::SaveAgent);
    assert!(matches!(cmds.last(), Some(Cmd::Open(RunnerSheet::Runner { id })) if *id == first));
}

#[test]
fn a_secret_made_on_the_secrets_tab_closes_the_sheet_even_on_a_phone() {
    let (mut model, mut stage) = world();
    stage.phone = true;
    let first = runner(&model, "Build runner 1");
    let mut st = RunnersUi { runner: Some(first), ..RunnersUi::default() };
    let facts = Facts { shown: false, ..stage.facts() };
    assert_eq!(runner_behind(&st, &model, &facts), None);
    assert!(runner_behind(&st, &model, &stage.facts()).is_some());
    st.drafts.secret = "Release signing key".to_string();
    let sheet = RunnerSheet::Secret { rename: None };
    let cmds = update(&mut st, &mut model, &facts, Some(&sheet), RunnersAct::SaveSecret);
    assert_eq!(shape(&cmds), ["quiet", "save", "close"]);
}
