use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    admin_model::{KeyOpens, ServerRole},
    groups::day_of,
    installs::{InstallError, Program},
    installs_fake::FakeInstall,
    key_store::MemoryKeyStore,
    limits::Limits,
    networks::NetworkKind,
    networks_sample::{sample_world, SAMPLE_SECONDS},
    pages_sample::sample_with_pages,
    server_orders::accounts::Opens,
    ssh_keys::generate_in_store,
    words::Words,
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::Act,
    ws_e2e::press,
    ws_key_work::KeyAct,
    ws_orders::{opens_noted, ws_orders_test::locked, LockAct, Then},
    ws_programs::{offered, ProgramSheet, StepsIn},
    ws_sshkeys::SshAct,
};

const HOST_KEY: &str = "SHA256:c2FtcGxlLWhvc3Qta2V5LW9mLXRoZS1zZXJ2ZXI";

/// A window on `workspace`, on the day it was made.
fn window_on(workspace: azworkspace_core::admin_model::Workspace) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    ws
}

/// The sample with pages: no network, no program on any server.
fn window() -> Ws {
    window_on(sample_with_pages())
}

/// The mail server of the sample, with its host key confirmed.
fn mail_server(ws: &mut Ws) -> String {
    let id = ws.workspace.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("a mail server");
    ws.workspace.server_mut(&id).expect("the server").host_key = Some(HOST_KEY.to_string());
    id
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn lock(act: LockAct) -> Act {
    Act::Ssh(SshAct::Key(KeyAct::Lock(act)))
}

fn install(server: &str, program: Program) -> Act {
    Act::Programs(ProgramsAct::Install { server: server.to_string(), program })
}

#[test]
fn a_program_is_put_on_a_server_and_the_server_joins_the_first_network_of_its_kind() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    assert!(ws.workspace.networks.list.is_empty());
    press(&mut ws, install(&server, Program::Azproxy));
    assert!(ws.workspace.has_program(&server, Program::Azproxy));
    assert!(ws.workspace.server(&server).expect("the server").roles.contains(&ServerRole::Pages), "the role came with the program");
    assert_eq!(ws.sheet, Sheet::Programs(ProgramSheet::Install));
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert!(matches!(run.ended, Some(Ok(_))));
    assert_eq!(run.joined.as_deref(), Some("default"));
    let nets = ws.workspace.networks_of_server(&server);
    assert_eq!(nets.len(), 1);
    assert_eq!(nets[0].name, "default");
    assert!(!ws.workspace.networks_shown(NetworkKind::Pages), "one network is not shown");
}

#[test]
fn a_program_on_a_server_that_is_locked_down_gets_its_ports() {
    for (program, ports) in [(Program::Azproxy, "80, 443"), (Program::Azci, "7477/udp")] {
        let mut ws = window();
        let server = mail_server(&mut ws);
        ws.workspace.server_mut(&server).expect("the server").key = Some(generate_in_store(&MemoryKeyStore::new(), "k").expect("a key"));
        locked(&mut ws, &server);
        press(&mut ws, install(&server, program));
        assert!(ws.workspace.has_program(&server, program));
        let said = ws.notice.as_ref().expect("a sentence");
        assert_eq!((said.key.as_str(), said.get("ports")), ("azworkspace-lock-opened", Some(ports)));
    }
}

/// A new server lets everybody in until it is locked down, so no program goes there before.
#[test]
fn the_first_program_waits_for_the_lock_down() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    ws.workspace.server_mut(&server).expect("the server").key = Some(generate_in_store(&MemoryKeyStore::new(), "k").expect("a key"));
    let act = ProgramsAct::Install { server: server.clone(), program: Program::Azproxy };
    let mut out = Vec::new();
    reduce(&mut ws, act.clone(), &mut out);
    assert!(ws.programs_ui.run.is_none() && !out.iter().any(|effect| matches!(effect, Effect::Job(_))));
    assert_eq!(ws.ssh_ui.lock.as_ref().map(|lock| lock.then.clone()), Some(Then::Programs(act)));
    press(&mut ws, lock(LockAct::Bring(server.clone())));
    assert!(!ws.workspace.has_program(&server, Program::Azproxy), "the person ticks the ports first");
    press(&mut ws, lock(LockAct::Down(server.clone())));
    assert!(ws.workspace.has_program(&server, Program::Azproxy));
    assert_eq!(ws.sheet, Sheet::Programs(ProgramSheet::Install), "the sheet of the install follows");
    // an update asks nothing
    press(&mut ws, install(&server, Program::Azproxy));
    assert!(matches!(ws.programs_ui.run.as_ref().map(|run| &run.ended), Some(Some(Ok(_)))));
}

/// The install of these programs is a script.
#[test]
fn a_key_that_opens_only_orders_opens_a_shell_before_an_install() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    ws.workspace.server_mut(&server).expect("the server").key = Some(generate_in_store(&MemoryKeyStore::new(), "k").expect("a key"));
    locked(&mut ws, &server);
    assert!(crate::ws_host_fleet::find_job(&ws, &server).is_some());
    press(&mut ws, lock(LockAct::KeyOpens { server: server.clone(), opens: Opens::OnlyOrders }));
    assert_eq!(opens_noted(&ws, &server), KeyOpens::OnlyOrders);
    assert!(crate::ws_host_fleet::find_job(&ws, &server).is_none(), "the look for programs is a script too");
    press(&mut ws, install(&server, Program::Azproxy));
    assert!(ws.workspace.has_program(&server, Program::Azproxy));
    assert_eq!(opens_noted(&ws, &server), KeyOpens::Shell);

    // a server that does not open it gets nothing
    press(&mut ws, lock(LockAct::KeyOpens { server: server.clone(), opens: Opens::OnlyOrders }));
    ws.services.door = Arc::new(crate::ws_fakes::SampleDoor::refusing(Words::new("azworkspace-orders-only-owner").arg("host", "h")));
    press(&mut ws, install(&server, Program::Azci));
    assert!(!ws.workspace.has_program(&server, Program::Azci));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-orders-only-owner"));
}

#[test]
fn a_server_that_cannot_be_locked_down_gets_a_program_only_after_another_yes() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    ws.workspace.server_mut(&server).expect("the server").key = Some(generate_in_store(&MemoryKeyStore::new(), "k").expect("a key"));
    ws.services.door = Arc::new(crate::ws_fakes::SampleDoor::refusing(Words::new("azworkspace-orders-other-machine").arg("host", "h")));
    press(&mut ws, install(&server, Program::Azci));
    // nothing was tried yet, so there is nothing to go around
    press(&mut ws, lock(LockAct::Without(server.clone())));
    assert!(!ws.workspace.has_program(&server, Program::Azci));
    press(&mut ws, lock(LockAct::Bring(server.clone())));
    assert!(!ws.workspace.has_program(&server, Program::Azci));
    press(&mut ws, lock(LockAct::Without(server.clone())));
    assert!(ws.workspace.has_program(&server, Program::Azci));
}

#[test]
fn beside_other_networks_the_server_joins_default() {
    let mut ws = window_on(sample_world().0);
    let server = mail_server(&mut ws);
    press(&mut ws, install(&server, Program::Azproxy));
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert!(matches!(run.ended, Some(Ok(_))));
    assert_eq!(run.joined.as_deref(), Some("default"));
    assert_eq!(ws.workspace.networks_of_server(&server).iter().map(|net| net.name.as_str()).collect::<Vec<_>>(), ["default"]);
}

#[test]
fn both_programs_go_one_after_the_other() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    press(&mut ws, Act::Programs(ProgramsAct::InstallMany { server: server.clone(), programs: Program::ALL.to_vec(), steps: StepsIn::Sheet }));
    assert!(ws.workspace.has_program(&server, Program::Azproxy));
    assert!(ws.workspace.has_program(&server, Program::Azci));
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert_eq!((run.index, run.total), (2, 2));
    assert_eq!(run.plan.program, Program::Azci);
    assert_eq!(ws.running, 0);
}

#[test]
fn a_server_whose_host_key_was_not_confirmed_is_not_touched() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    ws.workspace.server_mut(&server).expect("the server").host_key = None;
    press(&mut ws, install(&server, Program::Azproxy));
    assert_eq!(notice_key(&ws), Some("azworkspace-program-needs-host-key"));
    assert!(ws.programs_ui.run.is_none());
    assert_eq!(ws.sheet, Sheet::None);
    assert!(!ws.workspace.has_program(&server, Program::Azproxy));
}

#[test]
fn a_person_who_may_not_change_the_servers_installs_nothing() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    ws.groups_ui.actor = Some("ben@example.org".to_string());
    press(&mut ws, install(&server, Program::Azproxy));
    assert_eq!(notice_key(&ws), Some("azworkspace-networks-not-allowed"));
    assert!(ws.programs_ui.run.is_none());
}

#[test]
fn an_install_that_stops_says_where_and_notes_nothing() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    let fake = FakeInstall::new();
    fake.fail_at(3, InstallError::Failed { step: Some(3), text: "no space left".to_string() });
    ws.services.backends.install = Arc::new(fake);
    press(&mut ws, install(&server, Program::Azproxy));
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert_eq!(run.failed_at, Some(3));
    assert!(matches!(&run.ended, Some(Err(words)) if words.key == "azworkspace-program-failed-at"));
    assert!(!ws.workspace.has_program(&server, Program::Azproxy));
    assert!(ws.workspace.networks_of_server(&server).is_empty());
}

#[test]
fn a_server_that_does_not_answer_fails_at_the_first_step() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    let fake = FakeInstall::new();
    fake.set_down(&server, true);
    ws.services.backends.install = Arc::new(fake);
    press(&mut ws, install(&server, Program::Azproxy));
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert_eq!(run.failed_at, Some(1));
    assert!(matches!(&run.ended, Some(Err(words)) if words.key == "azworkspace-program-unreachable"));
}

#[test]
fn a_run_for_users_without_the_programs_says_what_is_missing() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    ws.services.backends = crate::ws_backends::Backends::unbuilt();
    press(&mut ws, install(&server, Program::Azci));
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert!(matches!(&run.ended, Some(Err(words)) if words.key == "azworkspace-program-not-built"));
    assert!(!ws.workspace.has_program(&server, Program::Azci));
}

#[test]
fn only_one_install_runs_at_a_time() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    let mut out = Vec::new();
    reduce(&mut ws, ProgramsAct::Install { server: server.clone(), program: Program::Azproxy }, &mut out);
    assert!(ws.install_running());
    assert_eq!(out.iter().filter(|e| matches!(e, Effect::Job(_))).count(), 1);
    let mut again = Vec::new();
    reduce(&mut ws, ProgramsAct::Install { server, program: Program::Azci }, &mut again);
    assert_eq!(notice_key(&ws), Some("azworkspace-program-busy"));
    assert!(again.iter().all(|e| !matches!(e, Effect::Job(_))));
}

#[test]
fn a_step_that_began_is_noted_and_does_not_end_the_work() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    let mut out = Vec::new();
    reduce(&mut ws, ProgramsAct::Install { server: server.clone(), program: Program::Azproxy }, &mut out);
    let step = Answer::Step { server: server.clone(), program: Program::Azproxy, stage: 2 };
    let next = apply(&mut ws, step);
    assert!(next.jobs.is_empty() && !next.save);
    assert_eq!(ws.programs_ui.run.as_ref().map(|r| r.stage), Some(2));
    // a step that comes late does not take the number back
    apply(&mut ws, Answer::Step { server, program: Program::Azproxy, stage: 1 });
    assert_eq!(ws.programs_ui.run.as_ref().map(|r| r.stage), Some(2));
}

#[test]
fn closing_the_sheet_forgets_a_run_that_ended_and_keeps_one_that_runs() {
    let mut ws = window();
    let server = mail_server(&mut ws);
    let mut out = Vec::new();
    reduce(&mut ws, ProgramsAct::Install { server: server.clone(), program: Program::Azproxy }, &mut out);
    ws.close_sheet();
    assert!(ws.programs_ui.run.is_some(), "it still runs");
    reduce(&mut ws, ProgramsAct::Show, &mut out);
    assert_eq!(ws.sheet, Sheet::Programs(ProgramSheet::Install));
    let mut done = window();
    let server = mail_server(&mut done);
    press(&mut done, install(&server, Program::Azproxy));
    done.close_sheet();
    assert!(done.programs_ui.run.is_none());
}

#[test]
fn the_program_a_role_takes_is_offered() {
    assert_eq!(offered(&[ServerRole::Pages]), vec![Program::Azproxy]);
    assert_eq!(offered(&[ServerRole::Mail, ServerRole::Runner]), vec![Program::Azci]);
    assert!(offered(&[ServerRole::Mail]).is_empty());
}
