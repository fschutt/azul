//! The pages of the domains: every button that they had is a command or a choice now, and what takes something away asks.

use azul_appkit::commands::{offered, Weight};

use super::*;
use crate::{has_id, ws_e2e::scene};

/// A manager whose workspace window is in the scene `name`.
fn manager_in(name: &str) -> Manager {
    let (config, _) = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#);
    let mut m = Manager::for_test(std::path::PathBuf::from("/tmp/azlin-test/config.json"), config.updates);
    assert_eq!(scene(&mut m.ws, name), Ok(()), "{name}");
    m
}

fn page_in(name: &str) -> Dom {
    page(&manager_in(name), &RefAny::new(0u8), &[])
}

#[test]
fn every_button_the_records_of_a_domain_had_is_still_there() {
    let _words = crate::l10n::in_english();
    let doms: Vec<Dom> = ["domains", "names-connect", "names-cloudflare", "names-own-servers", "advanced-table", "advanced-zone"].map(page_in).into();
    let offers: Vec<String> = doms.iter().flat_map(offered).collect();
    let before = [
        "adv-table", "adv-zone", "ask-zone", "ask-public", "ask-one", "copy-all", "copy-zone", "save-zone", "check-names", "adv-enter", "connect", "domain-remove", "cf-check", "cf-write",
    ];
    for name in before {
        let id = format!("workspace-{name}");
        assert!(offers.contains(&id), "{id} is nowhere");
    }
    let table = &doms[4];
    assert!(has_id(table, "workspace-row-0-copy") && has_id(table, "workspace-row-0-copy-name"), "the name and the value each have their Copy");
}

#[test]
fn a_domain_is_removed_only_after_a_question() {
    let m = manager_in("names-connect");
    let name = m.ws.workspace.domains[0].name.clone();
    let view = m.ws.domain_view_of(&name).expect("a view");
    for way in [Way::Connect, Way::Key, Way::Own] {
        for list in [page_commands(&m.ws, view, way, true), row_commands(&m.ws, &name)] {
            let dangers: Vec<&Command<Act>> = list.all().filter(|(weight, _)| *weight == Weight::Danger).map(|(_, command)| command).collect();
            assert_eq!(dangers.len(), 1, "{way:?}");
            assert!(matches!(&dangers[0].act, Act::Ask(act) if matches!(**act, Act::RemoveDomain(_))), "{} does not ask", dangers[0].id);
        }
    }
}

#[test]
fn a_domain_with_mail_and_websites_says_what_each_record_is_for() {
    let _words = crate::l10n::in_english();
    let m = manager_in("names-websites");
    let ws = &m.ws.workspace;
    let page = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&page, "workspace-names-mail") && !has_id(&page, "workspace-names-use-for-mail"));
    for index in 0..ws.websites_at("example.org").len() {
        assert!(has_id(&page, &format!("workspace-names-website-{index}")), "website {index} has its way");
    }
    let lines = shown(&m.ws, "example.org");
    let mail = ws.lines_to_have("example.org").len();
    assert!(mail > 0 && lines.len() > mail, "{mail} of {}", lines.len());
    assert!(lines[..mail].iter().all(|line| line.used_for == "Mail"));
    assert_eq!((lines[mail].used_for.as_str(), lines[mail].record.fqdn.as_str()), ("www.example.org", "www.example.org"));
    assert!(lines.iter().enumerate().all(|(at, line)| line.index == at), "a line is copied by its number");
}

/// A shop needs a website and no mail: its domain is complete without a mail server.
#[test]
fn a_domain_that_is_only_for_a_website_lacks_nothing() {
    let _words = crate::l10n::in_english();
    let m = manager_in("names-website-only");
    assert_eq!(m.ws.workspace.stand(&Thing::Domain("shop.example".to_string())), Some(Stand::Ready));
    let page = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&page, "workspace-names-website-0") && has_id(&page, "workspace-names-table"));
    assert!(has_id(&page, "workspace-names-use-for-mail"), "mail is offered");
    assert!(!has_id(&page, "workspace-names-empty") && !has_id(&page, "workspace-names-mail"));
    assert_eq!(uses(&m.ws, "shop.example").map(|words| words.replace(['\u{2068}', '\u{2069}'], "")), Some("Used for: www.shop.example".to_string()));
}

#[test]
fn a_domain_that_nothing_uses_offers_the_mail_once() {
    let mut m = manager_in("names-website-only");
    m.ws.workspace.pages.list.clear();
    let page = page(&m, &RefAny::new(0u8), &[]);
    assert!(has_id(&page, "workspace-names-empty") && has_id(&page, "workspace-names-use-for-mail"));
    assert!(!has_id(&page, "workspace-names-used-for"));
    assert_eq!(uses(&m.ws, "shop.example"), None);
}

#[test]
fn back_on_a_phone_leads_from_a_domain_to_the_list() {
    let mut m = manager_in("names-website-only");
    assert!(m.ws.step_back());
    assert_eq!((m.ws.section, m.ws.view()), (Section::Domains, View::Domains));
    assert_eq!(m.ws.domain_open, None);
}
