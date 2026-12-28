use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::{sample, NewServer, Role, Workspace},
    limits::Limits,
    wants::{Want, Wants},
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_actions::reduce as press,
};

fn window_on(workspace: Workspace) -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None)
}

/// A new workspace of its maker, with one address and nothing else.
fn with_an_address() -> (Ws, Thing) {
    let mut workspace = Workspace { wants: Wants::of(&[Want::Companies]), ..Workspace::default() };
    workspace.add_person_with_mail("Anna Meyer", "anna", MailDomain::NotChosen, Role::Owner, &Limits::default()).expect("an address without a domain");
    let ws = window_on(workspace);
    let anna = Thing::Address(ws.workspace.people[0].id.clone());
    (ws, anna)
}

fn manager(ws: Ws) -> Manager {
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), AzlinConfig::parse("{}").0.updates);
    m.ws = ws;
    m
}

fn titles(ws: &Ws) -> Vec<(String, String)> {
    open(ws).into_iter().map(|row| (row.title, row.about)).collect()
}

fn mailboxes(ws: &mut Ws) {
    show(ws, &Thing::Address(String::new()));
}

/// The owner's case: the address first, then the domain from its row, then the server from its row, and each time back at the address.
#[test]
fn an_address_leads_to_its_domain_and_then_to_its_server_and_back() {
    let _english = crate::l10n::in_english();
    let (mut ws, anna) = with_an_address();
    mailboxes(&mut ws);
    let at_the_list = (ws.section, ws.tab);
    assert_eq!(titles(&ws), [("Add domain".to_string(), "For Anna Meyer".to_string())]);

    press(&mut ws, Act::Half(HalfAct::Get { need: Need::Domain, whom: vec![anna.clone()] }));
    assert_eq!(ws.section, Section::Domains);
    assert!(ws.errand.is_some());
    ws.drafts.domain = "example.org".to_string();
    let effects = press(&mut ws, Act::AddDomain);
    assert!(effects.contains(&Effect::Save));
    assert_eq!((ws.section, ws.tab), at_the_list, "back at the address");
    assert_eq!(ws.workspace.people[0].address().as_deref(), Some("anna@example.org"));
    assert!(ws.errand.is_none());

    // the need of the domain is what the address needs
    assert_eq!(titles(&ws), [("Add mail server".to_string(), "For example.org, anna@example.org".to_string())]);
    press(&mut ws, Act::Half(HalfAct::Get { need: Need::MailServer, whom: vec![anna] }));
    assert_eq!((ws.flows.shown(), ws.vm.role, ws.vm.asks_role), (Some(Flow::Server), azworkspace_core::vm::lights::Role::Mail, crate::ws_vm_picker::AsksRole::No));
    assert!(titles(&ws).is_empty(), "the card of the flow goes on with it");
    let mail = server(&mut ws);
    assert_eq!(arrived(&mut ws, &Supply::Server(mail), &mut Vec::new()), Led::Back);
    assert_eq!((ws.section, ws.tab, ws.flows.shown()), (at_the_list.0, at_the_list.1, None));
}

/// A mail server in the list; its id.
fn server(ws: &mut Ws) -> Id {
    let new = NewServer { name: "Mail".to_string(), host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Mail] };
    let id = ws.workspace.add_server(new, &Limits::default()).expect("a server").id;
    for server in &mut ws.workspace.servers {
        server.ipv4 = Some(server.host.clone());
    }
    id
}

/// A domain that nobody has an address at gets the records for mail only when somebody says so.
#[test]
fn a_domain_is_used_for_mail_when_somebody_says_so() {
    let mut ws = window_on(Workspace::default());
    ws.workspace.add_domain("example.org", &Limits::default()).expect("a domain");
    let domain = Thing::Domain("example.org".to_string());
    let mail = server(&mut ws);
    assert!(ws.take_save().is_some());
    assert!(ws.workspace.lines_to_have("example.org").is_empty());
    let effects = press(&mut ws, Act::Half(HalfAct::MailAt("example.org".to_string())));
    assert!(effects.contains(&Effect::Save) && !ws.workspace.lines_to_have("example.org").is_empty());
    // the same from the other end: the domain asked for the server
    ws.workspace.domains[0].records.clear();
    ws.errand = Some(Errand { need: Need::MailServer, whom: vec![domain], back: (Section::Domains, 1) });
    assert_eq!(arrived(&mut ws, &Supply::Server(mail.clone()), &mut Vec::new()), Led::Back);
    assert!(!ws.workspace.lines_to_have("example.org").is_empty());
    assert_eq!(arrived(&mut ws, &Supply::Server(mail), &mut Vec::new()), Led::Nowhere);
}

#[test]
fn the_way_can_be_left_and_another_page_ends_it() {
    let (mut ws, anna) = with_an_address();
    mailboxes(&mut ws);
    let before = (ws.section, ws.tab);
    let go = Act::Half(HalfAct::Get { need: Need::ThisDomain("example.net".to_string()), whom: vec![anna] });
    press(&mut ws, go.clone());
    assert_eq!(ws.drafts.domain, "example.net", "the name that was typed with the address stands in the field");
    press(&mut ws, Act::Half(HalfAct::Back));
    assert_eq!((ws.section, ws.tab, ws.errand.is_none()), (before.0, before.1, true));
    press(&mut ws, go);
    press(&mut ws, Act::Open(Section::Pages));
    assert!(ws.errand.is_none());
    // a domain that is added later for itself leads nowhere
    ws.open_section(Section::Domains);
    ws.drafts.domain = "example.org".to_string();
    press(&mut ws, Act::AddDomain);
    assert_eq!(ws.section, Section::Domains);
}

#[test]
fn a_whole_address_says_its_domain_and_one_without_waits_for_it() {
    let mut ws = window_on(Workspace::default());
    ws.drafts.person_local = "ben@example.net".to_string();
    let effects = press(&mut ws, Act::AddPerson);
    assert!(effects.contains(&Effect::Save) && ws.notice.is_none());
    ws.drafts.person_local = "carl".to_string();
    press(&mut ws, Act::AddPerson);
    let stands: Vec<Option<Stand>> = ws.workspace.people.iter().map(|person| ws.workspace.stand(&Thing::Address(person.id.clone()))).collect();
    assert_eq!(stands, [Some(Stand::Needs(Need::ThisDomain("example.net".to_string()))), Some(Stand::Needs(Need::Domain))]);
}

#[test]
fn of_several_domains_one_is_picked_at_the_address() {
    let (mut ws, anna) = with_an_address();
    for name in ["example.org", "example.net"] {
        ws.workspace.add_domain(name, &Limits::default()).expect("a domain");
    }
    let Thing::Address(id) = &anna else { panic!("an address") };
    let row = address_row(&ws, &RefAny::new(0u8), &ws.workspace.people[0]).expect("a row");
    assert!(has_id(&row, &format!("workspace-person-{id}-domain-1")));
    press(&mut ws, Act::Half(HalfAct::Choose { person: id.clone(), domain: "example.net".to_string() }));
    assert_eq!(ws.workspace.people[0].address().as_deref(), Some("anna@example.net"));
}

/// Each open thing stands on the Overview once, and what is begun is not offered a second time.
#[test]
fn the_overview_says_each_thing_once() {
    let _english = crate::l10n::in_english();
    let (ws, _) = with_an_address();
    let app = RefAny::new(manager(ws));
    let mut shared = app.clone();
    let m = shared.downcast_ref::<Manager>().expect("the window");
    let page = crate::ws_overview::page(&m, &app, &m.ws.lines());
    assert!(has_id(&page, "workspace-next"));
    assert!(!has_id(&page, "workspace-guide-email"), "the address was the beginning of it");
    assert!(!has_id(&page, "workspace-overview-status"), "nothing is fine as long as something is open");
    assert!(has_id(&page, "workspace-guide-website"));
}

#[test]
fn a_workspace_in_which_all_is_done_has_no_open_points() {
    let ws = window_on(sample());
    assert!(titles(&ws).is_empty(), "{:?}", titles(&ws));
}

/// Many of one kind are one row, and it leads to their list.
#[test]
fn several_things_of_one_kind_are_one_row() {
    let _english = crate::l10n::in_english();
    let mut workspace = sample();
    for person in &mut workspace.people {
        if let Some(mail) = &mut person.mail {
            mail.mailbox = azworkspace_core::admin_model::Mailbox::No;
        }
    }
    let ws = window_on(workspace);
    let rows = open(&ws);
    assert_eq!(rows.iter().filter(|row| row.title == "Create mailbox").count(), 1);
    let row = rows.into_iter().find(|row| row.title == "Create mailbox").expect("the row");
    assert_eq!(row.act, list_of(&ws, &Thing::Address(String::new())));
}

/// The save is the one place where things find each other: whatever added them.
#[test]
fn a_save_puts_the_domain_and_the_server_together() {
    let (mut ws, _) = with_an_address();
    let limits = Limits::default();
    ws.workspace.add_domain("example.org", &limits).expect("a domain");
    server(&mut ws);
    assert!(ws.take_save().is_some());
    assert_eq!(ws.workspace.people[0].address().as_deref(), Some("anna@example.org"));
    assert_eq!(ws.workspace.domains[0].mail_server, Some(ws.workspace.servers[0].id.clone()));
}

/// Every kind of need and of press has words.
#[test]
fn every_need_and_press_has_its_words() {
    let _english = crate::l10n::in_english();
    let id = || "x".to_string();
    let presses = [
        Press::GiveKey(id()),
        Press::ConfirmServer(id()),
        Press::SetUpMail(id()),
        Press::PutProgram(id(), Program::Azproxy),
        Press::PutProgram(id(), Program::Azci),
        Press::AddRecords(id()),
        Press::MakeMailbox(id()),
        Press::MoveMail(id()),
        Press::SetAddress(id()),
        Press::PickServer(id()),
        Press::Publish(id()),
        Press::SetLink(id()),
    ];
    assert!(presses.iter().all(|press| t(label(press)) != label(press)));
    for need in [Need::Domain, Need::ThisDomain(id()), Need::WhichDomain, Need::MailServer, Need::WebServer] {
        assert!(!needs(&need).starts_with("azworkspace-"));
    }
}
