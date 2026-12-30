use std::sync::Arc;

use azworkspace_core::{
    admin_model::{self, Mailbox, TakesOrders},
    limits::Limits,
    server_orders::mail::{GONE, UNSURE},
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_fakes::SampleDoor,
    ws_jobs::{self, WsResult},
};

/// The sample window with the key of its server.
fn window() -> Ws {
    let mut ws = Ws::with("/azworkspace-test-nothing-is-written-here".into(), admin_model::sample(), Limits::default(), Services::sample(), None);
    for server in &mut ws.workspace.servers {
        server.key = Some(crate::ws_e2e::made_key());
    }
    ws
}

fn ben(ws: &Ws) -> Mailbox {
    ws.workspace.person("ben@example.org").and_then(|p| p.mail.as_ref()).expect("ben").mailbox.clone()
}

fn asked() -> Ws {
    let mut ws = window();
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Ask("ben@example.org".to_string())));
    assert_eq!(ws.sheet, Sheet::NewPassword(Ask { address: "ben@example.org".to_string(), all: true }), "all of them end unless the admin says so");
    ws
}

fn ended_of(ws: &Ws) -> EndedSignIns {
    match &ws.sheet {
        Sheet::Password { address, password, ended: Some(ended) } => {
            assert_eq!((address.as_str(), password.as_str()), ("ben@example.org", crate::ws_fakes::SAMPLE_PASSWORD));
            EndedSignIns::clone(ended)
        }
        other => panic!("the new password is shown with what ended, not {other:?}"),
    }
}

#[test]
fn a_new_password_is_asked_for_first_and_says_what_ended() {
    let mut ws = asked();
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Go));
    assert_eq!(ended_of(&ws), EndedSignIns { app_passwords: 2, programs: 2, notices: 1, ..EndedSignIns::default() });
    assert_eq!(ben(&ws), Mailbox::Yes);
    assert!(ws.activity.iter().any(|entry| entry.words.key == "azworkspace-password-made-log"));
    // once more: there is nothing left to end but the sign-ins with the password before
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Ask("ben@example.org".to_string())));
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Go));
    assert_eq!(ended_words(&ended_of(&ws)).len(), 1);
}

#[test]
fn the_admin_can_keep_the_app_passwords() {
    let mut ws = asked();
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Switch));
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Go));
    assert_eq!(ended_of(&ws), EndedSignIns { kept: 2, programs: 2, notices: 1, ..EndedSignIns::default() });
}

#[test]
fn a_mailbox_that_is_not_on_the_server_can_be_made_again() {
    let mut ws = window();
    let mail = ws.workspace.people.iter_mut().filter_map(|p| p.mail.as_mut()).find(|mail| mail.local_part == "ben").expect("ben");
    mail.local_part = "bella".to_string();
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Ask("bella@example.org".to_string())));
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Go));
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some(GONE));
    assert!(ws.workspace.person("bella@example.org").is_some_and(|p| !p.may_have_mailbox()));
    crate::ws_e2e::press(&mut ws, Act::MakeMailbox("bella@example.org".to_string()));
    assert!(matches!(&ws.sheet, Sheet::Password { ended: None, .. }), "a new mailbox had nothing to end");
}

#[test]
fn a_mailbox_that_was_there_before_the_app_made_it_says_what_ended_too() {
    let mut ws = window();
    crate::ws_e2e::press(&mut ws, Act::MakeMailbox("ben@example.org".to_string()));
    assert_eq!(ended_of(&ws).app_passwords, 2);
}

#[test]
fn a_server_that_does_not_answer_leaves_the_mailbox_as_it_was() {
    let mut ws = asked();
    let result = Err(Words::new("azworkspace-ssh-timeout").arg("host", "x"));
    ws_jobs::apply(&mut ws, ws_jobs::WsResult::MailboxMade { domain: "example.org".to_string(), local: "ben".to_string(), result, ended: None });
    assert_eq!(ben(&ws), Mailbox::Yes);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-ssh-timeout"));
}

/// The server counts the orders. The window keeps the number of the last one, or the next order would have to be sent twice.
#[test]
fn the_window_keeps_what_the_server_said_of_itself_also_when_no_password_was_made() {
    for asked in [Asked::Mailbox, Asked::NewPassword(Others::End)] {
        let mut ws = window();
        let id = ws.workspace.servers[0].id.clone();
        assert_eq!(ws.workspace.servers[0].orders, TakesOrders::NotYet);
        let job = ws_jobs::mailbox_job(&ws, &id, "example.org", "bella", asked).expect("a server with its key");
        let mut said = Vec::new();
        let last = ws_jobs::run_with(job, &Limits::default(), &mut |one| said.push(one));
        assert!(matches!((asked, &last), (Asked::Mailbox, WsResult::MailboxMade { result: Ok(_), .. }) | (Asked::NewPassword(_), WsResult::MailboxMade { result: Err(_), .. })), "{last:?}");
        assert_eq!(said.len(), 1);
        assert!(ws_jobs::apply(&mut ws, said.remove(0)).save);
        assert!(matches!(ws.workspace.servers[0].orders, TakesOrders::Yes { .. }));
    }
}

#[test]
fn a_server_that_takes_no_orders_leaves_the_mailbox_as_it_was() {
    let why = Words::new("azworkspace-orders-not-yet").arg("host", "h");
    let mut ws = asked();
    ws.services.door = Arc::new(SampleDoor::refusing(why.clone()));
    crate::ws_e2e::press(&mut ws, Act::Password(PasswordAct::Go));
    assert_eq!((ben(&ws), ws.notice.as_ref()), (Mailbox::Yes, Some(&why)));
    assert_eq!(ws.sheet, Sheet::None, "no password was shown");
}

#[test]
fn one_password_is_made_at_a_time_and_an_answer_that_did_not_come_is_in_the_activity() {
    let mut ws = asked();
    // the first one runs: the second one would take its sheet away
    let first = ws_actions::reduce(&mut ws, Act::Password(PasswordAct::Go));
    assert_eq!(first.len(), 1);
    ws_actions::reduce(&mut ws, Act::Password(PasswordAct::Ask("anna@example.org".to_string())));
    assert!(ws_actions::reduce(&mut ws, Act::Password(PasswordAct::Go)).is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-password-wait"));
    let result = Err(Words::new(UNSURE).arg("address", "ben@example.org"));
    ws_jobs::apply(&mut ws, ws_jobs::WsResult::MailboxMade { domain: "example.org".to_string(), local: "ben".to_string(), result, ended: None });
    assert!(ws.activity.iter().any(|entry| entry.words.key == UNSURE));
    ws_actions::reduce(&mut ws, Act::Password(PasswordAct::Ask("anna@example.org".to_string())));
    assert_eq!(ws_actions::reduce(&mut ws, Act::Password(PasswordAct::Go)).len(), 1, "and now it can");
}

#[test]
fn nothing_is_called_ended_when_nobody_can_say_it() {
    let ended = EndedSignIns { unsure: true, open: vec![Words::new("azworkspace-password-keys-open")], ..EndedSignIns::default() };
    assert!(ended_words(&ended).iter().all(|(level, _)| *level == Level::Warn));
}

#[test]
fn what_is_still_open_is_a_line_that_needs_a_look() {
    let _words = crate::l10n::in_english();
    let ended = EndedSignIns { open: vec![Words::new("azworkspace-password-notices-open")], ..EndedSignIns::default() };
    let words = ended_words(&ended);
    assert_eq!(words.last(), Some(&(Level::Warn, Words::new("azworkspace-password-notices-open"))));
    let app = RefAny::new(0u8);
    assert!(has_id(&ended_lines(&ended), "workspace-password-ended"));
    let (_, sheet) = sheet(&app, &Ask { address: "ben@example.org".to_string(), all: true });
    assert!(has_id(&sheet, "workspace-password-all") && has_id(&sheet, "workspace-password-new-go"));
}
