use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{limits::Limits, runners_sample::sample_with_runners, runs::RunState, runs_fake::FakeRuns};

use super::*;
use crate::{ws::Services, ws_actions::Act, ws_e2e::press};

const NOW: u64 = 1_800_000_000;

fn window() -> (Ws, Arc<FakeRuns>) {
    let fake = Arc::new(FakeRuns::sample(NOW));
    let mut services = Services::sample();
    services.backends.runs = fake.clone();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), services, None);
    ws.open_section(Section::Runners);
    ws.tab = 1;
    look_now(&mut ws);
    (ws, fake)
}

fn go(ws: &mut Ws, act: RunsAct) {
    press(ws, Act::Runs(act));
}

#[test]
fn the_newest_run_is_open_with_the_job_that_failed_its_step_and_the_log() {
    let (ws, _fake) = window();
    let seen = &ws.runs_ui.seen;
    assert_eq!(seen.runs.len(), 5);
    let run = seen.open().expect("a run");
    assert_eq!((run.state, seen.job.map(|i| run.jobs[i].name.as_str())), (RunState::Failed, Some("test")));
    assert_eq!(seen.step.map(|i| seen.steps[i].label.as_str()), Some("cargo test"));
    assert!(seen.log.contains("1 failed"), "{}", seen.log);
    assert_eq!(ws.runs_ui.picked, Picked::default(), "nothing was picked");
}

#[test]
fn a_run_a_job_and_a_step_open_by_a_press_and_a_look_keeps_them() {
    let (mut ws, _fake) = window();
    go(&mut ws, RunsAct::OpenStep(1));
    assert_eq!((ws.runs_ui.seen.job, ws.runs_ui.seen.step), (Some(2), Some(1)));
    go(&mut ws, RunsAct::OpenJob(0));
    assert_eq!((ws.runs_ui.seen.job, ws.runs_ui.seen.step), (Some(0), None));
    go(&mut ws, RunsAct::OpenRun("t4b-6pme-c9w".to_string()));
    assert!(ws.runs_ui.seen.log.contains("price_list"), "a command has its own log");
    go(&mut ws, RunsAct::Look);
    assert_eq!(ws.runs_ui.seen.run.as_deref(), Some("t4b-6pme-c9w"));
    go(&mut ws, RunsAct::CloseRun);
    assert_eq!(ws.runs_ui.picked, Picked::default());
}

#[test]
fn stop_ends_the_run_and_says_so_and_a_member_may_not() {
    let (mut ws, fake) = window();
    go(&mut ws, RunsAct::Stop("84a-he6g-uqu".to_string()));
    assert_eq!(fake.calls(), ["stop 84a-he6g-uqu"]);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-runs-stopped"));
    assert!(ws.runs_ui.seen.runs.iter().all(|r| !r.state.is_going()));
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "clara").map(azworkspace_core::admin_model::Person::address);
    go(&mut ws, RunsAct::Stop("84a-he6g-uqu".to_string()));
    assert_eq!(fake.calls().len(), 1);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-runners-not-allowed"));
}

#[test]
fn an_answer_about_a_run_that_is_not_open_any_more_is_not_shown() {
    let (mut ws, _fake) = window();
    let backend = ws.services.backends.runs.clone();
    let late = run(Job { backend, picked: Picked { run: Some("3k8-syc9-3mq".to_string()), ..Picked::default() }, stop: None });
    let before = ws.runs_ui.seen.clone();
    let _next = apply(&mut ws, late);
    assert_eq!(ws.runs_ui.seen, before);
}

#[test]
fn a_look_is_no_work_the_window_shows_and_a_sample_run_makes_none_by_itself() {
    let (mut ws, _fake) = window();
    assert_eq!(due(&ws, NOW * 2), None, "a sample run");
    let mut out = Vec::new();
    reduce(&mut ws, RunsAct::Look, &mut out);
    assert_eq!((ws.running, ws.runs_ui.looking, out.len()), (0, true, 1));
}
