use std::path::PathBuf;

use azul_appkit::azlin_config::UpdatesSection;

use azworkspace_core::words::Words;

use super::*;
use crate::{has_id, ws_mesh::UpdateEnd};

fn manager(scene: &str) -> Manager {
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), UpdatesSection::default());
    crate::ws_e2e_fleet::scene(&mut m.ws, scene);
    crate::ws_e2e::manager_scene(&mut m, scene);
    m
}

fn page(m: &Manager) -> Dom {
    crate::ws_updates::apps_page(m, &RefAny::new(0u8))
}

fn card<'a>(cards: &'a [Card], id: &str) -> &'a Card {
    cards.iter().find(|card| card.part.id == id).unwrap_or_else(|| panic!("no card {id}: {:?}", cards.iter().map(|card| &card.part.id).collect::<Vec<_>>()))
}

#[test]
fn one_list_has_the_apps_the_servers_the_mail_server_the_system_and_the_site() {
    let _words = crate::l10n::in_english();
    let m = manager("updates-everything");
    let dom = page(&m);
    for id in ["azsheets", "azproxy-vps1", "azproxy-vps2", "framework-shop-example-net", "plugin-forms-shop-example-net"] {
        assert!(has_id(&dom, &format!("workspace-row-{id}")), "{id}");
        assert!(has_id(&dom, &format!("workspace-update-{id}")), "{id}");
    }
    let mail = elsewhere(&m.ws, &RefAny::new(0u8)).into_iter().filter(|card| card.part.kind == Kind::Mail).count();
    let system = elsewhere(&m.ws, &RefAny::new(0u8)).into_iter().find(|card| card.part.kind == Kind::System).expect("the packages of the server");
    assert_eq!(mail, 1);
    let slug = azlin_update_list::plan::slug(&system.part.id);
    assert!(has_id(&dom, &format!("workspace-copy-{slug}")) && !has_id(&dom, &format!("workspace-update-{slug}")), "its packages need root: the card has the command");
    assert!(has_id(&dom, "workspace-security") && has_id(&dom, "workspace-up-to-date"));
}

#[test]
fn what_is_up_to_date_is_folded_until_somebody_opens_it() {
    let _words = crate::l10n::in_english();
    let mut m = manager("updates-everything");
    assert!(!has_id(&page(&m), "workspace-row-theme-paper-shop-example-net"));
    m.current_open = true;
    assert!(has_id(&page(&m), "workspace-row-theme-paper-shop-example-net"));
}

#[test]
fn a_site_that_was_updated_says_how_many_pages_were_checked_and_can_go_back() {
    let _words = crate::l10n::in_english();
    let m = manager("updates-everything-done");
    let cards = elsewhere(&m.ws, &RefAny::new(0u8));
    let first = card(&cards, "framework@shop.example.net");
    assert_eq!(first.progress, Progress::Ended { verdict: Verdict::Good, text: "Updated: 5 pages checked".to_string() });
    assert!(has_id(&page(&m), "workspace-revert-framework-shop-example-net"));
    assert_eq!(card(&cards, "azproxy@vps1").progress, Progress::Ended { verdict: Verdict::Good, text: "Updated".to_string() });
}

#[test]
fn an_update_that_waits_for_a_person_has_both_ways_and_no_new_update() {
    let _words = crate::l10n::in_english();
    let m = manager("updates-waits");
    let dom = page(&m);
    for id in ["workspace-back-framework-shop-example-net", "workspace-stay-framework-shop-example-net"] {
        assert!(has_id(&dom, id), "{id}");
    }
    let cards = elsewhere(&m.ws, &RefAny::new(0u8));
    assert!(matches!(&card(&cards, "framework@shop.example.net").progress, Progress::Ended { verdict: Verdict::Look, .. }));
    assert!(ws_fleet::outdated_sites(&m.ws.fleet_ui).is_empty(), "nothing new is put in before it is decided");
}

#[test]
fn an_update_of_a_site_that_failed_leaves_the_old_version_and_says_so() {
    let _words = crate::l10n::in_english();
    let m = manager("updates-went-back");
    let cards = elsewhere(&m.ws, &RefAny::new(0u8));
    assert!(matches!(&card(&cards, "framework@shop.example.net").progress, Progress::Ended { verdict: Verdict::WentBack, .. }));
    assert_eq!(card(&cards, "framework@shop.example.net").part.have, Have::Version("7.1.2".to_string()));
    assert!(m.ws.fleet_ui.later_sites.is_empty() && !m.ws.fleet_ui.running());
}

#[test]
fn the_card_of_a_proxy_with_a_newer_version_says_that_running_uploads_are_cut() {
    let _words = crate::l10n::in_english();
    let m = manager("updates-everything");
    let cards = elsewhere(&m.ws, &RefAny::new(0u8));
    let says = |id: &str| card(&cards, id).facts.iter().any(|fact| fact == "Running uploads are cut off");
    assert!(says("azproxy@vps1"));
    assert!(!says("framework@shop.example.net"), "a site is updated without a restart of the proxy");
}

#[test]
fn the_card_of_azci_shows_the_update_that_runs_and_how_the_last_one_ended() {
    let _words = crate::l10n::in_english();
    let mut m = manager("updates-everything");
    let machine = Machine { kind: azworkspace_core::mesh::MachineKind::Member, id: "m1".to_string(), name: "nuc".to_string(), login: String::new(), os: "Linux".to_string(), arch: "x86_64".to_string(), version: Some("0.2.0".to_string()), update: UpdateState::Available("0.3.0".to_string()), state: MachineState::Idle };
    m.ws.mesh_ui.machines = vec![machine];
    let shown = |m: &Manager| card(&elsewhere(&m.ws, &RefAny::new(0u8)), "azci@m1").progress.clone();
    assert_eq!(shown(&m), Progress::Rests);
    let words = Words::new("azworkspace-mesh-update-went-back").arg("name", "nuc").arg("why", "job: no line");
    m.ws.mesh_ui.ended.insert("m1".to_string(), UpdateEnd { verdict: Verdict::WentBack, words });
    assert!(matches!(shown(&m), Progress::Ended { verdict: Verdict::WentBack, text } if text.contains("nuc") && text.contains("job: no line")));
    assert!(has_id(&page(&m), "workspace-update-azci-m1"), "it can be tried again");
    m.ws.mesh_ui.updating = Some("m1".to_string());
    assert!(matches!(shown(&m), Progress::Runs(_)));
}
