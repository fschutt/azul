//! The tabs of the Pages section inside the window: the tab that is open decides the page, and the person who acts decides
//! what is dim.

use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{groups::day_of, limits::Limits, pages::PageMode, pages_sample::sample_with_pages};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_nav::Section,
    ws_pages_ui::{has_older, link_facts},
};

/// A window on the Pages section, tab `tab`, on the sample with pages.
fn manager(tab: usize) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_pages(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws.open_section(Section::Pages);
    ws.tab = tab;
    m.ws = ws;
    m
}

fn app() -> RefAny {
    RefAny::new(())
}

fn id_of(m: &Manager, name: &str) -> String {
    m.ws.workspace.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
}

// ---- the pages ----

#[test]
fn the_pages_page_lists_every_page_and_shows_the_open_one_beside_the_list() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let dom = page(&m, &app());
    for id in ["workspace-page-pages", "workspace-page-add", "workspace-page-row-0", "workspace-page-row-5", "workspace-page-detail"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-page-row-6"));
    assert!(!has_id(&dom, "workspace-pages-empty"));
}

#[test]
fn on_a_phone_the_list_is_the_page_and_the_page_is_a_sheet() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    m.ws.phone = true;
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-page-row-0"));
    assert!(!has_id(&dom, "workspace-page-detail"));
}

#[test]
fn a_workspace_with_no_page_says_so_and_still_offers_the_button() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    m.ws.workspace.pages.list.clear();
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-pages-empty"));
    assert!(has_id(&dom, "workspace-page-add"));
    assert!(!has_id(&dom, "workspace-page-detail"));
}

#[test]
fn the_card_of_a_proxy_page_has_its_address_machines_dns_versions_and_buttons() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let card = page_card(&m.ws, &app(), &id_of(&m, "Company site"));
    for id in [
        "workspace-page-detail",
        "workspace-page-address",
        "workspace-page-address-edit",
        "workspace-page-vm-0",
        "workspace-page-vm-2",
        "workspace-page-clear-text",
        "workspace-page-dns",
        "workspace-page-dns-copy",
        "workspace-page-roll-back",
        "workspace-page-versions",
        "workspace-page-pause",
        "workspace-page-rename",
        "workspace-page-remove",
    ] {
        assert!(has_id(&card, id), "{id}");
    }
    assert!(!has_id(&card, "workspace-page-vm-3"));
    assert!(!has_id(&card, "workspace-page-link-visible"), "a Proxy page has no share link");
    assert!(!has_id(&card, "workspace-page-not-allowed"));
    assert!(!has_id(&card, "workspace-page-mode-link"), "nothing serves a Link page: it is not offered");
}

#[test]
fn the_card_of_a_link_page_has_its_link_and_no_address_or_machine() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let card = page_card(&m.ws, &app(), &id_of(&m, "Product launch"));
    for id in ["workspace-page-mode-link", "workspace-page-mode-proxy", "workspace-page-link-visible", "workspace-page-link-paste", "workspace-page-link-remove", "workspace-page-roll-back"] {
        assert!(has_id(&card, id), "{id}");
    }
    for id in ["workspace-page-address", "workspace-page-vm-0", "workspace-page-dns", "workspace-page-link-none"] {
        assert!(!has_id(&card, id), "{id}");
    }
}

#[test]
fn a_link_page_with_no_link_says_so_and_offers_to_paste_one() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let card = page_card(&m.ws, &app(), &id_of(&m, "Handbook"));
    assert!(has_id(&card, "workspace-page-link-none"));
    assert!(has_id(&card, "workspace-page-link-paste"));
    assert!(!has_id(&card, "workspace-page-link-remove"));
    assert!(has_id(&card, "workspace-page-versions-none"), "and no version has come in");
    assert!(!has_id(&card, "workspace-page-roll-back"));
}

#[test]
fn a_proxy_page_with_no_address_or_machine_says_what_is_missing_instead_of_lines() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    let id = id_of(&m, "Company site");
    if let Some(page) = m.ws.workspace.pages.list.iter_mut().find(|p| p.id == id) {
        page.address.clear();
        page.vms.clear();
    }
    let card = page_card(&m.ws, &app(), &id);
    assert!(has_id(&card, "workspace-page-dns-none"));
    assert!(!has_id(&card, "workspace-page-dns"));
    assert!(!has_id(&card, "workspace-page-clear-text"));
}

#[test]
fn with_no_pages_vm_the_card_says_to_add_one() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    let vms: Vec<String> = m.ws.workspace.pages_vm_servers().iter().map(|s| s.id.clone()).collect();
    m.ws.workspace.servers.retain(|s| !vms.contains(&s.id));
    let card = page_card(&m.ws, &app(), &id_of(&m, "Company site"));
    assert!(has_id(&card, "workspace-page-vms-none"));
    assert!(!has_id(&card, "workspace-page-vm-0"));
}

#[test]
fn a_member_sees_the_card_with_the_reason_and_the_buttons_dim() {
    let _words = crate::l10n::in_english();
    let mut m = manager(0);
    m.ws.groups_ui.actor = m.ws.workspace.people.iter().find(|p| p.local_part == "clara").map(azworkspace_core::admin_model::Person::address);
    assert!(m.ws.groups_ui.actor.is_some());
    let card = page_card(&m.ws, &app(), &id_of(&m, "Company site"));
    assert!(has_id(&card, "workspace-page-not-allowed"));
    assert!(has_id(&card, "workspace-page-vm-0"), "the switch is there, dim");
    assert!(has_id(&card, "workspace-page-pause"));
}

#[test]
fn a_page_that_is_gone_says_nobody_is_open() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let card = page_card(&m.ws, &app(), "pag-gone");
    assert!(has_id(&card, "workspace-page-detail"));
    assert!(!has_id(&card, "workspace-page-mode-link"));
}

#[test]
fn the_share_link_shown_holds_the_end_of_the_key_and_no_more() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let page = m.ws.workspace.page(&id_of(&m, "Product launch")).expect("the page").clone();
    let link = page.link.expect("a link");
    assert_eq!(link_facts(&link).len(), 2);
    assert_eq!(link.tail, "1111");
    assert!(!link.visible.contains("k="));
}

#[test]
fn a_page_that_has_no_older_version_has_the_roll_back_button_off() {
    let _words = crate::l10n::in_english();
    let m = manager(0);
    let page = m.ws.workspace.page(&id_of(&m, "Old campaign")).expect("the page");
    assert!(!has_older(page));
    let company = m.ws.workspace.page(&id_of(&m, "Company site")).expect("the page");
    assert!(has_older(company));
}

// ---- the Pages VMs ----

#[test]
fn the_pages_vms_tab_lists_the_machines_with_an_add_button_and_the_note() {
    let _words = crate::l10n::in_english();
    let m = manager(1);
    let dom = page(&m, &app());
    for id in ["workspace-page-pagesvms", "workspace-pagesvm-add", "workspace-pagesvm-row-0", "workspace-pagesvm-row-2", "workspace-pagesvm-open-0"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-pagesvm-row-3"));
    assert!(!has_id(&dom, "workspace-pagesvm-empty"));
}

#[test]
fn with_no_pages_vm_the_tab_says_so_and_still_offers_the_button() {
    let _words = crate::l10n::in_english();
    let mut m = manager(1);
    let vms: Vec<String> = m.ws.workspace.pages_vm_servers().iter().map(|s| s.id.clone()).collect();
    m.ws.workspace.servers.retain(|s| !vms.contains(&s.id));
    let dom = page(&m, &app());
    assert!(has_id(&dom, "workspace-pagesvm-empty"));
    assert!(has_id(&dom, "workspace-pagesvm-add"));
}

// ---- the share links ----

#[test]
fn the_links_tab_lists_the_link_pages_with_what_can_be_done_with_each() {
    let _words = crate::l10n::in_english();
    let m = manager(2);
    let dom = page(&m, &app());
    for id in ["workspace-page-links", "workspace-link-row-0", "workspace-link-row-2", "workspace-link-paste-0", "workspace-link-remove-0", "workspace-link-paste-1"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-link-row-3"));
    assert!(!has_id(&dom, "workspace-link-remove-1"), "the Handbook has no link to remove");
    assert!(!has_id(&dom, "workspace-links-empty"));
}

#[test]
fn the_tab_that_is_open_decides_the_page() {
    let _words = crate::l10n::in_english();
    for (tab, id) in [(0, "workspace-page-pages"), (1, "workspace-page-pagesvms"), (2, "workspace-page-links")] {
        let m = manager(tab);
        assert!(has_id(&page(&m, &app()), id), "tab {tab}");
    }
}

/// `--screen requests`: the number of its tab depends on whether the tab of the share links is there.
#[test]
fn a_start_opens_the_requests_with_and_without_link_pages() {
    let _english = crate::l10n::in_english();
    for links in [true, false] {
        let mut m = manager(0);
        m.ws.open_section(Section::Overview);
        m.ws.workspace.pages.list.retain(|page| links || page.mode != PageMode::Link);
        crate::begin(&mut m, Some("requests"), false);
        assert_eq!(m.ws.view(), crate::ws_nav::View::Requests, "{links}");
    }
}
