//! The tabs of the Pages section on their own: the model, the facts of a stand-in world, and what is drawn from them.

use azworkspace_core::pages_sample::sample_with_pages;

use super::*;
use crate::{has_id, screen::Stage};

fn app() -> RefAny {
    RefAny::new(())
}

/// The sample with pages, and the owner who may change them.
fn world() -> (Workspace, Stage) {
    (sample_with_pages(), Stage::new("anna@example.org"))
}

fn id_of(model: &Workspace, name: &str) -> String {
    model.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
}

// ---- the pages ----

#[test]
fn the_pages_tab_lists_every_page_and_shows_the_open_one_beside_the_list() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let dom = pages(&PagesUi::default(), &model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &[], &stage.facts(), &app());
    for id in ["workspace-page-pages", "workspace-page-add", "workspace-page-row-0", "workspace-page-row-5", "workspace-page-detail"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-page-row-6"));
    assert!(!has_id(&dom, "workspace-pages-empty"));
}

#[test]
fn on_a_phone_the_list_is_the_page_and_the_page_is_a_sheet() {
    let _words = crate::l10n::in_english();
    let (model, mut stage) = world();
    stage.phone = true;
    let dom = pages(&PagesUi::default(), &model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &[], &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-page-row-0"));
    assert!(!has_id(&dom, "workspace-page-detail"));
}

#[test]
fn a_workspace_with_no_page_says_so_and_still_offers_the_button() {
    let _words = crate::l10n::in_english();
    let (mut model, stage) = world();
    model.pages.list.clear();
    let dom = pages(&PagesUi::default(), &model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &[], &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-pages-empty"));
    assert!(has_id(&dom, "workspace-page-add"));
    assert!(!has_id(&dom, "workspace-page-detail"));
}

#[test]
fn the_card_of_a_proxy_page_has_its_address_machines_dns_versions_and_buttons() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let card = page_card(&model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &stage.facts(), &app(), &id_of(&model, "Company site"));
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
    let (model, stage) = world();
    let card = page_card(&model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &stage.facts(), &app(), &id_of(&model, "Product launch"));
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
    let (model, stage) = world();
    let card = page_card(&model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &stage.facts(), &app(), &id_of(&model, "Handbook"));
    assert!(has_id(&card, "workspace-page-link-none"));
    assert!(has_id(&card, "workspace-page-link-paste"));
    assert!(!has_id(&card, "workspace-page-link-remove"));
    assert!(has_id(&card, "workspace-page-versions-none"), "and no version has come in");
    assert!(!has_id(&card, "workspace-page-roll-back"));
}

#[test]
fn a_member_sees_the_card_with_the_reason_and_the_buttons_dim() {
    let _words = crate::l10n::in_english();
    let (model, mut stage) = world();
    stage.actor = "clara@example.org".to_string();
    let card = page_card(&model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &stage.facts(), &app(), &id_of(&model, "Company site"));
    assert!(has_id(&card, "workspace-page-not-allowed"));
    assert!(has_id(&card, "workspace-page-vm-0"), "the switch is there, dim");
    assert!(has_id(&card, "workspace-page-pause"));
}

#[test]
fn a_page_that_is_gone_says_nobody_is_open() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let card = page_card(&model, &DeployUi::default(), &crate::ws_openfile::FileUi::default(), &crate::ws_connect::ConnectUi::default(), &stage.facts(), &app(), "pag-gone");
    assert!(has_id(&card, "workspace-page-detail"));
    assert!(!has_id(&card, "workspace-page-mode-link"));
}

#[test]
fn the_share_link_shown_holds_the_end_of_the_key_and_no_more() {
    let _words = crate::l10n::in_english();
    let (model, _stage) = world();
    let page = model.page(&id_of(&model, "Product launch")).expect("the page").clone();
    let link = page.link.expect("a link");
    assert_eq!(link_facts(&link).len(), 2);
    assert_eq!(link.tail, "1111");
    assert!(!link.visible.contains("k="));
}

#[test]
fn a_page_that_has_no_older_version_has_the_roll_back_button_off() {
    let (model, _stage) = world();
    let old = model.page(&id_of(&model, "Old campaign")).expect("the page");
    assert!(!has_older(old));
    let company = model.page(&id_of(&model, "Company site")).expect("the page");
    assert!(has_older(company));
}

// ---- the Pages VMs ----

#[test]
fn the_pages_vms_tab_lists_the_machines_with_an_add_button_and_the_note() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let dom = pages_vms(&model, &stage.facts(), &app());
    for id in ["workspace-page-pagesvms", "workspace-pagesvm-add", "workspace-pagesvm-row-0", "workspace-pagesvm-row-2", "workspace-pagesvm-open-0"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-pagesvm-row-3"));
    assert!(!has_id(&dom, "workspace-pagesvm-empty"));
}

#[test]
fn with_no_pages_vm_the_tab_says_so_and_still_offers_the_button() {
    let _words = crate::l10n::in_english();
    let (mut model, stage) = world();
    let vms: Vec<String> = model.pages_vm_servers().iter().map(|s| s.id.clone()).collect();
    model.servers.retain(|s| !vms.contains(&s.id));
    let dom = pages_vms(&model, &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-pagesvm-empty"));
    assert!(has_id(&dom, "workspace-pagesvm-add"));
}

#[test]
fn pages_vms_tab_shows_network_memory_row_and_button_when_a_pages_network_exists() {
    let _words = crate::l10n::in_english();
    let (mut model, stage) = world();
    let limits = azworkspace_core::limits::Limits::default();
    let c = azworkspace_core::pages::PagesCtx { actor: "anna@example.org", today: 20_833, limits: &limits };
    if model.networks_of_kind(NetworkKind::Pages).is_empty() {
        model.add_network(&c, "main", NetworkKind::Pages).expect("main");
    }
    let dom = pages_vms(&model, &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-pagesvm-memory-row-0"));
    assert!(has_id(&dom, "workspace-pagesvm-memory-0"));
}

// ---- the share links ----

#[test]
fn the_links_tab_lists_the_link_pages_with_what_can_be_done_with_each() {
    let _words = crate::l10n::in_english();
    let (model, stage) = world();
    let dom = links(&model, &stage.facts(), &app());
    for id in ["workspace-page-links", "workspace-link-row-0", "workspace-link-row-2", "workspace-link-paste-0", "workspace-link-remove-0", "workspace-link-paste-1"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-link-row-3"));
    assert!(!has_id(&dom, "workspace-link-remove-1"), "the Handbook has no link to remove");
    assert!(!has_id(&dom, "workspace-links-empty"));
}

#[test]
fn with_no_link_page_the_tab_says_so() {
    let _words = crate::l10n::in_english();
    let (mut model, stage) = world();
    model.pages.list.retain(|p| p.mode == PageMode::Proxy);
    let dom = links(&model, &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-links-empty"));
    assert!(!has_id(&dom, "workspace-link-row-0"));
}

// ---- the field key ----

#[test]
fn a_field_of_the_forms_has_its_own_key() {
    assert_eq!(key(PageField::Link), Field::Pages(PageField::Link));
    assert_ne!(key(PageField::Name), key(PageField::Address));
}
