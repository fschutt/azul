use super::*;

use azlin_mesh::heard::Stand;

use crate::{
    pages::PagesCtx,
    pages_backend::{remove_everywhere, NetworkRead},
    pages_net::pages_net_test::{setup, staged},
    limits::Limits,
};

const HOST: &str = "www.example.org";

fn ctx(limits: &Limits) -> PagesCtx<'_> {
    PagesCtx { actor: "anna@example.org", today: 20_833, limits }
}

fn names(delivery: &Delivery) -> (Vec<&str>, Vec<&str>) {
    (delivery.done(), delivery.missed())
}

/// The setup workspace and the machines that mirror it: v1 to v3, v3 live, both machines up.
fn world() -> (crate::admin_model::Workspace, FakePages, String) {
    let (ws, _, _, page) = setup();
    let fake = FakePages::new(1_000).mirror(&ws);
    (ws, fake, page)
}

#[test]
fn the_world_mirrors_the_workspace() {
    let (_, fake, _) = world();
    assert!(fake.is_sample());
    let networks = fake.read_networks().expect("the networks");
    assert_eq!(networks.len(), 1);
    assert_eq!((networks[0].name.as_str(), networks[0].kind, networks[0].members.clone()), ("main", NetworkKind::Pages, vec!["proxy-1".to_string(), "proxy-2".to_string()]));
    let sites = fake.read_sites("main").expect("the sites");
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].host, HOST);
    assert_eq!(sites[0].proxies.len(), 2);
    for proxy in &sites[0].proxies {
        assert!(proxy.reachable);
        assert_eq!((proxy.live, proxy.staged.clone(), proxy.rollout, proxy.bytes), (Some(3), Vec::new(), None, 43_000));
    }
    assert_eq!(fake.calls(), vec!["networks".to_string(), "sites main".to_string()]);
}

#[test]
fn a_network_that_is_not_there_is_refused() {
    let (_, fake, _) = world();
    assert_eq!(fake.read_sites("nope"), Err(PagesError::Refused(Words::new("azworkspace-networks-unknown"))));
}

#[test]
fn a_deploy_makes_the_version_live_unless_the_site_holds_versions_back() {
    let (ws, fake, page) = world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let plan = ws.plan_page_deploy(&c, &page).expect("a plan").remove(0);
    assert_eq!(plan.version, 4);
    let delivery = fake.deploy(&plan, &DeploySource::Sdt("Site.sdt".to_string())).expect("deployed");
    assert_eq!(names(&delivery), (vec!["proxy-1", "proxy-2"], Vec::new()));
    assert!(delivery.complete());
    assert_eq!(fake.site_on("proxy-1", HOST).map(|s| (s.live, s.staged)), Some((Some(4), Vec::new())));
    let mode = ws.plan_page_mode(&c, &page, true).expect("a plan").remove(0);
    fake.set_mode(&mode).expect("the mode");
    let second = DeployPlan { version: 5, staged: true, ..plan };
    fake.deploy(&second, &DeploySource::Folder("/home/me/site".to_string())).expect("deployed");
    assert_eq!(fake.site_on("proxy-2", HOST).map(|s| (s.live, s.staged)), Some((Some(4), vec![5])), "the new version waits");
    assert!(fake.calls().iter().any(|l| l == "deploy www.example.org v5 to main (folder)"));
}

#[test]
fn the_mode_and_the_rollout_need_a_site_and_a_version_on_the_machines() {
    let (ws, fake, page) = world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let mut mode = ws.plan_page_mode(&c, &page, true).expect("a plan").remove(0);
    mode.site.host = "other.example.org".to_string();
    assert_eq!(fake.set_mode(&mode), Err(PagesError::Refused(Words::new("azworkspace-pages-backend-no-site").arg("host", "other.example.org"))));
    let mut rollout = ws.plan_page_rollout(&c, &page, "v2", 25).expect("a plan").remove(0);
    rollout.new = 9;
    assert_eq!(fake.rollout(&rollout), Err(PagesError::Refused(Words::new("azworkspace-pages-backend-no-version").arg("version", 9))));
    assert!(fake.site_on("proxy-1", HOST).is_some_and(|s| s.rollout.is_none()));
}

#[test]
fn a_rollout_gives_a_share_and_then_everybody() {
    let (ws, fake, page) = staged_world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    fake.rollout(&plan).expect("rolled out");
    assert_eq!(fake.site_on("proxy-1", HOST).map(|s| (s.live, s.rollout)), Some((Some(3), Some((4, 25)))));
    let all = ws.plan_page_rollout(&c, &page, "v4", 100).expect("a plan").remove(0);
    fake.rollout(&all).expect("rolled out");
    assert_eq!(fake.site_on("proxy-2", HOST).map(|s| (s.live, s.rollout)), Some((Some(4), None)));
    assert_eq!(fake.calls(), vec!["rollout www.example.org v4 25% on main".to_string(), "rollout www.example.org v4 100% on main".to_string()]);
}

fn staged_world() -> (crate::admin_model::Workspace, FakePages, String) {
    let (ws, _, _, page) = staged();
    let fake = FakePages::new(1_000).mirror(&ws);
    (ws, fake, page)
}

#[test]
fn a_preview_is_a_made_up_link_for_a_time_and_the_calls_never_hold_it() {
    let (ws, fake, page) = staged_world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let plan = ws.plan_page_preview(&c, &page, "v4", 30).expect("a plan").remove(0);
    let link = fake.preview(&plan).expect("a link");
    assert_eq!(link.url.as_str(), "https://www.example.org/?azp-preview=sample-0001");
    assert_eq!(link.until, 1_000 + 30 * 60);
    assert!(link.delivery.complete());
    let second = fake.preview(&plan).expect("another link");
    assert_ne!(link.url.as_str(), second.url.as_str());
    assert_eq!(fake.site_on("proxy-1", HOST).map(|s| s.previews.len()), Some(2));
    assert!(fake.calls().iter().all(|line| !line.contains("azp-preview") && !line.contains("sample-")));
    assert!(!format!("{link:?}").contains("sample-0001"));
}

#[test]
fn a_site_takes_eight_previews_and_an_ended_one_makes_room() {
    let (ws, fake, page) = staged_world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let plan = ws.plan_page_preview(&c, &page, "v4", 10).expect("a plan").remove(0);
    for _ in 0..MAX_PREVIEWS {
        fake.preview(&plan).expect("a link");
    }
    let refused = fake.preview(&plan).expect_err("the ninth");
    assert_eq!(refused, PagesError::Refused(Words::new("azworkspace-pages-backend-previews-full").arg("max", MAX_PREVIEWS)));
    fake.set_now(1_000 + 10 * 60 + 1);
    assert_eq!(fake.site_on("proxy-1", HOST).map(|s| s.previews.len()), Some(0), "they ended");
    assert!(fake.preview(&plan).is_ok());
}

#[test]
fn the_previews_of_a_site_can_be_taken_away() {
    let (ws, fake, page) = staged_world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let plan = ws.plan_page_preview(&c, &page, "v4", 10).expect("a plan").remove(0);
    fake.preview(&plan).expect("a link");
    let site = ws.plan_page_sites(&c, &page).expect("a site").remove(0);
    fake.revoke_previews(&site).expect("revoked");
    assert_eq!(fake.site_on("proxy-2", HOST).map(|s| s.previews.len()), Some(0));
}

#[test]
fn a_preview_of_a_version_the_machines_do_not_hold_is_refused() {
    let (ws, fake, page) = staged_world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let mut plan = ws.plan_page_preview(&c, &page, "v4", 10).expect("a plan").remove(0);
    plan.version = 8;
    assert_eq!(fake.preview(&plan).expect_err("no such version"), PagesError::Refused(Words::new("azworkspace-pages-backend-no-version").arg("version", 8)));
}

#[test]
fn a_machine_that_is_down_misses_the_call_and_the_others_take_it() {
    let (ws, fake, page) = world();
    let limits = Limits::default();
    let c = ctx(&limits);
    fake.set_health("proxy-2", Health::Down);
    let plan = ws.plan_page_deploy(&c, &page).expect("a plan").remove(0);
    let delivery = fake.deploy(&plan, &DeploySource::Sdt("Site.sdt".to_string())).expect("one took it");
    assert_eq!(names(&delivery), (vec!["proxy-1"], vec!["proxy-2"]));
    assert!(!delivery.complete());
    let sites = fake.read_sites("main").expect("the sites");
    let silent = sites[0].proxies.iter().find(|p| p.proxy == "proxy-2").expect("the machine");
    assert!(!silent.reachable && silent.live.is_none());
    fake.set_health("proxy-1", Health::Down);
    assert_eq!(fake.deploy(&plan, &DeploySource::Sdt("Site.sdt".to_string())), Err(PagesError::Unreachable));
    assert_eq!(fake.read_sites("main"), Err(PagesError::Unreachable));
    fake.set_health("proxy-1", Health::Up);
    fake.set_health("proxy-2", Health::Up);
    assert!(fake.deploy(&plan, &DeploySource::Sdt("Site.sdt".to_string())).expect("both").complete());
}

#[test]
fn a_machine_that_lags_answers_but_takes_no_change() {
    let (ws, fake, page) = staged_world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let plan = ws.plan_page_rollout(&c, &page, "v4", 25).expect("a plan").remove(0);
    fake.rollout(&plan).expect("rolled out");
    fake.lag_behind("proxy-2", HOST);
    let site = fake.site_on("proxy-2", HOST).expect("the site");
    assert!(site.reachable && site.rollout.is_none(), "it has not got the rollout");
    let more = ws.plan_page_rollout(&c, &page, "v4", 50).expect("a plan").remove(0);
    let delivery = fake.rollout(&more).expect("one took it");
    assert_eq!(names(&delivery), (vec!["proxy-1"], vec!["proxy-2"]));
    assert_eq!(fake.site_on("proxy-1", HOST).and_then(|s| s.rollout), Some((4, 50)));
    assert_eq!(fake.site_on("proxy-2", HOST).and_then(|s| s.rollout), None);
}

#[test]
fn the_next_call_can_be_made_to_fail_once() {
    let (_, fake, _) = world();
    fake.fail_next(PagesError::Failed("boom".to_string()));
    assert_eq!(fake.read_networks(), Err(PagesError::Failed("boom".to_string())));
    assert!(fake.read_networks().is_ok());
}

#[test]
fn a_site_that_is_taken_away_is_gone_from_every_machine() {
    let (ws, fake, page) = world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let site = ws.plan_page_sites(&c, &page).expect("a site").remove(0);
    let delivery = fake.remove_site(&site).expect("removed");
    assert!(delivery.complete());
    assert!(fake.site_on("proxy-1", HOST).is_none() && fake.site_on("proxy-2", HOST).is_none());
    assert!(fake.read_sites("main").expect("the sites").is_empty());
}

#[test]
fn a_network_is_made_and_its_machines_are_read_back() {
    let (_, fake, _) = world();
    let edge = NetworkSync { name: "edge".to_string(), kind: NetworkKind::Pages, members: vec!["proxy-3".to_string()] };
    let delivery = fake.sync_network(&edge, &MemberChange::Made).expect("made").delivery;
    assert_eq!(names(&delivery), (vec!["proxy-3"], Vec::new()));
    let networks = fake.read_networks().expect("the networks");
    assert_eq!(networks.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), vec!["edge", "main"]);
    let none = NetworkSync { name: "empty".to_string(), kind: NetworkKind::Pages, members: Vec::new() };
    assert_eq!(fake.sync_network(&none, &MemberChange::Made), Ok(Synced::default()));
    // another computer put proxy-3 in: this window does not show it, and it stays
    let shown = NetworkSync { members: vec!["proxy-1".to_string()], ..edge.clone() };
    let synced = fake.sync_network(&shown, &MemberChange::Joined("proxy-1".to_string())).expect("added");
    assert_eq!(synced.learned, Learned { joined: vec!["proxy-3".to_string()], left: Vec::new() });
    let synced = fake.sync_network(&edge, &MemberChange::Left("proxy-1".to_string())).expect("taken out");
    assert_eq!((names(&synced.delivery).0, synced.learned), (vec!["proxy-3"], Learned::default()));
    fake.set_health("proxy-3", Health::Down);
    // nobody hears of a change now: it waits, and proxy-3 is still in
    let shown = NetworkSync { members: Vec::new(), ..edge.clone() };
    let synced = fake.sync_network(&shown, &MemberChange::Left("proxy-3".to_string())).expect("it waits");
    assert_eq!((names(&synced.delivery).0, synced.learned, fake.sent("edge")), (Vec::new(), Learned { joined: vec!["proxy-3".to_string()], left: Vec::new() }, Ok(Sent::NotYet(NotYet::Other))));
    fake.set_health("proxy-3", Health::Up);
    let synced = fake.sync_network(&shown, &MemberChange::Left("proxy-3".to_string())).expect("taken out");
    assert_eq!((synced.learned, fake.sent("edge")), (Learned::default(), Ok(Sent::Yes)));
}

#[test]
fn what_a_deploy_does_on_the_machines_is_what_the_page_takes_in_afterwards() {
    let (mut ws, fake, page) = staged_world();
    let limits = Limits::default();
    let c = ctx(&limits);
    let plan = ws.plan_page_deploy(&c, &page).expect("a plan").remove(0);
    assert_eq!((plan.version, plan.staged), (5, true));
    fake.deploy(&plan, &DeploySource::Sdt("Site.sdt".to_string())).expect("deployed");
    let read = NetworkRead { network: "main".to_string(), sites: fake.read_sites("main").expect("the sites") };
    ws.note_sites(&[read], 1_000, 20_833, &limits);
    let now = ws.page(&page).expect("the page").clone();
    assert_eq!(now.versions.last().map(|v| v.label.as_str()), Some("v5"), "the number the window said is the number the machines have");
    assert_eq!((now.live.as_deref(), now.next_version), (Some("v3"), 6));
    assert_eq!(now.staged_versions().len(), 2);
    assert_eq!(ws.page_agreement(&now), crate::pages_net::Agreement::All { count: 2 });
}

#[test]
fn pinning_and_memory_enforce_surge_headroom_budget_and_report_telemetry() {
    let (mut ws, fake, page) = world();
    let limits = Limits::default();
    let c = ctx(&limits);
    fake.set_machine_memory("proxy-1", 16, 15);
    fake.set_site_memory("proxy-1", HOST, 100_000, 1_100_000, 50_000);
    let pin = ws.plan_page_pin(&c, &page, true).expect("pin plan").remove(0);
    assert_eq!(fake.set_pinned(&pin), Err(PagesError::Refused(Words::new("azworkspace-pages-backend-pin-budget"))));
    fake.set_machine_memory("proxy-1", 32, 16);
    assert!(fake.set_pinned(&pin).expect("fits now").complete());
    let site = fake.site_on("proxy-1", HOST).unwrap();
    assert!(site.pinned);
    assert_eq!((site.memory_index_bytes, site.memory_body_bytes, site.app_cache_bytes), (100_000, 1_100_000, 50_000));
    let shrink = ws.plan_network_memory(&c, &ws.networks_of_kind(NetworkKind::Pages)[0].id.clone(), 16, 15).unwrap();
    assert_eq!(fake.set_memory(&shrink), Err(PagesError::Refused(Words::new("azworkspace-pages-backend-pin-budget"))));
    let grow = ws.plan_network_memory(&c, &ws.networks_of_kind(NetworkKind::Pages)[0].id.clone(), 64, 16).unwrap();
    assert!(fake.set_memory(&grow).expect("grow works").complete());
    let read = NetworkRead { network: "main".to_string(), sites: fake.read_sites("main").unwrap() };
    ws.note_sites(&[read], 1_000, 20_833, &limits);
    assert!(ws.page(&page).unwrap().pin_in_memory);
}

#[test]
fn a_page_leaves_the_list_only_with_the_word_of_every_server_there_is_now() {
    let limits = Limits::default();
    let c = ctx(&limits);
    let (mut ws, fake, page) = world();
    let sites = ws.plan_page_sites(&c, &page).expect("sites");
    fake.set_health("proxy-2", Health::Down);
    let some = remove_everywhere(&fake, &page, &sites, |_| {});
    let Stand::Some { missed, .. } = some.stand() else { panic!("{some:?}") };
    assert_eq!(missed, ["proxy-2"]);
    fake.set_health("proxy-2", Health::Up);
    let all = remove_everywhere(&fake, &page, &sites, |_| {});
    let Stand::Everybody(gone) = all.stand() else { panic!("{all:?}") };
    // a third server joins the network of the page after the others were asked
    let (net, third) = (ws.networks.list[0].id.clone(), ws.server_of_program("proxy-3", crate::installs::Program::Azproxy).expect("the third").id.clone());
    ws.set_network_member(&c, &net, &third, true).expect("joined");
    let words = ws.remove_page(&c, &gone).expect_err("one was not asked");
    assert_eq!((words.key.as_str(), words.get("servers")), ("azworkspace-pages-remove-not-asked", Some("proxy-3")));
    assert!(ws.page(&page).is_some());
    ws.set_network_member(&c, &net, &third, false).expect("left");
    ws.remove_page(&c, &gone).expect("every server there is now removed it");
    assert!(ws.page(&page).is_none());
}

#[test]
fn a_call_that_fails_for_one_network_is_no_removal() {
    let limits = Limits::default();
    let (ws, fake, page) = world();
    let sites = ws.plan_page_sites(&ctx(&limits), &page).expect("sites");
    fake.fail_next(PagesError::Failed("no".to_string()));
    let mut failed = 0;
    let heard = remove_everywhere(&fake, &page, &sites, |result| failed += usize::from(result.is_err()));
    assert_eq!(failed, 1);
    assert!(matches!(heard.stand(), Stand::Nobody { .. }));
}
