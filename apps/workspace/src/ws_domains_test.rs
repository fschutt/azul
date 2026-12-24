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
