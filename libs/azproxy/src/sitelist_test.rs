use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container, keyset, open, Keyset, SITE},
    plan::{Grant, Rollout, HASH_BYTES},
    store::version_name,
};

const NOW: u64 = 1_800_000_000;

struct Bench {
    _dir: TempDir,
    proxy: Store,
    store: Store,
    keys: Keyset,
}

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-sitelist");
    let proxy = Store::new(dir.path());
    let store = proxy.ensure_site("a.test").unwrap();
    Bench { _dir: dir, proxy, store, keys: keyset() }
}

/// Decodes a version with one page into the versions folder of the site, and gives its root.
fn add(bench: &Bench, version: u64, page: &str) -> [u8; 32] {
    let (bytes, _) = container(&bench.keys, SITE, version, &[("index.html", page.as_bytes())]);
    let opened = open(bytes, &bench.keys);
    let root = opened.root();
    crate::fixtures::decode(&opened, &bench.store.versions_dir().join(version_name(version, &root))).unwrap();
    root
}

pub(crate) fn info(host: &str, live: Option<u64>) -> SiteInfo {
    let version = |number: u64| VersionRef { version: number, root: format!("{number:064x}") };
    SiteInfo { host: host.to_string(), mode: "auto".to_string(), live: live.map(version), staged: Vec::new(), older: Vec::new(), highest: 0, with_setup: Vec::new(), rollout: None, previews: PreviewInfo::default(), bytes: 2048, changed: NOW - 120, follows: None, certificate: None, problem: None, publisher: None, approval: None, pinned: false, paused: None, memory_index_bytes: 0, memory_body_bytes: 0, app_cache_bytes: 0, services: crate::service_state::Services::default(), monitor: Default::default() }
}

fn down(name: &str, why: &str) -> ProxySites {
    ProxySites { proxy: name.to_string(), address: format!("{name}.example.org"), sites: Err(why.to_string()), memory: None, peers: None, disk: None, before: Ok(Vec::new()) }
}

#[test]
fn a_disk_that_is_nearly_full_is_a_problem_of_its_server() {
    let bench = bench();
    let mut listing = list_root(&bench.proxy, NOW, None).unwrap();
    listing.proxies[0].disk = Some("3.0 GiB of the disk are free, below 4.0 GiB".to_string());
    let disk = read_server_json_whole(&listing.to_json().to_string()).unwrap().disk;
    assert_eq!(disk.as_deref(), Some("3.0 GiB of the disk are free, below 4.0 GiB"));
    let listing = Listing { proxies: vec![proxy("web1", Vec::new()), ProxySites { disk, ..proxy("web2", Vec::new()) }] };
    let text = listing.status_text_with(Some("main"), "", "");
    assert!(text.lines().any(|line| line.contains("web2") && line.contains("PROBLEM")) && text.contains("web2: 3.0 GiB of the disk are free, below 4.0 GiB."), "{text}");
    assert!(text.lines().any(|line| line.contains("web1") && line.contains("  ok")), "{text}");
    assert!(listing.to_json()["proxies"][0].get("disk").is_none(), "nothing is said of a disk with room");
}

fn proxy(name: &str, sites: Vec<SiteInfo>) -> ProxySites {
    ProxySites { proxy: name.to_string(), address: format!("{name}.example.org"), sites: Ok(sites), memory: None, peers: None, disk: None, before: Ok(Vec::new()) }
}

#[test]
fn a_site_is_read_from_its_folder_with_the_versions_the_plan_and_the_size() {
    let bench = bench();
    let one = add(&bench, 1, "<h1>one</h1>");
    let two = add(&bench, 2, "<h1>two</h1>");
    let three = add(&bench, 3, "<h1>three</h1>");
    bench.store.set_current(&version_name(1, &one)).unwrap();
    let plan = Plan { mode: Mode::Staged, rollout: Some(Rollout { new: three, old: Some(one), percent: 5, issued: NOW }), grants: vec![Grant { root: two, token: [0u8; HASH_BYTES], until: NOW + 3600 }, Grant { root: three, token: [1u8; HASH_BYTES], until: NOW - 10 }] };
    plan.save(&bench.store).unwrap();
    crate::certs::CertStatus { checked: NOW, state: crate::certs::State::Serving, sha256: None, not_after: NOW + 61 * 86_400 + 5, names: vec!["a.test".to_string()], policy: crate::tls::Policy::Hybrid, hybrid: 0, classical: 0, note: String::new() }.save(&bench.store).unwrap();
    let infos = collect(&bench.proxy, NOW, None).unwrap();
    assert_eq!(infos.len(), 1);
    let info = &infos[0];
    assert_eq!((info.host.as_str(), info.mode.as_str()), ("a.test", "staged"));
    assert_eq!(info.live, Some(VersionRef { version: 1, root: hex(&one) }));
    assert_eq!(info.staged.iter().map(|one| one.version).collect::<Vec<_>>(), [2, 3]);
    let rollout = info.rollout.as_ref().unwrap();
    assert_eq!((rollout.percent, rollout.new_version, rollout.old_version), (5, Some(3), Some(1)));
    assert_eq!(info.previews, PreviewInfo { count: 2, open: 1, loaded: Some(0), last_end: NOW + 3600, ends: vec![(2, NOW + 3600)] }, "no proxy runs here that has loaded one");
    assert_eq!(info.certificate, Some(CertificateInfo { state: "serving".to_string(), days_left: 61, ended: false, renewal: None, failing: false, shares: None }));
    assert_eq!(info.bytes, "<h1>one</h1>".len() as u64);
    assert!(info.changed > 0 && info.problem.is_none(), "{info:?}");
    assert_eq!(collect(&bench.proxy, NOW, Some("a.test")).unwrap(), infos);
    let missing = collect(&bench.proxy, NOW, Some("b.test")).unwrap_err();
    assert_eq!(missing.exit, 64);
    assert!(missing.message.contains("a.test"), "{}", missing.message);
}

#[test]
fn a_site_with_nothing_live_and_a_plan_that_is_damaged_are_rows_not_failures() {
    let bench = bench();
    add(&bench, 4, "x");
    let info = &collect(&bench.proxy, NOW, None).unwrap()[0];
    assert!(info.live.is_none() && info.bytes == 0 && info.changed == 0, "{info:?}");
    assert_eq!(info.staged.len(), 1, "with nothing live every kept version is a staged one");
    std::fs::create_dir_all(bench.store.state_dir()).unwrap();
    std::fs::write(bench.store.plan_file(), "not a plan").unwrap();
    let damaged = &collect(&bench.proxy, NOW, None).unwrap()[0];
    assert!(damaged.problem.as_deref().is_some_and(|why| why.contains("plan file is damaged")), "{damaged:?}");
    assert!(damaged.row_words().contains("PROBLEM"), "{}", damaged.row_words());
}

#[test]
fn a_row_goes_to_json_and_back_and_a_row_that_is_none_is_refused() {
    let mut full = info("a.test", Some(7));
    full.mode = "staged".to_string();
    full.staged = vec![VersionRef { version: 8, root: "ab".repeat(32) }];
    full.older = vec![VersionRef { version: 5, root: "ee".repeat(32) }, VersionRef { version: 6, root: "ff".repeat(32) }];
    full.rollout = Some(RolloutInfo { percent: 5, new_version: Some(8), new_root: "ab".repeat(32), old_version: None, old_root: Some("cd".repeat(32)) });
    full.previews = PreviewInfo { count: 2, open: 1, loaded: None, last_end: NOW + 60, ends: vec![(2, NOW + 60)] };
    full.follows = Some("pages/site.sdt".to_string());
    full.certificate = Some(CertificateInfo { state: "kept-old".to_string(), days_left: 3, ended: false, renewal: None, failing: false, shares: None });
    for one in [full, info("b.test", None)] {
        assert_eq!(SiteInfo::from_json(&one.to_json()), Some(one.clone()), "{one:?}");
    }
    for bad in [json!({}), json!({ "host": "a" }), json!({ "host": "a", "mode": "auto", "staged": 1 })] {
        assert_eq!(SiteInfo::from_json(&bad), None, "{bad}");
    }
}

#[test]
fn what_a_server_prints_is_read_back_and_a_proxy_that_says_it_failed_is_a_failure() {
    let bench = bench();
    let one = add(&bench, 1, "<h1>one</h1>");
    bench.store.set_current(&version_name(1, &one)).unwrap();
    let listing = list_root(&bench.proxy, NOW, None).unwrap();
    let read = read_server_json(&listing.to_json().to_string()).unwrap();
    assert_eq!(read, listing.proxies[0].sites.clone().unwrap());
    for bad in ["", "[]", "{\"proxies\":[]}", "{\"proxies\":[{\"name\":\"x\"}]}", "{\"proxies\":[{\"name\":\"x\",\"sites\":[{}]}]}"] {
        assert_eq!(read_server_json(bad).unwrap_err().code, "site-list", "{bad}");
    }
    let said = read_server_json("{\"proxies\":[{\"name\":\"x\",\"sites\":null,\"error\":\"disk\"}]}").unwrap_err();
    assert!(said.message.contains("disk"), "{}", said.message);
}

#[test]
fn servers_that_hold_the_same_state_agree_and_the_one_that_differs_is_named_with_how() {
    let same = Listing { proxies: vec![proxy("one", vec![info("a.test", Some(7))]), proxy("two", vec![info("a.test", Some(7))]), proxy("three", vec![info("a.test", Some(7))])] };
    assert_eq!(same.agreement("a.test"), "all 3 servers agree");
    let mut behind = same.clone();
    behind.proxies[1].sites = Ok(vec![info("a.test", Some(6))]);
    assert_eq!(behind.agreement("a.test"), "the servers do not agree: two v6 live where the others have v7 live");
    let mut missing = same.clone();
    missing.proxies[2].sites = Ok(Vec::new());
    assert_eq!(missing.agreement("a.test"), "the servers do not agree: three has no such site");
    let mut away = same.clone();
    away.proxies[0].sites = Err("ssh to x failed".to_string());
    assert_eq!(away.agreement("a.test"), "all 2 servers agree; 1 could not be asked: one");
    let mut staged = same.clone();
    staged.proxies[0].sites = Ok(vec![SiteInfo { mode: "staged".to_string(), ..info("a.test", Some(7)) }]);
    assert_eq!(staged.agreement("a.test"), "the servers do not agree: one mode staged where the others have auto");
    assert_eq!(staged.next_line(None, " --network main"), "Next: azproxy site mode a.test staged --network main   (from then on a new version waits on every server for its share)");
    assert_eq!([&same, &missing, &staged].map(|listing| listing.lacks("a.test")), [false, true, false], "one has no such site");
    let mut both = staged.clone();
    both.proxies[0].sites = Ok(vec![SiteInfo { mode: "staged".to_string(), ..info("a.test", Some(6)) }]);
    assert!(both.next_line(None, "").starts_with("Next: azproxy deploy FOLDER --site a.test "), "the version comes first");
    let mut links = same.clone();
    links.proxies[0].sites = Ok(vec![SiteInfo { previews: PreviewInfo { count: 1, ..PreviewInfo::default() }, ..info("a.test", Some(7)) }]);
    assert_eq!(links.agreement("a.test"), "all 3 servers agree", "a link that is over is no difference for anybody");
    links.proxies[0].sites = Ok(vec![SiteInfo { previews: PreviewInfo { count: 1, open: 1, ..PreviewInfo::default() }, ..info("a.test", Some(7)) }]);
    assert_eq!(links.agreement("a.test"), "the servers do not agree: one 1 open preview links where the others have 0");
    let mut times = same.clone();
    times.proxies[0].sites = Ok(vec![SiteInfo { bytes: 1, changed: 5, certificate: Some(CertificateInfo { state: "serving".to_string(), days_left: 9, ended: false, renewal: None, failing: false, shares: None }), ..info("a.test", Some(7)) }]);
    assert_eq!(times.agreement("a.test"), "all 3 servers agree", "the size, the time and the certificate are shown and not compared");
    let alone = Listing { proxies: vec![proxy("one", vec![info("a.test", Some(7))])] };
    assert_eq!(alone.agreement("a.test"), "one server answered");
    assert_eq!(Listing { proxies: Vec::new() }.agreement("a.test"), "no server that answered has this site");
}

#[test]
fn a_rollout_on_one_server_only_is_a_difference_and_the_words_name_the_versions() {
    let mut rolling = info("a.test", Some(7));
    rolling.rollout = Some(RolloutInfo { percent: 5, new_version: Some(8), new_root: "08".repeat(32), old_version: Some(7), old_root: Some("07".repeat(32)) });
    let listing = Listing { proxies: vec![proxy("one", vec![rolling.clone()]), proxy("two", vec![rolling]), proxy("three", vec![info("a.test", Some(7))])] };
    assert_eq!(listing.agreement("a.test"), "the servers do not agree: three no rollout where the others have a rollout of 5% to v8 (the rest v7)");
    // Everybody gets the live version on both: one was told so, and the other got the site later.
    let mut done = info("a.test", Some(7));
    done.rollout = Some(RolloutInfo { percent: 100, new_version: Some(7), new_root: format!("{:064x}", 7), old_version: None, old_root: None });
    let listing = Listing { proxies: vec![proxy("one", vec![done.clone()]), proxy("two", vec![info("a.test", Some(7))])] };
    assert_eq!(listing.agreement("a.test"), "all 2 servers agree");
    done.rollout.as_mut().unwrap().new_root = format!("{:064x}", 8);
    let listing = Listing { proxies: vec![proxy("one", vec![done]), proxy("two", vec![info("a.test", Some(7))])] };
    assert!(listing.agreement("a.test").starts_with("the servers do not agree: "), "v8 is about to go live on one of them");
}

fn rolling(percent: u8) -> SiteInfo {
    let mut site = info("a.test", Some(7));
    site.mode = "staged".to_string();
    site.staged = vec![VersionRef { version: 8, root: format!("{:064x}", 8) }];
    site.rollout = Some(RolloutInfo { percent, new_version: Some(8), new_root: format!("{:064x}", 8), old_version: Some(7), old_root: Some(format!("{:064x}", 7)) });
    site.previews = PreviewInfo { count: 2, open: 2, loaded: None, last_end: NOW + 600, ends: Vec::new() };
    site.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left: 61, ended: false, renewal: None, failing: false, shares: None });
    site
}

#[test]
fn the_list_is_one_block_for_each_site_with_a_line_for_each_server_and_ends_with_what_to_type() {
    let listing = Listing { proxies: vec![proxy("web1", vec![rolling(5)]), proxy("web2", vec![rolling(5)])] };
    assert_eq!(
        listing.text(Some("main"), " --network main"),
        "a.test   network main   live v7   staged v8 at 5%   2 previews open\n  web1   ok        v7   v8 at 5%   certificate 61 days\n  web2   ok        v7   v8 at 5%   certificate 61 days\nall 2 servers agree\nNext: azproxy deploy --percent 25 --site a.test --version 8 --old 7 --network main   (to undo: deploy --percent 0)\n"
    );
    assert_eq!(Listing { proxies: Vec::new() }.text(None, ""), "no site on the servers that answered\nNext: azproxy deploy FOLDER --site HOST\n");
}

#[test]
fn a_server_that_differs_that_is_down_or_that_has_a_problem_says_so_in_its_line_and_in_the_next_line() {
    let mut behind = rolling(5);
    behind.rollout = None;
    behind.staged = Vec::new();
    let listing = Listing { proxies: vec![proxy("web1", vec![rolling(5)]), proxy("web2", vec![behind]), down("web3", "ssh to h failed")] };
    let text = listing.text(None, " --network main");
    assert!(text.starts_with("a.test   live v7   staged v8 at 5%   2 previews open\n"), "{text}");
    assert!(text.contains("\n  web1   ok        v7   v8 at 5%   certificate 61 days\n") && text.contains("\n  web2   differs   v7   certificate 61 days\n"), "{text}");
    assert!(text.contains("\n  web3   DOWN      ssh to h failed\n"), "{text}");
    assert!(text.contains("\nthe servers do not agree: web2 ") && text.ends_with("\nNext: azproxy status --long web3\n"), "{text}");
    let mut hurt = info("a.test", Some(7));
    hurt.problem = Some("the plan file is damaged: x".to_string());
    let text = Listing { proxies: vec![proxy("web1", vec![hurt])] }.text(None, "");
    assert!(text.contains("  web1   PROBLEM   v7   PROBLEM: the plan file is damaged: x\n"), "{text}");
    let behind_only = Listing { proxies: vec![proxy("web1", vec![info("a.test", Some(7))]), proxy("web2", vec![info("a.test", Some(6))])] };
    assert!(behind_only.text(None, " --network main").ends_with("Next: azproxy deploy FOLDER --site a.test --network main   (the same version again; a server that is behind takes it)\n"));
}

#[test]
fn what_to_type_next_follows_where_the_site_stands() {
    let one = |site: SiteInfo| Listing { proxies: vec![proxy("web1", vec![site])] };
    assert_eq!(one(info("a.test", Some(7))).next_line(None, " --proxy web1"), "Next: azproxy deploy FOLDER --site a.test   (a new version)");
    assert_eq!(one(info("a.test", None)).next_line(None, ""), "Next: azproxy deploy FOLDER --site a.test   (a new version)");
    let mut staged = info("a.test", Some(7));
    staged.staged = vec![VersionRef { version: 8, root: format!("{:064x}", 8) }];
    assert_eq!(one(staged.clone()).next_line(None, ""), "Next: azproxy deploy --percent 5 --site a.test --version 8 --old 7");
    staged.live = None;
    assert_eq!(one(staged).next_line(Some("a.test"), ""), "Next: azproxy deploy --percent 5 --site a.test --version 8");
    for (percent, step) in [(5, 25), (25, 50), (50, 100), (99, 100)] {
        assert!(one(rolling(percent)).next_line(None, "").starts_with(&format!("Next: azproxy deploy --percent {step} --site a.test --version 8 --old 7")), "{percent}");
    }
    let mut done = rolling(100);
    done.staged = Vec::new();
    assert_eq!(one(done).next_line(None, ""), "Next: azproxy deploy FOLDER --site a.test   (a new version)");
}

#[test]
fn show_says_every_version_with_its_root_and_an_unknown_site_names_the_known_ones() {
    let mut live = info("a.test", Some(7));
    live.staged = vec![VersionRef { version: 8, root: format!("{:064x}", 8) }];
    live.follows = Some("pages/site.sdt".to_string());
    let listing = Listing { proxies: vec![proxy("one", vec![live]), proxy("two", Vec::new())] };
    let text = listing.show_text("a.test", NOW, "").unwrap();
    assert!(text.starts_with("a.test\nserver one\n  mode       auto\n  live       v7 (root 0000"), "{text}");
    assert!(text.contains("  staged     v8 (root ") && text.contains("  size       2.0 KiB\n") && text.contains("  changed    2 min ago\n") && text.contains("  follows    pages/site.sdt\n"), "{text}");
    assert!(text.contains("server two\n  no such site\n") && text.contains("\nthe servers do not agree: two has no such site\nNext: "), "{text}");
    assert!(text.lines().last().unwrap().starts_with("Next: "), "{text}");
    let unknown = listing.show_text("b.test", NOW, "").unwrap_err();
    assert_eq!((unknown.exit, unknown.code.as_str()), (2, "unknown-site"));
    assert!(unknown.message.contains("a.test"), "{}", unknown.message);
}

#[test]
fn the_status_is_one_line_for_each_server_and_one_sentence_about_how_it_stands() {
    let mut web1 = info("pages.example.org", Some(3));
    web1.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left: 61, ended: false, renewal: None, failing: false, shares: None });
    let all_ok = Listing { proxies: vec![proxy("web1", vec![web1.clone()]), proxy("web2", vec![web1.clone()])] };
    assert_eq!(
        all_ok.status_text(Some("main"), " --network main"),
        "network main: 2 servers, 1 site\n  web1   web1.example.org   ok       pages.example.org v3\n  web2   web2.example.org   ok       pages.example.org v3\nAll 2 servers are ok.\nNext: azproxy site list\n"
    );
    let one_down = Listing { proxies: vec![proxy("web1", vec![web1.clone()]), down("web2", "did not answer in 10 s")] };
    assert_eq!(
        one_down.status_text(None, ""),
        "2 servers, 1 site\n  web1   web1.example.org   ok       pages.example.org v3\n  web2   web2.example.org   DOWN     did not answer in 10 s\n1 of 2 servers is down. Visitors can still load pages.example.org from web1.\nNext: azproxy status --long web2\n"
    );
    let mut near = web1.clone();
    near.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left: 12, ended: false, renewal: None, failing: false, shares: None });
    assert_eq!(
        Listing { proxies: vec![proxy("web1", vec![near.clone()])] }.status_text(None, ""),
        "1 server, 1 site\n  web1   web1.example.org   PROBLEM  pages.example.org v3\nweb1 needs a look: pages.example.org certificate 12 days: renew it.\nNext: azproxy status --long web1\n"
    );
    // The sentence names each site that needs a look and why, at most three; a site without a live version is no cause by itself.
    let mut damaged = info("b.example.org", Some(1));
    damaged.problem = Some("the plan file is damaged: line 2".to_string());
    let idle = info("localhost", None);
    let mut many = vec![near.clone(), damaged, idle];
    for host in ["c.example.org", "d.example.org"] {
        let mut one = near.clone();
        one.host = host.to_string();
        many.push(one);
    }
    let text = Listing { proxies: vec![proxy("web1", many)] }.status_text(None, "");
    assert!(text.contains("\nweb1 needs a look: pages.example.org certificate 12 days: renew it; b.example.org the plan file is damaged: line 2; c.example.org certificate 12 days: renew it; 1 more.\n"), "{text}");
    assert!(!text.contains("localhost certificate") && !text.contains("localhost no"), "{text}");
    let nothing = Listing { proxies: Vec::new() };
    assert_eq!(nothing.status_text(None, ""), "0 servers, 0 sites\nNext: azproxy install USER@HOST\n");
    let empty = Listing { proxies: vec![proxy("web1", Vec::new())] };
    assert_eq!(empty.status_text(None, " --proxy web1"), "1 server, 0 sites\n  web1   web1.example.org   ok       no site yet\nThe server is ok.\nNext: azproxy deploy FOLDER --site HOST\n");
}

#[test]
fn the_words_for_a_certificate_say_when_to_renew_with_one_number_for_everything() {
    let words = |state: &str, days_left: u64, ended: bool| CertificateInfo { state: state.to_string(), days_left, ended, renewal: None, failing: false, shares: None }.words();
    assert_eq!(words("serving", 61, false), "certificate 61 days");
    assert_eq!(words("serving", CERT_WARN_DAYS + 1, false), format!("certificate {} days", CERT_WARN_DAYS + 1));
    assert_eq!(words("serving", CERT_WARN_DAYS, false), format!("certificate {CERT_WARN_DAYS} days: renew it"));
    assert_eq!(words("serving", 1, false), "certificate 1 day: renew it");
    assert_eq!(words("serving", 0, true), "certificate ended: renew it");
    assert_eq!(words("none", 0, false), "no certificate yet");
    assert_eq!(words("self-signed", 390, false), "self-signed, no certificate yet");
    assert_eq!(words("kept-old", 40, false), "certificate 40 days (a newer file was not taken)");
}

#[test]
fn a_site_that_is_kept_by_acme_says_how_its_renewal_goes_instead_of_asking_for_a_hand() {
    let with = |days_left: u64, renewal: &str, failing: bool| CertificateInfo { state: "serving".to_string(), days_left, ended: false, renewal: Some(renewal.to_string()), failing, shares: None }.words();
    assert_eq!(with(61, "renews by itself", false), "certificate 61 days, renews by itself");
    assert_eq!(with(CERT_WARN_DAYS, "renews by itself", false), format!("certificate {CERT_WARN_DAYS} days, renews by itself"), "no \"renew it\" for a certificate that renews itself");
    assert_eq!(with(5, "WARNING: renewal failed 2 times", true), "certificate 5 days, WARNING: renewal failed 2 times");
    assert_eq!(with(1, "waiting for the CA's weekly limit", false), "certificate 1 day, waiting for the CA's weekly limit");
    let kept = CertificateInfo { state: "kept-old".to_string(), days_left: 40, ended: false, renewal: Some("renews by itself".to_string()), failing: false, shares: None };
    assert_eq!(kept.words(), "certificate 40 days (a newer file was not taken), renews by itself");
    let none = CertificateInfo { state: "none".to_string(), days_left: 0, ended: false, renewal: Some("asking for the first certificate".to_string()), failing: false, shares: None };
    assert_eq!(none.words(), "no certificate yet");
    let own = CertificateInfo { state: "self-signed".to_string(), days_left: 390, ended: false, renewal: Some("URGENT: no certificate, 3 times failed".to_string()), failing: true, shares: None };
    assert_eq!(own.words(), "self-signed, no certificate yet, URGENT: no certificate, 3 times failed");
    assert!(own.missing() && !own.in_use(), "a deploy with --acme still asks for the certificate");
    let mut row = info("a.test", Some(1));
    row.certificate = Some(CertificateInfo { days_left: 3, renewal: None, failing: false, ..own });
    assert!(!needs_a_look(&row), "the server makes its own pair new by itself");
}

#[test]
fn a_row_needs_a_look_for_a_renewal_that_fails_and_not_for_a_certificate_that_renews_itself_near_its_end() {
    let row = |days_left: u64, ended: bool, renewal: Option<&str>, failing: bool| {
        let mut one = info("a.test", Some(1));
        one.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left, ended, renewal: renewal.map(str::to_string), failing, shares: None });
        needs_a_look(&one)
    };
    assert!(!row(61, false, None, false));
    assert!(row(CERT_WARN_DAYS, false, None, false), "a certificate that a person renews and that is near its end");
    assert!(!row(CERT_WARN_DAYS, false, Some("renews by itself"), false), "one that renews by itself is not");
    assert!(row(CERT_WARN_DAYS + 20, false, Some("URGENT: renewal failed 4 times"), true), "a failing renewal is a look, far from the end too");
    assert!(row(0, true, Some("renews by itself"), false), "a certificate that ended is a look whoever renews it");
}

#[test]
fn the_renewal_is_in_the_json_of_a_row_and_a_row_of_an_older_server_without_it_is_read() {
    let mut one = info("a.test", Some(7));
    one.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left: 40, ended: false, renewal: Some("WARNING: renewal failed 1 time".to_string()), failing: true, shares: None });
    let json = one.to_json();
    assert_eq!((json["certificate"]["renewal"].as_str(), json["certificate"]["failing"].as_bool()), (Some("WARNING: renewal failed 1 time"), Some(true)));
    assert_eq!(SiteInfo::from_json(&json), Some(one));
    let old = serde_json::json!({ "host": "a.test", "mode": "auto", "live": null, "staged": [], "older": [], "rollout": null, "previews": { "count": 0, "open": 0, "last_end": 0 }, "bytes": 1, "changed": 2, "follows": null, "certificate": { "state": "serving", "days_left": 9, "ended": false }, "problem": null });
    let read = SiteInfo::from_json(&old).expect("the row of a server before ACME is read");
    assert_eq!(read.certificate, Some(CertificateInfo { state: "serving".to_string(), days_left: 9, ended: false, renewal: None, failing: false, shares: None }));
}

#[test]
fn a_site_on_the_self_signed_pair_is_one_without_a_certificate_for_a_program_of_an_earlier_version() {
    let mut one = info("a.test", Some(7));
    one.certificate = Some(CertificateInfo { state: "self-signed".to_string(), days_left: 390, ended: false, renewal: None, failing: false, shares: None });
    let json = one.to_json();
    assert_eq!((json["certificate"]["state"].as_str(), json["certificate"]["self_signed"].as_bool()), (Some("none"), Some(true)));
    assert_eq!(SiteInfo::from_json(&json), Some(one.clone()));
    one.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left: 60, ended: false, renewal: Some("comes with www.test".to_string()), failing: false, shares: Some("www.test".to_string()) });
    let mut json = one.to_json();
    assert_eq!(SiteInfo::from_json(&json), Some(one));
    // The word of a server goes into a sentence and a command of this computer: what is no host name is nothing.
    for odd in ["www.test --proxy x", "../www.test", "www.test\u{1b}[2J", "WWW.test", ""] {
        json["certificate"]["shares"] = serde_json::json!(odd);
        assert_eq!(SiteInfo::from_json(&json).unwrap().certificate.unwrap().shares, None, "{odd:?}");
    }
}

#[test]
fn a_site_with_an_acme_file_is_listed_with_the_words_of_its_renewal() {
    let bench = bench();
    crate::certs::CertStatus { checked: NOW, state: crate::certs::State::Serving, sha256: None, not_after: NOW + 40 * 86_400, names: vec!["a.test".to_string()], policy: crate::tls::Policy::Hybrid, hybrid: 0, classical: 0, note: String::new() }.save(&bench.store).unwrap();
    let plain = collect(&bench.proxy, NOW, None).unwrap();
    assert_eq!((plain[0].certificate.as_ref().unwrap().renewal.clone(), plain[0].certificate.as_ref().unwrap().failing), (None, false), "no acme.txt, no words");
    let settings = crate::acme_site::Settings { directory: crate::acme::LETS_ENCRYPT.to_string(), contact: None, terms: None, way: crate::acme_site::Way::Http, names: Vec::new() };
    azdrive_cli::tools::perm::write_file(&bench.store.acme_file(), settings.to_text().as_bytes(), 0o600, true).unwrap();
    let asking = collect(&bench.proxy, NOW, None).unwrap();
    let words = asking[0].certificate.as_ref().unwrap();
    assert_eq!((words.renewal.as_deref(), words.failing), (Some("asking for the first certificate"), false));
    let state = crate::acme_site::State { outcome: crate::acme_site::Outcome::Failed, tried: NOW - 10, failures: 3, since: NOW - 100, next: NOW + 100, said: "the authority said no".to_string(), ..crate::acme_site::State::never() };
    state.save(&bench.store).unwrap();
    let failing = collect(&bench.proxy, NOW, None).unwrap();
    let words = failing[0].certificate.as_ref().unwrap();
    assert_eq!((words.renewal.as_deref(), words.failing), (Some("URGENT: no certificate, 3 times failed"), true));
    assert!(needs_a_look(&failing[0]));
    assert_eq!(words.shares, None);
}

#[test]
fn a_site_with_the_certificate_of_another_one_names_it_and_one_that_is_on_acme_itself_does_not() {
    let bench = bench();
    let put = |path: &std::path::Path, bytes: &[u8]| azdrive_cli::tools::perm::write_file(path, bytes, 0o600, true).unwrap();
    let settings = |names: &[&str]| crate::acme_site::Settings { directory: crate::acme::LETS_ENCRYPT.to_string(), contact: None, terms: None, way: crate::acme_site::Way::Http, names: names.iter().map(|name| (*name).to_string()).collect() }.to_text();
    let first = bench.proxy.ensure_site("www.test").unwrap();
    put(&first.acme_file(), settings(&["a.test"]).as_bytes());
    let pki = crate::pki::make(&["www.test", "a.test"], (NOW - 86_400, NOW + 60 * 86_400), 1);
    let bundle = crate::certs::join_bundle(&pki.chain_pem, &pki.key_pem);
    put(&bench.store.bundle_file(), &bundle);
    let origin = crate::acme_site::Origin { host: "www.test".to_string(), bundles: vec![azul_crypto::compat::sha256(&bundle)] };
    put(&crate::acme_site::Origin::file(&bench.store), origin.to_text().as_bytes());
    crate::certs::CertStatus { checked: NOW, state: crate::certs::State::Serving, sha256: None, not_after: NOW + 60 * 86_400, names: vec!["a.test".to_string()], policy: crate::tls::Policy::Hybrid, hybrid: 0, classical: 0, note: String::new() }.save(&bench.store).unwrap();
    let shares = || collect(&bench.proxy, NOW, Some("a.test")).unwrap()[0].certificate.as_ref().unwrap().shares.clone();
    assert_eq!(shares().as_deref(), Some("www.test"));
    put(&bench.store.acme_file(), settings(&[]).as_bytes());
    assert_eq!(shares(), None, "it has settings of its own now, whatever file it still has");
}

#[test]
fn the_listing_as_json_has_every_server_and_for_each_host_whether_they_agree_and_what_to_type_next() {
    let listing = Listing { proxies: vec![proxy("one", vec![info("a.test", Some(7))]), proxy("two", vec![info("a.test", Some(6))]), down("three", "down")] };
    let json = listing.to_json();
    assert_eq!(json["proxies"].as_array().map(Vec::len), Some(3));
    assert_eq!((json["proxies"][0]["sites"][0]["host"].as_str(), json["proxies"][2]["error"].as_str()), (Some("a.test"), Some("down")));
    assert_eq!((json["proxies"][0]["reachable"].as_bool(), json["proxies"][2]["reachable"].as_bool(), json["proxies"][0]["address"].as_str()), (Some(true), Some(false), Some("one.example.org")));
    assert!(json["proxies"][2]["sites"].is_null());
    assert_eq!((json["sites"][0]["host"].as_str(), json["sites"][0]["agree"].as_bool()), (Some("a.test"), Some(false)));
    assert!(json["sites"][0]["summary"].as_str().is_some_and(|text| text.starts_with("the servers do not agree")), "{json}");
    assert_eq!(json["next"].as_str(), Some("Next: azproxy status --long three"));
}

#[test]
fn a_size_is_said_in_the_unit_a_person_reads() {
    assert_eq!(bytes_text(0), "0 B");
    assert_eq!(bytes_text(1023), "1023 B");
    assert_eq!(bytes_text(1024), "1.0 KiB");
    assert_eq!(bytes_text(1024 * 1024 - 1), "1024.0 KiB");
    assert_eq!(bytes_text(3 * 1024 * 1024 / 2), "1.5 MiB");
}

#[cfg(feature = "install")]
mod remote {
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        home::{Home, ProxyRecord},
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn home_of_two() -> (TempDir, Home) {
        let dir = TempDir::new("azproxy-sitelist-home");
        let home = Home::new(dir.path().join("home"));
        for name in ["one", "two"] {
            home.save_record(&ProxyRecord { name: name.to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![name.len() as u8; 32], link: crate::fixtures::link(name.len() as u8), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
        }
        let mut network = azlin_sdt::network::Network::new("main").unwrap();
        network.add("one").unwrap();
        network.add("two").unwrap();
        home.save_network(&network).unwrap();
        (dir, home)
    }

    /// What a proxy prints for its sites, as the script of the owner's computer reads it.
    fn answer(sites: Vec<SiteInfo>) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::Output> {
        let listing = Listing { proxies: vec![proxy("x", sites)] };
        output(0, &format!("AZ-RC=0\nAZ-JSON={}\n", listing.to_json()), "")
    }

    /// `sh -n`: the shell reads the script and says whether it parses, and runs none of it.
    fn parses(script: &str) {
        use std::{
            io::Write as _,
            process::{Command, Stdio},
        };
        let mut child = Command::new("sh").arg("-n").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn the_script_asks_the_proxy_as_its_own_user_for_a_json_line_and_names_the_site_only_when_asked() {
        for instance in [Instance::default(), Instance::new(Some("two")).unwrap()] {
            for site in [None, Some("a.test")] {
                let script = list_script(&instance, site);
                parses(&script);
                assert!(script.contains(&format!("runuser -u {} --", instance.user())) && script.contains(&format!("sudo -n -u {}", instance.user())), "{script}");
                assert!(script.contains("--root \"$ROOT\" --json") && script.contains("AZ-ERROR=not-installed") && script.contains("AZ-JSON="), "{script}");
                assert_eq!(words_of(&script, "R")[..2], ["site".to_string(), if site.is_some() { "show" } else { "list" }.to_string()], "{script}");
            }
        }
    }

    #[test]
    fn a_network_is_asked_one_proxy_after_the_other_and_one_that_cannot_answer_is_a_row_with_the_reason() {
        let (_dir, home) = home_of_two();
        let ssh = Scripted::new(1).answering(vec![answer(vec![info("a.test", Some(7))])]);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let found = listing(&ssh, &home, &Scope::Network("main".to_string()), None, NOW).unwrap();
        assert_eq!(found.proxies.iter().map(|proxy| proxy.proxy.as_str()).collect::<Vec<_>>(), ["one", "two"]);
        assert_eq!(found.proxies[0].sites, Ok(vec![info("a.test", Some(7))]));
        assert!(found.proxies[1].sites.as_ref().is_err_and(|why| !why.is_empty()), "{:?}", found.proxies[1]);
        assert_eq!(ssh.scripts().len(), 2);
        assert!(found.text(None, "").contains("\n  two   DOWN      "), "{}", found.text(None, ""));
        assert_eq!(found.proxies.iter().map(|proxy| proxy.address.as_str()).collect::<Vec<_>>(), ["example.org", "example.org"]);
    }

    /// The steps of the day are in the answer for one site only, so the server has to hear which one.
    #[test]
    fn the_server_is_told_the_site() {
        let (_dir, home) = home_of_two();
        let ssh = Scripted::new(1).answering(vec![answer(vec![info("a.test", Some(7))]), answer(Vec::new())]);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let found = listing(&ssh, &home, &Scope::Network("main".to_string()), Some("a.test"), NOW).unwrap();
        assert_eq!((found.proxies[0].sites.clone(), found.proxies[1].sites.clone()), (Ok(vec![info("a.test", Some(7))]), Ok(Vec::new())));
        assert!(ssh.scripts().iter().all(|script| words_of(script, "R") == ["site", "show", "a.test", "--root", "R", "--json"]));
    }

    /// The words that the script gives to the program, with `root` for its folder.
    fn words_of(script: &str, root: &str) -> Vec<String> {
        let line = script.lines().find(|line| line.starts_with("OUT=$(")).unwrap();
        let words = line.split_once("\"$BIN\" ").unwrap().1.split_once(" 2>").unwrap().0;
        words.split(' ').map(|word| word.trim_matches('\'').replace("\"$ROOT\"", root)).collect()
    }

    /// The very words of the script, with the program itself: the whole day of the site is in the answer, and it fits into what is read of it.
    #[test]
    fn the_program_knows_the_words_of_the_script_and_gives_the_day() {
        use crate::traffic::{Report, Step, Sums, STEP_SECONDS};
        let bench = super::bench();
        let steps = (0..288u64).map(|at| Step { start: 6_000_000 * STEP_SECONDS + at * STEP_SECONDS, sums: Sums { requests: 1_234_567, errors: 12_345, cache_hits: 987_654, cache_asks: 1_111_111, app_us: 98_765_432_100, app_count: 123_456, database_us: 45_678_901_234, database_count: 1_234_567, limited: 1_234, bands: [38_580; 32] }, memory_bytes: 123_456_789, peak: 98_765, peak_at: NOW }).collect();
        std::fs::create_dir_all(bench.store.traffic_file().parent().unwrap()).unwrap();
        std::fs::write(bench.store.traffic_file(), Report { checked: NOW, versions: Vec::new(), steps }.to_text()).unwrap();
        let ask = |site: Option<&str>| {
            let env = crate::cli::Env { home: None, keychain: crate::keychain::Keychain::files(), exe_dir: None, ssh_dir: None, ssh: None, host_name: None, vars: crate::cli::Vars::default(), resolve: None, now: NOW, stdin: None, allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None, colour: false };
            let line = words_of(&list_script(&Instance::default(), site), &bench.proxy.root().display().to_string());
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = crate::cli::run(&line, &env, &mut out, &mut err);
            assert_eq!(code, 0, "{line:?}: {}", String::from_utf8_lossy(&err));
            assert!(out.len() * 3 / 2 < remote_list::ANSWER_MAX, "{}", out.len());
            serde_json::from_slice::<Value>(&out).unwrap()["proxies"][0]["sites"].clone()
        };
        let day = ask(Some("a.test"));
        let first = &day[0]["traffic"]["steps"][0];
        assert_eq!((day.as_array().unwrap().len(), day[0]["traffic"]["steps"].as_array().map(Vec::len), first[1].as_u64(), first[11].as_u64()), (1, Some(288), Some(1_234_567), Some(123_456)));
        assert_eq!(ask(Some("b.test")), json!([]), "no such site is an answer, and no failure");
        let all = ask(None);
        assert!(all[0]["traffic"].is_object() && all[0]["traffic"]["steps"].is_null(), "the list of all sites stays short");
    }

    #[test]
    fn a_proxy_that_says_it_failed_or_is_not_installed_is_a_row_and_a_name_that_is_none_is_refused_first() {
        let (_dir, home) = home_of_two();
        let ssh = Scripted::new(1).answering(vec![output(0, "AZ-RC=78\nAZ-JSON=azproxy: the plan file is damaged\n", ""), output(40, "", "AZ-ERROR=not-installed\n")]);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let found = listing(&ssh, &home, &Scope::All, None, NOW).unwrap();
        assert!(found.proxies[0].sites.as_ref().is_err_and(|why| why.contains("plan file is damaged")), "{:?}", found.proxies[0]);
        assert!(found.proxies[1].sites.as_ref().is_err_and(|why| why.contains("not installed")), "{:?}", found.proxies[1]);
        let none = Scripted::new(1);
        assert_eq!(listing(&none, &home, &Scope::Proxy("nope".to_string()), None, NOW).unwrap_err().exit, 2);
        assert_eq!(listing(&none, &home, &Scope::Network("nope".to_string()), None, NOW).unwrap_err().exit, 2);
        assert_eq!(listing(&none, &home, &Scope::All, Some("A B"), NOW).unwrap_err().exit, 64);
        let other = TempDir::new("azproxy-sitelist-empty");
        let empty = Home::new(other.path().join("home"));
        assert_eq!(listing(&none, &empty, &Scope::All, None, NOW).unwrap_err().code, "no-proxies");
        assert!(none.scripts().is_empty());
    }

    #[test]
    fn a_line_on_the_standard_error_of_the_server_does_not_spoil_the_list() {
        // Seen on a server with an older glibc: the loader warns on the standard error and the program runs.
        let warning = "/usr/local/bin/azproxy: /lib/x86_64-linux-gnu/libc.so.6: weak version `GLIBC_2.39' not found";
        let json = r#"{"network":null,"proxies":[{"address":"","error":null,"name":"/var/lib/azproxy","reachable":true,"sites":[]}],"sites":[]}"#;
        assert_eq!(super::super::remote_list::answer_of(0, json, warning).unwrap().sites.len(), 0);
        let broken = super::super::remote_list::answer_of(0, "", warning).unwrap_err();
        assert!(broken.message.contains("not a list of sites") && broken.message.contains("GLIBC_2.39"), "{}", broken.message);
        let failed = super::super::remote_list::answer_of(78, "", "azproxy: the plan file is damaged").unwrap_err();
        assert!(failed.message.contains("plan file is damaged"), "{}", failed.message);
        let script = list_script(&Instance::default(), None);
        assert!(script.contains("--json 2>\"$ERRF\"") && script.contains("AZ-ERR=") && !script.contains("--json 2>&1"), "{script}");
    }

    #[test]
    fn a_root_on_this_computer_needs_no_server() {
        let bench = bench();
        let one = add(&bench, 1, "<h1>one</h1>");
        bench.store.set_current(&version_name(1, &one)).unwrap();
        let (_dir, home) = home_of_two();
        let none = Scripted::new(1);
        let found = listing(&none, &home, &Scope::Root(bench.proxy.root().to_path_buf()), Some("a.test"), NOW).unwrap();
        assert_eq!(found.hosts(), ["a.test"]);
        assert!(none.scripts().is_empty());
    }
}

#[test]
fn the_kept_versions_older_than_the_live_one_are_the_way_back() {
    let bench = bench();
    let one = add(&bench, 1, "<h1>one</h1>");
    let two = add(&bench, 2, "<h1>two</h1>");
    let three = add(&bench, 3, "<h1>three</h1>");
    bench.store.set_current(&version_name(2, &two)).unwrap();
    let info = &collect(&bench.proxy, NOW, None).unwrap()[0];
    assert_eq!(info.older, [VersionRef { version: 1, root: hex(&one) }]);
    assert_eq!(info.staged, [VersionRef { version: 3, root: hex(&three) }]);
    assert_eq!(SiteInfo::from_json(&info.to_json()).as_ref(), Some(info));
    // a server of an earlier version of the program does not say what it keeps: nothing is known to be kept
    let mut json = info.to_json();
    json.as_object_mut().unwrap().remove("older");
    assert!(SiteInfo::from_json(&json).unwrap().older.is_empty());
}

/// While the pages of a new version are made, visitors get the one before: that is what a server says is live, and the way back leads to it
/// and not to the version below it, whichever way the new one came.
#[test]
fn the_way_back_from_a_version_that_is_held_back_is_the_one_that_visitors_get() {
    let bench = bench();
    let roots: Vec<[u8; 32]> = (1..=3).map(|n| add(&bench, n, &format!("<h1>{n}</h1>"))).collect();
    let mut holder = crate::serving::Holder::take(&bench.store).unwrap();
    let gives = |live: usize, next: usize| crate::serving::Gives { live: Some((live as u64, roots[live - 1])), next: Some((next as u64, roots[next - 1])), share: None };
    holder.tell(gives(2, 3));
    let plan = crate::plan::Plan { mode: crate::plan::Mode::Staged, rollout: Some(crate::plan::Rollout { new: roots[2], old: Some(roots[1]), percent: 100, issued: 5 }), grants: Vec::new() };
    let plan_at_100 = plan.clone();
    // By a push (`state/current` names it already), and by a rollout that says 100 percent.
    for (named, plan) in [(3, None), (2, Some(plan))] {
        bench.store.set_current(&version_name(named, &roots[named as usize - 1])).unwrap();
        if let Some(plan) = plan {
            plan.save(&bench.store).unwrap();
        }
        let info = &collect(&bench.proxy, NOW, None).unwrap()[0];
        assert_eq!(info.live.as_ref().map(|live| live.version), Some(2), "state/current names {named}");
        let back = info.way_back().unwrap();
        assert_eq!((back.from_number, back.to_number, back.to_root), (Some(3), Some(2), hex(&roots[1])));
    }
    // Back from 3, which is live and broken, to 2, whose app is still starting: asked for again, it is the same way.
    bench.store.set_current(&version_name(3, &roots[2])).unwrap();
    holder.tell(gives(3, 2));
    let back_to_two = crate::plan::Rollout { new: roots[2], old: Some(roots[1]), percent: 0, issued: 6 };
    crate::plan::Plan { mode: crate::plan::Mode::Staged, rollout: Some(back_to_two), grants: Vec::new() }.save(&bench.store).unwrap();
    let info = &collect(&bench.proxy, NOW, None).unwrap()[0];
    assert_eq!(info.live.as_ref().map(|live| live.version), Some(3));
    let back = info.way_back().unwrap();
    assert_eq!((back.from_number, back.to_number, back.to_root), (Some(3), Some(2), hex(&roots[1])));
    bench.store.set_current(&version_name(2, &roots[1])).unwrap();
    plan_at_100.save(&bench.store).unwrap();
    drop(holder);
    let info = &collect(&bench.proxy, NOW, None).unwrap()[0];
    assert_eq!(info.rollout.as_ref().map(|rollout| rollout.percent), Some(100), "no server runs: the files say how it stands");
    assert_eq!(info.monitor.gives, Runs::NoServer, "and nobody gets anything from it");
    assert_eq!(SiteInfo::from_json(&info.to_json()).unwrap().monitor.gives, Runs::NoServer);
}

/// What the running server gives travels to the computer of the owner whole, or not at all.
#[test]
fn what_a_server_gives_travels_in_the_list() {
    let bench = bench();
    let one = add(&bench, 1, "<h1>one</h1>");
    let two = add(&bench, 2, "<h1>two</h1>");
    bench.store.set_current(&version_name(1, &one)).unwrap();
    let mut holder = crate::serving::Holder::take(&bench.store).unwrap();
    for share in [None, Some((25, two, one))] {
        let gives = crate::serving::Gives { live: Some((1, one)), next: None, share };
        holder.tell(gives);
        let info = &collect(&bench.proxy, NOW, None).unwrap()[0];
        assert_eq!(info.monitor.gives, Runs::Gives(gives));
        assert_eq!(SiteInfo::from_json(&info.to_json()).as_ref(), Some(info));
        assert!(info.holds(&one) && info.holds(&two) && !info.holds(&[9; 32]));
    }
    let mut json = collect(&bench.proxy, NOW, None).unwrap()[0].to_json();
    json["gives"]["share"]["new"] = serde_json::json!("no root");
    assert_eq!(SiteInfo::from_json(&json).unwrap().monitor.gives, Runs::NotSaid, "half of it would be another state");
    // an azproxy of an earlier version has no such field: that is no server that does not run
    json.as_object_mut().unwrap().remove("gives");
    let old = SiteInfo::from_json(&json).unwrap();
    assert_eq!(old.monitor.gives, Runs::NotSaid);
    assert_eq!(SiteInfo::from_json(&old.to_json()).unwrap().monitor.gives, Runs::NotSaid);
}

#[test]
fn the_versions_the_servers_name_are_found_by_number_and_a_number_with_two_contents_is_refused() {
    let mut one = info("a.test", Some(7));
    one.older = vec![VersionRef { version: 6, root: format!("{:064x}", 6) }];
    one.staged = vec![VersionRef { version: 8, root: format!("{:064x}", 8) }];
    let mut two = one.clone();
    two.staged.push(VersionRef { version: 9, root: format!("{:064x}", 9) });
    let listing = Listing { proxies: vec![proxy("one", vec![one.clone()]), proxy("two", vec![two]), down("three", "no ssh")] };
    let versions = listing.versions_of("a.test").unwrap();
    assert_eq!(versions.iter().map(|one| one.version).collect::<Vec<_>>(), [6, 7, 8, 9]);
    assert!(listing.versions_of("other.test").unwrap().is_empty());
    let (row, agree) = listing.held("a.test").unwrap();
    assert_eq!(row.host, "a.test");
    assert!(!agree, "one server has a version more");
    let mut clash = one.clone();
    clash.staged = vec![VersionRef { version: 8, root: format!("{:064x}", 88) }];
    let split = Listing { proxies: vec![proxy("one", vec![one]), proxy("two", vec![clash])] };
    let why = split.versions_of("a.test").unwrap_err();
    assert!(why.contains("number 8") && why.contains("a.test"), "{why}");
    let mut rolling = info("a.test", Some(7));
    rolling.rollout = Some(RolloutInfo { percent: 5, new_version: Some(8), new_root: "08".repeat(32), old_version: Some(7), old_root: Some(format!("{:064x}", 7)) });
    let found = Listing { proxies: vec![proxy("one", vec![rolling])] }.versions_of("a.test").unwrap();
    assert_eq!(found.iter().map(|one| one.version).collect::<Vec<_>>(), [7, 8], "the two versions of a rollout are named too");
}

#[test]
fn a_site_paused_on_one_server_is_said_and_the_servers_hold_the_same() {
    let shown = info("a.test", Some(7));
    let paused = SiteInfo { paused: Some(1_800_000_000), ..shown.clone() };
    let listing = Listing { proxies: vec![proxy("one", vec![shown.clone()]), proxy("two", vec![paused.clone()])] };
    assert_eq!(listing.agreement("a.test"), "the servers do not agree: two paused where the others are not");
    assert!(listing.held("a.test").unwrap().1, "the versions are the same on both");
    assert!(listing.fix("a.test", " --network main").starts_with("azproxy site go-on a.test --network main "), "{}", listing.fix("a.test", ""));
    let behind = Listing { proxies: vec![proxy("one", vec![info("a.test", Some(8))]), proxy("two", vec![paused])] };
    assert!(!behind.held("a.test").unwrap().1, "another version is live on one");
    assert!(behind.fix("a.test", "").starts_with("azproxy deploy FOLDER --site a.test"));
}

fn staged_site() -> SiteInfo {
    let mut site = info("a.test", Some(3));
    site.mode = "staged".to_string();
    site.older = vec![VersionRef { version: 2, root: format!("{:064x}", 2) }];
    site.staged = vec![VersionRef { version: 4, root: format!("{:064x}", 4) }, VersionRef { version: 5, root: format!("{:064x}", 5) }];
    site
}

#[test]
fn a_rollout_that_is_not_told_the_versions_takes_the_newest_staged_one_and_the_live_one() {
    let site = staged_site();
    assert_eq!(site.default_new().unwrap().version, 5);
    assert_eq!(site.default_old().unwrap().version, 3);
    let mut sharing = site.clone();
    sharing.rollout = Some(RolloutInfo { percent: 25, new_version: Some(4), new_root: format!("{:064x}", 4), old_version: Some(3), old_root: Some(format!("{:064x}", 3)) });
    assert_eq!(sharing.default_new().unwrap().version, 4, "the share that is on goes on with its own version, not the newest");
    assert_eq!(sharing.default_old().unwrap().version, 3);
    sharing.rollout.as_mut().unwrap().percent = 100;
    assert_eq!(sharing.default_new().unwrap().version, 5, "a share of 100 is done");
    let nothing = info("a.test", Some(3));
    let why = nothing.default_new().unwrap_err();
    assert!(why.contains("no version is staged for a.test") && why.contains("azproxy deploy FOLDER"), "{why}");
    let nothing_live = SiteInfo { live: None, ..info("a.test", None) };
    assert!(nothing_live.default_old().unwrap_err().contains("nothing is live for a.test yet"));
}

#[test]
fn going_back_is_to_the_old_version_of_the_share_that_is_on_else_to_the_kept_version_below_the_live_one() {
    let mut site = staged_site();
    site.rollout = Some(RolloutInfo { percent: 25, new_version: Some(4), new_root: format!("{:064x}", 4), old_version: Some(3), old_root: Some(format!("{:064x}", 3)) });
    let back = site.way_back().unwrap();
    assert_eq!((back.from_number, back.to_number), (Some(4), Some(3)));
    assert_eq!(back.words(&crate::outcome::Answers::ask(&["a"], |_| crate::outcome::Answer::Done(())).all_done().unwrap(), "a.test: "), "a.test: everybody is back on v3. v4 stays on the servers and nobody sees it.");
    // after 100 the new version is live and the old one is the kept version below it
    let mut done = staged_site();
    done.live = Some(VersionRef { version: 4, root: format!("{:064x}", 4) });
    done.older = vec![VersionRef { version: 2, root: format!("{:064x}", 2) }, VersionRef { version: 3, root: format!("{:064x}", 3) }];
    done.staged = Vec::new();
    done.rollout = Some(RolloutInfo { percent: 100, new_version: Some(4), new_root: format!("{:064x}", 4), old_version: None, old_root: None });
    let back = done.way_back().unwrap();
    assert_eq!((back.from_number, back.to_number, back.to_root.as_str()), (Some(4), Some(3), format!("{:064x}", 3).as_str()));
    // nothing older is kept
    let mut first = info("a.test", Some(1));
    first.older = Vec::new();
    let why = first.way_back().unwrap_err();
    assert!(why.contains("no older version on the servers") && why.contains("keep the last 3"), "{why}");
    assert!(info("a.test", None).way_back().is_err());
}

#[test]
fn pinned_flag_participates_in_agreement_and_proxy_memory_round_trips() {
    let mut pinned = info("a.test", Some(7));
    pinned.pinned = true;
    pinned.memory_index_bytes = 512;
    pinned.memory_body_bytes = 1024;
    pinned.app_cache_bytes = 256;
    assert_eq!(SiteInfo::from_json(&pinned.to_json()), Some(pinned.clone()));
    let mut p1 = proxy("web1", vec![pinned.clone()]);
    p1.memory = Some(ProxyMemory {
        total_bytes: 10240,
        surge_headroom_bytes: 2048,
        pin_budget_bytes: 8192,
        pinned_used_bytes: 1536,
        app_cache_used_bytes: 256,
        unpinned_used_bytes: 0,
        evictions: 3,
    });
    let listing = Listing { proxies: vec![p1.clone(), proxy("web2", vec![info("a.test", Some(7))])] };
    assert!(listing.agreement("a.test").contains("pinned in memory"), "{}", listing.agreement("a.test"));
    let json = listing.to_json().to_string();
    let (sites, mem) = read_server_json_with_memory(&json).unwrap();
    assert_eq!(sites, vec![pinned]);
    assert_eq!(mem, p1.memory);
    let old = r#"{"proxies":[{"name":"old","address":"","reachable":true,"sites":[{"host":"a.test","mode":"auto","live":null,"staged":[],"older":[],"rollout":null,"previews":{"count":0,"open":0,"last_end":0},"bytes":0,"changed":0,"follows":null,"certificate":null,"problem":null}],"error":null}]}"#;
    let (old_sites, old_mem) = read_server_json_with_memory(old).unwrap();
    assert_eq!(old_mem, None);
    assert!(!old_sites[0].pinned);
    assert_eq!((old_sites[0].memory_index_bytes, old_sites[0].memory_body_bytes, old_sites[0].app_cache_bytes), (0, 0, 0));
}

/// A server that joined a network has the pages at once and the certificate only when somebody brings it. A name in DNS leads to it all the same.
#[test]
fn a_server_without_the_certificate_that_the_others_have_is_not_called_ok() {
    let with = |state: &str, renewal: Option<&str>| {
        let mut one = info("pages.example.org", Some(3));
        one.certificate = Some(CertificateInfo { state: state.to_string(), days_left: 61, ended: false, renewal: renewal.map(str::to_string), failing: false, shares: None });
        one
    };
    let listing = |state: &str, renewal: Option<&str>| Listing { proxies: vec![proxy("web1", vec![with("serving", renewal)]), proxy("web2", vec![with(state, None)])] };
    for state in ["self-signed", "none"] {
        let text = listing(state, None).status_text(Some("main"), " --network main");
        assert!(text.contains("web1.example.org   ok ") && text.contains("web2.example.org   PROBLEM "), "{text}");
        assert!(text.contains("web2 has no certificate for pages.example.org, another server has: visitors get a warning there.") && !text.contains("are ok"), "{text}");
        assert!(text.ends_with("Next: azproxy cert --network main --site pages.example.org --cert FILE --key FILE\n"), "{text}");
    }
    let renews = listing("self-signed", Some("renews by itself")).status_text(Some("main"), " --network main");
    assert!(renews.ends_with("Next: azproxy cert pages.example.org --acme --network main\n"), "{renews}");
    assert_eq!(listing("none", None).to_json()["sites"][0]["without_certificate"], serde_json::json!(["web2"]));
    // A site that no server has a certificate for is as its owner left it: a first deploy, a site behind a TLS front.
    let nowhere = Listing { proxies: vec![proxy("web1", vec![with("none", None)]), proxy("web2", vec![with("none", None)])] };
    assert!(nowhere.status_text(None, "").contains("All 2 servers are ok."));
    assert_eq!(nowhere.to_json()["sites"][0]["without_certificate"], serde_json::json!([]));
}

/// A server that came later, or was off, may not have the version just before: then two servers would show two versions.
#[test]
fn the_way_back_is_a_version_that_every_server_has() {
    let version = |number: u64| VersionRef { version: number, root: format!("{number:064x}") };
    let site = |older: &[u64]| SiteInfo { live: Some(version(4)), staged: Vec::new(), rollout: None, older: older.iter().map(|one| version(*one)).collect(), ..info("a.test", Some(4)) };
    let of = |one: &[u64], two: &[u64]| Listing { proxies: vec![proxy("web1", vec![site(one)]), proxy("web2", vec![site(two)]), down("web3", "off")] }.way_back("a.test");
    let (back, lacking) = of(&[1, 2, 3], &[2, 3]).unwrap();
    assert_eq!((back.from_number, back.to_number, lacking.len()), (Some(4), Some(3), 0));
    let (back, lacking) = of(&[1, 2, 3], &[1, 2]).unwrap();
    assert_eq!((back.to_number, back.to_root, lacking), (Some(2), version(2).root, vec!["web2".to_string()]));
    let why = of(&[3], &[2]).unwrap_err();
    assert!(why.contains("v3 is not on web2") && why.contains("no older version is on every server"), "{why}");
    assert!(of(&[], &[]).unwrap_err().contains("no older version"));
}
