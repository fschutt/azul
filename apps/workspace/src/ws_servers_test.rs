use std::path::PathBuf;

use azworkspace_core::{admin_model, limits::Limits, test_mail::{check_of, TestMail}, words::Words};

use super::*;
use crate::{has_id, ws::{MailTest, PasswordShown, Services}};

fn window() -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None)
}

#[test]
fn the_password_sheet_says_a_test_mail_is_on_its_way_and_then_what_it_found() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    let none = password_sheet(&ws, &app, "ben@example.org", "valve-ocean-31-quiet", &PasswordShown::Once(None));
    assert!(has_id(&none, "workspace-password-copy"));
    assert!(!has_id(&none, "workspace-test-mail"), "no test mail, no line");
    ws.mail_test = Some(MailTest { address: "ben@example.org".to_string(), check: None });
    assert!(has_id(&password_sheet(&ws, &app, "ben@example.org", "x", &PasswordShown::Once(None)), "workspace-test-mail"));
    let found = TestMail { address: "ben@example.org".to_string(), sent: true, arrived: true, waited_seconds: 2 };
    ws.mail_test = Some(MailTest { address: "ben@example.org".to_string(), check: Some(check_of(&found)) });
    assert!(has_id(&password_sheet(&ws, &app, "ben@example.org", "x", &PasswordShown::Once(None)), "workspace-test-mail"));
    assert!(!has_id(&password_sheet(&ws, &app, "dora@example.org", "x", &PasswordShown::Once(None)), "workspace-test-mail"), "the test of another mailbox is not shown");
}

#[test]
fn every_step_of_the_flow_has_its_words_and_a_row_in_every_state() {
    use azworkspace_core::{stalwart_plan::StepState, words::Words};
    let _words = crate::l10n::in_english();
    assert_eq!(StepId::FLOW.len(), 11, "the seven steps of the mail server and the four of the mail to the drive");
    for step in StepId::FLOW {
        let said = crate::ws_look::say(&step.words());
        assert!(!said.is_empty() && !said.starts_with("azworkspace-"), "{step:?}: {said}");
        for status in [StepStatus::Pending, StepStatus::Running, StepStatus::Done(StepState::Changed), StepStatus::Failed(Words::new("azworkspace-ssh-timeout").arg("host", "x"))] {
            let _row = step_row(step, &status);
        }
    }
}

#[test]
fn every_button_of_a_server_is_a_command_and_removing_asks() {
    use azul_appkit::commands::{offered, Weight};
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    let times = |dom: &Dom, name: &str| offered(dom).iter().filter(|offer| offer.as_str() == name).count();
    let closed = page(&ws, &app);
    let id = ws.workspace.servers[0].id.clone();
    ws.show_server(&id, ServerTab::State);
    let open = page(&ws, &app);
    for name in ["workspace-server-check", "workspace-server-change", "workspace-server-remove"] {
        assert_eq!((times(&closed, name), times(&open, name)), (1, 1), "{name}");
    }
    for name in ["workspace-server-add", "workspace-servers-check"] {
        assert_eq!((times(&closed, name), times(&open, name)), (1, 0), "{name}");
    }
    let commands = server_commands(&ws, &ws.workspace.servers[0]);
    let dangers: Vec<_> = commands.all().filter(|(weight, _)| *weight == Weight::Danger).collect();
    assert!(matches!(dangers.as_slice(), [(_, command)] if matches!(&command.act, Act::Ask(act) if matches!(**act, Act::RemoveServer(_)))));
}

#[test]
fn every_tab_of_a_server_has_a_page_and_the_programs_are_looked_at_when_theirs_opens() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    let id = ws.workspace.servers[0].id.clone();
    ws.workspace.note_done(&id, 1, Went::Wrong, Words::new("azworkspace-check-ready"));
    ws.versions_at = 7;
    for (tab, shown) in [
        (ServerTab::State, "workspace-server-state".to_string()),
        (ServerTab::Programs, format!("workspace-programs-{id}")),
        (ServerTab::Keys, "workspace-server-keys".to_string()),
        (ServerTab::History, "workspace-server-history-0".to_string()),
    ] {
        ws.show_server(&id, tab);
        let dom = page(&ws, &app);
        for part in ["workspace-page-server", "workspace-server-tab", "workspace-server-back", shown.as_str()] {
            assert!(has_id(&dom, part), "{tab:?}: {part}");
        }
    }
    assert_eq!(ws.versions_at, 0, "the look at the versions starts over");
    ws.show_server("srv-gone", ServerTab::State);
    assert!(has_id(&page(&ws, &app), "workspace-page-servers"), "one that is gone leaves the list");
}

#[test]
fn the_list_can_show_the_servers_of_one_task() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    assert!(!has_id(&page(&ws, &app), "workspace-servers-shown"), "one task: nothing to choose");
    ws.workspace = azworkspace_core::pages_sample::sample_with_pages();
    let row = |server: &Server| format!("workspace-server-{}", server.id);
    let (mail, site) = (ws.workspace.servers.iter().find(|s| s.roles == [ServerRole::Mail]).map(row), ws.workspace.servers.iter().find(|s| s.roles == [ServerRole::Pages]).map(row));
    let (mail, site) = (mail.expect("a mail server"), site.expect("a server for websites"));
    let all = page(&ws, &app);
    assert!(has_id(&all, "workspace-servers-shown") && has_id(&all, &mail) && has_id(&all, &site));
    ws.servers_ui.shows = Shows::Task(ServerRole::Pages);
    let some = page(&ws, &app);
    assert!(!has_id(&some, &mail) && has_id(&some, &site));
}

/// What runs on a server leads to its page.
#[test]
fn a_server_names_its_mail_and_its_websites() {
    let mut ws = window();
    ws.workspace = azworkspace_core::pages_sample::sample_with_pages();
    let page = ws.workspace.pages.list.iter().find(|page| !page.vms.is_empty()).cloned().expect("a website on a server");
    let server = ws.workspace.server(&page.vms[0]).cloned().expect("its server");
    assert!(uses(&ws, &server).iter().any(|one| one.name == page.name && matches!(&one.open, Act::Half(ws_half::HalfAct::Show(Thing::Website(id))) if *id == page.id)));
}
