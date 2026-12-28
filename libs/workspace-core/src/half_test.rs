use super::*;
use crate::{
    admin_model::{NewServer, Role},
    ssh_keys::KeyRef,
    stalwart_plan::{StepId, StepState},
    words::Words,
};

const AT: &str = "example.org";

/// What a person can add, in any order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Added {
    Address,
    Domain,
    Server,
}

fn key() -> KeyRef {
    KeyRef { label: "work".to_string(), path: String::new(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: true }
}

fn add(ws: &mut Workspace, what: Added) {
    let limits = Limits::default();
    match what {
        Added::Address => {
            ws.add_person_with_mail("Anna", "anna", MailDomain::NotChosen, Role::Owner, &limits).unwrap();
        }
        Added::Domain => {
            ws.add_domain(AT, &limits).unwrap();
        }
        Added::Server => {
            ws.add_server(NewServer { name: "Mail".to_string(), host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] }, &limits).unwrap();
        }
    }
    let _changed = ws.settle(&limits); // drop: the second call below says whether something was left
    assert!(!ws.settle(&limits), "a second call finds nothing to do");
}

fn person(ws: &Workspace) -> Thing {
    Thing::Address(ws.people[0].id.clone())
}

fn mail(ws: &mut Workspace) -> &mut PersonMail {
    ws.people[0].mail.as_mut().unwrap()
}

/// The presses that come to `ws` one after the other, each done as the program does it, until nothing is open.
fn press_all(ws: &mut Workspace) -> Vec<What> {
    let mut done = Vec::new();
    while let Some(point) = ws.open_points().into_iter().next() {
        assert!(done.len() < 10, "it has an end: {done:?}");
        done.push(point.what.clone());
        match point.what {
            What::Do(Press::GiveKey(_)) => ws.servers[0].key = Some(key()),
            What::Do(Press::ConfirmServer(_)) => (ws.servers[0].host_key, ws.servers[0].ipv4) = (Some("SHA256:x".to_string()), Some("203.0.113.7".to_string())),
            What::Do(Press::SetUpMail(id)) => {
                StepId::ALL.iter().for_each(|step| ws.servers[0].install.set(*step, StepStatus::Done(StepState::Changed)));
                ws.plan_lines_of(&id);
                ws.domains[0].records.iter_mut().for_each(|record| record.state = State::Missing);
            }
            What::Do(Press::AddRecords(_)) => ws.domains[0].records.iter_mut().for_each(|record| record.state = State::Found),
            What::Do(Press::MakeMailbox(_)) => {
                mail(ws).mailbox = Mailbox::Yes;
                assert!(!ws.note_holder(AT, crate::mail_move::Holder::Nobody), "the lines stay as they are");
            }
            What::Do(Press::MoveMail(domain)) => {
                ws.move_mail(&domain).unwrap();
                ws.domains[0].records.iter_mut().for_each(|record| record.state = State::Missing);
            }
            other => panic!("nobody has to do this: {other:?}"),
        }
    }
    done
}

#[test]
fn whatever_is_added_first_the_same_presses_are_left_and_all_is_ready_at_the_end() {
    use Added::{Address, Domain, Server};
    let mut ends = Vec::new();
    for order in [[Address, Domain, Server], [Address, Server, Domain], [Domain, Address, Server], [Domain, Server, Address], [Server, Address, Domain], [Server, Domain, Address]] {
        let mut ws = Workspace::default();
        order.into_iter().for_each(|what| add(&mut ws, what));
        assert_eq!(ws.people[0].address().as_deref(), Some("anna@example.org"), "{order:?}");
        ends.push(press_all(&mut ws));
        assert!(ws.things().iter().all(|thing| ws.stand(thing) == Some(Stand::Ready)), "{order:?}");
    }
    assert_eq!(ends[0].len(), 7, "the lines come twice: ahead, and with the move");
    // the number of an entry says when it was added
    let presses: Vec<String> = ends.iter().map(|end| format!("{end:?}").replace(|c: char| c.is_ascii_digit(), "")).collect();
    assert!(presses.iter().all(|one| *one == presses[0]), "{presses:?}");
}

#[test]
fn each_link_of_the_chain_waits_for_the_next_and_only_the_last_one_is_to_do() {
    let mut ws = Workspace::default();
    add(&mut ws, Added::Address);
    assert_eq!(ws.stand(&person(&ws)), Some(Stand::Needs(Need::Domain)));
    assert_eq!(ws.open_points(), [Point { what: What::Get(Need::Domain), whom: vec![person(&ws)] }]);
    add(&mut ws, Added::Domain);
    let domain = Thing::Domain(AT.to_string());
    assert_eq!(ws.stand(&person(&ws)), Some(Stand::Behind(domain.clone())));
    assert_eq!(ws.open_points(), [Point { what: What::Get(Need::MailServer), whom: vec![domain.clone(), person(&ws)] }]);
    add(&mut ws, Added::Server);
    let server = Thing::Server(ws.servers[0].id.clone());
    assert_eq!((ws.stand(&person(&ws)), ws.stand(&domain)), (Some(Stand::Behind(server.clone())), Some(Stand::Behind(server.clone()))));
    let id = ws.servers[0].id.clone();
    assert_eq!(ws.open_points(), [Point { what: What::Do(Press::GiveKey(id.clone())), whom: vec![server.clone(), domain, person(&ws)] }]);
    assert_eq!(Press::GiveKey(id).thing(), server);
}

/// A server waits for a domain, and a domain for a server: never both in one workspace.
#[test]
fn a_mail_server_waits_for_a_domain_only_while_there_is_none() {
    let mut ws = Workspace::default();
    add(&mut ws, Added::Server);
    (ws.servers[0].key, ws.servers[0].host_key) = (Some(key()), Some("SHA256:x".to_string()));
    let server = Thing::Server(ws.servers[0].id.clone());
    assert_eq!(ws.stand(&server), Some(Stand::Needs(Need::Domain)));
    add(&mut ws, Added::Domain);
    assert_eq!(ws.stand(&server), Some(Stand::Asks(Press::SetUpMail(ws.servers[0].id.clone()))));
    assert_eq!(ws.stand(&Thing::Domain(AT.to_string())), Some(Stand::Unused), "nobody wants an address there yet");
}

/// Records for mail come to a domain with its first address, or when a person says so: a domain that is there for a website gets none.
#[test]
fn a_domain_without_addresses_gets_no_mail_records() {
    let limits = Limits::default();
    let mut ws = Workspace::default();
    add(&mut ws, Added::Server);
    add(&mut ws, Added::Domain);
    assert!(ws.domains[0].mail_server.is_none() && ws.domains[0].records.is_empty());
    let server = ws.servers[0].id.clone();
    (ws.servers[0].key, ws.servers[0].host_key) = (Some(key()), Some("SHA256:x".to_string()));
    assert_eq!(ws.domain_to_set_up(&server).map(|domain| domain.name.as_str()), Some(AT));
    // of two domains without an address a person says which one the server is for
    ws.add_domain("example.net", &limits).unwrap();
    assert!(!ws.settle(&limits));
    assert_eq!(ws.stand(&Thing::Server(server.clone())), Some(Stand::Needs(Need::WhichDomain)));
    ws.plan_mail_records("example.net", &server).unwrap();
    assert_eq!(ws.stand(&Thing::Server(server.clone())), Some(Stand::Asks(Press::SetUpMail(server.clone()))));
    assert_eq!(ws.stand(&Thing::Domain("example.net".to_string())), Some(Stand::Behind(Thing::Server(server.clone()))));
    // the first address brings the records to its domain
    ws.add_person_with_mail("Anna", "anna", AT, Role::Owner, &limits).unwrap();
    assert!(ws.settle(&limits));
    assert_eq!(ws.domains[0].mail_server, Some(server));
}

#[test]
fn what_is_taken_away_again_is_waited_for_and_nothing_of_the_address_is_lost() {
    let limits = Limits::default();
    let mut ws = crate::admin_model::sample();
    let addresses: Vec<Option<String>> = ws.people.iter().map(Person::address).collect();
    ws.remove_domain(AT).unwrap();
    let _changed = ws.settle(&limits); // drop: what matters is what is there afterwards
    assert_eq!(ws.people.iter().map(Person::address).collect::<Vec<_>>(), addresses);
    assert_eq!(ws.stand(&person(&ws)), Some(Stand::Needs(Need::ThisDomain(AT.to_string()))));
    // another domain does not take the place of the one that is named
    ws.add_domain("example.net", &limits).unwrap();
    let _changed = ws.settle(&limits); // drop: as above
    assert_eq!(ws.stand(&person(&ws)), Some(Stand::Needs(Need::ThisDomain(AT.to_string()))));
    ws.add_domain(AT, &limits).unwrap();
    assert!(ws.settle(&limits), "the domain gets the mail server that is there");
    assert_eq!(ws.stand(&person(&ws)), Some(Stand::Ready), "its mailbox was made before");
    // the server goes: its mailboxes and what the domain said of it go with it
    let server = ws.servers[0].id.clone();
    assert!(ws.remove_server(&server));
    assert_eq!(mail(&mut ws).mailbox, Mailbox::No);
    assert!(ws.domains.iter().all(|domain| domain.mail_server.is_none() && domain.records.is_empty() && domain.dkim.is_empty()));
    assert_eq!(ws.stand(&person(&ws)), Some(Stand::Behind(Thing::Domain(AT.to_string()))));
    assert_eq!(ws.stand(&Thing::Domain(AT.to_string())), Some(Stand::Needs(Need::MailServer)));
    assert_eq!(ws.stand(&Thing::Domain("example.net".to_string())), Some(Stand::Unused));
}

#[test]
fn of_several_domains_a_person_picks_one_and_the_same_first_part_is_no_clash_before() {
    let limits = Limits::default();
    let mut ws = Workspace::default();
    add(&mut ws, Added::Address);
    ws.add_person_with_mail("Other Anna", "ANNA", MailDomain::NotChosen, Role::Member, &limits).unwrap();
    let two = ws.clone();
    // one domain: the first of the two gets it, the other one waits for a person
    add(&mut ws, Added::Domain);
    assert_eq!(ws.people.iter().map(Person::address).collect::<Vec<_>>(), [Some("anna@example.org".to_string()), None]);
    assert_eq!(ws.stand(&Thing::Address(ws.people[1].id.clone())), Some(Stand::Needs(Need::WhichDomain)));
    // two at once: nobody is guessed for
    let mut ws = two;
    for name in ["example.org", "example.net"] {
        ws.add_domain(name, &limits).unwrap();
    }
    assert!(!ws.settle(&limits));
    assert_eq!(ws.open_points().iter().map(|point| (point.what.clone(), point.whom.len())).collect::<Vec<_>>(), [(What::Get(Need::WhichDomain), 2)]);
}

#[test]
fn a_named_domain_and_any_domain_are_one_thing_to_do() {
    let limits = Limits::default();
    let mut ws = Workspace::default();
    add(&mut ws, Added::Address);
    ws.add_person_with_mail("Ben", "ben", "example.net", Role::Member, &limits).unwrap();
    let points = ws.open_points();
    assert_eq!((points.len(), &points[0].what, points[0].whom.len()), (1, &What::Get(Need::ThisDomain("example.net".to_string())), 2));
}

#[test]
fn what_failed_is_to_do_again_and_what_runs_is_not() {
    let mut ws = crate::admin_model::sample();
    let id = ws.servers[0].id.clone();
    ws.servers[0].install.set(StepId::Verify, StepStatus::Failed(Words::new("azworkspace-check-no-answer")));
    let server = Thing::Server(id.clone());
    assert_eq!(ws.stand(&server), Some(Stand::Failed(Press::SetUpMail(id.clone()))));
    assert_eq!(ws.open_points()[0].what, What::Again(Press::SetUpMail(id)));
    ws.servers[0].install.set(StepId::Verify, StepStatus::Running);
    assert_eq!((ws.stand(&server), ws.open_points().len()), (Some(Stand::Settling), 0));
}

#[test]
fn records_that_nobody_could_read_are_no_press() {
    let mut ws = crate::admin_model::sample();
    let domain = Thing::Domain(AT.to_string());
    assert_eq!(ws.stand(&domain), Some(Stand::Ready));
    ws.domains[0].records[0].state = State::CouldNotAsk;
    assert_eq!(ws.stand(&domain), Some(Stand::Settling));
    ws.domains[0].records[1].state = State::Missing;
    assert_eq!(ws.stand(&domain), Some(Stand::Asks(Press::AddRecords(AT.to_string()))));
}

#[test]
fn a_website_waits_for_a_domain_then_for_a_server() {
    let limits = Limits::default();
    let mut ws = Workspace::default();
    ws.pages.list.push(Page::named("pag-1", "Shop", PageMode::Proxy));
    let website = Thing::Website("pag-1".to_string());
    assert_eq!(ws.stand(&website), Some(Stand::Needs(Need::Domain)));
    ws.add_domain(AT, &limits).unwrap();
    assert_eq!(ws.stand(&website), Some(Stand::Asks(Press::SetAddress("pag-1".to_string()))));
    ws.pages.list[0].address = "www.example.org".to_string();
    assert_eq!(ws.stand(&website), Some(Stand::Needs(Need::WebServer)));
    // a website is no mail: the domain needs nothing for it
    assert_eq!(ws.stand(&Thing::Domain(AT.to_string())), Some(Stand::Ready));
}

/// The list goes in the order in which one sets things up, and no two different things have one place.
#[test]
fn every_thing_to_do_has_its_own_place() {
    let id = || "x".to_string();
    let all = [
        What::Get(Need::Domain),
        What::Get(Need::ThisDomain(id())),
        What::Get(Need::WhichDomain),
        What::Get(Need::MailServer),
        What::Get(Need::WebServer),
        What::Do(Press::GiveKey(id())),
        What::Do(Press::ConfirmServer(id())),
        What::Do(Press::SetUpMail(id())),
        What::Do(Press::PutProgram(id(), Program::Azci)),
        What::Do(Press::AddRecords(id())),
        What::Do(Press::MakeMailbox(id())),
        What::Do(Press::MoveMail(id())),
        What::Do(Press::SetAddress(id())),
        What::Do(Press::PickServer(id())),
        What::Do(Press::Publish(id())),
        What::Do(Press::SetLink(id())),
    ];
    assert!(all.windows(2).all(|two| two[0].place() < two[1].place()));
}

#[test]
fn an_address_without_a_domain_comes_back_from_the_file_as_it_was() {
    let mut ws = Workspace::default();
    add(&mut ws, Added::Address);
    let text = serde_json::to_string(&ws).unwrap();
    assert!(text.contains("\"domain\":null"), "{text}");
    assert_eq!(serde_json::from_str::<Workspace>(&text).unwrap(), ws);
    assert_eq!(MailDomain::typed(" anna@Example.org "), ("anna", MailDomain::Of("Example.org".to_string())));
    assert_eq!((MailDomain::typed("anna"), MailDomain::typed("anna@")), (("anna", MailDomain::NotChosen), ("anna", MailDomain::NotChosen)));
}

/// A folder waits once, with what was said last, and it is saved with the workspace.
#[test]
fn a_sent_folder_waits_once_and_is_saved() {
    let mut ws = Workspace::default();
    let shop = |first| SentFolder { path: "/home/anna/Garden shop".to_string(), first };
    ws.keep_sent(shop(FirstTo::Everybody)).unwrap();
    ws.keep_sent(shop(FirstTo::AFew)).unwrap();
    assert_eq!(ws.sent, [shop(FirstTo::AFew)]);
    assert!(!ws.has_nothing());
    let back: Workspace = serde_json::from_str(&serde_json::to_string(&ws).unwrap()).unwrap();
    assert_eq!(back.sent, ws.sent);
    assert_eq!((ws.take_sent("/home/anna/Garden shop"), ws.take_sent("/home/anna/Garden shop")), (Some(shop(FirstTo::AFew)), None));
    for at in 0..MOST_SENT {
        ws.keep_sent(SentFolder { path: format!("/{at}"), first: FirstTo::Everybody }).unwrap();
    }
    assert!(ws.keep_sent(shop(FirstTo::Everybody)).is_err() && ws.sent.len() == MOST_SENT);
}
