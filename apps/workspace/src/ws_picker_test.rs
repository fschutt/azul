use azworkspace_core::{
    admin_model::{ConnectPath, Page, Workspace},
    domain_facts::DomainFacts,
    limits::Limits,
    providers::ProviderId,
};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce, Effect},
    ws_cloudflare::Cf,
    ws_fakes::CASE_UNKNOWN,
    ws_jobs::{self, WsJob},
};

fn window() -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    ws.onboarding_open = true;
    ws.workspace.onboarding.page = Page::WebAddress;
    ws
}

/// A press of a button with the work done at once, as the worker would.
fn press(ws: &mut Ws, act: Act) -> Vec<Effect> {
    let effects = reduce(ws, act);
    for effect in &effects {
        if let Effect::Job(job) = effect {
            let answer = ws_jobs::run((**job).clone(), &ws.limits);
            ws.running = ws.running.saturating_sub(1);
            ws_jobs::apply(ws, answer);
        }
    }
    effects
}

fn facts_of(domain: &str) -> Box<DomainFacts> {
    let services = Services::sample();
    let dns = services.discovery_dns();
    let bootstrap = azworkspace_core::rdap::Bootstrap::builtin();
    let rdap = azworkspace_core::rdap::Rdap::new(services.http.as_ref(), &bootstrap, Limits::default());
    Box::new(azworkspace_core::domain_facts::identify(dns.as_ref(), &rdap, domain, &Limits::default()).expect("facts"))
}

#[test]
fn a_look_chooses_the_company_the_name_servers_point_to_and_the_button_names_it() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.drafts.domain = "example.org".to_string();
    press(&mut ws, Act::QuickAddress);
    assert_eq!(ws.onboard.picker.pick, Some(Pick::Provider("cloudflare")));
    assert_eq!(next_label(&ws).as_deref(), Some("Continue with Cloudflare"));
    // the user picks another company: the button names that one
    press(&mut ws, Act::Pick(Pick::Provider("porkbun")));
    assert_eq!(next_label(&ws).as_deref(), Some("Continue with Porkbun"));
    // "I manage my DNS myself": the button says only Continue
    press(&mut ws, Act::Pick(Pick::Advanced));
    assert_eq!(next_label(&ws), None);
}

#[test]
fn a_name_without_name_servers_chooses_nothing() {
    let mut picker = Picker::default();
    picker.identified(facts_of("nobody-has-this.org"));
    assert_eq!(picker.pick, None);
    assert!(picker.facts.is_some());
}

#[test]
fn the_company_chosen_is_kept_with_the_domain_when_the_provider_says_nothing_else() {
    let mut ws = window();
    ws.drafts.domain = CASE_UNKNOWN.to_string();
    press(&mut ws, Act::QuickAddress);
    press(&mut ws, Act::Pick(Pick::Provider("porkbun")));
    press(&mut ws, Act::Next);
    let entry = ws.workspace.domain(CASE_UNKNOWN).expect("the domain was added");
    assert_eq!(entry.provider.as_deref(), Some("Porkbun"));
    assert_eq!(ws.workspace.onboarding.page, Page::Server);
}

#[test]
fn what_the_domains_own_record_says_about_its_provider_wins_over_a_pick() {
    let mut ws = window();
    ws.drafts.domain = "example.org".to_string();
    press(&mut ws, Act::QuickAddress);
    press(&mut ws, Act::Pick(Pick::Provider("godaddy")));
    press(&mut ws, Act::Next);
    let entry = ws.workspace.domain("example.org").expect("the domain was added");
    assert_eq!(entry.provider.as_deref(), Some("Cloudflare"));
}

#[test]
fn the_lines_to_copy_are_kept_as_the_way_when_the_user_manages_the_dns_themselves() {
    let mut ws = window();
    ws.drafts.domain = CASE_UNKNOWN.to_string();
    press(&mut ws, Act::QuickAddress);
    assert_eq!(ws.onboard.picker.pick, Some(Pick::Advanced));
    press(&mut ws, Act::Next);
    let entry = ws.workspace.domain(CASE_UNKNOWN).expect("the domain was added");
    assert_eq!(entry.path, ConnectPath::Checklist);
}

#[test]
fn a_name_that_is_wanted_is_checked_and_a_free_one_has_its_sellers() {
    let mut ws = window();
    press(&mut ws, Act::NoDomain);
    assert_eq!(ws.onboard.picker.mode, Mode::NoDomain);
    for name in ["my-mail.com", "my-mail.dev", "my-mail.de", "my-mail.org"] {
        ws.drafts.idea = name.to_string();
        press(&mut ws, Act::CheckName);
    }
    let verdicts: Vec<(String, Verdict)> = ws.onboard.picker.names.iter().map(|a| (a.name.clone(), a.verdict)).collect();
    assert_eq!(
        verdicts,
        vec![
            ("my-mail.com".to_string(), Verdict::Taken),
            ("my-mail.dev".to_string(), Verdict::LooksFree),
            ("my-mail.de".to_string(), Verdict::CannotTell),
            ("my-mail.org".to_string(), Verdict::LooksFree),
        ]
    );
    assert_eq!(ws.onboard.picker.chosen_name.as_deref(), Some("my-mail.org"));
}

#[test]
fn the_list_of_names_keeps_the_newest_and_a_name_checked_again_stays_once() {
    let mut picker = Picker::default();
    let services = Services::sample();
    for i in 0..(NAMES_KEPT + 3) {
        let answer = ws_jobs::run(WsJob::Available { name: format!("name-{i}.org"), services: services.clone() }, &Limits::default());
        if let ws_jobs::WsResult::Available { result: Ok(found) } = answer {
            picker.available(found);
        }
    }
    assert_eq!(picker.names.len(), NAMES_KEPT);
    assert_eq!(picker.names.last().map(|a| a.name.as_str()), Some(format!("name-{}.org", NAMES_KEPT + 2).as_str()));
    let again = ws_jobs::run(WsJob::Available { name: format!("name-{}.org", NAMES_KEPT + 2), services }, &Limits::default());
    if let ws_jobs::WsResult::Available { result: Ok(found) } = again {
        picker.available(found);
    }
    assert_eq!(picker.names.len(), NAMES_KEPT);
}

#[test]
fn an_empty_name_asks_for_one_and_runs_nothing() {
    let mut ws = window();
    press(&mut ws, Act::NoDomain);
    assert!(reduce(&mut ws, Act::CheckName).is_empty());
    assert!(ws.notice.is_some());
    assert_eq!(ws.running, 0);
}

#[test]
fn a_seller_opens_in_the_browser_and_the_app_waits_for_the_name() {
    let mut ws = window();
    let url = "https://sellers.example/search?q=my-mail.org".to_string();
    let effects = reduce(&mut ws, Act::OpenSeller { url: url.clone(), name: "my-mail.org".to_string() });
    assert_eq!(effects, vec![Effect::OpenUrl(url)]);
    assert_eq!(ws.onboard.picker.mode, Mode::Waiting);
    assert_eq!(ws.onboard.picker.wait.as_ref().map(|w| w.name.as_str()), Some("my-mail.org"));
}

#[test]
fn next_waits_while_a_name_is_checked_or_waited_for_and_says_why() {
    let mut ws = window();
    ws.drafts.domain = "example.org".to_string();
    press(&mut ws, Act::NoDomain);
    assert_eq!(blocked(&ws), Some("azworkspace-pick-need-name"));
    press(&mut ws, Act::Next);
    assert_eq!(ws.workspace.onboarding.page, Page::WebAddress, "the page stays");
    assert!(ws.notice.is_some());
    press(&mut ws, Act::Bought("my-mail.org".to_string()));
    assert_eq!(blocked(&ws), Some("azworkspace-pick-need-wait"));
    press(&mut ws, Act::BackToList);
    assert_eq!(blocked(&ws), None);
}

#[test]
fn a_name_that_is_not_registered_yet_is_waited_for_and_the_look_comes_again_in_half_a_minute() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    press(&mut ws, Act::Bought("my-mail.org".to_string()));
    let started = ws.onboard.picker.wait.as_ref().map(|w| w.since).expect("waiting");
    press(&mut ws, Act::WaitLook);
    let wait = ws.onboard.picker.wait.as_ref().expect("still waiting");
    assert_eq!(wait.last.as_ref().map(|w| w.key.as_str()), Some("azworkspace-wait-not-yet"));
    assert!(wait.next_look >= started + 30);
    assert_eq!(ws.onboard.picker.mode, Mode::Waiting);
}

#[test]
fn the_look_of_the_waiting_screen_comes_by_itself_only_for_a_real_run_that_is_idle() {
    let mut ws = window();
    press(&mut ws, Act::Bought("my-mail.org".to_string()));
    let due = ws.onboard.picker.wait.as_ref().map(|w| w.next_look).expect("waiting");
    assert_eq!(wait_due(&ws, due), None, "a sample run never looks by itself");
    ws.services.sample_dns = None;
    assert_eq!(wait_due(&ws, due - 1), None);
    assert_eq!(wait_due(&ws, due).as_deref(), Some("my-mail.org"));
    ws.running = 1;
    assert_eq!(wait_due(&ws, due), None, "not while work runs");
    ws.running = 0;
    ws.workspace.onboarding.stopped = true;
    assert_eq!(wait_due(&ws, due), None, "not while the user stopped");
}

#[test]
fn a_name_registered_long_ago_is_asked_about_and_a_yes_goes_on_with_its_company() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    press(&mut ws, Act::Bought("example.org".to_string()));
    press(&mut ws, Act::WaitLook);
    let wait = ws.onboard.picker.wait.as_ref().expect("waiting");
    assert!(wait.ask.is_some(), "the name is old: the user says whether it is theirs");
    assert_eq!(wait.last.as_ref().map(|w| w.key.as_str()), Some("azworkspace-wait-ask-yours"));
    assert_eq!(wait.last.as_ref().and_then(|w| w.get("year")), Some("2019"));
    ws.services.sample_dns = None;
    assert_eq!(wait_due(&ws, u64::MAX), None, "no look by itself while the question stands");
    press(&mut ws, Act::WaitYes);
    assert_eq!(ws.onboard.picker.mode, Mode::List);
    assert_eq!(ws.drafts.domain, "example.org");
    assert_eq!(ws.onboard.picker.pick, Some(Pick::Provider("cloudflare")));
}

#[test]
fn a_no_goes_back_to_the_names() {
    let mut ws = window();
    press(&mut ws, Act::Bought("example.org".to_string()));
    press(&mut ws, Act::WaitLook);
    press(&mut ws, Act::WaitNo);
    assert_eq!(ws.onboard.picker.mode, Mode::NoDomain);
    assert!(ws.onboard.picker.wait.is_none());
}

#[test]
fn the_page_has_a_tile_for_every_company_of_the_table_and_the_three_plain_lines() {
    let _words = crate::l10n::in_english();
    let tiles: Vec<&str> = presets::PRESETS.iter().map(|p| p.name).collect();
    assert_eq!(tiles.first(), Some(&"Cloudflare"), "Cloudflare is first");
    let choices = presets::choices();
    assert_eq!(choices.len(), tiles.len() + 3, "a line for every company, then the three plain lines");
    assert_eq!(choices.last().and_then(presets::Choice::words).map(|w| ws_look::say(&w)).as_deref(), Some("I manage my DNS myself"));
}

#[test]
fn what_a_quick_check_said_stays_on_its_page() {
    use crate::ws_onboard::Quick;
    let mut ws = window();
    ws.drafts.domain = "example.org".to_string();
    press(&mut ws, Act::QuickAddress);
    assert!(matches!(ws.onboard.quick, Quick::Good(_) | Quick::Problem(_)), "the look said something");
    press(&mut ws, Act::Next);
    assert_eq!(ws.workspace.onboarding.page, Page::Server);
    assert_eq!(ws.onboard.quick, Quick::Idle, "the next page starts without it");
}

#[test]
fn an_answer_to_the_question_belongs_to_its_page_and_the_next_page_starts_without_it() {
    let mut ws = window();
    ws.workspace.onboarding.page = Page::Key;
    press(&mut ws, Act::PickAnswer(1));
    assert_eq!(ws.onboard.picked, Some(1), "the other answer is kept as it was pressed");
    press(&mut ws, Act::PickAnswer(0));
    assert_eq!(ws.onboard.picked, Some(0));
    press(&mut ws, Act::PickAnswer(7));
    assert_eq!(ws.onboard.picked, None, "there are two answers");
    ws.workspace.onboarding.page = Page::Storage;
    press(&mut ws, Act::PickAnswer(1));
    press(&mut ws, Act::Next);
    assert_eq!(ws.onboard.picked, None, "the next page starts without the answer");
}

#[test]
fn another_company_chosen_in_the_setup_leaves_nothing_of_the_first_on_the_card() {
    let mut ws = window();
    ws.drafts.domain = CASE_UNKNOWN.to_string();
    press(&mut ws, Act::QuickAddress);
    press(&mut ws, Act::Pick(Pick::Provider("gandi")));
    press(&mut ws, Act::Next);
    ws.domain_view(CASE_UNKNOWN).cf = Cf::ReadyAt { company: ProviderId::Gandi };
    // back to the page of the address, the same domain at another company
    ws.workspace.onboarding.page = Page::WebAddress;
    press(&mut ws, Act::Pick(Pick::Provider("hetzner")));
    press(&mut ws, Act::Next);
    assert_eq!(ws.workspace.domain(CASE_UNKNOWN).and_then(|entry| entry.provider.as_deref()), Some("Hetzner"));
    assert_eq!(ws.domain_view_of(CASE_UNKNOWN).map(|view| &view.cf), Some(&Cf::Idle));
}
