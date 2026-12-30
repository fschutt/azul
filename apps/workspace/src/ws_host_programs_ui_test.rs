use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    admin_model::{Role, ServerRole},
    groups::day_of,
    installs::{InstallError, Program},
    installs_fake::FakeInstall,
    limits::Limits,
    networks::NetworkKind,
    networks_sample::{sample_world, SAMPLE_SECONDS},
    pages::PagesCtx,
    pages_sample::sample_with_pages,
};

use super::*;
use crate::{
    has_id,
    ws::{Services, Sheet},
    ws_e2e::press,
    ws_programs::{ProgramsAct, StepsIn},
    ws_programs_ui::{act, why_off},
};

const HOST_KEY: &str = "SHA256:c2FtcGxlLWhvc3Qta2V5LW9mLXRoZS1zZXJ2ZXI";

fn app() -> RefAny {
    RefAny::new(())
}

fn window_on(workspace: azworkspace_core::admin_model::Workspace) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(SAMPLE_SECONDS));
    ws
}

/// The mail server of the sample, with its host key confirmed.
fn mail_server(ws: &mut Ws) -> String {
    let id = ws.workspace.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("a mail server");
    ws.workspace.server_mut(&id).expect("the server").host_key = Some(HOST_KEY.to_string());
    id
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

fn card(ws: &Ws, id: &str) -> Dom {
    let server = ws.workspace.server(id).expect("the server");
    card_of(ws, &app(), server)
}

fn why_off_on(ws: &Ws, server: &azworkspace_core::admin_model::Server) -> Option<&'static str> {
    let pre = crate::ws_host::Pre::of(ws);
    let f = crate::ws_host::facts!(ws, pre, true);
    why_off(&ws.programs_ui, &ws.workspace, &f, server)
}

#[test]
fn the_card_of_a_server_without_programs_offers_each_program_and_both() {
    let _words = crate::l10n::in_english();
    let mut ws = window_on(sample_with_pages());
    let id = mail_server(&mut ws);
    let dom = card(&ws, &id);
    for suffix in ["azproxy", "azci", "both"] {
        assert!(has_id(&dom, &format!("workspace-program-{id}-{suffix}")), "{suffix}");
    }
    assert!(has_id(&dom, &format!("workspace-programs-{id}")));
    assert!(!has_id(&dom, "workspace-program-steps"));
    let said = said_on(&dom);
    assert!(said.contains("azproxy") && said.contains("azci"));
}

#[test]
fn a_program_that_is_on_the_server_shows_its_version_and_the_both_button_is_gone() {
    let _words = crate::l10n::in_english();
    let mut ws = window_on(sample_with_pages());
    let id = mail_server(&mut ws);
    press(&mut ws, act(ProgramsAct::Install { server: id.clone(), program: Program::Azproxy }));
    let dom = card(&ws, &id);
    assert!(!has_id(&dom, &format!("workspace-program-{id}-both")));
    assert!(has_id(&dom, &format!("workspace-program-{id}-azproxy")));
    assert!(said_on(&dom).contains("sample"), "the version the program reported: {}", said_on(&dom));
}

#[test]
fn a_run_that_goes_on_has_a_line_and_a_button_that_opens_its_sheet_again() {
    let _words = crate::l10n::in_english();
    let mut ws = window_on(sample_with_pages());
    let id = mail_server(&mut ws);
    let mut out = Vec::new();
    reduce(&mut ws, ProgramsAct::Install { server: id.clone(), program: Program::Azproxy }, &mut out);
    ws.close_sheet();
    let dom = card(&ws, &id);
    assert!(has_id(&dom, "workspace-program-steps"));
    assert!(said_on(&dom).contains("azproxy"));
}

#[test]
fn the_buttons_are_off_with_a_reason_when_they_cannot_work() {
    let mut ws = window_on(sample_with_pages());
    let id = mail_server(&mut ws);
    let server = ws.workspace.server(&id).expect("the server").clone();
    assert_eq!(why_off_on(&ws, &server), None);
    let mut no_key = server.clone();
    no_key.host_key = None;
    assert_eq!(why_off_on(&ws, &no_key), Some("azworkspace-program-host-key-first"));
    let mut out = Vec::new();
    reduce(&mut ws, ProgramsAct::Install { server: id, program: Program::Azproxy }, &mut out);
    assert_eq!(why_off_on(&ws, &server), Some("azworkspace-program-busy"));
    ws.programs_ui.run = None;
    ws.groups_ui.actor = Some("ben@example.org".to_string());
    assert_eq!(why_off_on(&ws, &server), Some("azworkspace-networks-not-allowed"));
}

#[test]
fn the_sheet_shows_the_four_counted_steps_the_end_and_the_line_for_a_terminal() {
    let _words = crate::l10n::in_english();
    let mut ws = window_on(sample_with_pages());
    let id = mail_server(&mut ws);
    press(&mut ws, act(ProgramsAct::Install { server: id, program: Program::Azproxy }));
    let (title, dom) = sheet(&ws, &app());
    assert_eq!(title, "azworkspace-program-sheet");
    for n in 1..=4 {
        assert!(has_id(&dom, &format!("workspace-program-step-{n}")), "step {n}");
    }
    assert!(!has_id(&dom, "workspace-program-step-5"));
    for id in ["workspace-program-done", "workspace-program-command", "workspace-program-command-copy", "workspace-sheet-close"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-program-failed"));
    let said = said_on(&dom);
    for n in 1..=4 {
        assert!(said.contains(&format!("[{n}/4]")), "[{n}/4] in {said}");
    }
    let run = ws.programs_ui.run.as_ref().expect("the run");
    assert!(said.contains(&run.plan.command()), "the command of the plan is shown");
    assert!(said.contains("is now installed on"));
}

#[test]
fn a_run_that_stopped_says_where_and_offers_to_run_it_again() {
    let _words = crate::l10n::in_english();
    let mut ws = window_on(sample_with_pages());
    let id = mail_server(&mut ws);
    let fake = FakeInstall::new();
    fake.fail_at(3, InstallError::Failed { step: Some(3), text: "no space left".to_string() });
    ws.services.backends.install = Arc::new(fake);
    press(&mut ws, act(ProgramsAct::Install { server: id, program: Program::Azproxy }));
    let (_, dom) = sheet(&ws, &app());
    assert!(has_id(&dom, "workspace-program-failed"));
    assert!(has_id(&dom, "workspace-program-again"));
    assert!(!has_id(&dom, "workspace-program-done"));
    let said = said_on(&dom);
    assert!(said.contains("stopped at step 3"), "{said}");
    assert!(!said.contains("no space left"), "the text of the program stays in the log");
}

#[test]
fn a_web_server_joins_default_without_a_question_and_with_two_networks_of_runners_the_person_chooses() {
    let _words = crate::l10n::in_english();
    let mut one = window_on(sample_with_pages());
    let id = mail_server(&mut one);
    press(&mut one, act(ProgramsAct::Install { server: id, program: Program::Azproxy }));
    let (_, dom) = sheet(&one, &app());
    assert!(!has_id(&dom, "workspace-program-networks"), "one network is no choice");
    assert!(said_on(&dom).contains("ready to serve websites"));

    let mut more = window_on(sample_world().0);
    let id = mail_server(&mut more);
    press(&mut more, act(ProgramsAct::Install { server: id, program: Program::Azproxy }));
    let (_, dom) = sheet(&more, &app());
    let said = said_on(&dom);
    assert!(!has_id(&dom, "workspace-program-networks") && said.contains("It joined the network") && said.contains("default"), "beside other networks it is said where it is: {said}");

    let mut runners = window_on(sample_world().0);
    let id = mail_server(&mut runners);
    let owner = runners.workspace.people.iter().find(|person| person.role == Role::Owner).map(|person| person.id.clone()).expect("an owner");
    let _second = runners.workspace.add_network(&PagesCtx { actor: &owner, today: day_of(SAMPLE_SECONDS), limits: &Limits::default() }, "second", NetworkKind::Runners).expect("a second network");
    press(&mut runners, act(ProgramsAct::Install { server: id, program: Program::Azci }));
    let (_, dom) = sheet(&runners, &app());
    assert!(has_id(&dom, "workspace-program-networks"));
    assert!(said_on(&dom).contains("Choose network"));
}

#[test]
fn both_programs_show_which_of_the_two_the_sheet_is_about() {
    let _words = crate::l10n::in_english();
    let mut ws = window_on(sample_with_pages());
    let id = mail_server(&mut ws);
    press(&mut ws, act(ProgramsAct::InstallMany { server: id, programs: Program::ALL.to_vec(), steps: StepsIn::Sheet }));
    let (_, dom) = sheet(&ws, &app());
    assert!(said_on(&dom).contains("Program 2 of 2"), "{}", said_on(&dom));
}

#[test]
fn a_sheet_without_a_run_says_so_and_can_be_closed() {
    let _words = crate::l10n::in_english();
    let ws = window_on(sample_with_pages());
    assert_eq!(ws.sheet, Sheet::None);
    let (title, dom) = sheet(&ws, &app());
    assert_eq!(title, "azworkspace-program-sheet");
    assert!(has_id(&dom, "workspace-sheet-close"));
    assert!(!has_id(&dom, "workspace-program-step-1"));
}
