use super::*;
use crate::{
    networks::networks_test::with_proxies,
    pages::PagesCtx,
    pages_net::{pages_net_test::{setup, staged}, Agreement},
};

const HOST: &str = "www.example.org";
const TODAY: u32 = 20_833;

fn site(proxy: &str, live: Option<u64>, staged: &[u64], rollout: Option<(u64, u8)>, previews: &[(u64, u64)]) -> ProxySite {
    ProxySite { proxy: proxy.to_string(), reachable: true, live, staged: staged.to_vec(), older: Vec::new(), rollout, previews: previews.to_vec(), bytes: 1, changed: 2, pinned: false, paused: false, memory_index_bytes: 0, memory_body_bytes: 0, app_cache_bytes: 0, troubles: Vec::new() }
}

fn down(proxy: &str) -> ProxySite {
    ProxySite { proxy: proxy.to_string(), ..ProxySite::default() }
}

fn read(network: &str, host: &str, proxies: Vec<ProxySite>) -> NetworkRead {
    NetworkRead { network: network.to_string(), sites: vec![SiteReport { host: host.to_string(), proxies }] }
}

fn the(ws: &Workspace, page: &str) -> Page {
    ws.page(page).expect("the page").clone()
}

#[test]
fn the_words_of_an_error_say_what_to_do_and_never_hold_the_text_of_a_program() {
    assert_eq!(PagesError::Unreachable.words().key, "azworkspace-pages-backend-unreachable");
    let not_built = PagesError::NotBuilt("rollout").words();
    assert_eq!((not_built.key.as_str(), not_built.get("what")), ("azworkspace-pages-backend-not-built", Some("rollout")));
    let refused = Words::new("azworkspace-pages-backend-no-site").arg("host", HOST);
    assert_eq!(PagesError::Refused(refused.clone()).words(), refused);
    let failed = PagesError::Failed("password=hunter2 at /root/.ssh".to_string());
    assert_eq!(failed.words(), Words::new("azworkspace-pages-backend-failed"));
    assert!(failed.to_string().contains("hunter2"), "the log has it");
    assert!(!format!("{}", PagesError::Unreachable).is_empty());
}

#[test]
fn a_delivery_is_complete_when_nobody_missed_it() {
    let all = Delivery { done: vec!["a".to_string(), "b".to_string()], missed: Vec::new(), ..Delivery::default() };
    assert!(all.complete());
    assert_eq!(all.words(&|p| p.to_string()), None);
    let some = Delivery { done: vec!["a".to_string()], missed: vec!["b".to_string(), "c".to_string()], ..Delivery::default() };
    assert!(!some.complete());
    let words = some.words(&|p| p.to_uppercase()).expect("a sentence");
    assert_eq!((words.key.as_str(), words.get("done"), words.get("total"), words.get("vms")), ("azworkspace-pages-delivery-missed", Some("1"), Some("3"), Some("B, C")));
}

#[test]
fn the_deliveries_of_several_networks_make_one() {
    let first = Delivery { done: vec!["a".to_string(), "b".to_string()], missed: vec!["c".to_string()], ..Delivery::default() };
    let second = Delivery { done: vec!["b".to_string(), "c".to_string(), "d".to_string()], missed: vec!["e".to_string()], ..Delivery::default() };
    let merged = Delivery::merged(&[first, second]);
    assert_eq!(merged.done, vec!["a".to_string(), "b".to_string(), "d".to_string()], "a machine that missed it in one network did not do it");
    assert_eq!(merged.missed, vec!["c".to_string(), "e".to_string()]);
    assert_eq!(Delivery::merged(&[]), Delivery::default());
}

#[test]
fn the_link_of_a_preview_is_not_in_its_debug_output() {
    let link = PreviewLink { url: Zeroizing::new("https://www.example.org/?azp-preview=abc123".to_string()), until: 9, delivery: Delivery::default() };
    let text = format!("{link:?}");
    assert!(!text.contains("abc123") && !text.contains("azp-preview") && text.contains("secret"), "{text}");
}

#[test]
fn what_a_machine_holds_becomes_what_the_page_keeps() {
    let report = site("proxy-1", Some(3), &[4, 5], Some((4, 25)), &[(4, 10), (5, 20)]).report(77);
    assert_eq!(report.proxy, "proxy-1");
    assert!(report.reachable);
    assert_eq!(report.live.as_deref(), Some("v3"));
    assert_eq!(report.staged, vec!["v4".to_string(), "v5".to_string()]);
    assert_eq!(report.rollout, Some(("v4".to_string(), 25)));
    assert_eq!((report.previews, report.at), (2, 77));
    let silent = down("proxy-2").report(77);
    assert!(!silent.reachable && silent.live.is_none() && silent.staged.is_empty());
}

#[test]
fn the_previews_of_a_site_are_one_for_each_version_the_longest_and_only_the_ones_in_force() {
    let report = SiteReport {
        host: HOST.to_string(),
        proxies: vec![
            site("proxy-1", Some(3), &[], None, &[(4, 500), (3, 90)]),
            site("proxy-2", Some(3), &[], None, &[(4, 700), (5, 800)]),
            down("proxy-3"),
            ProxySite { proxy: "proxy-4".to_string(), reachable: false, previews: vec![(6, 9_999)], ..ProxySite::default() },
        ],
    };
    let previews = report.previews(100);
    assert_eq!(previews, vec![Preview { version: "v4".to_string(), until: 700 }, Preview { version: "v5".to_string(), until: 800 }]);
    assert!(report.previews(800).is_empty());
}

#[test]
fn the_versions_that_the_machines_hold_are_those_of_all_that_answered() {
    let report = SiteReport { host: HOST.to_string(), proxies: vec![site("a", Some(3), &[4], None, &[]), site("b", Some(3), &[], Some((6, 5)), &[]), down("c")] };
    assert_eq!(report.held().into_iter().collect::<Vec<_>>(), [3, 4, 6]);
    let back = ProxySite { older: vec![1, 2], ..site("a", Some(3), &[], None, &[]) };
    assert_eq!(SiteReport { host: HOST.to_string(), proxies: vec![back] }.held().len(), 3);
    assert!(SiteReport { host: HOST.to_string(), proxies: vec![down("a")] }.held().is_empty());
}

// ---- taking in what the machines said ----

#[test]
fn what_the_machines_say_is_kept_as_reports_and_previews_without_a_change_of_the_page() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let rev = ws.pages.rev;
    let reads = [read("main", HOST, vec![site("proxy-1", Some(3), &[], None, &[(3, 5_000)]), site("proxy-2", Some(3), &[], None, &[(3, 6_000)])])];
    let unlisted = ws.note_sites(&reads, 1_000, TODAY, &limits);
    assert!(unlisted.is_empty());
    let now = the(&ws, &page);
    assert_eq!(now.reports.len(), 2);
    assert_eq!(now.reports[0].at, 1_000);
    assert_eq!(now.previews, vec![Preview { version: "v3".to_string(), until: 6_000 }]);
    assert_eq!(ws.pages.rev, rev, "nothing the company decided changed");
    assert_eq!(ws.page_agreement(&now), Agreement::All { count: 2 });
}

#[test]
fn versions_that_came_in_from_outside_are_added_and_wait() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let rev = ws.pages.rev;
    let reads = [read("main", HOST, vec![site("proxy-1", Some(3), &[4, 5], None, &[]), site("proxy-2", Some(3), &[4, 5], None, &[])])];
    ws.note_sites(&reads, 1_000, TODAY, &limits);
    let now = the(&ws, &page);
    assert_eq!(now.versions.iter().map(|v| v.label.as_str()).collect::<Vec<_>>(), vec!["v1", "v2", "v3", "v4", "v5"]);
    assert_eq!(now.versions[4].day, TODAY);
    assert_eq!((now.next_version, now.live.as_deref()), (6, Some("v3")));
    assert_eq!(now.staged_versions().len(), 2);
    assert!(ws.pages.rev > rev);
    let again = ws.pages.rev;
    ws.note_sites(&reads, 1_060, TODAY, &limits);
    assert_eq!(ws.pages.rev, again, "the same thing said twice changes nothing");
}

/// A build that no server took used its number up. A page that listed it offered it for "Roll back".
#[test]
fn a_number_that_no_machine_holds_is_no_version_of_the_page() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    ws.note_sites(&[read("main", HOST, vec![site("proxy-1", Some(6), &[], None, &[]), site("proxy-2", Some(6), &[], None, &[])])], 1_000, TODAY, &limits);
    let now = the(&ws, &page);
    assert_eq!(now.versions.iter().map(|v| v.label.as_str()).collect::<Vec<_>>(), ["v1", "v2", "v3", "v6"]);
    assert_eq!((now.next_version, now.older_than_live().map(|v| v.label.as_str())), (7, Some("v3")));
}

#[test]
fn a_release_by_a_job_makes_the_page_live_when_every_machine_says_so() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let reads = [read("main", HOST, vec![site("proxy-1", Some(5), &[], None, &[]), site("proxy-2", Some(5), &[], None, &[])])];
    ws.note_sites(&reads, 1_000, TODAY, &limits);
    assert_eq!(the(&ws, &page).live.as_deref(), Some("v5"));
}

#[test]
fn a_machine_that_did_not_answer_does_not_hold_the_page_back_and_one_that_differs_does() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let reads = [read("main", HOST, vec![site("proxy-1", Some(4), &[], None, &[]), down("proxy-2")])];
    ws.note_sites(&reads, 1_000, TODAY, &limits);
    assert_eq!(the(&ws, &page).live.as_deref(), Some("v4"), "the machine that answered says it");
    let split = [read("main", HOST, vec![site("proxy-1", Some(4), &[], None, &[]), site("proxy-2", Some(3), &[], None, &[])])];
    ws.note_sites(&split, 1_060, TODAY, &limits);
    assert_eq!(the(&ws, &page).live.as_deref(), Some("v4"), "no change while they differ");
    assert!(matches!(ws.page_agreement(ws.page(&page).expect("the page")), Agreement::Differs { .. }));
}

#[test]
fn a_rollout_on_the_machines_is_followed_and_its_end_too() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let running = [read("main", HOST, vec![site("proxy-1", Some(3), &[4], Some((4, 25)), &[]), site("proxy-2", Some(3), &[4], Some((4, 25)), &[])])];
    ws.note_sites(&running, 1_000, TODAY, &limits);
    assert_eq!(the(&ws, &page).rollout, Some(Rollout { version: "v4".to_string(), percent: 25, since: TODAY }));
    let later = [read("main", HOST, vec![site("proxy-1", Some(3), &[4], Some((4, 50)), &[]), site("proxy-2", Some(3), &[4], Some((4, 50)), &[])])];
    ws.note_sites(&later, 2_000, TODAY + 1, &limits);
    assert_eq!(the(&ws, &page).rollout, Some(Rollout { version: "v4".to_string(), percent: 50, since: TODAY }), "the day it began is kept");
    let ended = [read("main", HOST, vec![site("proxy-1", Some(4), &[], None, &[]), site("proxy-2", Some(4), &[], None, &[])])];
    ws.note_sites(&ended, 3_000, TODAY + 2, &limits);
    let now = the(&ws, &page);
    assert_eq!((now.rollout.is_none(), now.live.as_deref()), (true, Some("v4")));
}

#[test]
fn a_machine_that_does_not_have_the_rollout_keeps_the_page_from_changing_it() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let plan = ws.plan_page_rollout(&PagesCtx { actor: "anna@example.org", today: TODAY, limits: &limits }, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, TODAY, &limits).expect("noted");
    let split = [read("main", HOST, vec![site("proxy-1", Some(3), &[4], Some((4, 25)), &[]), site("proxy-2", Some(3), &[4], None, &[])])];
    ws.note_sites(&split, 1_000, TODAY, &limits);
    assert!(the(&ws, &page).rollout.is_some());
}

#[test]
fn a_site_nobody_listed_is_named_and_a_network_that_is_not_there_has_no_listed_site() {
    let (mut ws, _, _, _) = setup();
    let limits = Limits::default();
    let reads = [
        NetworkRead {
            network: "main".to_string(),
            sites: vec![
                SiteReport { host: "WWW.Example.org".to_string(), proxies: vec![site("proxy-1", Some(3), &[], None, &[])] },
                SiteReport { host: "old.example.org".to_string(), proxies: vec![site("proxy-1", Some(1), &[], None, &[])] },
            ],
        },
        read("ghost", HOST, vec![site("proxy-9", Some(1), &[], None, &[])]),
    ];
    assert_eq!(ws.note_sites(&reads, 1_000, TODAY, &limits), vec!["old.example.org".to_string(), HOST.to_string()]);
}

#[test]
fn many_versions_and_a_number_that_makes_no_sense_cannot_make_the_list_long() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits { page_versions: 5, ..Limits::default() };
    let many = [11, 12, 13, 14, 15, 16, 1_000_000];
    let reads = [read("main", HOST, vec![site("proxy-1", Some(3), &many, None, &[]), site("proxy-2", Some(3), &many, None, &[])])];
    ws.note_sites(&reads, 1_000, TODAY, &limits);
    let now = the(&ws, &page);
    assert_eq!(now.versions.len(), 5);
    assert_eq!(now.versions.last().map(|v| v.label.as_str()), Some("v1000000"));
    assert!(now.versions.iter().any(|v| v.label == "v3"), "the live version stays");
    assert_eq!(now.next_version, 1_000_001);
    let huge = [read("main", HOST, vec![site("proxy-1", Some(3), &[u64::MAX], None, &[])])];
    ws.note_sites(&huge, 2_000, TODAY, &limits);
    assert!(the(&ws, &page).versions.len() <= 5);
}

#[test]
fn a_network_that_was_not_read_keeps_what_the_page_knew_of_its_machines() {
    let (mut ws, ids, _, page) = setup();
    let limits = Limits::default();
    let c = PagesCtx { actor: "anna@example.org", today: TODAY, limits: &limits };
    let edge = ws.add_network(&c, "edge", NetworkKind::Pages).expect("edge").id;
    ws.set_network_member(&c, &edge, &ids[2], true).expect("a member");
    ws.set_page_network(&c, &page, &edge, true).expect("served by edge too");
    let both = [
        read("main", HOST, vec![site("proxy-1", Some(3), &[], None, &[]), site("proxy-2", Some(3), &[], None, &[])]),
        read("edge", HOST, vec![site("proxy-3", Some(3), &[], None, &[(3, 9_000)])]),
    ];
    ws.note_sites(&both, 1_000, TODAY, &limits);
    assert_eq!(the(&ws, &page).reports.len(), 3);
    let only_main = [read("main", HOST, vec![site("proxy-1", Some(3), &[], None, &[]), site("proxy-2", Some(3), &[], None, &[])])];
    ws.note_sites(&only_main, 2_000, TODAY, &limits);
    let now = the(&ws, &page);
    assert_eq!(now.reports.len(), 3, "the machine of the other network is still known");
    assert_eq!(now.reports.iter().find(|r| r.proxy == "proxy-3").map(|r| r.at), Some(1_000));
    assert_eq!(now.reports.iter().find(|r| r.proxy == "proxy-1").map(|r| r.at), Some(2_000));
    assert_eq!(now.previews, vec![Preview { version: "v3".to_string(), until: 9_000 }], "and its preview");
}

#[test]
fn a_page_without_a_network_is_left_alone() {
    let (mut ws, _) = with_proxies();
    let limits = Limits::default();
    let c = PagesCtx { actor: "anna@example.org", today: TODAY, limits: &limits };
    let page = ws.add_page(&c, "Company site", "Site.sdt", crate::pages::PageMode::Proxy).expect("a page").id;
    ws.set_page_address(&c, &page, HOST).expect("an address");
    let reads = [read("main", HOST, vec![site("proxy-1", Some(3), &[], None, &[])])];
    ws.note_sites(&reads, 1_000, TODAY, &limits);
    assert!(the(&ws, &page).reports.is_empty() && the(&ws, &page).versions.is_empty());
}

#[test]
fn a_machine_that_may_have_done_it_is_neither_done_nor_missed() {
    let unsure = Delivery { done: vec!["a".to_string()], missed: Vec::new(), unsure: vec!["b".to_string()], ..Delivery::default() };
    assert!(!unsure.complete());
    assert_eq!(unsure.unconfirmed(), ["b"]);
    assert_eq!(unsure.words(&str::to_uppercase).unwrap().key, "azworkspace-pages-delivery-unsure");
    let missed = Delivery { done: vec!["b".to_string()], missed: vec!["c".to_string()], unsure: vec!["a".to_string()], ..Delivery::default() };
    let all = Delivery::merged(&[unsure, missed]);
    assert_eq!((all.done.len(), all.missed.as_slice(), all.unsure.as_slice()), (0, &["c".to_string()][..], &["b".to_string(), "a".to_string()][..]), "a trouble of one part stays");
    assert_eq!(all.words(&str::to_uppercase).unwrap().key, "azworkspace-pages-delivery-missed-and-unsure");
}
