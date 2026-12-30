//! The cards and the sheets of the mesh inside the window.

use std::{path::PathBuf, sync::Arc};

use azul_appkit::l10n::t;
use azworkspace_core::{
    groups::day_of,
    limits::Limits,
    mesh::{JoinRequest, MachineKind, MachineState, UpdateState},
    mesh_fake::FakeMesh,
    networks_sample::{sample_world, SAMPLE_SECONDS},
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_actions::Act,
    ws_backends::Backends,
    ws_e2e::press,
    ws_host::{facts, Pre},
    ws_mesh_ui::{state_words, update_words, version_tag},
};

/// A machine whose id is its name, as the sample has them.
fn named(id: &str) -> crate::ws_mesh::Named {
    crate::ws_mesh::Named { id: id.to_string(), name: id.to_string() }
}

fn act(a: MeshAct) -> Act {
    ws_mesh_ui::act(a)
}

/// The card of the requests, as the window hands it to the screen.
fn requests_card(ws: &Ws, app: &RefAny) -> Option<Dom> {
    ws_mesh_ui::requests_card(&ws.mesh_ui, app)
}

/// The card of the machines, as the window hands it to the screen.
fn machines_card(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Runners);
    ws_mesh_ui::machines_card(&ws.mesh_ui, &ws.workspace, &f, app)
}

/// The minutes a request has left, from the last look of the window.
fn minutes_left(ws: &Ws, request: &JoinRequest) -> usize {
    ws_mesh_ui::minutes_left(&ws.mesh_ui, request)
}

fn app() -> RefAny {
    RefAny::new(())
}

/// The sample with a mesh of runners, and the stand-in mesh: three machines and one request to join.
fn window() -> Ws {
    let (workspace, machines) = sample_world();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    crate::ws_backends::stand_in(&mut ws, machines);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    ws
}

fn looked() -> Ws {
    let mut ws = window();
    press(&mut ws, act(MeshAct::Look));
    ws
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

fn said_on(dom: &Dom) -> String {
    let mut all = Vec::new();
    texts(dom, &mut all);
    all.join("\n")
}

fn assert_ids(dom: &Dom, present: &[&str], absent: &[&str]) {
    for id in present {
        assert!(has_id(dom, id), "{id} is on the page");
    }
    for id in absent {
        assert!(!has_id(dom, id), "{id} is not on the page");
    }
}

#[test]
fn before_the_first_look_there_is_no_card() {
    let ws = window();
    assert!(requests_card(&ws, &app()).is_none());
    assert!(machines_card(&ws, &app()).is_none());
}

#[test]
fn a_request_has_a_row_with_the_name_what_it_says_of_itself_and_a_review_button() {
    let _words = crate::l10n::in_english();
    let ws = looked();
    let dom = requests_card(&ws, &app()).expect("a request that waits");
    assert_ids(&dom, &["workspace-mesh-requests", "workspace-mesh-request-0", "workspace-mesh-review-0", "workspace-mesh-requests-command"], &["workspace-mesh-request-1"]);
    let said = said_on(&dom);
    assert!(said.contains("studio-laptop"), "{said}");
    assert!(said.contains("macOS") && said.contains("arm64"), "{said}");
    assert!(said.contains("azci node requests"), "the command that lists them: {said}");
    assert!(!said.contains("481") && !said.contains("7f3a"), "the code is on the sheet, not in the list: {said}");
}

#[test]
fn the_machines_of_the_mesh_are_listed_with_their_state_and_the_update_where_there_is_one() {
    let _words = crate::l10n::in_english();
    let ws = looked();
    let dom = machines_card(&ws, &app()).expect("the machines");
    assert_ids(
        &dom,
        &[
            "workspace-mesh-machines",
            "workspace-mesh-machine-0",
            "workspace-mesh-machine-1",
            "workspace-mesh-machine-2",
            "workspace-mesh-machine-3",
            "workspace-mesh-machine-4",
            "workspace-mesh-remove-0",
            "workspace-mesh-remove-2",
            "workspace-mesh-update-2",
            "workspace-mesh-look",
            "workspace-mesh-notify",
            "workspace-mesh-sample",
        ],
        &["workspace-mesh-machine-5", "workspace-mesh-update-0", "workspace-mesh-update-1", "workspace-mesh-update-3", "workspace-mesh-update-4", "workspace-mesh-error", "workspace-mesh-machines-none"],
    );
    let said = said_on(&dom);
    assert!(said.contains("box1") && said.contains("studio-mac") && said.contains("old-nuc") && said.contains("build-server") && said.contains("release-agent"), "{said}");
}

#[test]
fn a_look_that_failed_says_why_and_still_shows_the_card() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.services.backends = Backends::unbuilt();
    press(&mut ws, act(MeshAct::Look));
    let dom = machines_card(&ws, &app()).expect("the card says why");
    assert_ids(&dom, &["workspace-mesh-error", "workspace-mesh-look"], &["workspace-mesh-machine-0", "workspace-mesh-machines-none", "workspace-mesh-sample"]);
    assert!(said_on(&dom).contains("cannot control azci yet"), "{}", said_on(&dom));
}

#[test]
fn a_mesh_with_no_machine_says_so() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.services.backends.mesh = Arc::new(FakeMesh::new());
    press(&mut ws, act(MeshAct::Look));
    let dom = machines_card(&ws, &app()).expect("the card");
    assert_ids(&dom, &["workspace-mesh-machines-none"], &["workspace-mesh-machine-0"]);
    assert!(requests_card(&ws, &app()).is_none());
}

#[test]
fn the_look_button_is_dim_while_a_job_runs() {
    let _words = crate::l10n::in_english();
    let mut ws = looked();
    ws.running = 1;
    let dom = machines_card(&ws, &app()).expect("the card");
    assert!(has_id(&dom, "workspace-mesh-look"), "dim, not missing");
}

#[test]
fn the_notification_switch_turns_the_setting_and_shows_it() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    assert!(has_id(&crate::ws_mesh_ui::notify_switch(&ws.workspace, &app()), "workspace-mesh-notify"));
    press(&mut ws, act(MeshAct::Notify(false)));
    assert!(!ws.workspace.networks.notify_requests);
    assert!(has_id(&crate::ws_mesh_ui::notify_switch(&ws.workspace, &app()), "workspace-mesh-notify"));
    assert!(said_on(&crate::ws_mesh_ui::notify_switch(&ws.workspace, &app())).contains("wants to join"), "{}", said_on(&crate::ws_mesh_ui::notify_switch(&ws.workspace, &app())));
}

#[test]
fn the_sheet_of_a_request_shows_the_code_and_the_fingerprint_and_the_commands() {
    let _words = crate::l10n::in_english();
    let ws = looked();
    let (title, dom) = sheet(&ws, &app(), &MeshSheet::Request { id: "req-1".to_string() });
    assert_eq!(title, "azworkspace-mesh-sheet-request");
    assert_ids(
        &dom,
        &[
            "workspace-mesh-code",
            "workspace-mesh-fingerprint",
            "workspace-mesh-accept",
            "workspace-mesh-refuse",
            "workspace-sheet-close",
            "workspace-mesh-accept-command",
            "workspace-mesh-refuse-command",
        ],
        &["workspace-mesh-ask", "workspace-mesh-ask-command", "workspace-mesh-asked"],
    );
    let said = said_on(&dom);
    assert!(said.contains("481 927") && said.contains("7f3a 91bc"), "{said}");
    assert!(said.contains("studio-laptop"));
    assert!(said.contains("azci node accept req-1 CODE") && said.contains("azci node refuse req-1"), "{said}");
}

#[test]
fn a_computer_that_is_not_the_founders_can_pass_a_request_on_but_not_accept_it() {
    let _words = crate::l10n::in_english();
    let mut ws = looked();
    ws.mesh_ui.requests[0].can_accept = false;
    let (_, dom) = sheet(&ws, &app(), &MeshSheet::Request { id: "req-1".to_string() });
    assert_ids(&dom, &["workspace-mesh-ask", "workspace-mesh-ask-command", "workspace-mesh-refuse"], &["workspace-mesh-accept", "workspace-mesh-accept-command"]);
    assert!(said_on(&dom).contains("azci node ask req-1 CODE"));
    ws.mesh_ui.requests[0].asked = true;
    let (_, dom) = sheet(&ws, &app(), &MeshSheet::Request { id: "req-1".to_string() });
    assert_ids(&dom, &["workspace-mesh-asked"], &["workspace-mesh-ask", "workspace-mesh-accept"]);
}

#[test]
fn the_sheet_of_a_request_that_is_gone_shows_no_code_and_can_be_closed() {
    let _words = crate::l10n::in_english();
    let ws = looked();
    let (_, dom) = sheet(&ws, &app(), &MeshSheet::Request { id: "req-9".to_string() });
    assert_ids(&dom, &["workspace-sheet-close"], &["workspace-mesh-code", "workspace-mesh-fingerprint", "workspace-mesh-accept", "workspace-mesh-refuse"]);
}

#[test]
fn a_person_who_may_not_change_the_runners_sees_the_buttons_dim_not_missing() {
    let _words = crate::l10n::in_english();
    let mut ws = looked();
    ws.groups_ui.actor = Some("ben@example.org".to_string());
    let (_, dom) = sheet(&ws, &app(), &MeshSheet::Request { id: "req-1".to_string() });
    assert_ids(&dom, &["workspace-mesh-accept", "workspace-mesh-refuse"], &[]);
    let machines = machines_card(&ws, &app()).expect("the card");
    assert_ids(&machines, &["workspace-mesh-remove-0", "workspace-mesh-update-2"], &[]);
}

#[test]
fn the_question_before_a_machine_leaves_names_it() {
    let _words = crate::l10n::in_english();
    let ws = looked();
    let (title, dom) = sheet(&ws, &app(), &MeshSheet::Remove { machine: named("old-nuc"), kind: MachineKind::Ssh });
    assert_eq!(title, "azworkspace-mesh-sheet-remove");
    assert_ids(&dom, &["workspace-mesh-remove-go", "workspace-sheet-cancel"], &[]);
    assert!(said_on(&dom).contains("old-nuc"));
}

#[test]
fn the_question_about_a_host_key_shows_the_whole_fingerprint() {
    let _words = crate::l10n::in_english();
    let ws = looked();
    let print = "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU";
    let (title, dom) = sheet(&ws, &app(), &MeshSheet::HostKey { machine: named("box1"), host: "192.0.2.55".to_string(), fingerprint: print.to_string(), update: true });
    assert_eq!(title, "azworkspace-mesh-sheet-host-key");
    assert_ids(&dom, &["workspace-mesh-host-key", "workspace-mesh-host-key-go", "workspace-sheet-cancel"], &[]);
    assert!(said_on(&dom).contains(print) && said_on(&dom).contains("192.0.2.55"));
}

#[test]
fn what_a_machine_does_and_whether_it_runs_the_newest_program_are_words_and_a_button() {
    let _words = crate::l10n::in_english();
    assert_eq!(state_words(&MachineState::Idle), t("azworkspace-mesh-state-idle"));
    assert!(state_words(&MachineState::Running(2)).contains('2'));
    assert!(state_words(&MachineState::Silent(8)).contains('8'));
    assert_ne!(state_words(&MachineState::Unasked), t("azworkspace-mesh-state-idle"), "nobody asked it, so nobody knows that it is idle");
    assert!(!update_words(&UpdateState::Current).1);
    assert!(update_words(&UpdateState::Available("azci 0.2".to_string())).1);
    assert!(update_words(&UpdateState::Available("azci 0.2".to_string())).0.contains("azci 0.2"));
    assert!(!update_words(&UpdateState::Updating).1, "while it updates there is nothing to press");
    assert!(update_words(&UpdateState::Failed).1, "a failed update can be tried again");
    assert!(!update_words(&UpdateState::Unknown).1);
}

#[test]
fn the_minutes_a_request_has_left_count_from_the_last_look() {
    let mut ws = looked();
    ws.mesh_ui.looked_at = 1_000;
    let mut request = ws.mesh_ui.requests[0].clone();
    request.expires_at = 1_000 + 5 * 60 + 30;
    assert_eq!(minutes_left(&ws, &request), 5);
    request.expires_at = 900;
    assert_eq!(minutes_left(&ws, &request), 0, "an ended request has none");
}

#[test]
fn the_tag_of_a_version_has_its_text() {
    let _words = crate::l10n::in_english();
    assert!(said_on(&version_tag("azci 0.1.0")).contains("azci 0.1.0"));
}
