use super::*;

/// Finding 20 of the usability review: a typing error in a server or a domain can be corrected.
#[test]
fn a_server_is_changed_and_another_address_needs_its_key_confirmed_again() {
    let limits = Limits::default();
    let mut ws = sample();
    let id = ws.servers[0].id.clone();
    ws.servers[0].programs.clear();
    ws.servers[0].host_key = Some("SHA256:known".to_string());
    let known = Known { server: azlin_orders::ServerId([5; 32]), last: azlin_orders::Number::new(7), changed: azlin_orders::Number::NONE };
    let orders = TakesOrders::Yes { known, lock: Lock::Down { at: 1_800_000_000 }, opens: crate::server_orders::accounts::Opens::OnlyOrders };
    ws.servers[0].orders = orders;
    let kept: Workspace = serde_json::from_str(&serde_json::to_string(&ws).expect("text")).expect("a workspace");
    assert_eq!(kept.servers[0].orders, orders, "it is there after a restart");
    let (host, port, user) = (ws.servers[0].host.clone(), ws.servers[0].port, ws.servers[0].user.clone());
    assert_eq!(ws.change_server(&id, " Mail ", &host, port, &user, &limits), Ok(false));
    assert_eq!((ws.servers[0].name.as_str(), ws.servers[0].host_key.is_some(), ws.servers[0].orders), ("Mail", true, orders), "only the name changed");
    assert_eq!(ws.change_server(&id, "", "Mail2.Example.net", 2222, &user, &limits), Ok(true));
    let server = &ws.servers[0];
    assert_eq!((server.name.as_str(), server.host.as_str(), server.port, server.host_key.is_none(), server.checks.len()), ("mail2.example.net", "mail2.example.net", 2222, true, 0));
    assert_eq!(server.orders, TakesOrders::NotYet, "another machine");
    assert!(ws.change_server(&id, "", "not a host", 22, &user, &limits).is_err());
    assert_eq!(ws.change_server("srv-none", "", "a.example.net", 22, &user, &limits).map_err(|w| w.key), Err("azworkspace-model-unknown".to_string()));
}

#[test]
fn a_server_with_azproxy_keeps_its_address() {
    let limits = Limits::default();
    let mut ws = crate::networks_sample::sample_with_networks();
    let server = ws.servers.iter().find(|s| !s.programs.is_empty()).cloned().expect("a server with a program");
    assert_eq!(ws.change_server(&server.id, "Edge", &server.host, server.port, &server.user, &limits), Ok(false));
    assert_eq!(ws.change_server(&server.id, "Edge", "203.0.113.99", server.port, &server.user, &limits).map_err(|w| w.key), Err("azworkspace-model-server-programs".to_string()));
}

#[test]
fn a_domain_leaves_the_list_also_when_people_have_an_address_there() {
    let mut ws = sample();
    let name = ws.domains[0].name.clone();
    assert_eq!(ws.remove_domain(&name.to_uppercase()), Ok(()));
    assert!(ws.domain(&name).is_none());
    assert_eq!(ws.remove_domain(&name).map_err(|w| w.key), Err("azworkspace-model-unknown".to_string()));
}

/// A mail server moved: the lines of its domains named the old address, a look found them in DNS and all was green, and the mail went on to
/// the old machine.
#[test]
fn the_lines_of_a_domain_follow_the_address_of_its_mail_server() {
    let limits = Limits::default();
    let mut ws = sample();
    let domain = ws.domains.iter().find(|d| d.mail_server.is_some()).cloned().expect("a domain with mail");
    let id = domain.mail_server.clone().expect("its server");
    let server = ws.server(&id).cloned().expect("the server");
    let old = server.ipv4.clone().expect("its address");
    let names = |ws: &Workspace, address: &str| ws.domains.iter().filter(|d| d.name == domain.name).any(|d| d.records.iter().any(|r| r.value == address));
    assert!(ws.plan_mail_records(&domain.name, &id).is_ok() && names(&ws, &old), "the line with the address is planned");
    ws.server_mut(&id).expect("the server").programs.clear();
    assert_eq!(ws.change_server(&id, &server.name, "203.0.113.99", server.port, &server.user, &limits), Ok(true));
    assert!(!names(&ws, &old), "no look can find the old address and call it right");
    ws.server_mut(&id).expect("the server").ipv4 = Some("203.0.113.99".to_string());
    ws.plan_lines_of(&id);
    assert!(names(&ws, "203.0.113.99"));
}

#[test]
fn the_spf_line_that_is_copied_and_written_is_made_anew_of_each_look() {
    use crate::{dns::{Kind, StaticDns}, dns_records::Role, zone_net::{check_zone, CheckSource}, zone_net_tests::{addr, entry, StaticNet}};
    let mut ws = sample();
    let name = ws.domains[0].name.clone();
    assert!(ws.set_spf_include(&name, Some("mailgun.org")));
    let look = |ws: &mut Workspace, there: &str| {
        let mut dns = StaticDns::new();
        dns.set(&name, Kind::Ns, &["ns.example.net"]);
        dns.set(&name, Kind::Txt, &[there]);
        let mut net = StaticNet::new();
        net.delegation = Ok(vec![entry("ns.example.net", "192.0.2.1:53")]);
        net.servers.insert(addr("192.0.2.1:53"), dns);
        // what is looked for is the line as it is copied, as the window does it after writing
        let records = check_zone(&net, &name, &ws.lines_to_have(&name), &CheckSource::ZoneServers).records;
        ws.note_lines(&name, records, 7);
        ws.lines_to_have(&name).into_iter().find(|r| r.role == Role::Spf).map(|r| r.value).expect("a line")
    };
    assert_eq!(look(&mut ws, "v=spf1 include:_spf.google.com ~all"), "v=spf1 include:_spf.google.com include:mailgun.org ~all");
    // the person takes that sender out: it is not wanted any more
    assert_eq!(look(&mut ws, "v=spf1 mx ~all"), "v=spf1 mx include:mailgun.org ~all");
    let planned = |ws: &Workspace| ws.domains[0].records.iter().find(|r| r.role == Role::Spf).map(|r| r.value.clone());
    assert_eq!(planned(&ws).as_deref(), Some("v=spf1 mx include:mailgun.org ~all"), "the plan never takes in what was found");
}

#[test]
fn the_history_of_a_server_has_the_newest_first_and_ends_at_its_limit() {
    let mut ws = sample();
    let id = ws.servers[0].id.clone();
    for at in 0..HISTORY_MAX as u64 + 5 {
        ws.note_done(&id, at, Went::Well, Words::new("azworkspace-check-ready"));
    }
    ws.note_done("srv-gone", 1, Went::Wrong, Words::new("azworkspace-check-ready"));
    let history = &ws.servers[0].history;
    assert_eq!((history.len(), history[0].at), (HISTORY_MAX, HISTORY_MAX as u64 + 4));
    let kept: Workspace = serde_json::from_str(&serde_json::to_string(&ws).expect("text")).expect("a workspace");
    assert_eq!(&kept.servers[0].history, history, "it is there after a restart");
}

/// The mail went to our server before anybody had a mailbox there.
#[test]
fn the_mail_of_a_domain_is_moved_when_everybody_there_has_a_mailbox() {
    use crate::dns_records::Role as Of;
    let mut ws = sample();
    let name = ws.domains[0].name.clone();
    let set = |ws: &mut Workspace, state: State| ws.domains[0].records.iter_mut().filter(|r| r.role == Of::MailExchanger).for_each(|r| r.state = state.clone());
    set(&mut ws, State::Wrong("1 aspmx.l.google.com".to_string()));
    ws.domains[0].mail_move = MailMove::NotYet;
    assert!(ws.domains[0].mail_waits_at().is_some() && !ws.lines_to_have(&name).iter().any(|line| line.role == Of::MailExchanger));
    ws.people.iter_mut().filter_map(|person| person.mail.as_mut()).for_each(|mail| mail.mailbox = Mailbox::No);
    assert_eq!((ws.may_move_mail(&name), ws.move_mail(&name).map_err(|words| words.key)), (MayMove::NoMailbox, Err("azworkspace-move-no-mailbox".to_string())));
    let addresses: Vec<String> = ws.people.iter().filter_map(Person::address).filter(|address| address.ends_with(&format!("@{name}"))).collect();
    ws.people.iter_mut().filter_map(|person| person.mail.as_mut()).find(|mail| mail.is_at(&name)).expect("an address").mailbox = Mailbox::Yes;
    assert!(addresses.len() > 1 && matches!(ws.may_move_mail(&name), MayMove::Without(left) if left.len() == addresses.len() - 1));
    assert!(ws.move_mail(&name).is_err() && ws.domains[0].mail_waits_at().is_some(), "one of them would lose mail");
    ws.people.iter_mut().filter_map(|person| person.mail.as_mut()).for_each(|mail| mail.mailbox = Mailbox::Yes);
    assert_eq!(ws.move_mail(&name), Ok(()));
    assert!(ws.domains[0].mail_waits_at().is_none() && ws.lines_to_have(&name).iter().any(|line| line.role == Of::MailExchanger));
    // a domain whose mail arrived here once: another mail exchanger is a fault from then on
    ws.domains[0].mail_move = MailMove::NotYet;
    set(&mut ws, State::Found);
    let looked: Vec<Expected> = ws.domains[0].records.iter().cloned().map(|line| Expected { state: State::Found, ..line }).collect();
    ws.note_lines(&name, looked, 9);
    set(&mut ws, State::Wrong("5 mx.somebody.example".to_string()));
    assert!(ws.domains[0].mail_waits_at().is_none());
}
