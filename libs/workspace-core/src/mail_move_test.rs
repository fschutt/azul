//! The mail of a domain stays where it is until somebody says that it moves.

use super::*;
use crate::{
    admin_model::sample,
    dns::{Kind, StaticDns},
    dns_records::verify,
};

const AT: &str = "example.org";

/// The sample company before the move: the server is there, a mailbox too, and the lines are not read yet.
fn before() -> Workspace {
    let mut ws = sample();
    let entry = ws.domain_mut(AT).unwrap();
    (entry.mail_move, entry.holder) = (MailMove::Ahead, Holder::Unknown);
    entry.records.clear();
    let server = entry.mail_server.clone().unwrap();
    ws.plan_mail_records(AT, &server).unwrap();
    ws
}

fn roles(ws: &Workspace) -> Vec<Role> {
    ws.lines_to_have(AT).iter().map(|line| line.role).collect()
}

fn all_there(ws: &mut Workspace) {
    ws.domain_mut(AT).unwrap().records.iter_mut().for_each(|line| line.state = State::Found);
}

/// What a look finds when `exchangers` and `addresses` are in DNS.
fn looked(exchangers: &[&str], addresses: &[&str]) -> Holder {
    let mut dns = StaticDns::new();
    dns.set(AT, Kind::Mx, exchangers);
    dns.set("mail.example.org", Kind::A, addresses);
    let mut lines = holder_lines(&sample().mail_spec(AT).unwrap());
    verify(&dns, &mut lines);
    holder_of(&lines)
}

#[test]
fn before_the_move_no_line_changes_the_mail_that_runs_today() {
    let ws = before();
    assert_eq!(roles(&ws), [Role::Address, Role::Dkim, Role::Dkim]);
    let copied = crate::dns_records::zone_text(&ws.lines_to_have(AT));
    for early in [" MX ", "v=spf1", "v=DMARC1", "autodiscover", "autoconfig"] {
        assert!(!copied.contains(early), "{early} in {copied}");
    }
}

#[test]
fn the_look_says_who_has_the_mail() {
    let ours = "203.0.113.7";
    assert_eq!(looked(&[], &[]), Holder::Nobody);
    assert_eq!(looked(&["10 mail.example.org"], &[ours]), Holder::Us);
    assert_eq!(looked(&["5 mx.old.example"], &[ours]), Holder::Other("5 mx.old.example".to_string()));
    assert_eq!(looked(&["10 mail.example.org"], &["198.51.100.4"]), Holder::OtherAtOurName("198.51.100.4".to_string()));
    // the old company is asked first
    assert_eq!(looked(&["10 mail.example.org", "5 mx.old.example"], &[ours]), Holder::Other("10 mail.example.org, 5 mx.old.example".to_string()));
    assert_eq!(looked(&["10 mail.example.org", "5 mx.old.example"], &["198.51.100.4"]), Holder::OtherAtOurName("198.51.100.4".to_string()));
}

#[test]
fn the_address_of_a_name_that_the_old_server_has_moves_with_the_mail() {
    let mut ws = before();
    assert!(ws.note_holder(AT, Holder::OtherAtOurName("198.51.100.4".to_string())));
    assert_eq!(roles(&ws), [Role::Dkim, Role::Dkim]);
    all_there(&mut ws);
    assert_eq!(ws.move_stands(AT), MoveStand::Ready);
    ws.move_mail(AT).unwrap();
    assert!(roles(&ws).contains(&Role::Address));
}

#[test]
fn the_move_waits_for_all_that_the_mail_needs_and_then_for_a_press() {
    let mut ws = before();
    assert_eq!(ws.move_stands(AT), MoveStand::Waits(Wait::Lines));
    all_there(&mut ws);
    assert_eq!(ws.move_stands(AT), MoveStand::Waits(Wait::Look));
    // when DNS gives no answer, the move waits
    assert!(!ws.note_holder(AT, Holder::Unknown));
    assert_eq!(ws.move_mail(AT).unwrap_err().key, Wait::Look.key());
    assert_eq!(ws.domain(AT).unwrap().mail_move, MailMove::Ahead);
    assert!(!ws.note_holder(AT, Holder::Other("5 mx.old.example".to_string())));
    for person in &mut ws.people {
        person.mail.as_mut().unwrap().mailbox = Mailbox::No;
    }
    assert_eq!(ws.move_stands(AT), MoveStand::Waits(Wait::Mailbox));
    ws.people[0].mail.as_mut().unwrap().mailbox = Mailbox::Yes;
    assert_eq!(ws.without_mailbox_at(AT), ["ben@example.org"]);
    assert_eq!(ws.move_stands(AT), MoveStand::Ready);

    ws.move_mail(AT).unwrap();
    assert_eq!(ws.move_stands(AT), MoveStand::Moved);
    assert!(roles(&ws).contains(&Role::MailExchanger) && roles(&ws).contains(&Role::Spf));
    // what was read before the move stays read
    assert_eq!(ws.lines_to_have(AT)[0].state, State::Found);
}

#[test]
fn a_server_that_is_not_set_up_gets_no_mail() {
    let mut ws = before();
    all_there(&mut ws);
    let _changed = ws.note_holder(AT, Holder::Nobody);
    ws.servers[0].install = Default::default();
    assert_eq!(ws.move_stands(AT), MoveStand::Waits(Wait::Server));
}

#[test]
fn mail_that_comes_here_already_has_nothing_left_to_move() {
    let mut ws = before();
    assert!(ws.note_holder(AT, Holder::Us));
    assert_eq!(ws.move_stands(AT), MoveStand::Moved);
}

#[test]
fn another_mail_server_begins_before_the_move() {
    let mut ws = sample();
    let id = ws.servers[0].id.clone();
    assert!(ws.remove_server(&id));
    let entry = ws.domain(AT).unwrap();
    assert_eq!((entry.mail_move, &entry.holder), (MailMove::Ahead, &Holder::Unknown));
}

#[test]
fn the_page_of_the_provider_is_not_used_while_somebody_else_has_the_mail() {
    let mut ws = before();
    let groups = |ws: &Workspace| template_groups(ws.domain(AT).unwrap());
    assert!(groups(&ws).is_err());
    let _lines = ws.note_holder(AT, Holder::Other("5 mx.old.example".to_string()));
    assert!(groups(&ws).is_err());
    let _lines = ws.note_holder(AT, Holder::Nobody);
    assert_eq!(groups(&ws).unwrap(), Some("server,dkim"));
    let _lines = ws.note_holder(AT, Holder::Us);
    assert_eq!(groups(&ws).unwrap(), None);
}
