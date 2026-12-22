use super::*;
use crate::admin_model::{sample, NewServer};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";
const TODAY: u32 = 20_833;
const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> PagesCtx<'a> {
    PagesCtx { actor, today: TODAY, limits }
}

/// The sample workspace with three Pages VMs: their ids.
fn with_vms() -> (Workspace, Vec<Id>) {
    let limits = Limits::default();
    let mut ws = sample();
    let mut ids = Vec::new();
    for (name, host) in [("proxy-1", "198.51.100.11"), ("proxy-2", "198.51.100.12"), ("proxy-3", "198.51.100.13")] {
        let new = NewServer { name: name.to_string(), host: host.to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Pages] };
        ids.push(ws.add_server(new, &limits).expect("a Pages VM").id);
    }
    (ws, ids)
}

/// A workspace with one page of the given mode: its id.
fn with_page(mode: PageMode) -> (Workspace, Vec<Id>, Id) {
    let (mut ws, vms) = with_vms();
    let limits = Limits::default();
    let id = ws.add_page(&ctx(ANNA, &limits), "Company site", "Site.sdt", mode).expect("a page").id;
    (ws, vms, id)
}

fn key(result: Outcome<impl std::fmt::Debug>) -> String {
    result.expect_err("a refusal").key
}

fn live(ws: &Workspace, id: &str) -> Option<String> {
    ws.page(id).and_then(|p| p.live.clone())
}

// ---- adding a page ----

#[test]
fn a_page_starts_with_no_address_no_vm_no_link_and_no_version() {
    let (ws, _, id) = with_page(PageMode::Proxy);
    let page = ws.page(&id).expect("the page");
    assert_eq!((page.name.as_str(), page.file.as_str(), page.mode), ("Company site", "Site.sdt", PageMode::Proxy));
    assert!(page.address.is_empty() && page.vms.is_empty() && page.link.is_none());
    assert!(page.versions.is_empty() && page.live.is_none() && page.follow_newest && !page.paused);
    assert_eq!(page.added_on, TODAY);
    assert_eq!(ws.pages.rev, 1);
}

#[test]
fn a_page_without_a_name_is_named_after_its_file() {
    let (mut ws, _) = with_vms();
    let limits = Limits::default();
    let id = ws.add_page(&ctx(ANNA, &limits), "  ", "Handbook.sdt", PageMode::Link).expect("a page").id;
    assert_eq!(ws.page(&id).map(|p| p.name.as_str()), Some("Handbook"));
}

#[test]
fn ids_are_numbered_one_after_the_other() {
    let (mut ws, _) = with_vms();
    let limits = Limits::default();
    let first = ws.add_page(&ctx(ANNA, &limits), "A", "A.sdt", PageMode::Link).expect("a page").id;
    let second = ws.add_page(&ctx(ANNA, &limits), "B", "B.sdt", PageMode::Link).expect("a page").id;
    assert_eq!((first.as_str(), second.as_str()), ("pag-1", "pag-2"));
}

#[test]
fn a_file_has_to_be_a_name_that_ends_in_sdt() {
    let (mut ws, _) = with_vms();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let mut add = |file: &str| key(ws.add_page(&c, "x", file, PageMode::Link));
    assert_eq!(add(""), "azworkspace-pages-file-empty");
    assert_eq!(add("   "), "azworkspace-pages-file-empty");
    assert_eq!(add("Site.pdf"), "azworkspace-pages-file-not-sdt");
    assert_eq!(add("Site"), "azworkspace-pages-file-not-sdt");
    assert_eq!(add(".sdt"), "azworkspace-pages-file-name");
    assert_eq!(add(" .sdt"), "azworkspace-pages-file-name");
    assert_eq!(add("../Site.sdt"), "azworkspace-pages-file-name");
    assert_eq!(add("dir/Site.sdt"), "azworkspace-pages-file-name");
    assert_eq!(add("dir\\Site.sdt"), "azworkspace-pages-file-name");
    assert_eq!(add("Si\nte.sdt"), "azworkspace-pages-file-name");
    assert!(ws.pages.list.is_empty());
    assert_eq!(ws.pages.rev, 0, "a refusal changes nothing");
}

#[test]
fn a_file_in_capitals_is_a_file() {
    let (mut ws, _) = with_vms();
    let limits = Limits::default();
    assert!(ws.add_page(&ctx(ANNA, &limits), "Old", "OLD.SDT", PageMode::Link).is_ok());
}

#[test]
fn a_file_name_over_its_cap_is_refused_with_the_cap() {
    let (mut ws, _) = with_vms();
    let limits = Limits { file_chars: 12, ..Limits::default() };
    let words = ws.add_page(&ctx(ANNA, &limits), "x", "A-very-long-name.sdt", PageMode::Link).expect_err("too long");
    assert_eq!((words.key.as_str(), words.get("max")), ("azworkspace-pages-file-too-long", Some("12")));
    assert!(ws.add_page(&ctx(ANNA, &limits), "x", "Site.sdt", PageMode::Link).is_ok(), "a name within the cap is fine");
}

#[test]
fn a_file_and_a_name_are_in_the_list_once_whatever_their_capitals() {
    let (mut ws, _, _) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let words = ws.add_page(&c, "Other", "site.SDT", PageMode::Link).expect_err("the same file");
    assert_eq!((words.key.as_str(), words.get("file")), ("azworkspace-pages-file-exists", Some("site.SDT")));
    assert_eq!(key(ws.add_page(&c, "COMPANY SITE", "Other.sdt", PageMode::Link)), "azworkspace-pages-name-exists");
    assert_eq!(ws.pages.list.len(), 1);
}

#[test]
fn the_list_of_pages_is_held_to_its_cap() {
    let (mut ws, _) = with_vms();
    let limits = Limits { pages: 2, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    ws.add_page(&c, "A", "A.sdt", PageMode::Link).expect("one");
    ws.add_page(&c, "B", "B.sdt", PageMode::Link).expect("two");
    let words = ws.add_page(&c, "C", "C.sdt", PageMode::Link).expect_err("full");
    assert_eq!((words.key.as_str(), words.get("max")), ("azworkspace-pages-limit-pages", Some("2")));
}

#[test]
fn a_name_over_its_cap_is_cut_and_says_so() {
    let (mut ws, _) = with_vms();
    let limits = Limits { name_chars: 5, ..Limits::default() };
    let added = ws.add_page(&ctx(ANNA, &limits), "Company site", "Site.sdt", PageMode::Link).expect("a page");
    assert_eq!(ws.page(&added.id).map(|p| p.name.as_str()), Some("Compa"));
    assert_eq!(added.notes.first().map(|w| w.key.as_str()), Some("azworkspace-limit-name"));
}

#[test]
fn only_somebody_who_may_manage_servers_changes_pages() {
    let (mut ws, vms, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let before = ws.clone();
    let c = ctx(BEN, &limits);
    assert_eq!(key(ws.add_page(&c, "x", "X.sdt", PageMode::Link)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.rename_page(&c, &id, "x")), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.set_page_mode(&c, &id, PageMode::Link)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.set_page_address(&c, &id, "www.example.org")), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.set_page_vm(&c, &id, &vms[0], true)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.set_page_link(&c, &id, "https://v.example.org#k=1")), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.clear_page_link(&c, &id)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.set_page_paused(&c, &id, true)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.set_page_live(&c, &id, "v1")), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.roll_back_page(&c, &id)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.remove_page(&c, &id)), "azworkspace-pages-not-allowed");
    assert_eq!(ws, before, "nothing changed");
}

#[test]
fn somebody_who_is_nobody_of_the_workspace_may_not() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let words = ws.remove_page(&ctx("eve@example.net", &limits), &id).expect_err("a stranger");
    assert_eq!(words.key, "azworkspace-model-unknown");
    assert!(ws.page(&id).is_some());
}

#[test]
fn a_page_that_is_not_there_is_said_so_by_every_command() {
    let (mut ws, vms) = with_vms();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let gone = "pag-99";
    assert_eq!(key(ws.rename_page(&c, gone, "x")), "azworkspace-pages-unknown");
    assert_eq!(key(ws.set_page_mode(&c, gone, PageMode::Link)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.set_page_address(&c, gone, "www.example.org")), "azworkspace-pages-unknown");
    assert_eq!(key(ws.set_page_vm(&c, gone, &vms[0], true)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.set_page_link(&c, gone, "x")), "azworkspace-pages-unknown");
    assert_eq!(key(ws.clear_page_link(&c, gone)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.set_page_paused(&c, gone, true)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.set_page_live(&c, gone, "v1")), "azworkspace-pages-unknown");
    assert_eq!(key(ws.roll_back_page(&c, gone)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.remove_page(&c, gone)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.note_page_version(gone, TODAY, &limits)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.note_page_certificate(gone, None)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.note_page_checks(gone, Vec::new(), 0)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.page_wanted(gone)), "azworkspace-pages-unknown");
}

// ---- rename, remove ----

#[test]
fn a_page_is_renamed_and_the_name_is_not_taken_twice() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.add_page(&c, "Docs", "Docs.sdt", PageMode::Link).expect("another");
    assert_eq!(key(ws.rename_page(&c, &id, "docs")), "azworkspace-pages-name-exists");
    assert_eq!(key(ws.rename_page(&c, &id, "  ")), "azworkspace-pages-name-empty");
    ws.rename_page(&c, &id, "COMPANY SITE").expect("its own name again, in capitals");
    ws.rename_page(&c, &id, "Our site").expect("a new name");
    assert_eq!(ws.page(&id).map(|p| p.name.as_str()), Some("Our site"));
}

#[test]
fn a_page_is_taken_out_of_the_list() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let rev = ws.pages.rev;
    ws.remove_page(&ctx(ANNA, &limits), &id).expect("removed");
    assert!(ws.page(&id).is_none() && ws.pages.list.is_empty());
    assert_eq!(ws.pages.rev, rev + 1);
    assert_eq!(key(ws.remove_page(&ctx(ANNA, &limits), &id)), "azworkspace-pages-unknown", "twice is no page");
}

// ---- the mode ----

#[test]
fn going_from_proxy_to_link_drops_the_address_and_the_vms_and_says_so() {
    let (mut ws, vms, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_address(&c, &id, "www.example.org").expect("an address");
    ws.set_page_vm(&c, &id, &vms[0], true).expect("a vm");
    let notes = ws.set_page_mode(&c, &id, PageMode::Link).expect("the mode");
    assert_eq!(notes.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), vec!["azworkspace-pages-mode-cleared-proxy"]);
    let page = ws.page(&id).expect("the page");
    assert!(page.address.is_empty() && page.vms.is_empty() && page.cert_until.is_none());
}

#[test]
fn going_from_link_to_proxy_drops_the_share_link_and_says_so() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_link(&c, &id, &format!("https://view.example.org/s/1#k={KEY}")).expect("a link");
    let notes = ws.set_page_mode(&c, &id, PageMode::Proxy).expect("the mode");
    assert_eq!(notes.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(), vec!["azworkspace-pages-mode-cleared-link"]);
    assert!(ws.page(&id).is_some_and(|p| p.link.is_none() && p.mode == PageMode::Proxy));
}

#[test]
fn a_switch_that_drops_nothing_says_nothing_and_the_same_mode_changes_nothing() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let rev = ws.pages.rev;
    assert!(ws.set_page_mode(&c, &id, PageMode::Link).expect("the same").is_empty());
    assert_eq!(ws.pages.rev, rev, "no change, no new number");
    assert!(ws.set_page_mode(&c, &id, PageMode::Proxy).expect("the other").is_empty());
    assert_eq!(ws.pages.rev, rev + 1);
}

// ---- the address ----

#[test]
fn an_address_is_kept_in_lower_case_and_replaced_by_the_next() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_address(&c, &id, " WWW.Example.org. ").expect("an address");
    assert_eq!(ws.page(&id).map(|p| p.address.as_str()), Some("www.example.org"));
    ws.set_page_address(&c, &id, "site.example.org").expect("another");
    assert_eq!(ws.page(&id).map(|p| p.address.as_str()), Some("site.example.org"));
}

#[test]
fn an_address_has_to_be_a_name_a_visitor_can_type() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert_eq!(key(ws.set_page_address(&c, &id, "")), "azworkspace-pages-address-empty");
    assert_eq!(key(ws.set_page_address(&c, &id, "  ")), "azworkspace-pages-address-empty");
    for text in ["localhost", "198.51.100.7", "my_site.example.org", "a..example.org", "https://www.example.org", "www.example.org/x", "ww w.example.org"] {
        let words = ws.set_page_address(&c, &id, text).expect_err(text);
        assert_eq!(words.key, "azworkspace-pages-address-invalid", "{text}");
        assert_eq!(words.get("name"), Some(text.trim()));
    }
    assert!(ws.page(&id).is_some_and(|p| p.address.is_empty()));
}

#[test]
fn an_address_belongs_to_one_page() {
    let (mut ws, _, first) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let second = ws.add_page(&c, "Docs", "Docs.sdt", PageMode::Proxy).expect("a page").id;
    ws.set_page_address(&c, &first, "www.example.org").expect("an address");
    let words = ws.set_page_address(&c, &second, "WWW.example.org").expect_err("taken");
    assert_eq!((words.key.as_str(), words.get("name")), ("azworkspace-pages-address-exists", Some("www.example.org")));
    ws.set_page_address(&c, &first, "www.example.org").expect("the page's own address again");
}

#[test]
fn a_link_page_has_no_address() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    assert_eq!(key(ws.set_page_address(&ctx(ANNA, &limits), &id, "www.example.org")), "azworkspace-pages-address-needs-proxy");
}

// ---- the VMs ----

#[test]
fn a_pages_vm_serves_a_page_once_and_leaves_it() {
    let (mut ws, vms, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_vm(&c, &id, &vms[0], true).expect("on");
    ws.set_page_vm(&c, &id, &vms[1], true).expect("on");
    let rev = ws.pages.rev;
    ws.set_page_vm(&c, &id, &vms[0], true).expect("on again");
    assert_eq!(ws.pages.rev, rev, "already there: no change");
    assert_eq!(ws.page(&id).map(|p| p.vms.clone()), Some(vec![vms[0].clone(), vms[1].clone()]));
    ws.set_page_vm(&c, &id, &vms[0], false).expect("off");
    ws.set_page_vm(&c, &id, &vms[0], false).expect("off again");
    assert_eq!(ws.page(&id).map(|p| p.vms.clone()), Some(vec![vms[1].clone()]));
}

#[test]
fn only_a_pages_vm_may_serve_a_page() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let mail = ws.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("the mail server");
    assert_eq!(key(ws.set_page_vm(&c, &id, &mail, true)), "azworkspace-pages-vm-not-a-vm");
    assert_eq!(key(ws.set_page_vm(&c, &id, "srv-99", true)), "azworkspace-pages-vm-not-a-vm");
    assert!(ws.page(&id).is_some_and(|p| p.vms.is_empty()));
}

#[test]
fn a_link_page_has_no_vm() {
    let (mut ws, vms, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    assert_eq!(key(ws.set_page_vm(&ctx(ANNA, &limits), &id, &vms[0], true)), "azworkspace-pages-vm-needs-proxy");
}

#[test]
fn the_vms_of_one_page_are_held_to_their_cap() {
    let (mut ws, vms, id) = with_page(PageMode::Proxy);
    let limits = Limits { page_vms: 2, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    ws.set_page_vm(&c, &id, &vms[0], true).expect("one");
    ws.set_page_vm(&c, &id, &vms[1], true).expect("two");
    let words = ws.set_page_vm(&c, &id, &vms[2], true).expect_err("full");
    assert_eq!((words.key.as_str(), words.get("max")), ("azworkspace-pages-limit-vms", Some("2")));
    ws.set_page_vm(&c, &id, &vms[1], false).expect("one goes");
    ws.set_page_vm(&c, &id, &vms[2], true).expect("room again");
}

// ---- the share link ----

#[test]
fn a_share_link_is_read_into_the_page_and_the_part_that_opens_it_is_handed_back() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let part = ws.set_page_link(&ctx(ANNA, &limits), &id, &format!("https://view.example.org/s/ab12cd#k={KEY}")).expect("a link");
    assert_eq!(part.fragment(), format!("k={KEY}"));
    let link = ws.page(&id).and_then(|p| p.link.clone()).expect("the link");
    assert_eq!((link.visible.as_str(), link.tail.as_str(), link.store.as_str(), link.made_on), ("https://view.example.org/s/ab12cd", "cdef", "view.example.org", TODAY));
}

#[test]
fn the_saved_workspace_holds_no_digit_of_the_part_that_opens_the_page() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    ws.set_page_link(&ctx(ANNA, &limits), &id, &format!("https://view.example.org/s/ab12cd#k={KEY}")).expect("a link");
    let saved = serde_json::to_string(&ws).expect("saved");
    assert!(!saved.contains(&KEY[..32]) && !saved.contains("#k="), "{saved}");
}

#[test]
fn a_link_that_is_refused_changes_nothing_and_a_proxy_page_takes_none() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_link(&c, &id, &format!("https://view.example.org/s/1#k={KEY}")).expect("a link");
    let before = ws.clone();
    assert_eq!(key(ws.set_page_link(&c, &id, "https://view.example.org/s/2")), "azworkspace-pages-link-no-key");
    assert_eq!(ws, before, "the old link stays when the new one is refused");
    ws.set_page_mode(&c, &id, PageMode::Proxy).expect("proxy");
    assert_eq!(key(ws.set_page_link(&c, &id, &format!("https://view.example.org/s/1#k={KEY}"))), "azworkspace-pages-link-needs-link");
}

#[test]
fn a_share_link_is_replaced_by_the_next_and_taken_out() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_link(&c, &id, &format!("https://view.example.org/s/1#k={KEY}")).expect("a link");
    ws.set_page_link(&c, &id, &format!("https://view.example.org/s/2#k={KEY}")).expect("another");
    assert_eq!(ws.page(&id).and_then(|p| p.link.as_ref()).map(|l| l.visible.as_str()), Some("https://view.example.org/s/2"));
    let rev = ws.pages.rev;
    ws.clear_page_link(&c, &id).expect("out");
    assert!(ws.page(&id).is_some_and(|p| p.link.is_none()));
    ws.clear_page_link(&c, &id).expect("out again");
    assert_eq!(ws.pages.rev, rev + 1, "only the first one changed anything");
}

// ---- pausing ----

#[test]
fn a_page_is_paused_and_served_again() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let rev = ws.pages.rev;
    ws.set_page_paused(&c, &id, false).expect("no change");
    assert_eq!(ws.pages.rev, rev);
    ws.set_page_paused(&c, &id, true).expect("paused");
    assert!(ws.page(&id).is_some_and(|p| p.paused));
    assert_eq!(ws.page_rows(TODAY)[0].state.key, "azworkspace-pages-state-paused");
    ws.set_page_paused(&c, &id, false).expect("served");
    assert!(ws.page(&id).is_some_and(|p| !p.paused));
}

// ---- versions ----

#[test]
fn versions_are_numbered_and_the_newest_is_live() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    assert_eq!(ws.note_page_version(&id, TODAY, &limits).expect("v"), "v1");
    assert_eq!(ws.note_page_version(&id, TODAY + 1, &limits).expect("v"), "v2");
    assert_eq!(live(&ws, &id).as_deref(), Some("v2"));
    let page = ws.page(&id).expect("the page");
    assert_eq!(page.versions.iter().map(|v| (v.label.as_str(), v.day)).collect::<Vec<_>>(), vec![("v1", TODAY), ("v2", TODAY + 1)]);
}

#[test]
fn rolling_back_goes_one_version_back_at_a_time_and_stops_at_the_first() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    for day in 0..3 {
        ws.note_page_version(&id, TODAY + day, &limits).expect("v");
    }
    assert_eq!(ws.roll_back_page(&c, &id).expect("back"), "v2");
    assert_eq!(ws.roll_back_page(&c, &id).expect("back"), "v1");
    assert_eq!(key(ws.roll_back_page(&c, &id)), "azworkspace-pages-no-older");
    assert_eq!(live(&ws, &id).as_deref(), Some("v1"));
}

#[test]
fn a_page_without_a_version_cannot_be_rolled_back() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    assert_eq!(key(ws.roll_back_page(&ctx(ANNA, &limits), &id)), "azworkspace-pages-no-older");
}

#[test]
fn after_a_roll_back_a_version_that_comes_in_does_not_take_its_place() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.note_page_version(&id, TODAY, &limits).expect("v1");
    ws.note_page_version(&id, TODAY, &limits).expect("v2");
    ws.roll_back_page(&c, &id).expect("back");
    ws.note_page_version(&id, TODAY, &limits).expect("v3");
    assert_eq!(live(&ws, &id).as_deref(), Some("v1"), "the page stays where the person put it");
    assert_eq!(ws.page(&id).map(|p| p.versions.len()), Some(3));
    ws.set_page_live(&c, &id, "v3").expect("the newest");
    ws.note_page_version(&id, TODAY, &limits).expect("v4");
    assert_eq!(live(&ws, &id).as_deref(), Some("v4"), "the newest picked: the page follows again");
}

#[test]
fn a_version_that_is_not_in_the_list_cannot_be_made_live() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    ws.note_page_version(&id, TODAY, &limits).expect("v1");
    let words = ws.set_page_live(&ctx(ANNA, &limits), &id, "v7").expect_err("not there");
    assert_eq!((words.key.as_str(), words.get("version")), ("azworkspace-pages-version-unknown", Some("v7")));
}

#[test]
fn the_list_of_versions_keeps_the_newest_and_the_live_one() {
    let (mut ws, _, id) = with_page(PageMode::Proxy);
    let limits = Limits { page_versions: 3, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    for _ in 0..3 {
        ws.note_page_version(&id, TODAY, &limits).expect("v");
    }
    ws.set_page_live(&c, &id, "v1").expect("the oldest live");
    ws.note_page_version(&id, TODAY, &limits).expect("v4");
    ws.note_page_version(&id, TODAY, &limits).expect("v5");
    let labels: Vec<&str> = ws.page(&id).map(|p| p.versions.iter().map(|v| v.label.as_str()).collect()).unwrap_or_default();
    assert_eq!(labels, vec!["v1", "v4", "v5"], "the live one stays, the oldest of the others go");
    assert_eq!(live(&ws, &id).as_deref(), Some("v1"));
}

// ---- the state of a page ----

fn set_checks(ws: &mut Workspace, vm: &str, level: Option<Level>) {
    if let Some(server) = ws.server_mut(vm) {
        server.checks = level.map(|l| Check::new("report", l, Words::new("azworkspace-pages-vm-reporting"))).into_iter().collect();
    }
}

/// A Proxy page with an address, the first VM reporting and a live version.
fn served() -> (Workspace, Vec<Id>, Id) {
    let (mut ws, vms, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_address(&c, &id, "www.example.org").expect("an address");
    ws.set_page_vm(&c, &id, &vms[0], true).expect("a vm");
    set_checks(&mut ws, &vms[0], Some(Level::Ok));
    ws.note_page_version(&id, TODAY, &limits).expect("a version");
    ws.note_page_certificate(&id, Some(TODAY + 60)).expect("a certificate");
    (ws, vms, id)
}

fn state(ws: &Workspace, id: &str) -> (Level, String) {
    let (level, words) = ws.page_state(ws.page(id).expect("the page"), TODAY);
    (level, words.key)
}

#[test]
fn a_proxy_page_that_is_served_by_a_vm_that_reports_is_green() {
    let (ws, _, id) = served();
    assert_eq!(state(&ws, &id), (Level::Ok, "azworkspace-pages-state-proxy-ok".to_string()));
}

#[test]
fn a_proxy_page_says_what_is_missing_in_the_order_the_person_does_it() {
    let (mut ws, vms, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert_eq!(state(&ws, &id), (Level::Warn, "azworkspace-pages-state-no-address".to_string()));
    ws.set_page_address(&c, &id, "www.example.org").expect("an address");
    assert_eq!(state(&ws, &id), (Level::Warn, "azworkspace-pages-state-no-vm".to_string()));
    ws.set_page_vm(&c, &id, &vms[0], true).expect("a vm");
    assert_eq!(state(&ws, &id).1, "azworkspace-pages-state-vm-quiet", "a VM nobody heard from is not green");
    set_checks(&mut ws, &vms[0], Some(Level::Ok));
    assert_eq!(state(&ws, &id).1, "azworkspace-pages-state-no-version");
    ws.note_page_version(&id, TODAY, &limits).expect("a version");
    assert_eq!(state(&ws, &id), (Level::Ok, "azworkspace-pages-state-proxy-ok".to_string()));
}

#[test]
fn a_vm_that_does_not_answer_makes_the_page_red_and_names_it() {
    let (mut ws, vms, id) = served();
    set_checks(&mut ws, &vms[0], Some(Level::Fail));
    let (level, words) = ws.page_state(ws.page(&id).expect("the page"), TODAY);
    assert_eq!((level, words.key.as_str(), words.get("vm")), (Level::Fail, "azworkspace-pages-state-vm-down", Some("proxy-1")));
}

#[test]
fn the_worst_vm_decides_and_a_second_vm_that_reports_does_not_hide_it() {
    let (mut ws, vms, id) = served();
    let limits = Limits::default();
    ws.set_page_vm(&ctx(ANNA, &limits), &id, &vms[1], true).expect("a second vm");
    set_checks(&mut ws, &vms[1], Some(Level::Fail));
    assert_eq!(state(&ws, &id).0, Level::Fail);
}

#[test]
fn the_certificate_warns_two_weeks_before_the_end_and_fails_after_it() {
    let (mut ws, _, id) = served();
    ws.note_page_certificate(&id, Some(TODAY + 15)).expect("far");
    assert_eq!(state(&ws, &id).0, Level::Ok);
    ws.note_page_certificate(&id, Some(TODAY + 14)).expect("near");
    let (level, words) = ws.page_state(ws.page(&id).expect("the page"), TODAY);
    assert_eq!((level, words.key.as_str(), words.get("days")), (Level::Warn, "azworkspace-pages-state-cert-soon", Some("14")));
    ws.note_page_certificate(&id, Some(TODAY)).expect("today");
    assert_eq!(state(&ws, &id).1, "azworkspace-pages-state-cert-soon");
    ws.note_page_certificate(&id, Some(TODAY - 1)).expect("past");
    assert_eq!(state(&ws, &id), (Level::Fail, "azworkspace-pages-state-cert-ended".to_string()));
    ws.note_page_certificate(&id, None).expect("unknown");
    assert_eq!(state(&ws, &id).0, Level::Ok, "no news of the certificate is no warning");
}

#[test]
fn a_look_that_found_the_page_not_answering_is_red_even_when_every_vm_is_green() {
    let (mut ws, _, id) = served();
    ws.note_page_checks(&id, vec![Check::new("answer", Level::Fail, Words::new("azworkspace-pages-state-no-answer"))], 1_800_000_000).expect("a look");
    assert_eq!(state(&ws, &id), (Level::Fail, "azworkspace-pages-state-no-answer".to_string()));
    assert_eq!(ws.page(&id).map(|p| p.checked_at), Some(1_800_000_000));
    ws.note_page_checks(&id, vec![Check::new("answer", Level::Warn, Words::new("azworkspace-pages-state-slow"))], 1).expect("a look");
    assert_eq!(state(&ws, &id), (Level::Warn, "azworkspace-pages-state-slow".to_string()));
}

#[test]
fn a_link_page_is_green_with_a_link_and_a_version_and_says_what_is_missing_without() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert_eq!(state(&ws, &id), (Level::Warn, "azworkspace-pages-state-no-link".to_string()));
    ws.set_page_link(&c, &id, &format!("https://view.example.org/s/1#k={KEY}")).expect("a link");
    assert_eq!(state(&ws, &id).1, "azworkspace-pages-state-no-version");
    ws.note_page_version(&id, TODAY, &limits).expect("a version");
    assert_eq!(state(&ws, &id), (Level::Ok, "azworkspace-pages-state-link-ok".to_string()));
}

#[test]
fn a_paused_page_is_a_warning_whatever_else_is_true() {
    let (mut ws, _, id) = served();
    let limits = Limits::default();
    ws.set_page_paused(&ctx(ANNA, &limits), &id, true).expect("paused");
    assert_eq!(state(&ws, &id), (Level::Warn, "azworkspace-pages-state-paused".to_string()));
}

// ---- the rows ----

#[test]
fn the_rows_say_the_names_of_the_vms_and_how_many_pages_each_serves() {
    let (mut ws, vms, id) = served();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_vm(&c, &id, &vms[1], true).expect("a second vm");
    let other = ws.add_page(&c, "Docs", "Docs.sdt", PageMode::Proxy).expect("a page").id;
    ws.set_page_vm(&c, &other, &vms[0], true).expect("a vm");
    let rows = ws.page_rows(TODAY);
    assert_eq!(rows[0].vms.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), vec!["proxy-1", "proxy-2"]);
    assert_eq!(rows[0].live.as_deref(), Some("v1"));
    let vm_rows = ws.pages_vm_rows();
    assert_eq!(vm_rows.iter().map(|r| r.pages).collect::<Vec<_>>(), vec![2, 1, 0]);
    assert_eq!(vm_rows[0].state.key, "azworkspace-pages-vm-state-ok");
    assert_eq!(vm_rows[1].state.key, "azworkspace-pages-vm-state-unknown", "no look yet");
    assert_eq!(vm_rows[0].host, "198.51.100.11");
}

#[test]
fn a_link_page_is_served_by_no_vm_and_the_vm_rows_do_not_count_it() {
    let (ws, _, _) = with_page(PageMode::Link);
    assert_eq!(ws.pages_vm_rows().iter().map(|r| r.pages).sum::<usize>(), 0);
}

#[test]
fn only_the_servers_with_the_role_are_pages_vms() {
    let (ws, vms) = with_vms();
    assert_eq!(ws.pages_vm_servers().iter().map(|s| s.id.clone()).collect::<Vec<_>>(), vms);
    assert!(ws.servers.iter().any(|s| s.roles.contains(&ServerRole::Mail)), "the mail server is not in the list");
}

// ---- the sentence of the proxy ----

#[test]
fn the_dialog_says_that_the_proxy_reads_the_page_in_clear_text() {
    let (ws, vms) = with_vms();
    let one = ws.clear_text_words(&vms[..1]).expect("one vm");
    assert_eq!((one.key.as_str(), one.get("vm")), ("azworkspace-pages-clear-text", Some("proxy-1")));
    let two = ws.clear_text_words(&vms[..2]).expect("two vms");
    assert_eq!((two.key.as_str(), two.get("vms")), ("azworkspace-pages-clear-text-many", Some("proxy-1, proxy-2")));
    assert!(ws.clear_text_words(&[]).is_none());
    assert!(ws.clear_text_words(&["srv-99".to_string()]).is_none(), "a VM that is gone is not named");
}

// ---- the DNS lines ----

#[test]
fn the_address_lines_are_one_per_vm_in_the_zone_of_the_company() {
    let (mut ws, vms, id) = served();
    let limits = Limits::default();
    ws.set_page_vm(&ctx(ANNA, &limits), &id, &vms[1], true).expect("a second vm");
    let wanted = ws.page_wanted(&id).expect("the lines");
    assert_eq!(wanted.zone, "example.org");
    assert_eq!(wanted.records.iter().map(|r| (r.fqdn.as_str(), r.value.as_str())).collect::<Vec<_>>(), vec![("www.example.org", "198.51.100.11"), ("www.example.org", "198.51.100.12")]);
}

#[test]
fn an_address_outside_every_domain_of_the_company_has_the_last_two_labels_as_its_zone() {
    let (mut ws, _, id) = served();
    let limits = Limits::default();
    ws.set_page_address(&ctx(ANNA, &limits), &id, "www.shop.other.net").expect("an address");
    assert_eq!(ws.page_zone("www.shop.other.net"), None);
    assert_eq!(ws.page_wanted(&id).expect("the lines").zone, "other.net");
}

#[test]
fn the_zone_is_the_longest_domain_of_the_company_that_holds_the_address() {
    let (mut ws, _, _) = served();
    let limits = Limits::default();
    ws.add_domain("shop.example.org", &limits).expect("a domain");
    assert_eq!(ws.page_zone("www.shop.example.org").as_deref(), Some("shop.example.org"));
    assert_eq!(ws.page_zone("shop.example.org").as_deref(), Some("shop.example.org"));
    assert_eq!(ws.page_zone("www.example.org").as_deref(), Some("example.org"));
    assert_eq!(ws.page_zone("notexample.org"), None, "a name that only ends in the same letters is not under it");
}

#[test]
fn a_page_with_no_address_or_no_vm_or_in_link_mode_has_no_lines() {
    let (mut ws, vms, id) = with_page(PageMode::Proxy);
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert_eq!(key(ws.page_wanted(&id)), "azworkspace-pages-address-empty");
    ws.set_page_address(&c, &id, "www.example.org").expect("an address");
    assert_eq!(key(ws.page_wanted(&id)), "azworkspace-pages-state-no-vm");
    ws.set_page_vm(&c, &id, &vms[0], true).expect("a vm");
    assert!(ws.page_wanted(&id).is_ok());
    ws.set_page_mode(&c, &id, PageMode::Link).expect("link");
    assert_eq!(key(ws.page_wanted(&id)), "azworkspace-pages-address-needs-proxy");
}

// ---- when a machine goes ----

#[test]
fn a_server_that_is_removed_leaves_the_pages_that_it_served() {
    let (mut ws, vms, id) = served();
    let limits = Limits::default();
    ws.set_page_vm(&ctx(ANNA, &limits), &id, &vms[1], true).expect("a second vm");
    let rev = ws.pages.rev;
    assert!(ws.remove_server(&vms[0]));
    assert_eq!(ws.page(&id).map(|p| p.vms.clone()), Some(vec![vms[1].clone()]));
    assert_eq!(ws.pages.rev, rev + 1);
    assert!(ws.remove_server(&vms[2]));
    assert_eq!(ws.pages.rev, rev + 1, "a server no page used changes no page");
}

#[test]
fn a_runner_that_is_removed_takes_its_setting_with_it() {
    let limits = Limits::default();
    let mut ws = sample();
    let new = NewServer { name: "r".to_string(), host: "198.51.100.40".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
    let runner = ws.add_server(new, &limits).expect("a runner").id;
    let c = crate::runners::RunnersCtx { actor: ANNA, today: TODAY, limits: &limits };
    ws.set_team_offload(&c, &runner, true).expect("a setting");
    assert_eq!(ws.runners.settings.len(), 1);
    let rev = ws.runners.rev;
    assert!(ws.remove_server(&runner));
    assert!(ws.runners.settings.is_empty());
    assert_eq!(ws.runners.rev, rev + 1, "the signed settings are new");
}

// ---- after a load ----

#[test]
fn a_file_with_no_pages_loads_with_none() {
    let ws = sample();
    let mut json: serde_json::Value = serde_json::to_value(&ws).expect("json");
    json.as_object_mut().expect("an object").remove("pages");
    let loaded: Workspace = serde_json::from_value(json).expect("an old file");
    assert!(loaded.pages.list.is_empty());
    assert_eq!(loaded.pages.counter, 1);
}

#[test]
fn healing_repairs_what_a_damaged_file_holds_and_says_how_much() {
    let (mut ws, vms, id) = served();
    let limits = Limits::default();
    ws.set_page_vm(&ctx(ANNA, &limits), &id, &vms[1], true).expect("a second vm");
    let mail = ws.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()).expect("mail");
    if let Some(page) = ws.pages.list.first_mut() {
        page.vms.push(mail);
        page.vms.push("srv-99".to_string());
        page.vms.push(vms[0].clone());
        page.live = Some("v9".to_string());
        page.link = ws_link();
    }
    let notes = ws.heal_pages(&limits);
    assert_eq!(notes.first().map(|w| w.key.as_str()), Some("azworkspace-pages-heal"));
    let page = ws.page(&id).expect("the page");
    assert_eq!(page.vms, vec![vms[0].clone(), vms[1].clone()]);
    assert_eq!(page.live.as_deref(), Some("v1"), "a live version that is gone becomes the newest");
    assert!(page.link.is_none(), "a Proxy page has no share link");
    assert!(ws.heal_pages(&limits).is_empty(), "a healed workspace is healed");
}

fn ws_link() -> Option<ShareLink> {
    Some(ShareLink { visible: "https://view.example.org/s/1".to_string(), tail: "cdef".to_string(), store: "view.example.org".to_string(), made_on: TODAY })
}

#[test]
fn healing_clears_the_address_of_a_link_page_and_cuts_a_list_to_its_caps() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits { page_versions: 2, page_vms: 1, ..Limits::default() };
    for _ in 0..4 {
        ws.note_page_version(&id, TODAY, &limits).expect("v");
    }
    if let Some(page) = ws.pages.list.first_mut() {
        page.address = "www.example.org".to_string();
        page.versions.extend((0..3).map(|n| PageVersion { label: format!("x{n}"), day: TODAY }));
        page.live = Some("x2".to_string());
    }
    assert_eq!(ws.heal_pages(&limits).len(), 1);
    let page = ws.page(&id).expect("the page");
    assert!(page.address.is_empty());
    assert_eq!(page.versions.len(), 2);
    assert_eq!(page.live.as_deref(), Some("x2"));
    let few = Limits { pages: 0, ..Limits::default() };
    assert_eq!(ws.heal_pages(&few).len(), 1);
    assert!(ws.pages.list.is_empty());
}

#[test]
fn a_link_that_could_not_be_kept_is_dropped_by_the_report_and_its_store_name_is_the_pages() {
    let (mut ws, _, id) = with_page(PageMode::Link);
    let limits = Limits::default();
    ws.set_page_link(&ctx(ANNA, &limits), &id, &format!("https://view.example.org/s/1#k={KEY}")).expect("a link");
    let rev = ws.pages.rev;
    ws.drop_page_link(&id).expect("dropped");
    assert!(ws.page(&id).is_some_and(|p| p.link.is_none()));
    assert_eq!(ws.pages.rev, rev + 1);
    ws.drop_page_link(&id).expect("twice is nothing");
    assert_eq!(ws.pages.rev, rev + 1);
    assert_eq!(key(ws.drop_page_link("pag-99")), "azworkspace-pages-unknown");
    assert_eq!(crate::page_link::share_store_name(&id), "azlin-workspace-page-pag-1");
}

/// Nothing serves a Link page yet: a new page is none, and one that is there can be given servers.
#[test]
fn only_what_serves_a_page_is_offered() {
    assert_eq!(PageMode::OFFERED, [PageMode::Proxy]);
    assert_eq!(PageMode::Proxy.choices(), [PageMode::Proxy]);
    assert_eq!(PageMode::Link.choices(), [PageMode::Link, PageMode::Proxy]);
}
