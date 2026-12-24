use azworkspace_core::{
    admin_model::{sample, Onboarding, Stage, Workspace},
    ssh_keys::KeyRef,
};

use super::*;
use crate::{
    ws::Sheet,
    ws_actions::{reduce, Effect},
    ws_flow::FlowAct,
    ws_guide::Step,
};

/// The window with the flow on `page`, in the sample company, whose server is confirmed and has the mail program.
fn at(page: Page) -> Manager {
    let updates = azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates;
    let mut m = Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), updates);
    let mut workspace = sample();
    workspace.onboarding.stage = Stage::At(page);
    workspace.onboarding.server = workspace.servers.first().map(|server| server.id.clone());
    m.ws = with(workspace);
    m.ws.flows.open(Flow::Email);
    m
}

fn with(workspace: Workspace) -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None)
}

fn act_of(main: &Main) -> Option<&Act> {
    match main {
        Main::Go { press: Press::Act(act), .. } => Some(act),
        Main::Go { press: Press::Apps(_), .. } | Main::Held { .. } => None,
    }
}

fn jobs(effects: &[Effect]) -> usize {
    effects.iter().filter(|effect| matches!(effect, Effect::Job(_))).count()
}

#[test]
fn every_page_has_a_name_in_both_languages_and_no_two_have_the_same() {
    use azul_appkit::l10n::set_locale;
    let _words = crate::l10n::in_english();
    for language in ["en-US", "de-DE"] {
        let _language = set_locale(language);
        let names: std::collections::BTreeSet<String> = Page::ALL.iter().map(|page| t(name(*page))).collect();
        assert_eq!(names.len(), Page::ALL.len(), "{language}: {names:?}");
        assert!(names.iter().all(|name| !name.starts_with("azworkspace-")), "{language}: {names:?}");
    }
    let _language = set_locale("en-US");
}

#[test]
fn the_wish_opens_the_flow_with_the_domain_that_has_no_mail_and_a_restart_goes_on_with_it() {
    let mut workspace = Workspace::default();
    workspace.add_domain("shop.example", &azworkspace_core::limits::Limits::default()).unwrap();
    let mut ws = with(workspace);
    assert!(ws.flows.begun().is_empty());
    assert!(reduce(&mut ws, Act::Start(Step::Email)).contains(&Effect::Save));
    assert!(shows(&ws, Page::Domain));
    assert_eq!(ws.drafts.domain, "shop.example");
    reduce(&mut ws, Act::Next);
    assert!(shows(&ws, Page::Server));
    // the app is closed here and opened again
    let mut again = with(ws.workspace.clone());
    assert_eq!((again.flows.shown(), again.flows.begun()), (None, vec![Flow::Email]), "it is not in the way, and it is not lost");
    reduce(&mut again, Act::Flow(FlowAct::Continue(Flow::Email)));
    assert!(shows(&again, Page::Server));
    reduce(&mut again, Act::Back);
    assert_eq!(again.drafts.domain, "shop.example", "Back shows what was typed");
}

#[test]
fn without_a_server_the_main_button_adds_one_and_the_new_one_holds_the_mail() {
    let mut m = at(Page::Server);
    m.ws.workspace.servers.clear();
    m.ws.workspace.onboarding.server = None;
    assert_eq!(act_of(&main(&m.ws, Page::Server)), Some(&Act::AddServerSheet));
    reduce(&mut m.ws, Act::AddServerSheet);
    m.ws.pending_key = Some(KeyRef { label: "mail".to_string(), path: String::new(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: true });
    m.ws.drafts.server_host = "203.0.113.20".to_string();
    reduce(&mut m.ws, Act::SubmitServer);
    let new = m.ws.workspace.servers.last().expect("a server").id.clone();
    assert_eq!(chosen(&m.ws).map(|server| server.id.clone()), Some(new.clone()));
    // its fingerprint is not confirmed: the main button asks for it
    m.ws.running = 0;
    assert_eq!(act_of(&main(&m.ws, Page::Server)), Some(&Act::CheckServer(new)));
    reduce(&mut m.ws, Act::Next);
    assert!(shows(&m.ws, Page::Server), "no mail goes onto a server that nobody has confirmed");
}

#[test]
fn a_form_of_a_server_that_was_cancelled_leaves_nothing_for_the_next_one() {
    let mut m = at(Page::Server);
    reduce(&mut m.ws, Act::AddServerSheet);
    m.ws.drafts.server_host = "Bakery Lane 4".to_string();
    reduce(&mut m.ws, Act::CloseSheet);
    assert_eq!(m.ws.sheet, Sheet::None);
    reduce(&mut m.ws, Act::AddServerSheet);
    assert_eq!(m.ws.drafts.server_host, "");
}

#[test]
fn a_server_of_the_list_that_is_picked_gets_the_role_and_the_records_of_the_domain() {
    let mut m = at(Page::Server);
    let id = m.ws.workspace.servers[0].id.clone();
    m.ws.workspace.servers[0].roles = vec![ServerRole::Pages];
    m.ws.workspace.onboarding.server = None;
    m.ws.workspace.onboarding.domain = "example.org".to_string();
    reduce(&mut m.ws, Act::PickMailServer(id.clone()));
    assert_eq!(act_of(&main(&m.ws, Page::Server)), Some(&Act::Next));
    reduce(&mut m.ws, Act::Next);
    assert!(shows(&m.ws, Page::Install));
    assert!(m.ws.workspace.servers[0].roles.contains(&ServerRole::Mail));
    assert_eq!(m.ws.workspace.domain("example.org").and_then(|domain| domain.mail_server.clone()), Some(id));
}

#[test]
fn the_records_hold_the_flow_until_the_ones_that_mail_needs_are_found() {
    let mut m = at(Page::Records);
    m.ws.workspace.onboarding.domain = "example.org".to_string();
    for record in &mut m.ws.workspace.domains[0].records {
        record.state = dns_records::State::Missing;
    }
    assert!(matches!(main(&m.ws, Page::Records), Main::Held { .. }));
    for record in &mut m.ws.workspace.domains[0].records {
        record.state = dns_records::State::Found;
    }
    assert_eq!(act_of(&main(&m.ws, Page::Records)), Some(&Act::Next));
}

/// The mail of the domain is at another company: everything else is set up first, and the last page says what is left.
#[test]
fn a_domain_whose_mail_is_elsewhere_is_not_switched_on_the_way() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(0u8);
    let mut m = at(Page::Records);
    m.ws.workspace.onboarding.domain = "example.org".to_string();
    for record in &mut m.ws.workspace.domains[0].records {
        record.state = match record.role {
            dns_records::Role::MailExchanger => State::Wrong("1 aspmx.l.google.com".to_string()),
            dns_records::Role::Spf => State::Wrong("v=spf1 include:_spf.google.com ~all".to_string()),
            dns_records::Role::Address | dns_records::Role::Dkim | dns_records::Role::Dmarc | dns_records::Role::TlsReport | dns_records::Role::Alias | dns_records::Role::Service => State::Found,
        };
    }
    assert_eq!(act_of(&main(&m.ws, Page::Records)), Some(&Act::Next));
    let write = Act::CfWrite { domain: "example.org".to_string(), replace: true };
    assert_eq!(crate::ws_domains::asks_first(&m.ws, "example.org", write.clone()), Act::Ask(Box::new(write.clone())));
    let (_, words, _) = crate::ws_question::words(&m.ws, &write);
    assert!(ws_look::say(&words).contains("Google"), "{words:?}");
    let last = pieces::column("", content(&m, &app, Page::Done));
    assert!(crate::has_id(&last, "workspace-mail-today") && crate::has_id(&last, "workspace-email-records"));
    // a domain without mail is asked nothing
    for record in &mut m.ws.workspace.domains[0].records {
        record.state = State::Missing;
    }
    assert_eq!(crate::ws_domains::asks_first(&m.ws, "example.org", write.clone()), write);
}

#[test]
fn an_answer_that_comes_while_another_page_is_shown_moves_the_flow_on() {
    let mut m = at(Page::Install);
    m.ws.open_section(crate::ws_nav::Section::Overview);
    passed(&mut m.ws, Page::Mailbox);
    assert!(m.ws.workspace.onboarding.is_at(Page::Install), "it was for another page");
    passed(&mut m.ws, Page::Install);
    assert!(m.ws.workspace.onboarding.is_at(Page::Records));
    assert_eq!(m.ws.flows.shown(), None, "nothing jumps into the way of the person");
}

#[test]
fn cancel_asks_when_something_would_be_lost_and_takes_the_answers_and_no_server() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(0u8);
    let mut m = at(Page::Domain);
    let asks = |m: &Manager| matches!(flow_page(m, &app).cancel, Some(Press::Act(act)) if matches!(*act, Act::Ask(_)));
    assert!(!asks(&m), "nothing was typed");
    m.ws.drafts.domain = "shop.example".to_string();
    assert!(asks(&m));
    m.ws.workspace.onboarding.stage = Stage::At(Page::Install);
    assert!(asks(&m));
    let servers = m.ws.workspace.servers.len();
    reduce(&mut m.ws, Act::Flow(FlowAct::Discard(Flow::Email)));
    assert_eq!(m.ws.workspace.onboarding, Onboarding { storage: m.ws.workspace.onboarding.storage.clone(), ..Onboarding::default() });
    assert_eq!((m.ws.flows.shown(), m.ws.flows.begun().len(), m.ws.workspace.servers.len()), (None, 0, servers));
}

#[test]
fn the_last_page_has_no_way_back_and_its_button_ends_the_flow() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(0u8);
    let mut m = at(Page::Done);
    let page = flow_page(&m, &app);
    assert!(page.back.is_none() && page.cancel.is_none());
    reduce(&mut m.ws, Act::Next);
    assert!(m.ws.workspace.onboarding.is_finished());
    assert!(m.ws.flows.begun().is_empty());
}

#[test]
fn the_install_runs_once_and_next_waits_for_its_end() {
    let mut m = at(Page::Install);
    assert_eq!(act_of(&main(&m.ws, Page::Install)), Some(&Act::Next), "the server of the sample has the mail program");
    m.ws.workspace.servers[0].install = azworkspace_core::admin_model::Install::default();
    m.ws.workspace.servers[0].key = Some(KeyRef { label: "mail".to_string(), path: "/keys/mail.key".to_string(), algorithm: "ssh-ed25519".to_string(), public_line: None, fingerprint: None, key_id: None, generated: true });
    assert_eq!(act_of(&main(&m.ws, Page::Install)), Some(&Act::InstallNow));
    assert_eq!(jobs(&reduce(&mut m.ws, Act::InstallNow)), 1);
    assert!(matches!(main(&m.ws, Page::Install), Main::Held { .. }));
}
