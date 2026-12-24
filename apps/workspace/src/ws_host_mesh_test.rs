//! The mesh screen inside the window: the buttons are pressed through the host, the workers are run in place, the answers are read
//! in the window.

use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    checks::Level,
    groups::day_of,
    limits::Limits,
    mesh::{JoinRequest, Machine, MachineKind, MachineState, UpdateState},
    mesh_fake::FakeMesh,
    networks_sample::{sample_world, SAMPLE_SECONDS},
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce as reduce_act, Act},
    ws_backends::{stand_in, Backends},
    ws_e2e::press,
    ws_lines::Place,
    ws_mesh::{name, LOOK_EVERY_SECS},
};

/// A machine whose id is its name, as the sample has them.
fn named(id: &str) -> crate::ws_mesh::Named {
    crate::ws_mesh::Named { id: id.to_string(), name: id.to_string() }
}

/// The sample with a mesh of runners and the stand-in mesh of the sample: five machines and one request to join.
fn window() -> Ws {
    let (workspace, machines) = sample_world();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    stand_in(&mut ws, machines);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    ws
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn mesh(act: MeshAct) -> Act {
    Act::Mesh(act)
}

fn request(id: &str, name: &str, now: u64) -> JoinRequest {
    JoinRequest {
        id: id.to_string(),
        name: name.to_string(),
        code: "123 456".to_string(),
        fingerprint: "aa11 bb22".to_string(),
        from: "192.0.2.9".to_string(),
        os: "Linux".to_string(),
        arch: "x86-64".to_string(),
        can_accept: true,
        asked: false,
        asked_at: now,
        expires_at: now + 300,
    }
}

fn now() -> u64 {
    azul_appkit::update::unix_now()
}

#[test]
fn a_server_of_the_house_fills_the_form_and_the_name_of_the_person_stays() {
    let mut ws = window();
    press(&mut ws, Act::AddServerSheet);
    assert_eq!(ws.mesh_ui.found, None, "nobody looked yet");
    press(&mut ws, mesh(MeshAct::Take(0)));
    assert_eq!(ws.vm.typed.address, "", "nothing to take");
    press(&mut ws, mesh(MeshAct::Find));
    let list = ws.mesh_ui.found.clone().expect("somebody looked");
    assert_eq!((list.len(), list[0].name.as_str()), (1, "linux-box"));
    assert_eq!(ws.flows.shown(), Some(crate::ws_flow::Flow::Server), "the page stays open");
    press(&mut ws, mesh(MeshAct::Take(7)));
    assert_eq!(ws.vm.typed.address, "");
    press(&mut ws, mesh(MeshAct::Take(0)));
    assert_eq!((ws.vm.typed.name.as_str(), ws.vm.typed.address.as_str(), ws.vm.typed.port.as_str()), ("linux-box", "192.0.2.88", "22"));
    // the second one takes the place of the first, with its name
    ws.mesh_ui.found.as_mut().unwrap().push(azworkspace_core::mesh::Found { name: "nuc".to_string(), address: "192.0.2.99".to_string(), program: "azci 0.2.0".to_string(), ssh_port: 2222 });
    press(&mut ws, mesh(MeshAct::Take(1)));
    assert_eq!((ws.vm.typed.name.as_str(), ws.vm.typed.address.as_str(), ws.vm.typed.port.as_str()), ("nuc", "192.0.2.99", "2222"));
    ws.vm.typed.name = "Office".to_string();
    press(&mut ws, mesh(MeshAct::Take(0)));
    assert_eq!(ws.vm.typed.name, "Office");
    press(&mut ws, Act::Flow(crate::ws_flow::FlowAct::Discard(crate::ws_flow::Flow::Server)));
    press(&mut ws, Act::AddServerSheet);
    assert_eq!(ws.mesh_ui.found, None, "a flow that is begun again shows no old answers");
}

#[test]
fn a_look_fills_the_machines_and_the_requests_and_tells_the_system_once() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    assert_eq!(ws.mesh_ui.machines.len(), 5);
    assert_eq!(ws.mesh_ui.requests.len(), 1);
    assert!(ws.mesh_ui.error.is_none());
    assert_eq!(ws.outbox.len(), 1);
    let out = &ws.outbox[0];
    assert_eq!(out.id, "req-1");
    assert_eq!(out.body.key, "azworkspace-mesh-notify-body");
    assert_eq!(out.body.get("name"), Some("studio-laptop"));
    press(&mut ws, mesh(MeshAct::Look));
    assert_eq!(ws.outbox.len(), 1, "the second look has no news");
}

#[test]
fn the_notification_names_the_machine_and_never_the_code() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    let out = &ws.outbox[0];
    let shown: Vec<&str> = out.title.args.iter().chain(out.body.args.iter()).map(|(_, v)| v.as_str()).collect();
    assert!(shown.iter().all(|v| !v.contains("481") && !v.contains("927") && !v.contains("7f3a")), "no code, no fingerprint: {shown:?}");
    assert!(shown.iter().all(|v| !v.contains("192.0.2")), "no address");
    assert!(out.title.args.is_empty());
    assert_eq!(out.body.args.len(), 1);
}

#[test]
fn the_setting_turns_the_notification_off_and_the_card_stays() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Notify(false)));
    assert!(!ws.workspace.networks.notify_requests);
    press(&mut ws, mesh(MeshAct::Look));
    assert!(ws.outbox.is_empty());
    assert_eq!(ws.mesh_ui.requests.len(), 1, "the request is on the screen all the same");
    press(&mut ws, mesh(MeshAct::Notify(true)));
    press(&mut ws, mesh(MeshAct::Look));
    assert_eq!(ws.outbox.len(), 1, "turned on again, the request that waits is told");
}

#[test]
fn a_request_is_accepted_with_the_code_that_is_on_the_screen() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    press(&mut ws, mesh(MeshAct::OpenRequest("req-1".to_string())));
    assert_eq!(ws.sheet, Sheet::Mesh(MeshSheet::Request { id: "req-1".to_string() }));
    press(&mut ws, mesh(MeshAct::Accept("req-1".to_string())));
    assert_eq!(notice_key(&ws), Some("azworkspace-mesh-done-accepted"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("name")), Some("studio-laptop"));
    assert!(ws.mesh_ui.requests.is_empty());
    assert!(ws.mesh_ui.machines.iter().any(|m| m.name == "studio-laptop"), "it is a machine of the mesh now");
    assert_eq!(ws.sheet, Sheet::None, "the sheet of an answered request closes");
}

#[test]
fn a_request_that_is_gone_is_said_in_words_and_nothing_is_called() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    let effects = reduce_act(&mut ws, mesh(MeshAct::Accept("req-9".to_string())));
    assert_eq!(notice_key(&ws), Some("azworkspace-mesh-gone"));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Job(_))));
}

#[test]
fn a_request_is_refused_by_name() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    press(&mut ws, mesh(MeshAct::Refuse("req-1".to_string())));
    assert_eq!(notice_key(&ws), Some("azworkspace-mesh-done-refused"));
    assert_eq!(ws.notice.as_ref().and_then(|w| w.get("name")), Some("studio-laptop"));
    assert!(ws.mesh_ui.requests.is_empty());
    assert!(!ws.mesh_ui.machines.iter().any(|m| m.name == "studio-laptop"));
}

#[test]
fn a_computer_that_is_not_the_founders_passes_the_request_on_and_cannot_accept() {
    let mut ws = window();
    let mesh_backend = FakeMesh::new().with_request(JoinRequest { can_accept: false, ..request("req-2", "kitchen-pc", now()) });
    ws.services.backends.mesh = Arc::new(mesh_backend);
    press(&mut ws, mesh(MeshAct::Look));
    assert_eq!(ws.mesh_ui.requests.len(), 1);
    let effects = reduce_act(&mut ws, mesh(MeshAct::Accept("req-2".to_string())));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Job(_))), "accepting is not offered to a computer that is not the founder's");
    press(&mut ws, mesh(MeshAct::Ask("req-2".to_string())));
    assert_eq!(notice_key(&ws), Some("azworkspace-mesh-done-asked"));
    assert!(ws.mesh_ui.requests[0].asked);
}

#[test]
fn a_machine_is_brought_up_to_date_and_taken_out_after_a_question() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    press(&mut ws, mesh(MeshAct::Update(named("old-nuc"))));
    assert_eq!(notice_key(&ws), Some("azworkspace-mesh-done-updated"));
    let nuc = ws.mesh_ui.machines.iter().find(|m| m.name == "old-nuc").expect("the machine");
    assert_eq!(nuc.update, UpdateState::Current);
    assert_ne!(nuc.state, MachineState::Silent(8));
    press(&mut ws, mesh(MeshAct::AskRemove(named("old-nuc"), MachineKind::Ssh)));
    assert_eq!(ws.sheet, Sheet::Mesh(MeshSheet::Remove { machine: named("old-nuc"), kind: MachineKind::Ssh }));
    press(&mut ws, mesh(MeshAct::Remove(named("old-nuc"), MachineKind::Ssh)));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(notice_key(&ws), Some("azworkspace-mesh-done-removed"));
    assert!(!ws.mesh_ui.machines.iter().any(|m| m.name == "old-nuc"));
}

#[test]
fn a_machine_that_is_not_there_is_said_in_words() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Remove(named("no-such-machine"), MachineKind::Ssh)));
    assert_eq!(notice_key(&ws), Some("azworkspace-mesh-no-machine"));
}

#[test]
fn a_person_who_may_not_change_the_runners_answers_no_request() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    ws.groups_ui.actor = Some("ben@example.org".to_string());
    for act in [
        MeshAct::Accept("req-1".to_string()),
        MeshAct::Refuse("req-1".to_string()),
        MeshAct::Ask("req-1".to_string()),
        MeshAct::Update(named("box1")),
        MeshAct::AskRemove(named("box1"), MachineKind::Ssh),
        MeshAct::Remove(named("box1"), MachineKind::Ssh),
    ] {
        ws.notice = None;
        let effects = reduce_act(&mut ws, mesh(act.clone()));
        assert_eq!(notice_key(&ws), Some("azworkspace-runners-not-allowed"), "{act:?}");
        assert!(!effects.iter().any(|e| matches!(e, Effect::Job(_))), "{act:?}");
    }
    assert_eq!(ws.mesh_ui.requests.len(), 1);
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn the_text_of_a_foreign_machine_is_made_safe_before_it_is_shown_or_told() {
    let mut ws = window();
    let dirty = format!("evil\u{202e}name\n{}", "x".repeat(200));
    ws.services.backends.mesh = Arc::new(FakeMesh::new().with_request(request("req-3", &dirty, now())));
    press(&mut ws, mesh(MeshAct::Look));
    let shown = &ws.mesh_ui.requests[0].name;
    assert!(shown.chars().count() <= azworkspace_core::mesh::NAME_CHARS, "cut: {shown}");
    assert!(!shown.contains('\u{202e}') && !shown.contains('\n'));
    let told = ws.outbox[0].body.get("name").expect("a name");
    assert_eq!(told, shown);
}

#[test]
fn every_request_is_told_once_and_one_that_is_answered_is_forgotten() {
    let mut ws = window();
    let at = now();
    ws.services.backends.mesh = Arc::new(FakeMesh::new().with_request(request("a", "one", at)).with_request(request("b", "two", at)));
    press(&mut ws, mesh(MeshAct::Look));
    assert_eq!(ws.outbox.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    assert_eq!(ws.mesh_ui.notified.len(), 2);
    press(&mut ws, mesh(MeshAct::Refuse("a".to_string())));
    assert_eq!(ws.outbox.len(), 2, "no new notification");
    assert_eq!(ws.mesh_ui.notified.len(), 1, "the answered request is forgotten");
}

#[test]
fn a_request_that_has_ended_is_neither_shown_nor_told() {
    let mut ws = window();
    let long_ago = now().saturating_sub(1000);
    ws.services.backends.mesh = Arc::new(FakeMesh::new().with_request(request("old", "late", long_ago)));
    press(&mut ws, mesh(MeshAct::Look));
    assert!(ws.mesh_ui.requests.is_empty());
    assert!(ws.outbox.is_empty());
}

#[test]
fn the_timer_looks_while_there_is_a_mesh_and_never_in_a_sample() {
    let mut ws = window();
    assert_eq!(due(&ws, 1_000), None, "a sample run never looks by itself");
    ws.services.sample_dns = None;
    ws.onboarding_open = false;
    ws.mesh_ui.looked_at = 0;
    assert_eq!(due(&ws, 1_000), Some(MeshAct::Look));
    ws.mesh_ui.looked_at = 1_000 - LOOK_EVERY_SECS + 1;
    assert_eq!(due(&ws, 1_000), None, "not yet");
    ws.mesh_ui.looked_at = 1_000 - LOOK_EVERY_SECS;
    assert_eq!(due(&ws, 1_000), Some(MeshAct::Look));
    ws.running = 1;
    assert_eq!(due(&ws, 1_000), None, "not while a job runs");
}

#[test]
fn a_window_with_no_runner_and_no_network_of_runners_does_not_look() {
    let mut ws = Ws::with(
        PathBuf::from("/azworkspace-test-nothing-is-written-here"),
        azworkspace_core::pages_sample::sample_with_pages(),
        Limits::default(),
        Services::sample(),
        None,
    );
    ws.services.sample_dns = None;
    ws.workspace.servers.clear();
    assert_eq!(due(&ws, 1_000_000), None);
}

#[test]
fn the_lines_name_a_request_that_waits_and_a_machine_that_does_not_answer() {
    let mut ws = window();
    assert!(lines(&ws).is_empty(), "nothing is known before the first look");
    press(&mut ws, mesh(MeshAct::Look));
    let lines = lines(&ws);
    let waiting = lines.iter().find(|l| l.id == "mesh-request:req-1").expect("the request");
    assert_eq!(waiting.level, Level::Warn);
    assert_eq!(waiting.place, Place::Runners);
    assert_eq!(waiting.source, "studio-laptop");
    let silent = lines.iter().find(|l| l.id == "mesh-silent:old-nuc").expect("the silent machine");
    assert_eq!(silent.level, Level::Fail);
    assert_eq!(silent.words.get("minutes"), Some("8"));
    assert_eq!(lines.len(), 2, "the machines that answer have no line");
}

#[test]
fn a_mesh_that_is_not_connected_says_so_and_shows_no_invented_machine() {
    let mut ws = window();
    ws.services.backends = Backends::unbuilt();
    press(&mut ws, mesh(MeshAct::Look));
    assert!(ws.mesh_ui.machines.is_empty());
    assert!(ws.mesh_ui.requests.is_empty());
    assert_eq!(ws.mesh_ui.error.as_ref().map(|w| w.key.as_str()), Some("azworkspace-mesh-not-built"));
    assert!(ws.outbox.is_empty());
}

#[test]
fn the_sheets_have_names_for_the_state_op() {
    assert_eq!(name(&MeshSheet::Request { id: "r".into() }), "mesh-request");
    assert_eq!(name(&MeshSheet::Remove { machine: named("m"), kind: MachineKind::Ssh }), "mesh-remove");
    assert_eq!(name(&MeshSheet::HostKey { machine: named("m"), host: "h".into(), fingerprint: "f".into(), update: true }), "mesh-host-key");
}

#[test]
fn a_close_leaves_the_sheet() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    press(&mut ws, mesh(MeshAct::OpenRequest("req-1".to_string())));
    press(&mut ws, mesh(MeshAct::Close));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn the_host_key_of_a_machine_of_the_command_line_is_confirmed_without_an_update() {
    let mut ws = window();
    press(&mut ws, mesh(MeshAct::Look));
    let id = ws.mesh_ui.machines[0].id.clone();
    let unconfirmed = FakeMesh::new().with_machine(Machine { state: MachineState::Unconfirmed, ..ws.mesh_ui.machines[0].clone() });
    ws.services.backends.mesh = std::sync::Arc::new(unconfirmed);
    press(&mut ws, mesh(MeshAct::AskTrust(named(&id))));
    let Sheet::Mesh(MeshSheet::HostKey { machine, fingerprint, update, .. }) = ws.sheet.clone() else { panic!("the question: {:?}", ws.sheet) };
    assert!(!update && machine.id == id && fingerprint.starts_with("SHA256:"));
    press(&mut ws, mesh(MeshAct::Trust(machine, fingerprint)));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.mesh_ui.machines[0].state, MachineState::Idle, "it was asked at once");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-mesh-done-trusted"));
}
