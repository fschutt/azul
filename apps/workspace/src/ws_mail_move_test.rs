//! The button that moves the mail of a domain to the new server. It is locked until the DNS records and a mailbox are there, it asks for
//! confirmation, and the MX record changes only after that.

use azworkspace_core::{
    admin_model::{sample, Mailbox, Page, ServerRole},
    dns_records::{Role, State},
    installs::{Program, ProgramRecord},
    limits::Limits,
    ssh_keys::KeyRef,
};

use super::*;
use crate::{
    has_id,
    ws::{Services, Sheet},
    ws_actions::reduce,
};

const AT: &str = "example.org";

/// A company with a server and mailboxes whose mail is at `holder` today; every line that goes ahead is there.
fn before(holder: Holder) -> Ws {
    let mut workspace = sample();
    let entry = workspace.domain_mut(AT).unwrap();
    (entry.mail_move, entry.holder) = (MailMove::Ahead, holder);
    entry.records.clear();
    let server = entry.mail_server.clone().unwrap();
    workspace.plan_mail_records(AT, &server).unwrap();
    workspace.domain_mut(AT).unwrap().records.iter_mut().for_each(|line| line.state = State::Found);
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None)
}

fn elsewhere() -> Holder {
    Holder::Other("10 mx1.old.example., 20 mx2.old.example.".to_string())
}

fn has_exchanger(ws: &Ws) -> bool {
    ws.workspace.lines_to_have(AT).iter().any(|line| line.role == Role::MailExchanger)
}

fn shown(ws: &Ws) -> Dom {
    card_of(ws, &RefAny::new(()), AT).expect("a card")
}

#[test]
fn the_move_asks_first_and_names_the_server_that_has_the_mail_and_who_gets_none() {
    let mut ws = before(elsewhere());
    ws.workspace.people[1].mail.as_mut().unwrap().mailbox = Mailbox::No;
    let _ = reduce(&mut ws, Act::Ask(Box::new(Act::MailMove(AT.to_string()))));
    assert!(matches!(ws.sheet, Sheet::Question(_)) && !is_moved(&ws, AT) && !has_exchanger(&ws));
    let asked = ws_look::say(&question(&ws, AT));
    assert!(asked.contains("mx1.old.example, mx2.old.example") && asked.contains("ben@example.org") && !asked.contains("anna@"), "{asked}");
    let effects = reduce(&mut ws, Act::Sure(Box::new(Act::MailMove(AT.to_string()))));
    assert!(is_moved(&ws, AT) && has_exchanger(&ws));
    assert!(effects.contains(&Effect::Save) && effects.iter().any(|effect| matches!(effect, Effect::Job(job) if job.name() == "look")), "DNS is read again");
}

#[test]
fn the_move_that_waits_has_its_reason_and_changes_nothing() {
    let mut ws = before(elsewhere());
    ws.workspace.people.iter_mut().filter_map(|person| person.mail.as_mut()).for_each(|mail| mail.mailbox = Mailbox::No);
    assert!(has_id(&shown(&ws), "workspace-mail-move-waits") && has_id(&shown(&ws), "workspace-mail-move-mailbox"));
    let _ = reduce(&mut ws, Act::Sure(Box::new(Act::MailMove(AT.to_string()))));
    assert!(!is_moved(&ws, AT) && !has_exchanger(&ws));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some(Wait::Mailbox.key()));
}

#[test]
fn a_look_that_finds_the_mail_here_leaves_nothing_to_move_and_one_that_finds_it_elsewhere_moves_nothing() {
    let mut ws = before(Holder::Unknown);
    let _ = looked(&mut ws, AT, elsewhere());
    assert!(!is_moved(&ws, AT));
    let _ = looked(&mut ws, AT, Holder::Us);
    assert!(is_moved(&ws, AT));
}

#[test]
fn a_provider_that_keeps_port_25_shut_is_named_before_the_move() {
    let mut ws = before(elsewhere());
    assert!(!has_id(&shown(&ws), "workspace-mail-move-sending"));
    let server = ws.workspace.servers[0].id.clone();
    ws.mail_ui.port25.saved.server = server;
    ws.mail_ui.port25.saved.port25.recorded(1, azworkspace_core::port25_probe::Port25Verdict::Shut);
    assert!(has_id(&shown(&ws), "workspace-mail-move-sending"));
}

/// A server that is in the list is used for the mail without typing it again; one with websites says why it is not.
#[test]
fn a_server_of_the_list_goes_on_with_the_look_and_one_with_websites_does_not() {
    let mut ws = before(elsewhere());
    let id = ws.workspace.servers[0].id.clone();
    let server = ws.workspace.server_mut(&id).unwrap();
    server.key = Some(KeyRef { label: "mail".to_string(), path: "/keys/mail.key".to_string(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: false });
    server.roles = vec![ServerRole::Pages];
    server.install = Default::default();
    server.programs.push(ProgramRecord { program: Program::Azproxy, name: "web1".to_string(), version: String::new(), at: 0 });
    (ws.onboarding_open, ws.workspace.onboarding.page) = (true, Page::Server);
    assert!(reduce(&mut ws, Act::UseServer(id.clone())).is_empty());
    assert_eq!((ws.workspace.onboarding.page, ws.notice.is_some()), (Page::Server, true));
    ws.workspace.server_mut(&id).unwrap().programs.clear();
    let effects = reduce(&mut ws, Act::UseServer(id.clone()));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Job(_))));
    assert_eq!((ws.workspace.onboarding.page, ws.workspace.onboarding.server.as_ref()), (Page::HostCheck, Some(&id)));
    assert!(ws.workspace.server(&id).unwrap().roles.contains(&ServerRole::Mail));
}
