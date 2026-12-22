use azworkspace_core::networks_sample::sample_world;

use super::*;
use crate::screen::Stage;

fn model() -> Workspace {
    sample_world().0
}

fn stage(model: &Workspace) -> Stage {
    let owner = model.people.iter().find(|person| person.role == azworkspace_core::admin_model::Role::Owner).unwrap();
    Stage::new(&owner.address())
}

fn job(cmds: &[Cmd]) -> Option<Job> {
    cmds.iter().find_map(|cmd| if let screen::Cmd::Out(Out::Job { job, .. }) = cmd { Some(job.clone()) } else { None })
}

#[test]
fn only_a_page_that_own_servers_serve_is_watched() {
    let model = model();
    let all = sites(&model);
    assert!(!all.is_empty());
    assert!(all.iter().all(|site| model.page(&site.page).unwrap().mode == PageMode::Proxy && !site.networks.is_empty() && site.networks.iter().all(|network| !network.is_empty()) && site.host.contains('.')));
    assert!(sites(&Workspace::default()).is_empty());
}

#[test]
fn a_look_fills_the_day_and_the_next_one_waits_a_minute() {
    let (model, mut st) = (model(), SiteUi::default());
    let stage = stage(&model);
    assert!(due(&st, &model, &stage.facts()));
    let cmds = update(&mut st, &model, &stage.facts(), SiteAct::Look);
    assert!(!due(&st, &model, &stage.facts()), "it is asked once, also when no answer comes");
    apply(&mut st, &model, run(job(&cmds).unwrap()));
    let host = st.shown(&model).unwrap().host;
    assert_eq!(st.days[&host].servers.len(), 2);
    let mut later = stage.facts();
    later.now += LOOK_EVERY;
    assert!(due(&st, &model, &later));
}

#[test]
fn a_server_that_is_down_leaves_the_last_numbers_and_says_why() {
    let (model, mut st) = (model(), SiteUi::default());
    let host = st.shown(&model).unwrap().host;
    st.days.insert(host.clone(), SiteDay::sample(&host, 1_800_000_000, false));
    apply(&mut st, &model, Answer::Day { host: host.clone(), result: Err(Words::new("azworkspace-pages-backend-unreachable")) });
    assert!(st.days.contains_key(&host) && st.problem.contains_key(&host));
    apply(&mut st, &model, Answer::Day { host: host.clone(), result: Ok(SiteDay::default()) });
    assert!(!st.problem.contains_key(&host));
}

#[test]
fn an_answer_for_another_site_does_not_fill_the_open_one() {
    let (model, mut st) = (model(), SiteUi::default());
    st.adv.open = true;
    let answer = AdvAnswer { end: End::Looked, held: Ok(crate::ws_advdb::Held::default()), tell: None };
    apply(&mut st, &model, Answer::Adv { host: "elsewhere.example".to_string(), answer: Box::new(answer) });
    assert!(st.adv.held.is_none());
}

/// The sample company with one more page like its first one.
fn two_sites() -> (Workspace, Site, Site) {
    let mut model = model();
    let first = sites(&model).remove(0);
    let mut page = model.page(&first.page).unwrap().clone();
    page.networks.truncate(1);
    (page.id, page.address) = ("page-second".to_string(), "second.example.org".to_string());
    model.pages.list.push(page);
    for page in &mut model.pages.list {
        page.networks.truncate(1);
    }
    let all = sites(&model);
    (model, all[0].clone(), all[all.len() - 1].clone())
}

fn adv(act: AdvAct) -> SiteAct {
    SiteAct::Adv(act)
}

fn key(cmds: &[Cmd]) -> Option<String> {
    cmds.iter().find_map(|cmd| if let screen::Cmd::Notice(Some(words)) = cmd { Some(words.key.clone()) } else { None })
}

/// Opens the advanced part of the site that is shown.
fn open(st: &mut SiteUi, model: &Workspace, stage: &Stage) {
    let cmds = update(st, model, &stage.facts(), adv(AdvAct::Toggle));
    apply(st, model, run(job(&cmds).unwrap()));
    assert!(st.adv.held.is_some());
}

#[test]
fn what_was_typed_for_one_site_never_reaches_another() {
    let (mut model, first, _) = two_sites();
    let (stage, mut st) = (stage(&model), SiteUi::default());
    open(&mut st, &model, &stage);
    st.adv.passwords.push(("DB_DB2".to_string(), azworkspace_core::stalwart_plan::Secret::new("geheim")));
    st.adv.dirty = true;
    // The page is taken away in another section: nobody picked a site, and the next one is shown.
    model.pages.list.retain(|page| page.address != first.host);
    let shown = st.shown(&model).unwrap().host;
    assert_ne!(shown, first.host);
    for act in [AdvAct::Save, AdvAct::Tell, AdvAct::Promote("db2".to_string()), AdvAct::SaveSettings] {
        st.adv.host = Some(first.host.clone());
        let cmds = update(&mut st, &model, &stage.facts(), adv(act));
        assert!(matches!(job(&cmds).unwrap().call, Call::Adv(AdvCall::Look)), "it looks at the other site and changes nothing");
        assert!(st.adv.passwords.is_empty() && !st.adv.dirty && st.adv.host.as_deref() == Some(shown.as_str()));
    }
}

#[test]
fn one_change_at_a_time_and_its_end_is_kept_for_its_site() {
    let (model, first, second) = two_sites();
    let (stage, mut st) = (stage(&model), SiteUi::default());
    open(&mut st, &model, &stage);
    st.adv.set(crate::ws_advdb::AdvField::Setting(0), "12");
    let cmds = update(&mut st, &model, &stage.facts(), adv(AdvAct::SaveSettings));
    let running = job(&cmds).unwrap();
    assert!(st.running.contains(&first.host));
    assert_eq!(key(&update(&mut st, &model, &stage.facts(), adv(AdvAct::SaveSettings))).as_deref(), Some("azworkspace-advdb-running"));
    // Another site is opened while it runs. How it ended is said now, and stands at its site.
    update(&mut st, &model, &stage.facts(), SiteAct::Pick(second.host.clone()));
    let cmds = apply(&mut st, &model, run(running));
    assert_eq!(key(&cmds).as_deref(), Some("azworkspace-advdb-elsewhere"));
    assert!(!st.running.contains(&first.host) && st.told.contains_key(&first.host) && !st.told.contains_key(&second.host));
}

#[test]
fn a_page_in_several_networks_is_watched_in_all_and_changed_in_none() {
    let (mut model, first, _) = two_sites();
    let stage = stage(&model);
    let mut st = SiteUi::default();
    open(&mut st, &model, &stage);
    let other = model.networks.list.iter().map(|network| network.id.clone()).find(|id| model.network(id).unwrap().name != first.networks[0]);
    let Some(other) = other else { return };
    let page = model.pages.list.iter_mut().find(|page| page.id == first.page).unwrap();
    page.networks.push(other);
    assert_eq!(st.shown(&model).unwrap().networks.len(), 2);
    st.adv.set(crate::ws_advdb::AdvField::Setting(0), "12");
    assert_eq!(key(&update(&mut st, &model, &stage.facts(), adv(AdvAct::SaveSettings))).as_deref(), Some("azworkspace-advdb-several-networks"));
}

/// The answer of two real servers after a busy day, as azproxy prints it, is read whole.
#[test]
fn a_full_day_of_two_servers_is_read() {
    use azproxy::{sitelist::{Listing, Monitor, PreviewInfo, ProxySites, SiteInfo}, traffic::{Report, Step, Sums}};
    const NOW: u64 = 1_800_000_000;
    let steps = (0..288u64).map(|at| Step { start: NOW - NOW % 300 - (287 - at) * 300, sums: Sums { requests: 1_234_567, errors: 12_345, cache_hits: 987_654, cache_asks: 1_111_111, app_us: 98_765_432_100, app_count: 123_456, database_us: 45_678_901_234, database_count: 1_234_567, bands: [38_580; 32] }, memory_bytes: 123_456_789, peak: 98_765, peak_at: NOW }).collect();
    let traffic = Report { checked: NOW, versions: Vec::new(), steps }.to_json(true);
    let site = SiteInfo {
        host: "shop.example.org".to_string(), mode: "staged".to_string(), live: None, staged: Vec::new(), older: Vec::new(), highest: 0, rollout: None, previews: PreviewInfo::default(), bytes: 0, changed: 0, follows: None, certificate: None,
        problem: None, publisher: None, approval: None, pinned: false, memory_index_bytes: 0, memory_body_bytes: 0, app_cache_bytes: 0, services: azproxy::service_state::Services::default(), monitor: Monitor { traffic: Some(traffic), ..Monitor::default() },
    };
    let proxies = ["pages-1", "pages-2"].map(|name| ProxySites { proxy: name.to_string(), address: "example.org".to_string(), sites: Ok(vec![site.clone()]), memory: None, peers: None, disk: None }).to_vec();
    let text = serde_json::to_string_pretty(&Listing { proxies }.to_json()).unwrap();
    assert!(text.len() > 128 * 1024 && text.len() * 32 < crate::ws_site_backend::MAX_DAY_BYTES, "{}", text.len());
    let day = SiteDay::parse(text.as_bytes(), "shop.example.org").unwrap();
    let merged = day.merged();
    assert_eq!((merged.len(), merged[0].requests, merged[0].app_count, merged[0].app_us), (288, 2 * 1_234_567, 2 * 123_456, 98_765_432_100 / 123_456));
}

#[test]
fn the_numbers_of_the_days_are_asked_for_the_time_that_is_shown() {
    let (model, mut st) = (model(), SiteUi::default());
    let stage = stage(&model);
    let host = st.shown(&model).unwrap().host;
    assert!(numbers_due(&st, &model, &stage.facts()));
    let cmds = update(&mut st, &model, &stage.facts(), SiteAct::Numbers(NumbersAct::Range(7)));
    assert!(!numbers_due(&st, &model, &stage.facts()));
    // The person goes on to a year while the servers still answer about the week.
    let year = update(&mut st, &model, &stage.facts(), SiteAct::Numbers(NumbersAct::Range(365)));
    apply(&mut st, &model, run(job(&cmds).unwrap()));
    assert!(st.numbers.shown(&host).is_none(), "a week is no year");
    apply(&mut st, &model, run(job(&year).unwrap()));
    assert_eq!(st.numbers.shown(&host).unwrap().all.rows.len(), 365);
    let back = update(&mut st, &model, &stage.facts(), SiteAct::Numbers(NumbersAct::Range(7)));
    assert!(job(&back).is_none() && st.numbers.shown(&host).unwrap().all.rows.len() == 7, "it is there already");
    assert!(job(&update(&mut st, &model, &stage.facts(), SiteAct::Numbers(NumbersAct::Apart))).is_none() && st.numbers.apart);
}

/// A page in two networks. The server web1 is in both; in the second one web9 is silent, and web2 has counted nothing yet.
struct TwoNetworks;

impl SiteBackend for TwoNetworks {
    fn is_sample(&self) -> bool {
        true
    }
    fn has_topologies(&self) -> bool {
        false
    }
    fn day(&self, _: &str, _: &str) -> Result<SiteDay, Words> {
        unreachable!()
    }
    fn numbers(&self, network: &str, _: &str, days: u32) -> Result<View, Words> {
        let view = azworkspace_core::site_numbers::sample(days, 1_797_944_700);
        Ok(if network == "one" { view } else { View { each: Vec::new(), missed: vec!["web9".to_string()], ..view } })
    }
    fn changes(&self, network: &str, _: Option<&str>) -> Result<Seen, Words> {
        let log = |server: &str| azproxy::changes::Log { server: server.to_string(), broken: None, entries: vec![azproxy::changes::Entry { seq: 1, what: "secret".to_string(), ..Default::default() }] };
        match network {
            "one" => Ok(Seen { logs: vec![log("web1")], missed: vec!["web2".to_string()] }),
            "two" => Ok(Seen { logs: vec![log("web1"), log("web2")], missed: vec!["web9".to_string()] }),
            _ => Err(Words::new("azworkspace-pages-backend-unreachable")),
        }
    }
    fn relay(&self, _: &str, _: &str, _: &[&str], _: Option<&azworkspace_core::stalwart_plan::Secret>) -> Result<Vec<crate::ws_site_backend::Said>, Words> {
        unreachable!()
    }
    fn promote(&self, _: &str, _: &str, _: &str, _: bool, _: Option<(&str, &azworkspace_core::stalwart_plan::Secret)>) -> Result<(Vec<String>, Vec<String>), Words> {
        unreachable!()
    }
    fn secret(&self, _: &str, _: &str, _: &str, _: &azworkspace_core::stalwart_plan::Secret) -> Result<(), Words> {
        unreachable!()
    }
}

#[test]
fn a_page_in_two_networks_counts_each_server_once_and_names_the_silent_ones() {
    let networks = ["one", "two"].map(str::to_string).to_vec();
    let view = numbers(&TwoNetworks, &networks, "a.example", 30).unwrap();
    assert_eq!((view.each.len(), view.missed.as_slice()), (2, &["web9".to_string()][..]));
    let seen = changes(&TwoNetworks, &(networks, None)).unwrap();
    assert_eq!(seen.logs.iter().map(|log| log.server.as_str()).collect::<Vec<_>>(), ["web1", "web2"]);
    assert_eq!(seen.missed, ["web9"], "web2 answered in the other network");
    let gone = changes(&TwoNetworks, &(vec!["gone".to_string()], None));
    assert!(gone.is_err());
}

/// Servers that need more than a minute to answer: the next look is a minute after the answer.
#[test]
fn a_slow_answer_does_not_make_the_page_due_at_once() {
    let mut st = NumbersUi::default();
    st.ask("a.example", 1_000);
    st.answered("a.example", 30, 1_090);
    assert!(!st.is_due("a.example", 1_091) && st.is_due("a.example", 1_150));
}
