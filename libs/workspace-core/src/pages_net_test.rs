use super::*;
use crate::{
    admin_model::Workspace,
    checks::Check,
    networks::networks_test::with_proxies,
    pages::PageMode,
};

const ANNA: &str = "anna@example.org";
const BEN: &str = "ben@example.org";
const TODAY: u32 = 20_833;
const HOST: &str = "www.example.org";

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> PagesCtx<'a> {
    PagesCtx { actor, today: TODAY, limits }
}

fn key<T: std::fmt::Debug>(result: Outcome<T>) -> String {
    result.expect_err("a refusal").key
}

/// Three servers with azproxy; the network `main` with the first two; a Proxy page at `www.example.org` served by `main` with the
/// versions v1 to v3 (v3 live). Returns the workspace, the servers, the network and the page.
pub(crate) fn setup() -> (Workspace, Vec<Id>, Id, Id) {
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let (mut ws, ids) = with_proxies();
    let net = ws.add_network(&c, "main", NetworkKind::Pages).expect("main").id;
    for id in &ids[..2] {
        ws.set_network_member(&c, &net, id, true).expect("a member");
    }
    let page = ws.add_page(&c, "Company site", "Site.sdt", PageMode::Proxy).expect("a page").id;
    ws.set_page_address(&c, &page, HOST).expect("an address");
    ws.set_page_network(&c, &page, &net, true).expect("served by main");
    for day in [10, 20, 30] {
        ws.note_page_version(&page, day, &limits).expect("a version");
    }
    (ws, ids, net, page)
}

/// The same, and the page holds new versions back; v4 came in and waits.
pub(crate) fn staged() -> (Workspace, Vec<Id>, Id, Id) {
    let limits = Limits::default();
    let (mut ws, ids, net, page) = setup();
    ws.note_page_mode(&page, true).expect("staged");
    ws.note_page_version(&page, 40, &limits).expect("v4");
    (ws, ids, net, page)
}

pub(crate) fn report(proxy: &str, live: &str, staged: &[&str], rollout: Option<(&str, u8)>) -> ProxyReport {
    ProxyReport {
        proxy: proxy.to_string(),
        reachable: true,
        live: Some(live.to_string()),
        staged: staged.iter().map(ToString::to_string).collect(),
        rollout: rollout.map(|(label, percent)| (label.to_string(), percent)),
        previews: 0,
        at: 1,
        pinned: false,
        paused: false,
        memory_index_bytes: 0,
        memory_body_bytes: 0,
        app_cache_bytes: 0,
        troubles: Vec::new(),
    }
}

fn the(ws: &Workspace, page: &str) -> Page {
    ws.page(page).expect("the page").clone()
}

#[test]
fn a_version_label_is_v_and_the_number() {
    assert_eq!(version_label(7), "v7");
    assert_eq!(version_number("v7"), Some(7));
    assert_eq!((version_number("7"), version_number("v"), version_number("vx"), version_number("v-1")), (None, None, None, None));
}

#[test]
fn the_machines_of_a_page_are_the_servers_of_its_networks() {
    let (mut ws, ids, net, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert_eq!(the(&ws, &page).vms, vec![ids[0].clone(), ids[1].clone()]);
    ws.set_network_member(&c, &net, &ids[2], true).expect("a third machine");
    assert_eq!(the(&ws, &page).vms.len(), 3, "the page follows the network");
    ws.set_network_member(&c, &net, &ids[0], false).expect("one leaves");
    assert_eq!(the(&ws, &page).vms, vec![ids[1].clone(), ids[2].clone()]);
    ws.set_page_network(&c, &page, &net, false).expect("not served by it any more");
    assert!(the(&ws, &page).vms.is_empty());
}

#[test]
fn a_page_with_networks_does_not_pick_machines_by_hand() {
    let (mut ws, ids, _, page) = setup();
    let limits = Limits::default();
    assert_eq!(key(ws.set_page_vm(&ctx(ANNA, &limits), &page, &ids[2], true)), "azworkspace-pages-vm-from-network");
}

#[test]
fn a_page_picks_networks_of_pages_machines_only() {
    let (mut ws, _, net, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let link = ws.add_page(&c, "Handbook", "Handbook.sdt", PageMode::Link).expect("a Link page").id;
    assert_eq!(key(ws.set_page_network(&c, &link, &net, true)), "azworkspace-pages-network-needs-proxy");
    assert_eq!(key(ws.set_page_network(&c, &page, "net-99", true)), "azworkspace-networks-unknown");
    let mesh = ws.add_network(&c, "mesh", NetworkKind::Runners).expect("a mesh").id;
    assert_eq!(key(ws.set_page_network(&c, &page, &mesh, true)), "azworkspace-networks-unknown");
    assert_eq!(key(ws.set_page_network(&c, "pag-99", &net, true)), "azworkspace-pages-unknown");
    assert_eq!(key(ws.set_page_network(&ctx(BEN, &limits), &page, &net, false)), "azworkspace-pages-not-allowed");
}

#[test]
fn a_page_has_at_most_so_many_networks() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits { page_networks: 1, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    let edge = ws.add_network(&c, "edge", NetworkKind::Pages).expect("edge").id;
    let error = ws.set_page_network(&c, &page, &edge, true).expect_err("full");
    assert_eq!((error.key.as_str(), error.get("max")), ("azworkspace-pages-limit-networks", Some("1")));
}

#[test]
fn putting_a_network_on_a_page_twice_changes_nothing() {
    let (mut ws, _, net, page) = setup();
    let limits = Limits::default();
    let rev = ws.pages.rev;
    ws.set_page_network(&ctx(ANNA, &limits), &page, &net, true).expect("again");
    assert_eq!(ws.pages.rev, rev);
}

#[test]
fn a_page_made_a_link_page_loses_its_networks_and_what_came_with_them() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, TODAY, &limits).expect("noted");
    ws.note_page_previews(&page, vec![Preview { version: "v4".to_string(), until: 9 }], &limits).expect("noted");
    ws.note_page_reports(&page, vec![report("proxy-1", "v3", &["v4"], None)], &limits).expect("noted");
    ws.set_page_mode(&c, &page, PageMode::Link).expect("a Link page");
    let page = the(&ws, &page);
    assert!(page.networks.is_empty() && page.rollout.is_none() && page.previews.is_empty() && page.reports.is_empty());
}

// ---- the plans ----

#[test]
fn every_plan_is_refused_to_somebody_who_may_not_and_for_a_page_that_cannot() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let b = ctx(BEN, &limits);
    assert_eq!(key(ws.plan_page_sites(&b, &page)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.plan_page_deploy(&b, &page)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.plan_page_rollout(&b, &page, "v2", 50)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.plan_page_rollback(&b, &page)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.plan_page_preview(&b, &page, "v2", 10)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.plan_page_mode(&b, &page, true)), "azworkspace-pages-not-allowed");
    assert_eq!(key(ws.plan_page_sites(&c, "pag-99")), "azworkspace-pages-unknown");
    let link = ws.add_page(&c, "Handbook", "Handbook.sdt", PageMode::Link).expect("a Link page").id;
    assert_eq!(key(ws.plan_page_sites(&c, &link)), "azworkspace-pages-rollout-needs-proxy");
    let bare = ws.add_page(&c, "Press kit", "Press.sdt", PageMode::Proxy).expect("a Proxy page").id;
    assert_eq!(key(ws.plan_page_sites(&c, &bare)), "azworkspace-pages-address-empty");
    ws.set_page_address(&c, &bare, "press.example.org").expect("an address");
    assert_eq!(key(ws.plan_page_sites(&c, &bare)), "azworkspace-pages-rollout-needs-network");
}

#[test]
fn a_network_without_a_machine_is_no_place_for_a_site() {
    let (mut ws, ids, net, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    for id in &ids[..2] {
        ws.set_network_member(&c, &net, id, false).expect("leaves");
    }
    assert_eq!(key(ws.plan_page_sites(&c, &page)), "azworkspace-pages-rollout-needs-network");
}

#[test]
fn a_site_is_the_address_on_each_network_that_serves_the_page() {
    let (mut ws, ids, net, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let edge = ws.add_network(&c, "edge", NetworkKind::Pages).expect("edge").id;
    ws.set_network_member(&c, &edge, &ids[2], true).expect("a member");
    ws.set_page_network(&c, &page, &edge, true).expect("served by edge too");
    let sites = ws.plan_page_sites(&c, &page).expect("the sites");
    assert_eq!(sites.iter().map(|s| (s.network.as_str(), s.host.as_str())).collect::<Vec<_>>(), vec![("main", HOST), ("edge", HOST)]);
    assert_eq!(sites[0].page, page);
    assert_eq!(sites[0].remove_command(), "azproxy site remove www.example.org --network main --yes");
    assert_eq!(sites[0].revoke_command(), "azproxy preview --site www.example.org --revoke --network main");
    assert_eq!(sites[0].list_command(), "azproxy site list --network main");
    assert_eq!(the(&ws, &page).vms.len(), 3);
    let one = ws.plan_page_unserve(&c, &page, &net).expect("the site on main");
    assert_eq!((one.network.as_str(), one.host.as_str()), ("main", HOST));
    assert_eq!(key(ws.plan_page_unserve(&c, &page, "net-99")), "azworkspace-networks-unknown");
}

#[test]
fn a_deploy_says_the_next_number_and_whether_the_version_waits() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plans = ws.plan_page_deploy(&c, &page).expect("a plan");
    assert_eq!(plans.len(), 1);
    assert_eq!((plans[0].version, plans[0].staged), (4, false));
    assert_eq!(plans[0].command(&DeploySource::Folder("/home/me/site".to_string())), "azproxy deploy /home/me/site --network main --site www.example.org");
    assert_eq!(plans[0].command(&DeploySource::Folder("my site".to_string())), "azproxy deploy 'my site' --network main --site www.example.org");
    assert_eq!(plans[0].command(&DeploySource::Sdt("Site.sdt".to_string())), "azproxy deploy Site.sdt --network main --site www.example.org");
    assert_eq!(DeploySource::Sdt("Site.sdt".to_string()).path(), "Site.sdt");
    let project = |output: &str| DeploySource::Project { folder: "blog".to_string(), framework: Framework::Astro, output: OutputFolder::typed(output) };
    assert_eq!(plans[0].command(&project("my dist")), "azproxy deploy blog --network main --site www.example.org --framework astro --output 'my dist'");
    assert_eq!(plans[0].command(&project("")), "azproxy deploy blog --network main --site www.example.org --framework astro");
    assert_eq!(project("").path(), "blog");
    assert_eq!(plans[0].commands(&project("")).len(), 1);
    // a PHP site is taken apart first, and what came of it is deployed
    let php = DeploySource::Php("my shop".to_string());
    assert_eq!(plans[0].commands(&php), ["azproxy package 'my shop' --site www.example.org", "azproxy deploy 'my shop/.azproxy/build' --network main --site www.example.org"]);
    assert_eq!(plans[0].pack_args(&php).expect("a command"), ["package", "my shop", "--site", "www.example.org"]);
    assert_eq!(php.path(), "my shop");
    ws.note_page_mode(&page, true).expect("staged");
    let waits = ws.plan_page_deploy(&c, &page).expect("a plan").remove(0);
    assert!(waits.staged, "a page that holds versions back");
    // without a share azproxy gives a new version to everybody, also on a site that holds versions back
    assert_eq!(waits.command(&DeploySource::Folder("site".to_string())), "azproxy deploy site --network main --site www.example.org --percent 0");
    assert_eq!(waits.command(&DeploySource::Sdt("Site.sdt".to_string())), "azproxy deploy Site.sdt --network main --site www.example.org --percent 0");
}

#[test]
fn a_deploy_while_a_rollout_runs_waits() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, TODAY, &limits).expect("noted");
    ws.note_page_mode(&page, false).expect("follows the newest again");
    assert!(ws.plan_page_deploy(&c, &page).expect("a plan")[0].staged);
}

#[test]
fn the_mode_of_a_site_is_staged_or_auto() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plans = ws.plan_page_mode(&c, &page, true).expect("a plan");
    assert_eq!(plans[0].command(), "azproxy site mode www.example.org staged --network main");
    assert_eq!(ws.plan_page_mode(&c, &page, false).expect("a plan")[0].command(), "azproxy site mode www.example.org auto --network main");
    assert!(the(&ws, &page).follow_newest);
    ws.note_page_mode(&page, true).expect("noted");
    assert!(!the(&ws, &page).follow_newest, "a new version waits");
    let rev = ws.pages.rev;
    ws.note_page_mode(&page, true).expect("again");
    assert_eq!(ws.pages.rev, rev, "nothing changed");
    ws.note_page_mode(&page, false).expect("noted");
    assert!(the(&ws, &page).follow_newest);
    assert_eq!(key(ws.note_page_mode("pag-99", true)), "azworkspace-pages-unknown");
}

#[test]
fn a_staged_version_waits_and_does_not_replace_the_live_one() {
    let (ws, _, _, page) = staged();
    let page = the(&ws, &page);
    assert_eq!(page.live.as_deref(), Some("v3"));
    assert_eq!(page.staged_versions().iter().map(|v| v.label.as_str()).collect::<Vec<_>>(), vec!["v4"]);
    assert_eq!(page.older_than_live().map(|v| v.label.as_str()), Some("v2"));
}

#[test]
fn a_rollout_plan_names_the_new_and_the_old_version_and_the_line() {
    let (ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plans = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan");
    assert_eq!(plans.len(), 1);
    assert_eq!((plans[0].label.as_str(), plans[0].new, plans[0].old, plans[0].percent), ("v4", 4, Some(3), 25));
    assert_eq!(plans[0].command(), "azproxy deploy --percent 25 --site www.example.org --version 4 --old 3 --network main");
    let all = ws.plan_page_rollout(&c, &page, "v4", 100).expect("everybody");
    assert_eq!(all[0].old, None);
    assert_eq!(all[0].command(), "azproxy deploy --percent 100 --site www.example.org --version 4 --network main");
}

#[test]
fn a_rollout_is_refused_when_it_makes_no_sense() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    assert_eq!(key(ws.plan_page_rollout(&c, &page, "v4", 0)), "azworkspace-pages-rollout-percent");
    assert_eq!(key(ws.plan_page_rollout(&c, &page, "v4", 101)), "azworkspace-pages-rollout-percent");
    assert_eq!(key(ws.plan_page_rollout(&c, &page, "v9", 50)), "azworkspace-pages-version-unknown");
    assert_eq!(key(ws.plan_page_rollout(&c, &page, "v3", 50)), "azworkspace-pages-rollout-same");
    assert!(ws.plan_page_rollout(&c, &page, "v3", 100).is_ok(), "all of them get the live version: nothing to share out, but allowed");
    ws.pages.get_mut(&page).expect("the page").live = None;
    assert_eq!(key(ws.plan_page_rollout(&c, &page, "v4", 50)), "azworkspace-pages-rollout-no-live");
    assert!(ws.plan_page_rollout(&c, &page, "v4", 100).is_ok(), "the first version needs no live one");
}

#[test]
fn the_steps_of_a_rollout_are_the_ones_the_screen_offers() {
    assert_eq!(ROLLOUT_STEPS, [5, 10, 25, 50, 75, 100]);
    assert_eq!(PREVIEW_MINUTES, (1, 10_080));
}

#[test]
fn a_rollout_the_machines_took_is_noted_with_its_history() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    let rev = ws.pages.rev;
    ws.note_page_rollout(&page, &plan, 100, &limits).expect("noted");
    assert!(ws.pages.rev > rev);
    let now = the(&ws, &page);
    assert_eq!(now.rollout, Some(Rollout { version: "v4".to_string(), percent: 25, since: 100 }));
    assert_eq!(now.live.as_deref(), Some("v3"), "the others keep the live version");
    assert_eq!(now.history, vec![RolloutEvent { day: 100, version: "v4".to_string(), percent: 25 }]);
    let more = ws.plan_page_rollout(&c, &page, "v4", 50).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &more, 101, &limits).expect("noted");
    let now = the(&ws, &page);
    assert_eq!(now.rollout.as_ref().map(|r| r.percent), Some(50));
    assert_eq!(now.history.len(), 2, "no event that takes anything back");
}

#[test]
fn a_rollout_of_another_version_takes_the_first_back_and_says_so() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let first = ws.plan_page_rollout(&c, &page, "v4", 10).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &first, 100, &limits).expect("noted");
    ws.note_page_version(&page, 101, &limits).expect("v5");
    let second = ws.plan_page_rollout(&c, &page, "v5", 5).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &second, 102, &limits).expect("noted");
    let now = the(&ws, &page);
    assert_eq!(now.rollout.as_ref().map(|r| (r.version.as_str(), r.percent)), Some(("v5", 5)));
    let history: Vec<(&str, u8)> = now.history.iter().map(|e| (e.version.as_str(), e.percent)).collect();
    assert_eq!(history, vec![("v4", 10), ("v4", 0), ("v5", 5)]);
}

#[test]
fn a_rollout_to_everybody_makes_the_version_live() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let some = ws.plan_page_rollout(&c, &page, "v4", 50).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &some, 100, &limits).expect("noted");
    let all = ws.plan_page_rollout(&c, &page, "v4", 100).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &all, 101, &limits).expect("noted");
    let now = the(&ws, &page);
    assert_eq!((now.live.as_deref(), now.rollout.is_none(), now.follow_newest), (Some("v4"), true, true));
    assert_eq!(now.history.last().map(|e| e.percent), Some(100));
}

#[test]
fn a_rollout_noted_for_a_version_the_page_does_not_have_is_refused() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let mut plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    plan.label = "v9".to_string();
    assert_eq!(key(ws.note_page_rollout(&page, &plan, 1, &limits)), "azworkspace-pages-version-unknown");
    assert_eq!(key(ws.note_page_rollout("pag-99", &plan, 1, &limits)), "azworkspace-pages-unknown");
    assert!(the(&ws, &page).rollout.is_none());
}

#[test]
fn the_history_keeps_the_newest_steps() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits { rollout_history: 3, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    for (day, percent) in [(1, 5), (2, 10), (3, 25), (4, 50), (5, 75)] {
        let plan = ws.plan_page_rollout(&c, &page, "v4", percent).expect("a plan").remove(0);
        ws.note_page_rollout(&page, &plan, day, &limits).expect("noted");
    }
    let days: Vec<u32> = the(&ws, &page).history.iter().map(|e| e.day).collect();
    assert_eq!(days, vec![3, 4, 5]);
}

#[test]
fn a_new_version_does_not_replace_the_live_one_while_a_rollout_runs() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, 1, &limits).expect("noted");
    ws.note_page_mode(&page, false).expect("follows the newest");
    ws.note_page_version(&page, 2, &limits).expect("v5");
    assert_eq!(the(&ws, &page).live.as_deref(), Some("v3"));
}

#[test]
fn a_version_that_leaves_the_list_takes_its_previews_with_it() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits { page_versions: 4, ..Limits::default() };
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, 1, &limits).expect("noted");
    ws.note_page_previews(&page, vec![Preview { version: "v1".to_string(), until: 9 }, Preview { version: "v4".to_string(), until: 9 }], &limits).expect("noted");
    ws.note_page_version(&page, 2, &limits).expect("v5");
    let now = the(&ws, &page);
    assert_eq!(now.versions.len(), 4);
    assert!(now.versions.iter().all(|v| v.label != "v1"), "the oldest went");
    assert_eq!(now.previews.iter().map(|p| p.version.as_str()).collect::<Vec<_>>(), vec!["v4"]);
    assert!(now.rollout.is_some(), "its version is still there");
}

// ---- rolling back ----

#[test]
fn a_rollback_goes_to_the_version_before_the_live_one_for_everybody() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plans = ws.plan_page_rollback(&c, &page).expect("a plan");
    assert_eq!((plans[0].label.as_str(), plans[0].new, plans[0].old, plans[0].percent), ("v2", 2, None, 100));
    assert_eq!(plans[0].command(), "azproxy deploy --percent 100 --site www.example.org --version 2 --network main");
    ws.note_page_rollout(&page, &plans[0], 50, &limits).expect("noted");
    let now = the(&ws, &page);
    assert_eq!(now.live.as_deref(), Some("v2"));
    assert!(!now.follow_newest, "the version that was left does not come back by itself");
    ws.note_page_version(&page, 51, &limits).expect("v4");
    assert_eq!(the(&ws, &page).live.as_deref(), Some("v2"));
}

#[test]
fn a_rollback_while_a_rollout_runs_goes_back_to_the_live_version() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, 1, &limits).expect("noted");
    let back = ws.plan_page_rollback(&c, &page).expect("a plan").remove(0);
    assert_eq!((back.label.as_str(), back.percent), ("v3", 100));
    ws.note_page_rollout(&page, &back, 2, &limits).expect("noted");
    let now = the(&ws, &page);
    assert_eq!((now.live.as_deref(), now.rollout.is_none()), (Some("v3"), true));
    assert_eq!(now.history.iter().map(|e| (e.version.as_str(), e.percent)).collect::<Vec<_>>(), vec![("v4", 25), ("v4", 0), ("v3", 100)]);
}

#[test]
fn a_rollback_with_nothing_before_is_refused() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    ws.set_page_live(&c, &page, "v1").expect("the first");
    assert_eq!(key(ws.plan_page_rollback(&c, &page)), "azworkspace-pages-no-older");
}

#[test]
fn the_old_rollback_of_the_model_cancels_a_running_rollout() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, 1, &limits).expect("noted");
    assert_eq!(ws.roll_back_page(&c, &page).expect("back"), "v3");
    assert!(the(&ws, &page).rollout.is_none());
    ws.note_page_rollout(&page, &plan, 2, &limits).expect("again");
    ws.set_page_live(&c, &page, "v2").expect("a version picked by hand");
    assert!(the(&ws, &page).rollout.is_none(), "picking the live version ends a rollout");
}

// ---- previews ----

#[test]
fn a_preview_plan_names_the_version_and_the_time_and_the_line_has_no_link() {
    let (ws, _, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let plans = ws.plan_page_preview(&c, &page, "v4", 30).expect("a plan");
    assert_eq!((plans[0].label.as_str(), plans[0].version, plans[0].minutes), ("v4", 4, 30));
    assert_eq!(plans[0].command(), "azproxy preview --site www.example.org --version 4 --minutes 30 --network main");
    assert!(!plans[0].command().contains("azp-preview"));
    assert_eq!(key(ws.plan_page_preview(&c, &page, "v9", 30)), "azworkspace-pages-version-unknown");
    for minutes in [0, 10_081] {
        let error = ws.plan_page_preview(&c, &page, "v4", minutes).expect_err("out of range");
        assert_eq!((error.key.as_str(), error.get("least"), error.get("most")), ("azworkspace-pages-preview-minutes", Some("1"), Some("10080")));
    }
    assert!(ws.plan_page_preview(&c, &page, "v4", 1).is_ok() && ws.plan_page_preview(&c, &page, "v4", 10_080).is_ok());
}

#[test]
fn the_previews_the_machines_hold_replace_what_the_page_knew_and_are_cut() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits { page_previews: 2, ..Limits::default() };
    let previews = vec![
        Preview { version: "v4".to_string(), until: 100 },
        Preview { version: "v9".to_string(), until: 100 },
        Preview { version: "v3".to_string(), until: 200 },
        Preview { version: "v2".to_string(), until: 300 },
    ];
    ws.note_page_previews(&page, previews, &limits).expect("noted");
    let now = the(&ws, &page);
    assert_eq!(now.previews.iter().map(|p| p.version.as_str()).collect::<Vec<_>>(), vec!["v4", "v3"], "an unknown version is left out, the list is cut");
    assert_eq!(now.live_previews(150).iter().map(|p| p.version.as_str()).collect::<Vec<_>>(), vec!["v3"]);
    assert!(now.live_previews(200).is_empty(), "it ends at its time");
    ws.note_page_previews(&page, Vec::new(), &limits).expect("none");
    assert!(the(&ws, &page).previews.is_empty());
}

// ---- what the machines said ----

#[test]
fn reports_of_machines_the_page_does_not_have_are_left_out() {
    let (mut ws, _, _, page) = setup();
    let limits = Limits::default();
    let reports = vec![report("proxy-1", "v3", &[], None), report("ghost", "v3", &[], None), report("proxy-3", "v3", &[], None)];
    ws.note_page_reports(&page, reports, &limits).expect("noted");
    assert_eq!(the(&ws, &page).reports.iter().map(|r| r.proxy.as_str()).collect::<Vec<_>>(), vec!["proxy-1"]);
    assert_eq!(key(ws.note_page_reports("pag-99", Vec::new(), &limits)), "azworkspace-pages-unknown");
}

fn agreement(ws: &mut Workspace, page: &str, reports: Vec<ProxyReport>) -> Agreement {
    ws.note_page_reports(page, reports, &Limits::default()).expect("noted");
    ws.page_agreement(ws.page(page).expect("the page"))
}

#[test]
fn nothing_is_known_before_the_machines_said_something() {
    let (ws, _, _, page) = setup();
    assert_eq!(ws.page_agreement(ws.page(&page).expect("the page")), Agreement::Unknown);
}

#[test]
fn machines_that_say_the_same_agree_however_the_staged_versions_are_listed() {
    let (mut ws, _, _, page) = setup();
    let said = agreement(&mut ws, &page, vec![report("proxy-1", "v3", &["v5", "v4"], None), report("proxy-2", "v3", &["v4", "v5"], None)]);
    assert_eq!(said, Agreement::All { count: 2 });
    // seen on two real servers: one rolled v3 out to everybody, the other was given it when it was live
    let said = agreement(&mut ws, &page, vec![report("proxy-1", "v3", &[], Some(("v3", 100))), report("proxy-2", "v3", &[], None)]);
    assert_eq!(said, Agreement::All { count: 2 });
}

#[test]
fn a_machine_that_says_something_else_is_the_odd_one() {
    let (mut ws, ids, net, page) = setup();
    let limits = Limits::default();
    ws.set_network_member(&ctx(ANNA, &limits), &net, &ids[2], true).expect("a third machine");
    let said = agreement(&mut ws, &page, vec![report("proxy-1", "v3", &[], None), report("proxy-2", "v3", &[], None), report("proxy-3", "v2", &[], None)]);
    assert_eq!(said, Agreement::Differs { agree: 2, total: 3, odd: vec!["proxy-3".to_string()] });
    let rollout = agreement(&mut ws, &page, vec![report("proxy-1", "v3", &["v4"], Some(("v4", 25))), report("proxy-2", "v3", &["v4"], Some(("v4", 25))), report("proxy-3", "v3", &["v4"], None)]);
    assert_eq!(rollout, Agreement::Differs { agree: 2, total: 3, odd: vec!["proxy-3".to_string()] });
}

#[test]
fn with_two_machines_that_differ_the_first_one_is_the_one_that_counts() {
    let (mut ws, _, _, page) = setup();
    let said = agreement(&mut ws, &page, vec![report("proxy-2", "v2", &[], None), report("proxy-1", "v3", &[], None)]);
    assert_eq!(said, Agreement::Differs { agree: 1, total: 2, odd: vec!["proxy-2".to_string()] });
}

#[test]
fn a_machine_that_did_not_answer_or_was_not_heard_from_is_odd() {
    let (mut ws, _, _, page) = setup();
    let mut silent = report("proxy-2", "v3", &[], None);
    silent.reachable = false;
    let said = agreement(&mut ws, &page, vec![report("proxy-1", "v3", &[], None), silent.clone()]);
    assert_eq!(said, Agreement::Differs { agree: 1, total: 2, odd: vec!["proxy-2".to_string()] });
    let missing = agreement(&mut ws, &page, vec![report("proxy-1", "v3", &[], None)]);
    assert_eq!(missing, Agreement::Differs { agree: 1, total: 2, odd: vec!["proxy-2".to_string()] });
    let mut first = report("proxy-1", "v3", &[], None);
    first.reachable = false;
    let nobody = agreement(&mut ws, &page, vec![first, silent]);
    assert_eq!(nobody, Agreement::Differs { agree: 0, total: 2, odd: vec!["proxy-1".to_string(), "proxy-2".to_string()] }, "nobody answering is no agreement");
}

#[test]
fn the_agreement_is_said_in_words() {
    let name_of = |proxy: &str| proxy.to_uppercase();
    let (words, level) = Agreement::Unknown.words(&name_of);
    assert_eq!((words.key.as_str(), level), ("azworkspace-pages-agree-unknown", Level::Ok));
    let (words, level) = Agreement::All { count: 2 }.words(&name_of);
    assert_eq!((words.key.as_str(), words.get("count"), level), ("azworkspace-pages-agree-all", Some("2"), Level::Ok));
    let (words, level) = Agreement::Differs { agree: 1, total: 3, odd: vec!["a".to_string(), "b".to_string()] }.words(&name_of);
    assert_eq!((words.key.as_str(), words.get("agree"), words.get("total"), words.get("vms"), level), ("azworkspace-pages-agree-differs", Some("1"), Some("3"), Some("A, B"), Level::Warn));
}

// ---- what the list shows ----

fn quiet_ok(ws: &mut Workspace, ids: &[Id]) {
    for id in ids {
        ws.server_mut(id).expect("the server").checks = vec![Check::new("report", Level::Ok, Words::new("azworkspace-pages-vm-reporting"))];
    }
}

#[test]
fn the_state_of_a_page_says_the_machines_differ_and_a_rollout_runs() {
    let (mut ws, ids, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    quiet_ok(&mut ws, &ids[..2]);
    let state = |ws: &Workspace| ws.page_state(ws.page(&page).expect("the page"), TODAY);
    assert_eq!(state(&ws).1.key, "azworkspace-pages-state-proxy-ok");
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, TODAY, &limits).expect("noted");
    let (level, words) = state(&ws);
    assert_eq!((level, words.key.as_str(), words.get("version"), words.get("percent")), (Level::Ok, "azworkspace-pages-state-rollout", Some("v4"), Some("25")));
    ws.note_page_reports(&page, vec![report("proxy-1", "v3", &["v4"], Some(("v4", 25))), report("proxy-2", "v3", &["v4"], None)], &limits).expect("noted");
    let (level, words) = state(&ws);
    assert_eq!((level, words.key.as_str(), words.get("count")), (Level::Warn, "azworkspace-pages-state-differs", Some("1")));
}

#[test]
fn a_page_is_paused_when_every_server_that_answers_says_so_and_partly_otherwise() {
    let (mut ws, ids, _, page) = staged();
    let limits = Limits::default();
    quiet_ok(&mut ws, &ids[..2]);
    let mut look = |first: (bool, bool), second: (bool, bool)| {
        let said = |name: &str, (reachable, paused): (bool, bool)| ProxyReport { reachable, paused, ..report(name, "v3", &[], None) };
        ws.note_page_reports(&page, vec![said("proxy-1", first), said("proxy-2", second)], &limits).expect("noted");
        let of = ws.page(&page).expect("the page");
        let (_, words) = ws.page_state(of, TODAY);
        (of.paused_on(), of.is_paused(), words.key.clone(), words.get("count").map(str::to_string), words.get("all").map(str::to_string))
    };
    assert_eq!(look((true, true), (true, true)), ((2, 2), true, "azworkspace-pages-state-paused".to_string(), None, None));
    assert_eq!(look((true, true), (true, false)), ((1, 2), false, "azworkspace-pages-state-paused-partly".to_string(), Some("1".to_string()), Some("2".to_string())));
    let not_there = ProxyReport { live: None, ..report("proxy-2", "v3", &[], None) };
    ws.note_page_reports(&page, vec![ProxyReport { paused: true, ..report("proxy-1", "v3", &[], None) }, not_there], &limits).expect("noted");
    assert!(ws.page(&page).expect("the page").is_paused(), "a server without the page has nothing to pause");
    let mut look = |first: (bool, bool), second: (bool, bool)| {
        let said = |name: &str, (reachable, paused): (bool, bool)| ProxyReport { reachable, paused, ..report(name, "v3", &[], None) };
        ws.note_page_reports(&page, vec![said("proxy-1", first), said("proxy-2", second)], &limits).expect("noted");
        let of = ws.page(&page).expect("the page");
        (of.paused_on(), of.is_paused())
    };
    // a server that did not answer says nothing, whatever it said before
    assert_eq!((look((true, true), (false, false)), look((true, false), (false, true))), (((1, 1), true), ((0, 1), false)));
}

#[test]
fn a_row_of_the_list_has_the_networks_the_staged_versions_and_the_rollout() {
    let (mut ws, ids, _, page) = staged();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    quiet_ok(&mut ws, &ids[..2]);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    ws.note_page_rollout(&page, &plan, TODAY, &limits).expect("noted");
    ws.note_page_reports(&page, vec![report("proxy-1", "v3", &["v4"], Some(("v4", 25))), report("proxy-2", "v3", &["v4"], Some(("v4", 25)))], &limits).expect("noted");
    let rows = ws.page_rows(TODAY);
    let row = rows.iter().find(|r| r.id == page).expect("the row");
    assert_eq!(row.networks, vec!["main".to_string()]);
    assert_eq!(row.staged, vec!["v4".to_string()]);
    assert_eq!(row.rollout, Some(("v4".to_string(), 25)));
    assert_eq!((row.agree.key.as_str(), row.agree_level), ("azworkspace-pages-agree-all", Level::Ok));
    assert_eq!(row.vms.len(), 2);
}

/// Two servers that serve the same version agree, and the page is still not well when the app of one does not answer or its backup fails.
#[test]
fn what_does_not_work_on_a_server_is_the_state_of_the_page_although_all_agree() {
    let (mut ws, ids, _, page) = staged();
    let limits = Limits::default();
    quiet_ok(&mut ws, &ids[..2]);
    let mut look = |first: Vec<PageTrouble>, second: ProxyReport| {
        ws.note_page_reports(&page, vec![ProxyReport { troubles: first, ..report("proxy-1", "v3", &["v4"], None) }, second], &limits).expect("noted");
        let row = ws.page_rows(TODAY).into_iter().find(|r| r.id == page).expect("the row");
        (row.level, row.state.key, row.agree_level, row.trouble_level)
    };
    let well = report("proxy-2", "v3", &["v4"], None);
    let backup = PageTrouble::Job { name: "backup".to_string(), note: "failed: exit code 1".to_string() };
    assert_eq!(look(Vec::new(), well.clone()).3, Level::Ok);
    assert_eq!(look(vec![backup.clone()], well.clone()), (Level::Warn, "azworkspace-pages-trouble-job".to_string(), Level::Ok, Level::Warn));
    let app = ProxyReport { troubles: vec![PageTrouble::App { note: "ended 5 times".to_string() }], ..well.clone() };
    assert_eq!(look(vec![backup.clone()], app.clone()), (Level::Fail, "azworkspace-pages-trouble-app".to_string(), Level::Ok, Level::Fail));
    assert_eq!(look(Vec::new(), ProxyReport { reachable: false, ..app }).3, Level::Ok, "a server that did not answer said nothing");
    assert_eq!(backup.words().get("name"), Some("backup"));
}

#[test]
fn a_page_loaded_from_an_old_file_has_none_of_it() {
    let (ws, _, _, page) = setup();
    let page = the(&ws, &page);
    let mut value = serde_json::to_value(&page).expect("json");
    let object = value.as_object_mut().expect("an object");
    for field in ["networks", "rollout", "history", "previews", "reports"] {
        object.remove(field);
    }
    let old: Page = serde_json::from_value(value).expect("an old page");
    assert!(old.networks.is_empty() && old.rollout.is_none() && old.history.is_empty() && old.previews.is_empty() && old.reports.is_empty());
    let plain = serde_json::to_value(&old).expect("json");
    assert!(plain.as_object().is_some_and(|o| !o.contains_key("rollout") && !o.contains_key("previews")), "empty is left out of the file");
}

#[test]
fn no_preview_link_is_in_anything_a_page_keeps() {
    let (mut ws, _, _, page) = staged();
    let limits = Limits::default();
    ws.note_page_previews(&page, vec![Preview { version: "v4".to_string(), until: 99 }], &limits).expect("noted");
    let text = serde_json::to_string(&ws).expect("the file");
    assert!(!text.contains("azp-preview") && !text.contains("https://www.example.org"));
}

#[test]
fn the_arguments_of_a_call_are_the_words_of_the_line_unquoted() {
    let site = SitePlan { page: "page-1".to_string(), network: "main".to_string(), host: HOST.to_string() };
    let words = |line: String| line.split(' ').skip(1).map(str::to_string).collect::<Vec<_>>();
    assert_eq!(site.remove_args(), words(site.remove_command()));
    assert_eq!(site.revoke_args(), words(site.revoke_command()));
    assert_eq!(SitePlan::list_json_args("main"), ["site", "list", "--network", "main", "--json"]);
    assert_eq!(SitePlan::list_all_json_args(), ["site", "list", "--json"]);
    let mode = ModePlan { site: site.clone(), staged: true };
    assert_eq!(mode.args(), words(mode.command()));
    let rollout = RolloutPlan { site: site.clone(), label: "v3".to_string(), new: 3, old: Some(2), percent: 25 };
    assert_eq!(rollout.args(), words(rollout.command()));
    let preview = PreviewPlan { site: site.clone(), label: "v3".to_string(), version: 3, minutes: 60 };
    assert_eq!(preview.args(), words(preview.command()));
    let mut deploy = DeployPlan { site, version: 4, staged: false, smaller: None };
    // a folder with a space is one argument, and quoted only in the line
    let folder = DeploySource::Folder("/home/anna/my site".to_string());
    assert_eq!(deploy.args(&folder), ["deploy", "/home/anna/my site", "--network", "main", "--site", HOST]);
    assert!(deploy.command(&folder).contains("'/home/anna/my site'"));
    for (on, words) in [(&Smaller::ALL[..], "all"), (&[], "none"), (&[Smaller::Texts, Smaller::Copies], "texts,copies")] {
        deploy.smaller = Some(on.to_vec());
        assert!(deploy.command(&folder).ends_with(&format!(" --optimize {words}")), "{}", deploy.command(&folder));
        assert!(!deploy.command(&DeploySource::Sdt("a.sdt".to_string())).contains("--optimize"), "a file is made already");
    }
}

#[test]
fn pin_and_memory_plans_validate_and_note_changes() {
    let (mut ws, _, net, page) = setup();
    let limits = Limits::default();
    let c = ctx(ANNA, &limits);
    let pin = ws.plan_page_pin(&c, &page, true).expect("pin plan").remove(0);
    assert_eq!(pin.args(), ["site", "pin", HOST, "on", "--network", "main"]);
    assert_eq!(pin.command(), format!("azproxy site pin {HOST} on --network main"));
    ws.note_page_pin(&page, true).expect("note pin");
    assert!(the(&ws, &page).pin_in_memory);
    let unpin = ws.plan_page_pin(&c, &page, false).expect("unpin plan").remove(0);
    assert_eq!(unpin.args(), ["site", "pin", HOST, "off", "--network", "main"]);
    ws.set_page_mode(&c, &page, PageMode::Link).expect("switch to link");
    assert!(!the(&ws, &page).pin_in_memory, "switching to Link clears pin_in_memory");

    let mem = ws.plan_network_memory(&c, &net, 1024, 128).expect("memory plan");
    assert_eq!(mem.args(), ["set", "memory-mb=1024", "surge-headroom-mb=128", "--network", "main"]);
    assert_eq!(mem.command(), "azproxy set memory-mb=1024 surge-headroom-mb=128 --network main");
    ws.note_network_memory(&net, 1024, 128).expect("note memory");
    assert_eq!((ws.network(&net).unwrap().memory_mb, ws.network(&net).unwrap().surge_headroom_mb), (Some(1024), Some(128)));
    assert_eq!(key(ws.plan_network_memory(&c, &net, 8, 0)), "azworkspace-networks-memory-range");
    assert_eq!(key(ws.plan_network_memory(&c, &net, 512, 512)), "azworkspace-networks-headroom-too-large");
    ws.set_network_memory(&c, &net, 2048, 256).expect("set network memory");
    assert_eq!((ws.network(&net).unwrap().memory_mb, ws.network(&net).unwrap().surge_headroom_mb), (Some(2048), Some(256)));
}
