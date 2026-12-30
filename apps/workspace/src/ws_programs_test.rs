//! The screen of the programs on its own: no window, only the model, the facts of a stand-in world, the stand-in install and the
//! commands it answers with.

use std::sync::Arc;

use azworkspace_core::{
    admin_model::{Role, ServerRole},
    installs_fake::FakeInstall,
    limits::Limits,
    networks_sample::{sample_world, SAMPLE_SECONDS},
    pages_sample::sample_with_pages,
};

use super::*;
use crate::{screen::Stage, ws_backends::Backends};

const HOST_KEY: &str = "SHA256:c2FtcGxlLWhvc3Qta2V5LW9mLXRoZS1zZXJ2ZXI";

/// A workspace and the world around the screen, for the person who owns it.
fn world_on(model: Workspace) -> (Workspace, Stage) {
    let owner = model.people.iter().find(|p| p.role == Role::Owner).map(|p| p.id.clone()).expect("an owner");
    (model, Stage::new(&owner))
}

/// The sample with pages: no network, no program on any server.
fn world() -> (Workspace, Stage) {
    world_on(sample_with_pages())
}

/// The mail server of the sample, with its host key confirmed.
fn mail_server(model: &mut Workspace) -> String {
    let id = model.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("a mail server");
    model.server_mut(&id).expect("the server").host_key = Some(HOST_KEY.to_string());
    id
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
            Cmd::Copy(_) | Cmd::CopySays(..) | Cmd::CopySecret(_) => "copy",
            Cmd::Log(..) => "log",
            Cmd::Notify(_) => "notify",
            Cmd::Unfocus => "unfocus",
            Cmd::Out(Out::Job { .. }) => "job",
            Cmd::Out(Out::Sync(..)) => "sync",
            Cmd::Out(Out::OpenNetworks(_)) => "networks",
            Cmd::Out(Out::Leave(_)) => "leave",
        })
        .collect()
}

fn said(cmds: &[Cmd]) -> Option<&str> {
    cmds.iter().find_map(|cmd| match cmd {
        Cmd::Notice(Some(words)) => Some(words.key.as_str()),
        _ => None,
    })
}

/// The job a list of commands asked for.
fn job_of(cmds: Vec<Cmd>) -> Option<Job> {
    cmds.into_iter().find_map(|cmd| match cmd {
        Cmd::Out(Out::Job { job, .. }) => Some(job),
        _ => None,
    })
}

fn install(server: &str, program: Program) -> ProgramsAct {
    ProgramsAct::Install { server: server.to_string(), program }
}

/// Presses the button, runs the job it asked for on the stand-in install, and puts the answer into the screen. Returns the
/// commands of the answer; the steps that came while the job ran are put in too.
fn press_and_run(st: &mut ProgramsUi, model: &mut Workspace, stage: &Stage, act: ProgramsAct) -> Vec<Cmd> {
    let cmds = update(st, model, &stage.facts(), act);
    let Some(job) = job_of(cmds) else { return Vec::new() };
    let mut steps = Vec::new();
    let answer = run(job, &mut |step| steps.push(step));
    for step in steps {
        assert!(matches!(step, Answer::Step { .. }));
        apply(st, model, &stage.facts(), step);
    }
    apply(st, model, &stage.facts(), answer)
}

#[test]
fn a_button_opens_the_sheet_and_asks_for_one_job_and_a_save() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    assert_eq!(shape(&cmds), ["quiet", "open", "save", "job"]);
    assert!(matches!(&cmds[1], Cmd::Open(ProgramSheet::Install)));
    assert!(matches!(&cmds[3], Cmd::Out(Out::Job { busy, .. }) if *busy == "azworkspace-busy-program"));
    assert!(st.install_running());
    assert!(model.server(&server).expect("the server").roles.contains(&ServerRole::Pages), "the role came with the program");
    assert!(!model.has_program(&server, Program::Azproxy), "nothing is on the server before the job ended");
}

#[test]
fn a_program_is_put_on_a_server_and_the_server_joins_the_first_network_of_its_kind() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    assert!(model.networks.list.is_empty());
    let mut st = ProgramsUi::default();
    let cmds = press_and_run(&mut st, &mut model, &stage, install(&server, Program::Azproxy));
    assert_eq!(shape(&cmds), ["save", "sync"]);
    assert!(model.has_program(&server, Program::Azproxy));
    let run = st.run.as_ref().expect("the run");
    assert!(matches!(run.ended, Some(Ok(_))));
    assert_eq!(run.joined.as_deref(), Some("default"));
    assert_eq!(run.stage, 4, "every step was told");
    let nets = model.networks_of_server(&server);
    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].name, "default");
    assert!(!model.networks_shown(NetworkKind::Pages), "one network is not shown");
    assert!(!st.install_running());
}

#[test]
fn beside_other_networks_a_pages_server_joins_default() {
    let (mut model, stage) = world_on(sample_world().0);
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    let cmds = press_and_run(&mut st, &mut model, &stage, install(&server, Program::Azproxy));
    assert_eq!(shape(&cmds), ["save", "sync"]);
    assert_eq!(st.run.as_ref().and_then(|run| run.joined.as_deref()), Some("default"));
    assert_eq!(model.networks_of_server(&server).iter().map(|net| net.name.as_str()).collect::<Vec<_>>(), ["default"]);
}

#[test]
fn with_two_networks_of_runners_the_server_is_left_for_the_person_to_place() {
    let (mut model, stage) = world_on(sample_world().0);
    let server = mail_server(&mut model);
    let owner = model.people.iter().find(|p| p.role == Role::Owner).map(|p| p.id.clone()).expect("an owner");
    let limits = Limits::default();
    let _second = model.add_network(&PagesCtx { actor: &owner, today: azworkspace_core::groups::day_of(SAMPLE_SECONDS), limits: &limits }, "second", NetworkKind::Runners).expect("a second network");
    let mut st = ProgramsUi::default();
    let cmds = press_and_run(&mut st, &mut model, &stage, install(&server, Program::Azci));
    assert_eq!(shape(&cmds), ["save"]);
    let run = st.run.as_ref().expect("the run");
    assert!(matches!(run.ended, Some(Ok(_))));
    assert_eq!(run.joined, None);
    assert!(model.networks_of_server(&server).is_empty());
}

/// The workspace had the server in "main", azproxy never heard of it, and every publish failed.
#[test]
fn a_program_that_ends_after_a_sign_out_joins_no_network() {
    let (mut model, mut stage) = world();
    let server = mail_server(&mut model);
    stage.seat = Seat::Left;
    let mut st = ProgramsUi::default();
    let cmds = press_and_run(&mut st, &mut model, &stage, install(&server, Program::Azproxy));
    assert_eq!(shape(&cmds), ["save", "leave"]);
    assert!(matches!(&cmds[1], Cmd::Out(Out::Leave(Left::Servers))));
    assert!(model.has_program(&server, Program::Azproxy) && model.networks.list.is_empty());
}

#[test]
fn both_programs_go_one_after_the_other() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), ProgramsAct::InstallMany { server: server.clone(), programs: Program::ALL.to_vec(), steps: StepsIn::Sheet });
    let first = job_of(cmds).expect("the first job");
    let after_first = apply(&mut st, &mut model, &stage.facts(), run(first, &mut |_| {}));
    assert_eq!(shape(&after_first), ["save", "sync", "job"], "the second starts when the first ended well");
    assert!(model.has_program(&server, Program::Azproxy));
    assert!(!model.has_program(&server, Program::Azci));
    assert_eq!(st.run.as_ref().map(|r| (r.index, r.total, r.plan.program)), Some((2, 2, Program::Azci)));
    assert!(st.install_running());
    let second = job_of(after_first).expect("the second job");
    let after_second = apply(&mut st, &mut model, &stage.facts(), run(second, &mut |_| {}));
    assert_eq!(shape(&after_second), ["save", "sync"]);
    assert!(model.has_program(&server, Program::Azci));
    let run = st.run.as_ref().expect("the run");
    assert_eq!(run.done.iter().map(|(program, _)| *program).collect::<Vec<_>>(), [Program::Azproxy, Program::Azci]);
    assert!(!st.install_running());
}

#[test]
fn a_server_whose_host_key_was_not_confirmed_is_not_touched() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    model.server_mut(&server).expect("the server").host_key = None;
    let mut st = ProgramsUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    assert_eq!(shape(&cmds), ["quiet", "notice"]);
    assert_eq!(said(&cmds), Some("azworkspace-program-needs-host-key"));
    assert!(st.run.is_none());
    assert!(!model.has_program(&server, Program::Azproxy));
}

#[test]
fn a_person_who_may_not_change_the_servers_installs_nothing() {
    let (mut model, mut stage) = world();
    let server = mail_server(&mut model);
    stage.actor = "ben@example.org".to_string();
    let mut st = ProgramsUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    assert_eq!(said(&cmds), Some("azworkspace-networks-not-allowed"));
    assert!(job_of(cmds).is_none());
    assert!(st.run.is_none());
}

#[test]
fn an_install_that_stops_says_where_and_notes_nothing() {
    let (mut model, mut stage) = world();
    let server = mail_server(&mut model);
    let fake = FakeInstall::new();
    fake.fail_at(3, InstallError::Failed { step: Some(3), text: "no space left".to_string() });
    stage.backends.install = Arc::new(fake);
    let mut st = ProgramsUi::default();
    let cmds = press_and_run(&mut st, &mut model, &stage, install(&server, Program::Azproxy));
    assert_eq!(shape(&cmds), ["save"]);
    assert_eq!(model.server(&server).expect("the server").history.len(), 2, "the stop and what the program said are in the history of the server");
    let run = st.run.as_ref().expect("the run");
    assert_eq!(run.failed_at, Some(3));
    assert!(matches!(&run.ended, Some(Err(words)) if words.key == "azworkspace-program-failed-at"));
    assert!(!model.has_program(&server, Program::Azproxy));
    assert!(model.networks_of_server(&server).is_empty());
}

#[test]
fn a_server_that_does_not_answer_fails_at_the_first_step() {
    let (mut model, mut stage) = world();
    let server = mail_server(&mut model);
    let fake = FakeInstall::new();
    fake.set_down(&server, true);
    stage.backends.install = Arc::new(fake);
    let mut st = ProgramsUi::default();
    press_and_run(&mut st, &mut model, &stage, install(&server, Program::Azproxy));
    let run = st.run.as_ref().expect("the run");
    assert_eq!(run.failed_at, Some(1));
    assert!(matches!(&run.ended, Some(Err(words)) if words.key == "azworkspace-program-unreachable"));
}

#[test]
fn a_run_for_users_without_the_programs_says_what_is_missing() {
    let (mut model, mut stage) = world();
    let server = mail_server(&mut model);
    stage.backends = Backends::unbuilt();
    let mut st = ProgramsUi::default();
    press_and_run(&mut st, &mut model, &stage, install(&server, Program::Azci));
    let run = st.run.as_ref().expect("the run");
    assert!(matches!(&run.ended, Some(Err(words)) if words.key == "azworkspace-program-not-built"));
    assert!(!model.has_program(&server, Program::Azci));
}

#[test]
fn only_one_install_runs_at_a_time() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    assert_eq!(cmds.iter().filter(|c| matches!(c, Cmd::Out(Out::Job { .. }))).count(), 1);
    let again = update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azci));
    assert_eq!(shape(&again), ["notice"]);
    assert_eq!(said(&again), Some("azworkspace-program-busy"));
}

#[test]
fn a_step_that_began_is_noted_and_does_not_end_the_work() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    let step = Answer::Step { server: server.clone(), program: Program::Azproxy, stage: 2 };
    assert!(apply(&mut st, &mut model, &stage.facts(), step).is_empty());
    assert_eq!(st.run.as_ref().map(|r| r.stage), Some(2));
    // a step that comes late does not take the number back
    apply(&mut st, &mut model, &stage.facts(), Answer::Step { server, program: Program::Azproxy, stage: 1 });
    assert_eq!(st.run.as_ref().map(|r| r.stage), Some(2));
}

#[test]
fn an_answer_that_is_about_another_run_is_left_alone() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    let cmds = update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    let job = job_of(cmds).expect("a job");
    let Answer::Ended { mut plan, result, at } = run(job, &mut |_| {}) else { panic!("a run ends") };
    plan.program = Program::Azci;
    let cmds = apply(&mut st, &mut model, &stage.facts(), Answer::Ended { plan, result, at });
    assert!(cmds.is_empty());
    assert!(st.install_running(), "the run that was asked for still waits for its own answer");
    assert!(!model.has_program(&server, Program::Azproxy));
}

#[test]
fn the_sheet_is_opened_again_closed_and_the_networks_are_shown_on_request() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    assert!(update(&mut st, &mut model, &stage.facts(), ProgramsAct::Show).is_empty(), "no run, no sheet to show");
    update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    assert_eq!(shape(&update(&mut st, &mut model, &stage.facts(), ProgramsAct::Show)), ["open"]);
    assert_eq!(shape(&update(&mut st, &mut model, &stage.facts(), ProgramsAct::Done)), ["close"]);
    let cmds = update(&mut st, &mut model, &stage.facts(), ProgramsAct::OpenNetworks);
    assert_eq!(shape(&cmds), ["close", "networks"]);
    assert!(matches!(cmds.last(), Some(Cmd::Out(Out::OpenNetworks(NetworkKind::Pages)))));
}

#[test]
fn closing_the_sheet_forgets_a_run_that_ended_and_keeps_one_that_runs() {
    let (mut model, stage) = world();
    let server = mail_server(&mut model);
    let mut st = ProgramsUi::default();
    update(&mut st, &mut model, &stage.facts(), install(&server, Program::Azproxy));
    closed(&mut st);
    assert!(st.run.is_some(), "it still runs");
    let (mut done_model, done_stage) = world();
    let server = mail_server(&mut done_model);
    let mut done = ProgramsUi::default();
    press_and_run(&mut done, &mut done_model, &done_stage, install(&server, Program::Azproxy));
    closed(&mut done);
    assert!(done.run.is_none());
}

#[test]
fn the_program_a_role_takes_is_offered() {
    assert_eq!(offered(&[ServerRole::Pages]), vec![Program::Azproxy]);
    assert_eq!(offered(&[ServerRole::Mail, ServerRole::Runner]), vec![Program::Azci]);
    assert!(offered(&[ServerRole::Mail]).is_empty());
}
