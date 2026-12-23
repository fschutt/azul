//! The pages screen inside the window: what a press does to the window as a whole (the sheet, the notice, the jobs, the
//! other sections), as the person sees it. The screen alone is tested in `ws_pages_test`.

use std::path::PathBuf;

use azworkspace_core::{admin_model::ServerRole, checks::Level, groups::day_of, limits::Limits, pages::PageMode, pages_sample::sample_with_pages};

use super::*;
use crate::{ws::Services, ws_actions::Act, ws_lines::Place};

const LINK: &str = "https://view.example.org/s/9f3a1c#k=2222222222222222222222222222222222222222222222222222222222222222";

/// The sample with pages, on the day it was made.
fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_pages(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws
}

fn page(ws: &Ws, name: &str) -> String {
    ws.workspace.pages.list.iter().find(|p| p.name == name).map(|p| p.id.clone()).expect("a page")
}

fn vm(ws: &Ws, name: &str) -> String {
    ws.workspace.pages_vm_servers().iter().find(|s| s.name == name).map(|s| s.id.clone()).expect("a Pages VM")
}

/// A press of a button: what the model said stays in the notice, the effects are returned.
fn go(ws: &mut Ws, act: PagesAct) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    out
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

/// The key store jobs among the effects: the name and whether a part goes in.
fn keeps(out: &[Effect]) -> Vec<(String, bool)> {
    out.iter()
        .filter_map(|effect| match effect {
            Effect::Job(job) => match &**job {
                WsJob::KeepShare { name, part, .. } => Some((name.clone(), part.is_some())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The window with the sheet `sheet` open on the Pages section.
fn with_sheet(sheet: PageSheet) -> Ws {
    let mut ws = window();
    ws.open_section(Section::Pages);
    go(&mut ws, PagesAct::Sheet(sheet));
    ws
}

// ---- who acts, what is open ----

#[test]
fn the_page_shows_the_page_chosen_and_else_the_first() {
    let mut ws = window();
    let (first, second) = (page(&ws, "Company site"), page(&ws, "Documentation"));
    assert_eq!(open_page(&ws), Some(first.clone()));
    ws.pages_ui.page = Some(second.clone());
    assert_eq!(open_page(&ws), Some(second));
    ws.pages_ui.page = Some("pag-gone".to_string());
    assert_eq!(open_page(&ws), Some(first), "a page that is gone is not shown");
    ws.workspace.pages.list.clear();
    assert_eq!(open_page(&ws), None);
}

#[test]
fn the_owner_may_change_the_pages_and_a_member_may_not() {
    let mut ws = window();
    assert!(ws.may_change_pages());
    ws.groups_ui.actor = Some("clara@example.org".to_string());
    assert!(!ws.may_change_pages());
    ws.groups_ui.actor = Some("nobody@example.org".to_string());
    assert!(!ws.may_change_pages(), "somebody who is not in the workspace may not");
}

#[test]
fn a_member_who_presses_is_told_by_the_model_and_nothing_changes() {
    let mut ws = window();
    ws.groups_ui.actor = Some("clara@example.org".to_string());
    let id = page(&ws, "Company site");
    let before = ws.workspace.clone();
    let out = go(&mut ws, PagesAct::RemovePage(id));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-not-allowed"));
    assert_eq!(ws.workspace, before);
    assert!(!out.contains(&Effect::Save));
}

#[test]
fn a_press_on_a_page_opens_it_and_on_a_phone_as_a_sheet() {
    let mut ws = window();
    let id = page(&ws, "Documentation");
    go(&mut ws, PagesAct::OpenPage(id.clone()));
    assert_eq!(ws.pages_ui.page, Some(id.clone()));
    assert_eq!(ws.sheet, Sheet::None);
    ws.phone = true;
    go(&mut ws, PagesAct::OpenPage(id.clone()));
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Page { id }));
}

#[test]
fn a_sheet_opens_with_its_form_empty_or_with_what_it_is_about() {
    let ws = with_sheet(PageSheet::Add);
    assert!(ws.pages_ui.drafts.file.is_empty() && ws.pages_ui.drafts.name.is_empty() && ws.pages_ui.drafts.address.is_empty());
    assert_eq!(ws.pages_ui.mode, PageMode::Proxy);
    let id = page(&ws, "Company site");
    let ws = with_sheet(PageSheet::Rename { id: id.clone() });
    assert_eq!(ws.pages_ui.drafts.name, "Company site");
    let ws = with_sheet(PageSheet::Address { id });
    assert_eq!(ws.pages_ui.drafts.address, "www.example.org");
}

#[test]
fn opening_a_sheet_lets_go_of_a_link_that_was_typed_before() {
    let mut ws = window();
    ws.pages_ui.drafts.link = LINK.to_string();
    go(&mut ws, PagesAct::Sheet(PageSheet::Add));
    assert!(ws.pages_ui.drafts.link.is_empty());
}

// ---- the mode, the machines ----

#[test]
fn a_proxy_page_that_becomes_a_link_page_loses_its_address_and_machines_and_says_so() {
    let mut ws = window();
    let id = page(&ws, "Company site");
    let out = go(&mut ws, PagesAct::Mode { page: id.clone(), mode: PageMode::Link });
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-mode-cleared-proxy"));
    assert!(out.contains(&Effect::Save));
    let page = ws.workspace.page(&id).expect("the page");
    assert!(page.address.is_empty() && page.vms.is_empty() && page.mode == PageMode::Link);
    assert!(keeps(&out).is_empty(), "no link to forget: it had none");
}

#[test]
fn a_link_page_that_becomes_a_proxy_page_has_the_key_store_forget_its_link() {
    let mut ws = window();
    let id = page(&ws, "Product launch");
    let out = go(&mut ws, PagesAct::Mode { page: id.clone(), mode: PageMode::Proxy });
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-mode-cleared-link"));
    assert_eq!(keeps(&out), vec![(format!("azlin-workspace-page-{id}"), false)]);
    assert!(ws.workspace.page(&id).is_some_and(|p| p.link.is_none()));
}

#[test]
fn a_mode_that_is_refused_forgets_nothing() {
    let mut ws = window();
    ws.groups_ui.actor = Some("clara@example.org".to_string());
    let id = page(&ws, "Product launch");
    let out = go(&mut ws, PagesAct::Mode { page: id.clone(), mode: PageMode::Proxy });
    assert!(keeps(&out).is_empty());
    assert!(ws.workspace.page(&id).is_some_and(|p| p.link.is_some()));
}

#[test]
fn a_switch_puts_a_vm_to_a_page_and_takes_it_away() {
    let mut ws = window();
    let (id, third) = (page(&ws, "Company site"), vm(&ws, "Pages VM 3"));
    let out = go(&mut ws, PagesAct::Vm { page: id.clone(), vm: third.clone(), on: true });
    assert!(out.contains(&Effect::Save));
    assert!(ws.workspace.page(&id).is_some_and(|p| p.vms.contains(&third)));
    go(&mut ws, PagesAct::Vm { page: id.clone(), vm: third.clone(), on: false });
    assert!(ws.workspace.page(&id).is_some_and(|p| !p.vms.contains(&third)));
}

#[test]
fn a_link_page_takes_no_vm_and_the_notice_says_so() {
    let mut ws = window();
    let (id, first) = (page(&ws, "Product launch"), vm(&ws, "Pages VM 1"));
    go(&mut ws, PagesAct::Vm { page: id, vm: first, on: true });
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-vm-needs-proxy"));
}

#[test]
fn the_button_that_adds_a_vm_opens_the_form_of_a_server_for_a_pages_vm() {
    let mut ws = window();
    go(&mut ws, PagesAct::AddVm);
    assert_eq!(ws.sheet, Sheet::AddServer);
    assert_eq!(ws.drafts.server_role, Some(ServerRole::Pages));
    assert_eq!(ws.drafts.server_port, "22");
}

#[test]
fn a_member_cannot_open_the_form_of_a_pages_vm() {
    let mut ws = window();
    ws.groups_ui.actor = Some("clara@example.org".to_string());
    go(&mut ws, PagesAct::AddVm);
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-not-allowed"));
}

#[test]
fn a_full_list_of_servers_says_so_instead_of_opening_the_form() {
    let mut ws = window();
    ws.limits.servers = ws.workspace.servers.len();
    go(&mut ws, PagesAct::AddVm);
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(notice_key(&ws), Some("azworkspace-limit-servers"));
}

#[test]
fn a_vm_is_opened_where_the_servers_are_looked_after() {
    let mut ws = window();
    let id = vm(&ws, "Pages VM 2");
    go(&mut ws, PagesAct::OpenVm(id.clone()));
    assert_eq!((ws.section, ws.server_open), (Section::Servers, Some(id)));
}

// ---- the form that adds a page ----

#[test]
fn a_link_page_is_added_with_its_link_and_the_part_that_opens_it_goes_to_the_key_store() {
    let mut ws = with_sheet(PageSheet::Add);
    ws.pages_ui.drafts.file = "Report.sdt".to_string();
    ws.pages_ui.drafts.link = LINK.to_string();
    ws.pages_ui.mode = PageMode::Link;
    let out = go(&mut ws, PagesAct::SavePage);
    assert_eq!(notice_key(&ws), None);
    assert_eq!(ws.sheet, Sheet::None);
    let id = page(&ws, "Report");
    assert_eq!(ws.pages_ui.page, Some(id.clone()));
    let link = ws.workspace.page(&id).and_then(|p| p.link.clone()).expect("the link");
    assert_eq!((link.tail.as_str(), link.store.as_str()), ("2222", "view.example.org"));
    assert_eq!(keeps(&out), vec![(format!("azlin-workspace-page-{id}"), true)]);
    assert!(out.contains(&Effect::Save));
    assert!(ws.pages_ui.drafts.link.is_empty() && ws.pages_ui.drafts.file.is_empty());
    let saved = serde_json::to_string(&ws.workspace).expect("saved");
    assert!(!saved.contains("2222222222222222"), "no digit of the key is in the workspace");
}

#[test]
fn a_proxy_page_is_added_with_its_address_and_machines() {
    let mut ws = with_sheet(PageSheet::Add);
    ws.pages_ui.drafts.file = "Shop.sdt".to_string();
    ws.pages_ui.drafts.name = "Shop".to_string();
    go(&mut ws, PagesAct::DraftMode(PageMode::Proxy));
    ws.pages_ui.drafts.address = "shop.example.org".to_string();
    let (first, second) = (vm(&ws, "Pages VM 1"), vm(&ws, "Pages VM 2"));
    go(&mut ws, PagesAct::DraftVm(first.clone()));
    go(&mut ws, PagesAct::DraftVm(second.clone()));
    go(&mut ws, PagesAct::DraftVm(second));
    let out = go(&mut ws, PagesAct::SavePage);
    let id = page(&ws, "Shop");
    let added = ws.workspace.page(&id).expect("the page");
    assert_eq!((added.address.as_str(), added.vms.clone()), ("shop.example.org", vec![first]));
    assert!(keeps(&out).is_empty(), "a Proxy page has no link to keep");
    assert!(ws.pages_ui.vms.is_empty(), "the form is empty again");
}

#[test]
fn a_form_that_is_refused_adds_nothing_at_all_and_keeps_what_was_typed() {
    let mut ws = with_sheet(PageSheet::Add);
    ws.pages_ui.drafts.file = "Shop.sdt".to_string();
    go(&mut ws, PagesAct::DraftMode(PageMode::Proxy));
    ws.pages_ui.drafts.address = "198.51.100.7".to_string();
    let before = ws.workspace.clone();
    let out = go(&mut ws, PagesAct::SavePage);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-address-invalid"));
    assert_eq!(ws.workspace, before, "not even the page itself: the form is all or nothing");
    assert!(out.is_empty());
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Add));
    assert_eq!(ws.pages_ui.drafts.file, "Shop.sdt");
}

#[test]
fn a_link_that_is_refused_in_the_form_is_cleared_and_adds_nothing() {
    let mut ws = with_sheet(PageSheet::Add);
    ws.pages_ui.drafts.file = "Report.sdt".to_string();
    ws.pages_ui.drafts.link = "http://view.example.org/s/1".to_string();
    ws.pages_ui.mode = PageMode::Link;
    let before = ws.workspace.clone();
    let out = go(&mut ws, PagesAct::SavePage);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-link-not-https"));
    assert!(ws.pages_ui.drafts.link.is_empty(), "the text of a link does not stay");
    assert_eq!(ws.workspace, before);
    assert!(out.is_empty());
}

#[test]
fn the_form_without_a_file_says_so() {
    let mut ws = with_sheet(PageSheet::Add);
    go(&mut ws, PagesAct::SavePage);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-file-empty"));
}

#[test]
fn on_a_phone_a_page_that_was_added_is_shown_as_a_sheet() {
    let mut ws = window();
    ws.phone = true;
    ws.open_section(Section::Pages);
    go(&mut ws, PagesAct::Sheet(PageSheet::Add));
    ws.pages_ui.drafts.file = "Report.sdt".to_string();
    go(&mut ws, PagesAct::SavePage);
    let id = page(&ws, "Report");
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Page { id }));
}

#[test]
fn enter_in_a_field_presses_the_button_of_the_sheet() {
    let mut ws = with_sheet(PageSheet::Add);
    ws.pages_ui.drafts.file = "Report.sdt".to_string();
    go(&mut ws, PagesAct::Enter);
    assert!(ws.workspace.pages.list.iter().any(|p| p.name == "Report"));
    let id = page(&ws, "Company site");
    let mut ws = with_sheet(PageSheet::Rename { id: id.clone() });
    ws.pages_ui.drafts.name = "Our site".to_string();
    go(&mut ws, PagesAct::Enter);
    assert_eq!(page(&ws, "Our site"), id);
    let mut ws = window();
    go(&mut ws, PagesAct::Enter);
    assert_eq!(notice_key(&ws), None, "no sheet: nothing happens");
}

// ---- the name, the address, the link ----

#[test]
fn a_page_is_renamed_and_a_name_that_is_taken_is_refused_inside_the_sheet() {
    let id = {
        let ws = window();
        page(&ws, "Company site")
    };
    let mut ws = with_sheet(PageSheet::Rename { id: id.clone() });
    ws.pages_ui.drafts.name = "Documentation".to_string();
    go(&mut ws, PagesAct::SaveName);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-name-exists"));
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Rename { id: id.clone() }));
    ws.pages_ui.drafts.name = "Our site".to_string();
    let out = go(&mut ws, PagesAct::SaveName);
    assert!(out.contains(&Effect::Save));
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(ws.workspace.page(&id).map(|p| p.name.as_str()), Some("Our site"));
}

#[test]
fn an_address_is_saved_or_refused_in_the_words_of_the_model() {
    let id = {
        let ws = window();
        page(&ws, "Company site")
    };
    let mut ws = with_sheet(PageSheet::Address { id: id.clone() });
    ws.pages_ui.drafts.address = "docs.example.org".to_string();
    go(&mut ws, PagesAct::SaveAddress);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-address-exists"));
    ws.pages_ui.drafts.address = "Site.Example.org".to_string();
    go(&mut ws, PagesAct::SaveAddress);
    assert_eq!(ws.workspace.page(&id).map(|p| p.address.as_str()), Some("site.example.org"));
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_link_is_read_the_part_that_opens_the_page_goes_to_the_key_store_and_the_text_is_cleared() {
    let id = {
        let ws = window();
        page(&ws, "Handbook")
    };
    let mut ws = with_sheet(PageSheet::Link { id: id.clone() });
    ws.pages_ui.drafts.link = LINK.to_string();
    let out = go(&mut ws, PagesAct::SaveLink);
    assert!(ws.pages_ui.drafts.link.is_empty());
    assert_eq!(keeps(&out), vec![(format!("azlin-workspace-page-{id}"), true)]);
    assert!(out.contains(&Effect::Save));
    assert_eq!(ws.sheet, Sheet::None);
    assert!(ws.workspace.page(&id).is_some_and(|p| p.link.is_some()));
}

#[test]
fn a_link_that_is_refused_is_cleared_too_and_nothing_goes_to_the_key_store() {
    let id = {
        let ws = window();
        page(&ws, "Handbook")
    };
    let mut ws = with_sheet(PageSheet::Link { id: id.clone() });
    ws.pages_ui.drafts.link = "https://view.example.org/s/1#k=abc".to_string();
    let out = go(&mut ws, PagesAct::SaveLink);
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-link-key"));
    assert!(ws.pages_ui.drafts.link.is_empty());
    assert!(out.is_empty());
    assert!(ws.workspace.page(&id).is_some_and(|p| p.link.is_none()));
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Link { id }));
}

#[test]
fn leaving_the_link_sheet_lets_go_of_what_was_typed() {
    let mut ws = with_sheet(PageSheet::Link { id: "pag-1".to_string() });
    ws.pages_ui.drafts.link = LINK.to_string();
    go(&mut ws, PagesAct::Back(None));
    assert!(ws.pages_ui.drafts.link.is_empty());
    assert_eq!(ws.sheet, Sheet::None);
}

#[test]
fn a_phone_goes_back_to_the_page_after_a_sheet() {
    let mut ws = window();
    ws.phone = true;
    ws.open_section(Section::Pages);
    let id = page(&ws, "Company site");
    go(&mut ws, PagesAct::OpenPage(id.clone()));
    go(&mut ws, PagesAct::Sheet(PageSheet::Address { id: id.clone() }));
    ws.pages_ui.drafts.address = "site.example.org".to_string();
    go(&mut ws, PagesAct::SaveAddress);
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Page { id: id.clone() }));
    go(&mut ws, PagesAct::Sheet(PageSheet::Versions { id: id.clone() }));
    let behind = page_behind(&ws);
    go(&mut ws, PagesAct::Back(behind));
    assert_eq!(ws.sheet, Sheet::Pages(PageSheet::Page { id }));
}

#[test]
fn the_link_of_a_page_is_taken_out_and_the_key_store_forgets_it() {
    let mut ws = window();
    let id = page(&ws, "Product launch");
    let out = go(&mut ws, PagesAct::ClearLink(id.clone()));
    assert!(ws.workspace.page(&id).is_some_and(|p| p.link.is_none()));
    assert_eq!(keeps(&out), vec![(format!("azlin-workspace-page-{id}"), false)]);
}

// ---- pausing, versions, removing ----

#[test]
fn rolling_back_goes_one_version_back_and_the_last_one_says_there_is_no_older() {
    let mut ws = window();
    let id = page(&ws, "Product launch");
    assert_eq!(ws.workspace.page(&id).and_then(|p| p.live.clone()).as_deref(), Some("v2"));
    go(&mut ws, PagesAct::RollBack(id.clone()));
    assert_eq!(ws.workspace.page(&id).and_then(|p| p.live.clone()).as_deref(), Some("v1"));
    go(&mut ws, PagesAct::RollBack(id));
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-no-older"));
}

#[test]
fn a_version_is_made_live_by_its_label() {
    let mut ws = window();
    let id = page(&ws, "Company site");
    go(&mut ws, PagesAct::SetLive { page: id.clone(), label: "v2".to_string() });
    assert_eq!(ws.workspace.page(&id).and_then(|p| p.live.clone()).as_deref(), Some("v2"));
    go(&mut ws, PagesAct::SetLive { page: id, label: "v9".to_string() });
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-version-unknown"));
}

#[test]
fn a_page_is_removed_the_sheet_closes_and_the_key_store_forgets_its_link() {
    let mut ws = window();
    let id = page(&ws, "Old campaign");
    go(&mut ws, PagesAct::Sheet(PageSheet::Remove { id: id.clone() }));
    let out = go(&mut ws, PagesAct::RemovePage(id.clone()));
    assert!(ws.workspace.page(&id).is_none());
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(keeps(&out), vec![(format!("azlin-workspace-page-{id}"), false)]);
    assert!(out.contains(&Effect::Save));
}

#[test]
fn the_dns_lines_of_a_proxy_page_are_copied_as_zone_lines() {
    let mut ws = window();
    let id = page(&ws, "Company site");
    let out = go(&mut ws, PagesAct::CopyLines(id));
    let copied: Vec<&String> = out.iter().filter_map(|e| if let Effect::Copy(text) = e { Some(text) } else { None }).collect();
    assert_eq!(copied.len(), 1);
    assert!(copied[0].contains("www.example.org 300 IN A 198.51.100.31"), "{}", copied[0]);
    assert!(copied[0].contains("198.51.100.32"));
}

#[test]
fn the_dns_lines_of_a_page_that_has_none_say_why() {
    let mut ws = window();
    let id = page(&ws, "Product launch");
    let out = go(&mut ws, PagesAct::CopyLines(id));
    assert!(out.is_empty());
    assert_eq!(notice_key(&ws), Some("azworkspace-pages-address-needs-proxy"));
}

// ---- the lines to look at ----

#[test]
fn the_pages_that_need_a_look_are_lines_and_a_paused_page_is_not() {
    let ws = window();
    let found = lines(&ws);
    let names: Vec<&str> = found.iter().map(|l| l.source.as_str()).collect();
    assert_eq!(names, vec!["Documentation", "Press kit", "Handbook"], "a certificate soon, a VM that does not answer, no link");
    assert!(found.iter().all(|l| matches!(l.place, Place::Page(_)) && l.place.section() == Section::Pages));
    assert_eq!(found.iter().find(|l| l.source == "Press kit").map(|l| l.level), Some(Level::Fail));
}

#[test]
fn a_workspace_without_pages_has_no_page_lines() {
    let mut ws = window();
    ws.workspace.pages.list.clear();
    assert!(lines(&ws).is_empty());
}

#[test]
fn the_lines_of_the_window_hold_the_page_lines_and_a_press_on_one_opens_the_page() {
    let mut ws = window();
    let line = ws.lines().into_iter().find(|l| l.source == "Press kit").expect("a line");
    let _effects = crate::ws_actions::reduce(&mut ws, Act::Fix(line.id.clone()));
    assert_eq!(ws.section, Section::Pages);
    assert_eq!(ws.pages_ui.page, Some(page(&ws, "Press kit")));
}

/// The key of a share link was on its way to the key store, and the window closed: the link was kept without it.
#[test]
fn a_share_link_on_its_way_to_the_key_store_counts_and_holds_the_window() {
    let mut ws = window();
    let page = page(&ws, "Product launch");
    let mut out = Vec::new();
    carry_out(&mut ws, Out::KeepShare { page, part: None }, &mut out);
    assert_eq!((ws.running, ws.holds, keeps(&out).len()), (1, true, 1));
}
