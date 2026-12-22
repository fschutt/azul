use std::net::IpAddr;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container, keyset, open, Keyset, SITE},
    plan::{Grant, Rollout},
    store::version_name,
};

const NOW: u64 = 1_800_000_000;

struct Bench {
    _dir: TempDir,
    store: Store,
    keys: Keyset,
}

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-rollout");
    let proxy = Store::new(dir.path());
    let store = proxy.ensure_site("a.test").unwrap();
    Bench { _dir: dir, store, keys: keyset() }
}

/// Decodes a version with one page into the versions folder of the site, and gives its root.
fn add(bench: &Bench, version: u64, page: &str) -> [u8; 32] {
    let (bytes, _) = container(&bench.keys, SITE, version, &[("index.html", page.as_bytes())]);
    let opened = open(bytes, &bench.keys);
    let root = opened.root();
    crate::fixtures::decode(&opened, &bench.store.versions_dir().join(version_name(version, &root))).unwrap();
    root
}

fn site(bench: &Bench, version: u64, page: &str) -> Arc<Site> {
    let root = add(bench, version, page);
    Arc::new(Site::load(&bench.store.version_dir(&root).unwrap()).unwrap())
}

fn request(query: Option<&str>) -> http::Request {
    http::Request { path: "/".to_string(), query: query.map(str::to_string), ..http::Request::default() }
}

fn extras(cookie: Option<&str>, agent: &str) -> http::Extras {
    http::Extras { cookie: cookie.map(str::to_string), user_agent: Some(agent.to_string()), ..http::Extras::default() }
}

fn visit(extras: &http::Extras, secure: bool) -> Visit<'_> {
    Visit { address: Some(IpAddr::from([203, 0, 113, 7])), extras, secure }
}

/// What a request is served: the site, the cookies set, whether the answer is private, whether it is the 503 of a staged site.
fn served(chosen: Chosen) -> (Option<Arc<Site>>, Vec<String>, bool, bool) {
    match chosen {
        Chosen::Serve { site, cookies, between, unreleased } => (site, cookies, between, unreleased),
        Chosen::Answer(_) => panic!("an answer that is ready was not expected"),
    }
}

fn split_picture(new: &Arc<Site>, old: &Arc<Site>, percent: u8) -> Picture {
    Picture { plan: Plan::default(), complete: true, staged: true, host: "a.test".to_string(), split: Some(Split { new: Arc::clone(new), old: Arc::clone(old), percent }), previews: Vec::new() }
}

#[test]
fn the_cookie_of_a_name_is_found_among_others() {
    assert_eq!(cookie_value("a=1; azp-bucket=12.abcd1234; b=2", "azp-bucket"), Some("12.abcd1234"));
    assert_eq!(cookie_value("azp-bucket=5.x", "azp-bucket"), Some("5.x"));
    assert_eq!(cookie_value("xazp-bucket=5.x; azp-bucket2=1", "azp-bucket"), None, "a name is a whole name");
    assert_eq!(cookie_value("", "azp-bucket"), None);
    assert_eq!(cookie_value("novalue; =3", "azp-bucket"), None);
}

#[test]
fn a_bucket_is_from_0_to_9999_the_same_for_the_same_visitor_and_another_for_another_rollout() {
    let (id, root, other) = ([1u8; 16], [2u8; 32], [3u8; 32]);
    let address = Some(IpAddr::from([203, 0, 113, 7]));
    let bucket = bucket_of(&id, &root, address, "Mozilla/5.0");
    assert!(u64::from(bucket) < BUCKETS);
    assert_eq!(bucket, bucket_of(&id, &root, address, "Mozilla/5.0"));
    let varied = [bucket_of(&id, &other, address, "Mozilla/5.0"), bucket_of(&id, &root, Some(IpAddr::from([203, 0, 113, 8])), "Mozilla/5.0"), bucket_of(&id, &root, address, "Mozilla/6.0"), bucket_of(&[9u8; 16], &root, address, "Mozilla/5.0")];
    assert!(varied.iter().any(|other| *other != bucket), "a visitor falls in another bucket for another version, address, agent or site");
    // A v4 and a v6 address of the same four bytes are two clients.
    assert_ne!(bucket_of(&id, &root, Some(IpAddr::from([1, 2, 3, 4])), ""), bucket_of(&id, &root, Some(IpAddr::from([0, 0, 0, 0, 0, 0, 0x0102, 0x0304])), ""));
}

#[test]
fn twenty_thousand_named_visitors_fall_in_the_buckets_as_a_fair_hash_does() {
    // The visitors are named, so the count is the same on every run. A fair hash puts about 5% of 20,000 below the bucket 500: mean 1,000, standard deviation 30.8 (binomial). Four deviations are 123.
    let (id, root) = ([0xa1u8; 16], [0x5au8; 32]);
    let address = Some(IpAddr::from([127, 0, 0, 1]));
    let below = |limit: u16| (0..20_000).filter(|number| bucket_of(&id, &root, address, &format!("visitor-{number}")) < limit).count();
    let five = below(500);
    assert!((877..=1123).contains(&five), "{five} of 20,000 are below the bucket 500");
    let half = below(5000);
    assert!((9_717..=10_283).contains(&half), "{half} of 20,000 are below the bucket 5000");
}

#[test]
fn a_visitor_with_no_cookie_gets_the_version_its_bucket_says_and_a_cookie_that_keeps_it() {
    let bench = bench();
    let (old, new) = (site(&bench, 1, "old"), site(&bench, 2, "new"));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(split_picture(&new, &old, 5));
    let tag = tag_of(&new);
    assert_eq!(tag, hex(&new.root)[..8].to_string());
    let (mut got_new, mut got_old) = (0, 0);
    for number in 0..300 {
        let agent = format!("visitor-{number}");
        let visitor = extras(None, &agent);
        let bucket = bucket_of(&new.site_id, &new.root, Some(IpAddr::from([203, 0, 113, 7])), &agent);
        let (site, cookies, between, unreleased) = served(choose(&shared, &request(None), &visit(&visitor, false), NOW));
        let site = site.unwrap();
        assert_eq!(site.version, if bucket < 500 { 2 } else { 1 }, "bucket {bucket}");
        assert!(between && !unreleased);
        assert_eq!(cookies, [format!("azp-bucket={bucket}.{tag}; Max-Age=86400; Path=/; HttpOnly; SameSite=Lax")]);
        if site.version == 2 {
            got_new += 1;
        } else {
            got_old += 1;
        }
        // The same visitor, now with its cookie: the same version, and no new cookie.
        let held = format!("other=1; azp-bucket={bucket}.{tag}");
        let again = extras(Some(&held), &agent);
        let (site_again, cookies_again, _, _) = served(choose(&shared, &request(None), &visit(&again, false), NOW));
        assert_eq!((site_again.unwrap().version, cookies_again.len()), (site.version, 0));
    }
    assert!(got_new > 0 && got_old > 0, "{got_new} new and {got_old} old of 300");
}

#[test]
fn the_cookie_of_another_rollout_or_a_bad_one_is_ignored_and_replaced() {
    let bench = bench();
    let (old, new) = (site(&bench, 1, "old"), site(&bench, 2, "new"));
    let shared = Shared::new(Some(Site::load(old.dir()).unwrap()));
    shared.set_picture(split_picture(&new, &old, 50));
    let tag = tag_of(&new);
    for cookie in ["azp-bucket=10.deadbeef".to_string(), format!("azp-bucket=10000.{tag}"), format!("azp-bucket=x.{tag}"), format!("azp-bucket={tag}"), "azp-bucket=".to_string()] {
        let held = extras(Some(&cookie), "visitor");
        let (_, cookies, _, _) = served(choose(&shared, &request(None), &visit(&held, false), NOW));
        assert_eq!(cookies.len(), 1, "{cookie}: a cookie that is not for this rollout is replaced");
    }
    // A held bucket decides, whatever the address and the agent say now.
    let low = extras(Some(&format!("azp-bucket=0.{tag}")), "visitor");
    let high = extras(Some(&format!("azp-bucket=9999.{tag}")), "visitor");
    assert_eq!(served(choose(&shared, &request(None), &visit(&low, false), NOW)).0.unwrap().version, 2);
    assert_eq!(served(choose(&shared, &request(None), &visit(&high, false), NOW)).0.unwrap().version, 1);
    // The edge of the share: at 50% the bucket 4999 gets the new version and 5000 the old one.
    let (last_new, first_old) = (extras(Some(&format!("azp-bucket=4999.{tag}")), "v"), extras(Some(&format!("azp-bucket=5000.{tag}")), "v"));
    assert_eq!(served(choose(&shared, &request(None), &visit(&last_new, false), NOW)).0.unwrap().version, 2);
    assert_eq!(served(choose(&shared, &request(None), &visit(&first_old, false), NOW)).0.unwrap().version, 1);
}

#[test]
fn a_cookie_on_https_is_secure() {
    let bench = bench();
    let (old, new) = (site(&bench, 1, "old"), site(&bench, 2, "new"));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(split_picture(&new, &old, 5));
    let plain = extras(None, "visitor");
    let (_, secure, _, _) = served(choose(&shared, &request(None), &visit(&plain, true), NOW));
    assert!(secure[0].ends_with("; SameSite=Lax; Secure"), "{secure:?}");
    let (_, unsecured, _, _) = served(choose(&shared, &request(None), &visit(&plain, false), NOW));
    assert!(!unsecured[0].contains("Secure"), "{unsecured:?}");
}

#[test]
fn when_the_share_rises_visitors_are_added_to_the_new_version_and_none_goes_back() {
    let bench = bench();
    let (old, new) = (site(&bench, 1, "old"), site(&bench, 2, "new"));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    let tag = tag_of(&new);
    // Every 25th bucket holds a cookie: 400 visitors, 4 of them in each percent.
    let on_new = |percent: u8| -> Vec<bool> {
        shared.set_picture(split_picture(&new, &old, percent));
        (0..10_000u32)
            .step_by(25)
            .map(|bucket| {
                let held = extras(Some(&format!("azp-bucket={bucket}.{tag}")), "visitor");
                served(choose(&shared, &request(None), &visit(&held, false), NOW)).0.unwrap().version == 2
            })
            .collect()
    };
    let mut before = on_new(1);
    assert_eq!(before.iter().filter(|on| **on).count(), 4);
    for percent in [5u8, 20, 50, 99] {
        let now = on_new(percent);
        assert_eq!(now.iter().filter(|on| **on).count(), usize::from(percent) * 4, "{percent} percent");
        assert!(before.iter().zip(&now).all(|(was, is)| !*was || *is), "a visitor on the new version at a lower share is on it at {percent} percent");
        before = now;
    }
}

#[test]
fn a_site_with_no_share_and_no_grant_is_answered_from_its_live_version_and_is_not_private() {
    let bench = bench();
    let live = site(&bench, 1, "live");
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&live));
    let plain = extras(None, "visitor");
    let (site, cookies, between, unreleased) = served(choose(&shared, &request(None), &visit(&plain, false), NOW));
    assert_eq!((site.unwrap().version, cookies.len(), between, unreleased), (1, 0, false, false));
    // Nothing live in the mode auto is the old 503. In the mode staged it is the 503 of a site that has no release.
    let nothing = Shared::new(None);
    assert!(!served(choose(&nothing, &request(None), &visit(&plain, false), NOW)).3);
    nothing.set_picture(Picture { staged: true, complete: true, ..Picture::default() });
    let (none, _, _, unreleased) = served(choose(&nothing, &request(None), &visit(&plain, false), NOW));
    assert!(none.is_none() && unreleased);
}

fn previews_picture(host: &str, grants: &[(&str, &Arc<Site>, u64)]) -> Picture {
    Picture {
        complete: true,
        host: host.to_string(),
        previews: grants.iter().map(|(token, site, until)| Preview { token: plan::token_hash(host, token), until: *until, site: Arc::clone(site), of_key: false }).collect(),
        ..Picture::default()
    }
}

#[test]
fn a_preview_link_sets_a_cookie_and_the_cookie_shows_the_version_of_its_grant() {
    let bench = bench();
    let (old, new) = (site(&bench, 1, "old"), site(&bench, 2, "new"));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(previews_picture("a.test", &[("tok2", &new, NOW + 600), ("tok1", &old, NOW + 600)]));
    let visitor = extras(None, "visitor");
    // The link: a redirect without the parameter, and the cookie for the rest of the grant.
    let Chosen::Answer(redirect) = choose(&shared, &request(Some("azp-preview=tok2")), &visit(&visitor, false), NOW) else { panic!("the link is answered with a redirect") };
    assert_eq!(redirect.status, 302);
    assert_eq!(redirect.header("Location"), Some("/"));
    assert_eq!(redirect.header("Set-Cookie"), Some("azp-preview=tok2; Max-Age=87000; Path=/; HttpOnly; SameSite=Lax"), "the cookie outlives the grant by a day");
    assert_eq!(redirect.header("Cache-Control"), Some("no-store"));
    let Chosen::Answer(other) = choose(&shared, &request(Some("x=1&azp-preview=tok1&y=2")), &visit(&visitor, true), NOW) else { panic!("redirect") };
    assert_eq!(other.header("Location"), Some("/?x=1&y=2"), "the other parameters stay");
    assert!(other.header("Set-Cookie").unwrap().ends_with("; Secure"));
    // The cookie: the version of the grant, whatever is live, and the answer is private.
    let browser_new = extras(Some("a=b; azp-preview=tok2"), "browser");
    let (site, cookies, between, _) = served(choose(&shared, &request(None), &visit(&browser_new, false), NOW));
    assert_eq!((site.unwrap().version, cookies.len(), between), (2, 0, true));
    let browser_old = extras(Some("azp-preview=tok1"), "browser");
    assert_eq!(served(choose(&shared, &request(None), &visit(&browser_old, false), NOW)).0.unwrap().version, 1);
}

#[test]
fn a_token_that_matches_no_open_grant_never_gets_the_live_site_but_a_page_that_says_so() {
    let bench = bench();
    let (old, new) = (site(&bench, 1, "old"), site(&bench, 2, "new"));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    shared.set_picture(previews_picture("a.test", &[("tok2", &new, NOW + 600), ("gone", &new, NOW)]));
    let visitor = extras(None, "visitor");
    // A dead token in the link, and in the cookie: the proxy's page, not the live version. A visitor who carries no token gets the live site.
    let is_page = |chosen: Chosen| matches!(chosen, Chosen::Answer(response) if response.status == 200 && matches!(&response.body, http::Body::Bytes(b) if String::from_utf8_lossy(b).contains("not available")));
    for query in ["azp-preview=wrong", "azp-preview=gone", "azp-preview=tok2!", "azp-preview=Tok2"] {
        assert!(is_page(choose(&shared, &request(Some(query)), &visit(&visitor, false), NOW)), "{query}");
    }
    for cookie in ["azp-preview=wrong", "azp-preview=gone", "azp-preview=tok2tok2"] {
        let browser = extras(Some(cookie), "browser");
        assert!(is_page(choose(&shared, &request(None), &visit(&browser, false), NOW)), "{cookie}");
        assert!(holds_dead_preview(&shared, Some(cookie), NOW), "the app path refuses a write with {cookie}");
    }
    // The live visitor, and a valid cookie, are untouched.
    assert_eq!(served(choose(&shared, &request(None), &visit(&visitor, false), NOW)).0.unwrap().version, 1, "no token: the live site");
    assert!(!holds_dead_preview(&shared, None, NOW) && !holds_dead_preview(&shared, Some("azp-preview=tok2"), NOW));
    // A token of another site is no token: the grant holds a hash made with the host.
    let mut moved = previews_picture("b.test", &[("tok2", &new, NOW + 600)]);
    moved.host = "a.test".to_string();
    shared.set_picture(moved);
    assert!(is_page(choose(&shared, &request(None), &visit(&extras(Some("azp-preview=tok2"), "browser"), false), NOW)));
    // When the grant is over the cookie still gets the page (it outlives the grant), not the live site.
    shared.set_picture(previews_picture("a.test", &[("tok2", &new, NOW - 1)]));
    assert!(is_page(choose(&shared, &request(None), &visit(&extras(Some("azp-preview=tok2"), "browser"), false), NOW)));
    assert_eq!(served(choose(&shared, &request(None), &visit(&visitor, false), NOW)).0.unwrap().version, 1, "a visitor with no token still gets the live site");
    // "Go to the site" clears the cookie and redirects to the live site.
    let Chosen::Answer(exit) = choose(&shared, &request(Some("azp-exit=1")), &visit(&extras(Some("azp-preview=tok2"), "browser"), true), NOW) else { panic!("the exit is a redirect") };
    assert_eq!(exit.status, 302);
    assert_eq!(exit.header("Location"), Some("/"));
    assert!(exit.header("Set-Cookie").is_some_and(|c| c.starts_with("azp-preview=; Max-Age=0")));
}

#[test]
fn a_preview_cookie_wins_over_the_share_and_a_visitor_with_none_follows_the_share() {
    let bench = bench();
    let (old, new) = (site(&bench, 1, "old"), site(&bench, 2, "new"));
    let shared = Shared::new(None);
    shared.set_arc(Arc::clone(&old));
    let mut picture = split_picture(&new, &old, 50);
    picture.host = "a.test".to_string();
    picture.previews = vec![Preview { token: plan::token_hash("a.test", "tok1"), until: NOW + 600, site: Arc::clone(&old), of_key: false }];
    shared.set_picture(picture);
    let tag = tag_of(&new);
    // The bucket 0 is the new version at 50%, and the grant pins this browser to the old one, with no bucket cookie set.
    let pinned = extras(Some(&format!("azp-preview=tok1; azp-bucket=0.{tag}")), "browser");
    let (site, cookies, between, _) = served(choose(&shared, &request(None), &visit(&pinned, false), NOW));
    assert_eq!((site.unwrap().version, cookies.len(), between), (1, 0, true));
    let follower = extras(Some(&format!("azp-bucket=0.{tag}")), "browser");
    assert_eq!(served(choose(&shared, &request(None), &visit(&follower, false), NOW)).0.unwrap().version, 2);
}

fn put_plan(bench: &Bench, plan: &Plan) {
    plan.save(&bench.store).unwrap();
}

fn staged(rollout: Rollout) -> Plan {
    Plan { mode: Mode::Staged, rollout: Some(rollout), grants: Vec::new() }
}

fn current_version(bench: &Bench) -> Option<u64> {
    let dir = bench.store.current().unwrap()?;
    Some(Site::load(&dir).unwrap().version)
}

#[test]
fn the_first_release_makes_the_version_live_and_names_it_in_state_current() {
    let bench = bench();
    let one = add(&bench, 1, "one");
    let shared = Shared::new(None);
    let limits = Limits::default();
    // A site in the mode staged with a file and no rollout has nothing live.
    put_plan(&bench, &Plan { mode: Mode::Staged, ..Plan::default() });
    assert_eq!(take(&bench.store, &limits, &shared), None);
    assert!(shared.get().is_none() && current_version(&bench).is_none());
    assert!(shared.picture().staged);
    put_plan(&bench, &staged(Rollout { new: one, old: None, percent: 100, issued: NOW }));
    assert_eq!(take(&bench.store, &limits, &shared), None);
    assert_eq!(shared.get().unwrap().version, 1);
    assert_eq!(current_version(&bench), Some(1), "a restart agrees");
    assert!(shared.picture().split.is_none() && shared.picture().complete);
}

#[test]
fn a_share_keeps_the_old_version_live_and_gives_the_new_one_to_a_part_of_the_visitors() {
    let bench = bench();
    let (one, two) = (add(&bench, 1, "one"), add(&bench, 2, "two"));
    let shared = Shared::new(None);
    let limits = Limits::default();
    put_plan(&bench, &staged(Rollout { new: one, old: None, percent: 100, issued: NOW }));
    assert_eq!(take(&bench.store, &limits, &shared), None);
    put_plan(&bench, &staged(Rollout { new: two, old: Some(one), percent: 5, issued: NOW + 1 }));
    assert_eq!(take(&bench.store, &limits, &shared), None);
    let picture = shared.picture();
    let split = picture.split.as_ref().unwrap();
    assert_eq!((split.percent, split.new.version, split.old.version), (5, 2, 1));
    assert_eq!((shared.get().unwrap().version, current_version(&bench)), (1, Some(1)), "the old version is the live one");
    // 100 percent: the new version is live for everyone and the share is gone.
    put_plan(&bench, &staged(Rollout { new: two, old: Some(one), percent: 100, issued: NOW + 2 }));
    assert_eq!(take(&bench.store, &limits, &shared), None);
    assert_eq!((shared.get().unwrap().version, current_version(&bench), shared.picture().split.is_none()), (2, Some(2), true));
    // 0 percent is the way back.
    put_plan(&bench, &staged(Rollout { new: two, old: Some(one), percent: 0, issued: NOW + 3 }));
    assert_eq!(take(&bench.store, &limits, &shared), None);
    assert_eq!((shared.get().unwrap().version, current_version(&bench), shared.picture().split.is_none()), (1, Some(1), true));
}

#[test]
fn a_rollout_that_names_a_version_not_here_yet_leaves_everything_as_it_was_until_it_arrives() {
    let bench = bench();
    let one = add(&bench, 1, "one");
    let shared = Shared::new(None);
    let limits = Limits::default();
    put_plan(&bench, &staged(Rollout { new: one, old: None, percent: 100, issued: NOW }));
    assert_eq!(take(&bench.store, &limits, &shared), None);
    let before = shared.picture();
    put_plan(&bench, &staged(Rollout { new: [7; 32], old: Some(one), percent: 5, issued: NOW + 1 }));
    let note = take(&bench.store, &limits, &shared).unwrap();
    assert!(note.contains("a version that this proxy does not have yet"), "{note}");
    assert!(note.contains(&hex(&[7u8; 32])[..16]) && note.contains("keeps serving what it served"), "{note}");
    assert_eq!(shared.get().unwrap().version, 1);
    assert!(Arc::ptr_eq(&before, &shared.picture()), "the picture is not touched while a version is missing");
    // The version arrives: the next look applies the rollout.
    let two = add(&bench, 2, "two");
    put_plan(&bench, &staged(Rollout { new: two, old: Some(one), percent: 5, issued: NOW + 2 }));
    assert_eq!(take(&bench.store, &limits, &shared), None);
    assert_eq!(shared.picture().split.as_ref().unwrap().new.version, 2);
    // And a look with nothing new does nothing: the picture is the same one.
    let kept = shared.picture();
    assert_eq!(take(&bench.store, &limits, &shared), None);
    assert!(Arc::ptr_eq(&kept, &shared.picture()));
}

#[test]
fn previews_are_loaded_with_their_versions_and_wait_for_a_version_that_is_not_here() {
    let bench = bench();
    let two = add(&bench, 2, "two");
    let shared = Shared::new(None);
    let limits = Limits::default();
    let grant = |root: [u8; 32], token: &str, until: u64| Grant { root, token: plan::token_hash("a.test", token), until };
    let plan = Plan { mode: Mode::Auto, rollout: None, grants: vec![grant(two, "tok2", NOW + 600), grant([9; 32], "tok9", NOW + 600)] };
    put_plan(&bench, &plan);
    let note = take(&bench.store, &limits, &shared).unwrap();
    assert!(note.contains("does not have yet"), "{note}");
    let picture = shared.picture();
    assert!(!picture.complete, "a version that a grant names is missing: the picture is made again at each look");
    assert_eq!((picture.previews.len(), picture.previews[0].site.version, picture.host.as_str()), (1, 2, "a.test"));
    // The grants are taken back: the picture is complete and holds none.
    put_plan(&bench, &Plan::default());
    assert_eq!(take(&bench.store, &limits, &shared), None);
    assert!(shared.picture().previews.is_empty() && shared.picture().complete);
}

#[test]
fn versions_that_do_not_fit_the_memory_of_a_site_together_are_not_applied() {
    let bench = bench();
    let mut roots = Vec::new();
    for version in [1u64, 2] {
        // The root names the content, not the version number: the two versions differ in their bytes.
        let many: Vec<(String, Vec<u8>)> = (0..40).map(|number| (format!("page-{number:03}.html"), vec![b'a' + version as u8])).collect();
        let files: Vec<(&str, &[u8])> = many.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())).collect();
        let (bytes, _) = container(&bench.keys, SITE, version, &files);
        let opened = open(bytes, &bench.keys);
        let root = opened.root();
        crate::fixtures::decode(&opened, &bench.store.versions_dir().join(version_name(version, &root))).unwrap();
        roots.push(root);
    }
    assert_ne!(roots[0], roots[1]);
    let limits = Limits { memory_mb: 1, sites: 256, ..Limits::default() };
    let shared = Shared::new(None);
    put_plan(&bench, &staged(Rollout { new: roots[1], old: Some(roots[0]), percent: 5, issued: NOW }));
    let note = take(&bench.store, &limits, &shared).unwrap();
    assert!(note.contains("together") && note.contains("memory-mb=1") && note.contains("the plan is not applied"), "{note}");
    assert!(shared.get().is_none() && shared.picture().split.is_none());
}

#[test]
fn a_plan_that_cannot_be_read_is_said_and_applies_nothing() {
    let bench = bench();
    let shared = Shared::new(None);
    std::fs::write(bench.store.plan_file(), "azproxy-plan 1\nmode nonsense\n").unwrap();
    let note = take(&bench.store, &Limits::default(), &shared).unwrap();
    assert!(note.contains("damaged") && note.contains("not applied"), "{note}");
}

/// A push names the new version in `state/current` while visitors still have the one before (its pages are being made). A rollback then has
/// to take it back there too, or it would go live after all.
#[test]
fn a_way_back_while_a_version_is_held_names_the_old_one_in_state_current() {
    let bench = bench();
    let (one, two) = (add(&bench, 1, "one"), add(&bench, 2, "two"));
    bench.store.set_current(&crate::store::version_name(1, &one)).unwrap();
    let live = Site::load(&bench.store.current().unwrap().unwrap()).unwrap();
    let shared = Shared::new(Some(live));
    bench.store.set_current(&crate::store::version_name(2, &two)).unwrap();
    put_plan(&bench, &staged(Rollout { new: two, old: Some(one), percent: 0, issued: 5 }));
    assert_eq!(take(&bench.store, &Limits::default(), &shared), None);
    assert_eq!((current_version(&bench), shared.get().map(|site| site.version)), (Some(1), Some(1)));
}
