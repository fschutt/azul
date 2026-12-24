use std::path::PathBuf;

use azworkspace_core::{admin_model, limits::Limits, test_mail::{check_of, TestMail}};

use super::*;
use crate::{has_id, ws::{MailTest, Services}};

fn window() -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None)
}

#[test]
fn the_password_sheet_says_a_test_mail_is_on_its_way_and_then_what_it_found() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    let none = password_sheet(&ws, &app, "ben@example.org", "valve-ocean-31-quiet", None);
    assert!(has_id(&none, "workspace-password-copy"));
    assert!(!has_id(&none, "workspace-test-mail"), "no test mail, no line");
    ws.mail_test = Some(MailTest { address: "ben@example.org".to_string(), check: None });
    assert!(has_id(&password_sheet(&ws, &app, "ben@example.org", "x", None), "workspace-test-mail"));
    let found = TestMail { address: "ben@example.org".to_string(), sent: true, arrived: true, waited_seconds: 2 };
    ws.mail_test = Some(MailTest { address: "ben@example.org".to_string(), check: Some(check_of(&found)) });
    assert!(has_id(&password_sheet(&ws, &app, "ben@example.org", "x", None), "workspace-test-mail"));
    assert!(!has_id(&password_sheet(&ws, &app, "dora@example.org", "x", None), "workspace-test-mail"), "the test of another mailbox is not shown");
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
    let closed = list(&ws, &app, &[]);
    let id = ws.workspace.servers[0].id.clone();
    ws.server_open = Some(id);
    let open = list(&ws, &app, &[]);
    for name in ["workspace-server-add", "workspace-servers-check", "workspace-server-check", "workspace-server-change", "workspace-server-remove"] {
        for dom in [&closed, &open] {
            assert_eq!(offered(dom).iter().filter(|offer| offer.as_str() == name).count(), 1, "{name}");
        }
    }
    let commands = server_commands(&ws, &ws.workspace.servers[0]);
    let dangers: Vec<_> = commands.all().filter(|(weight, _)| *weight == Weight::Danger).collect();
    assert!(matches!(dangers.as_slice(), [(_, command)] if matches!(&command.act, Act::Ask(act) if matches!(**act, Act::RemoveServer(_)))));
    for role in ["mail", "pages", "runner"] {
        assert!(offered(&role_choice(&ws, &app)).contains(&format!("workspace-server-role-{role}")));
    }
}
