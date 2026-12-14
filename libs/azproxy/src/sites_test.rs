use azul_storage::testing::TempDir;

use super::*;
use crate::site::Site;

fn proxy() -> (TempDir, Store) {
    let dir = TempDir::new("azproxy-sites");
    let store = Store::new(dir.path().join("proxy"));
    (dir, store)
}

fn shared() -> Arc<Shared> {
    Arc::new(Shared::new(None::<Site>))
}

fn hosts_of(route: &Route, a: &Arc<Shared>, b: &Arc<Shared>) -> &'static str {
    match route {
        Route::Site(found) if Arc::ptr_eq(found, a) => "a",
        Route::Site(found) if Arc::ptr_eq(found, b) => "b",
        Route::Site(_) => "other",
        Route::Nobody => "nobody",
        Route::Foreign => "foreign",
    }
}

#[test]
fn a_table_adds_finds_replaces_and_takes_out_sites() {
    let sites = Sites::new();
    assert!(sites.is_empty() && sites.hosts().is_empty());
    assert_eq!(sites.len(), 0);
    let (a, b) = (shared(), shared());
    sites.add("b.test", Arc::clone(&b));
    sites.add("a.test", Arc::clone(&a));
    assert_eq!(sites.hosts(), ["a.test", "b.test"]);
    assert!(Arc::ptr_eq(&sites.get("a.test").unwrap(), &a));
    assert!(sites.get("c.test").is_none());
    let again = shared();
    sites.add("a.test", Arc::clone(&again));
    assert_eq!(sites.len(), 2, "the same host is one entry");
    assert!(Arc::ptr_eq(&sites.get("a.test").unwrap(), &again));
    sites.remove("a.test");
    assert!(sites.get("a.test").is_none());
    assert_eq!(sites.hosts(), ["b.test"]);
    sites.remove("nothing.test");
    assert_eq!(sites.len(), 1);
}

#[test]
fn the_plain_listener_picks_the_site_by_its_host() {
    let sites = Sites::new();
    let (a, b) = (shared(), shared());
    assert_eq!(hosts_of(&sites.route_plain(Some("a.test")), &a, &b), "nobody", "no site at all");
    assert_eq!(hosts_of(&sites.route_plain(None), &a, &b), "nobody");
    sites.add("a.test", Arc::clone(&a));
    assert_eq!(hosts_of(&sites.route_plain(None), &a, &b), "a", "the only site answers a request with no host");
    assert_eq!(hosts_of(&sites.route_plain(Some("127.0.0.1")), &a, &b), "a", "and a host that is no site: this is the computer itself");
    sites.add("b.test", Arc::clone(&b));
    assert_eq!(hosts_of(&sites.route_plain(Some("a.test")), &a, &b), "a");
    assert_eq!(hosts_of(&sites.route_plain(Some("b.test")), &a, &b), "b");
    assert_eq!(hosts_of(&sites.route_plain(Some("c.test")), &a, &b), "foreign", "two sites and neither is named");
    assert_eq!(hosts_of(&sites.route_plain(None), &a, &b), "foreign");
}

#[test]
fn a_new_site_is_refused_when_the_proxy_has_as_many_as_the_setting_allows() {
    let (_dir, proxy) = proxy();
    let mut limits = Limits { sites: 2, ..Limits::default() };
    room_for(&proxy, "a.test", &limits).unwrap();
    proxy.ensure_site("a.test").unwrap();
    proxy.ensure_site("b.test").unwrap();
    room_for(&proxy, "a.test", &limits).unwrap();
    let refused = room_for(&proxy, "c.test", &limits).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "sites-full"));
    assert!(refused.message.contains("a.test, b.test") && refused.message.contains("setting sites"), "{}", refused.message);
    limits.sites = 3;
    room_for(&proxy, "c.test", &limits).unwrap();
}

#[test]
fn a_site_that_is_named_is_made_when_that_is_allowed_and_found_when_it_is_not() {
    let (_dir, proxy) = proxy();
    let limits = Limits::default();
    let missing = pick_site(&proxy, Some("a.test"), false, &limits).unwrap_err();
    assert_eq!(missing.exit, 64);
    assert!(missing.message.contains("no site a.test") && missing.message.contains("no site at all yet"), "{}", missing.message);
    assert!(!proxy.sites_dir().exists(), "looking does not make a folder");
    let made = pick_site(&proxy, Some("a.test"), true, &limits).unwrap();
    assert_eq!(made.site_name().as_deref(), Some("a.test"));
    assert!(made.root().is_dir() && made.versions_dir().is_dir());
    let found = pick_site(&proxy, Some("a.test"), false, &limits).unwrap();
    assert_eq!(found.root(), made.root());
    let other = pick_site(&proxy, Some("b.test"), false, &limits).unwrap_err();
    assert!(other.message.contains("(it has: a.test)"), "{}", other.message);
}

#[test]
fn a_name_that_is_no_host_is_a_usage_failure_and_makes_no_folder() {
    let (_dir, proxy) = proxy();
    let limits = Limits::default();
    for bad in ["", "..", "../x", "a/b", "A.test", "a b", "-a.test", "a..test", "a.test:8080", "[::1]"] {
        for create in [false, true] {
            let failure = pick_site(&proxy, Some(bad), create, &limits).unwrap_err();
            assert_eq!(failure.exit, 64, "{bad:?} create={create}: {failure:?}");
        }
    }
    assert!(proxy.site_names().is_empty());
    assert!(!proxy.sites_dir().exists());
}

#[test]
fn with_no_name_the_only_site_is_the_one_and_two_sites_need_a_name() {
    let (_dir, proxy) = proxy();
    let limits = Limits::default();
    let none = pick_site(&proxy, None, true, &limits).unwrap_err();
    assert_eq!(none.exit, 64);
    assert!(none.message.contains("no site yet") && none.message.contains("--site"), "{}", none.message);
    proxy.ensure_site("a.test").unwrap();
    assert_eq!(pick_site(&proxy, None, false, &limits).unwrap().site_name().as_deref(), Some("a.test"));
    proxy.ensure_site("b.test").unwrap();
    let many = pick_site(&proxy, None, false, &limits).unwrap_err();
    assert_eq!(many.exit, 64);
    assert!(many.message.contains("2 sites (a.test, b.test)") && many.message.contains("--site HOST"), "{}", many.message);
}

#[test]
fn a_new_site_over_the_setting_is_refused_when_it_is_named_to_be_made() {
    let (_dir, proxy) = proxy();
    let limits = Limits { sites: 1, ..Limits::default() };
    pick_site(&proxy, Some("a.test"), true, &limits).unwrap();
    assert_eq!(pick_site(&proxy, Some("b.test"), true, &limits).unwrap_err().code, "sites-full");
    assert_eq!(proxy.site_names(), ["a.test"], "the refused site has no folder");
    pick_site(&proxy, Some("a.test"), true, &limits).unwrap();
}
