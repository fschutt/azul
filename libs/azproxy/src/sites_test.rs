use azul_storage::testing::TempDir;

use super::*;
use crate::{site::Site, store::Store};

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
fn a_link_with_the_host_of_a_request_leads_to_a_site_to_this_server_near_here_or_to_a_stranger() {
    let sites = Sites::new();
    sites.add("a.test", shared());
    let own: IpAddr = "::ffff:6.6.6.6".parse().unwrap();
    for (host, local, wanted) in [
        ("a.test:80", None, Leads::KnownName),
        ("A.test", Some(own), Leads::KnownName),
        ("6.6.6.6:80", Some(own), Leads::OwnAddress),
        ("[2600::6]:80", Some("2600::6".parse().unwrap()), Leads::OwnAddress),
        ("127.0.0.1", Some("127.0.0.1".parse().unwrap()), Leads::NearHere),
        ("6.6.6.6", None, Leads::Stranger),
        ("6.6.6.7:80", Some(own), Leads::Stranger),
        ("[2600::7]", Some("2600::6".parse().unwrap()), Leads::Stranger),
        ("b.test", Some(own), Leads::Stranger),
        ("10.1.2.3:80", Some(own), Leads::NearHere),
        ("169.254.1.1", None, Leads::NearHere),
        ("[fd00::1]", None, Leads::NearHere),
        ("[fe80::1]:80", None, Leads::NearHere),
        ("localhost", None, Leads::NearHere),
        ("box.lan:8080", None, Leads::NearHere),
    ] {
        assert_eq!(sites.leads(&crate::http::host_said(host).unwrap(), local), wanted, "{host} at {local:?}");
    }
}

/// `192.168.1.5` in a mail to somebody on the internet leads to a machine of his own network, also when it is the address of this server behind its router.
#[test]
fn a_name_near_here_is_for_a_visitor_who_is_near() {
    let sites = Sites::new();
    sites.add("a.test", shared());
    let at = |text: &str| Some(text.parse::<IpAddr>().unwrap());
    for host in ["192.168.1.5", "192.168.1.9:80", "10.0.0.1", "localhost", "127.0.0.1", "box", "box.lan", "[::1]", "[fd00::1]", "[::ffff:192.168.1.5]"] {
        let said = crate::http::host_said(host).unwrap();
        for (caller, wanted) in [
            (at("6.6.6.6"), false), (at("::ffff:6.6.6.6"), false), (at("2600::6"), false), (None, false),
            (at("192.168.1.9"), true), (at("::ffff:192.168.1.9"), true), (at("127.0.0.1"), true), (at("::1"), true), (at("fe80::9"), true), (at("fd00::9"), true),
        ] {
            let caller = Caller::of(caller, b"GET / HTTP/1.1\r\nHost: x\r\nAccept: via: x");
            assert_eq!(sites.asks_app(&said, at("::ffff:192.168.1.5"), caller), wanted, "{host} for {caller:?}");
        }
    }
    for (host, local, wanted) in [("a.test", "192.168.1.5", true), ("7.7.7.7", "7.7.7.7", true), ("7.7.7.8", "7.7.7.7", false), ("b.test", "7.7.7.7", false)] {
        assert_eq!(sites.asks_app(&crate::http::host_said(host).unwrap(), at(local), Caller::Far), wanted, "{host} at {local}");
    }
}

/// A tunnel on this computer: the address of the connection is near, and the visitor may be anybody.
#[test]
fn a_visitor_whose_request_was_passed_on_is_not_near() {
    let near: Option<IpAddr> = Some("127.0.0.1".parse().unwrap());
    for line in ["X-Forwarded-For: 6.6.6.6", "x-forwarded-proto: https", "Forwarded: for=6.6.6.6", "VIA: 1.1 tunnel", "Via:1.1 tunnel", "X-Real-IP: 6.6.6.6", "CF-Connecting-IP: 6.6.6.6"] {
        assert_eq!(Caller::of(near, format!("GET / HTTP/1.1\r\nHost: localhost\r\n{line}").as_bytes()), Caller::Far, "{line}");
    }
    for line in ["Viable: x", "X-Real: x", "Accept: x-forwarded-for: x"] {
        assert_eq!(Caller::of(near, format!("GET /via: HTTP/1.1\r\nHost: localhost\r\n{line}").as_bytes()), Caller::Near, "{line}");
    }
}
