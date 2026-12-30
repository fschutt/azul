use azul_storage::testing::TempDir;

use super::*;
use crate::{
    args, folders, help,
    home::ProxyRecord,
    sitelist::{CertificateInfo, PreviewInfo, ProxySites, SiteInfo},
};

fn home_with(names: &[&str]) -> (TempDir, Home) {
    let dir = TempDir::new("azproxy-mesh");
    let home = Home::new(dir.path().join("home"));
    for name in names {
        home.save_record(&ProxyRecord { name: (*name).to_string(), login: format!("deploy@{name}.example.org"), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![7; 32], link: crate::fixtures::link(7), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    }
    (dir, home)
}

fn parsed(words: &[&str]) -> Parsed {
    let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
    args::parse(help::find("install").unwrap(), &words).unwrap()
}

fn after(home: &Home, request: &Request, proxy: &str) -> (Result<(), Failure>, String) {
    let mut out = Vec::new();
    let result = after_install(home, request, proxy, "", &mut out);
    (result, String::from_utf8(out).unwrap())
}

fn site(host: &str) -> SiteInfo {
    SiteInfo { host: host.to_string(), mode: "auto".to_string(), live: None, staged: Vec::new(), older: Vec::new(), highest: 0, with_setup: Vec::new(), rollout: None, previews: PreviewInfo::default(), bytes: 0, changed: 0, follows: None, certificate: Some(CertificateInfo { state: "none".to_string(), days_left: 0, ended: false, renewal: None, failing: false, shares: None }), problem: None, publisher: None, approval: None, pinned: false, paused: None, memory_index_bytes: 0, memory_body_bytes: 0, app_cache_bytes: 0, services: crate::service_state::Services::default(), monitor: Default::default() }
}

fn listing(names: &[&str], hosts: &[&str]) -> Listing {
    Listing { proxies: names.iter().map(|name| ProxySites { proxy: (*name).to_string(), address: format!("{name}.example.org"), sites: Ok(hosts.iter().map(|host| site(host)).collect()), memory: None, peers: None, disk: None }).collect() }
}

fn bind(home: &Home, host: &str, network: &str, folder: &std::path::Path) {
    folders::write(home, &folders::Binding { host: host.to_string(), network: network.to_string(), folder: folder.to_path_buf(), staging: folders::Staging::New }).unwrap();
}

#[test]
fn kilometres_are_written_with_a_comma_between_the_thousands() {
    for (km, text) in [(0, "0 km"), (7, "7 km"), (999, "999 km"), (1000, "1,000 km"), (8600, "8,600 km"), (12_345, "12,345 km"), (1_234_567, "1,234,567 km")] {
        assert_eq!(km_text(km), text);
    }
}

#[test]
fn the_flags_of_install_are_read_before_the_server_is_touched() {
    let (_dir, home) = home_with(&[]);
    assert!(Request::read(&parsed(&[]), &home).unwrap().is_empty());
    let all = Request::read(&parsed(&["--network", "main", "--location", "37.77,-122.42", "--label", "San Francisco"]), &home).unwrap();
    assert_eq!(all.network.as_deref(), Some("main"));
    assert_eq!(all.place.as_ref().map(Position::words).as_deref(), Some("San Francisco (37.77,-122.42)"));
    let only_place = Request::read(&parsed(&["--location", "1,2"]), &home).unwrap();
    assert_eq!((only_place.network, only_place.place.map(|place| place.coordinates())), (None, Some("1,2".to_string())));
    let label = Request::read(&parsed(&["--label", "Berlin"]), &home).unwrap_err();
    assert_eq!(label.exit, 64);
    assert!(label.message.contains("--label goes with --location"), "{}", label.message);
    let range = Request::read(&parsed(&["--location", "95,10"]), &home).unwrap_err();
    assert!(range.message.contains("-90 to 90"), "{}", range.message);
    for bad in ["bad name", "-x", ".dot", "a/b"] {
        assert_eq!(Request::read(&parsed(&["--network", bad]), &home).unwrap_err().exit, 64, "{bad}");
    }
}

#[test]
fn a_full_network_refuses_a_server_that_is_named_and_is_no_member_before_anything_is_installed() {
    let names: Vec<String> = (0..MAX_MEMBERS).map(|number| format!("web{number:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_dir, home) = home_with(&refs);
    let mut full = Network::new("main").unwrap();
    for name in &names {
        full.add(name).unwrap();
    }
    home.save_network(&full).unwrap();
    let refused = Request::read(&parsed(&["--network", "main", "--name", "extra"]), &home).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "sdt-network-full"));
    assert!(refused.message.contains(&MAX_MEMBERS.to_string()), "{}", refused.message);
    Request::read(&parsed(&["--network", "main", "--name", "web03"]), &home).unwrap();
    Request::read(&parsed(&["--network", "main"]), &home).unwrap();
    let (_, other) = home_with(&[]);
    std::fs::create_dir_all(other.networks_dir()).unwrap();
    std::fs::write(other.networks_dir().join("main"), "damaged\n").unwrap();
    assert_eq!(Request::read(&parsed(&["--network", "main"]), &other).unwrap_err().exit, 78);
}

#[test]
fn after_the_install_the_server_joins_a_network_that_is_made_and_keeps_its_place() {
    let (_dir, home) = home_with(&["us-east", "eu-west"]);
    let request = Request { network: Some("main".to_string()), place: Some(Position::parse("37.77,-122.42", Some("San Francisco")).unwrap()), ..Request::default() };
    let (result, out) = after(&home, &request, "us-east");
    result.unwrap();
    assert_eq!(out, "place of us-east: San Francisco (37.77,-122.42)\nnetwork main: made now, us-east is its first server\nNext: azproxy deploy FOLDER --site HOST --network main\n");
    assert_eq!(home.network("main").unwrap().members, ["us-east"]);
    assert_eq!(home.place("us-east").unwrap().unwrap().coordinates(), "37.77,-122.42");
    let second = Request { network: Some("main".to_string()), place: None, ..Request::default() };
    let (result, out) = after(&home, &second, "eu-west");
    result.unwrap();
    assert!(out.starts_with("network main: eu-west joined, the network has 2 servers\n"), "{out}");
    assert_eq!(home.network("main").unwrap().members, ["eu-west", "us-east"]);
    assert_eq!(home.place("eu-west").unwrap(), None, "no place was given, none is kept");
    let (result, again) = after(&home, &second, "eu-west");
    result.unwrap();
    assert!(again.starts_with("network main: eu-west is a member already, the network has 2 servers\n"), "{again}");
    assert_eq!(home.network("main").unwrap().epoch, 0, "a server that joins changes no key");
}

#[test]
fn a_network_with_sites_needs_no_deploy_line_because_the_install_brings_them() {
    let (dir, home) = home_with(&["web1"]);
    let folder = dir.path().join("pages");
    for host in ["a.test", "z.other"] {
        bind(&home, host, if host == "z.other" { "apps" } else { "main" }, &folder);
    }
    let request = Request { network: Some("main".to_string()), place: None, ..Request::default() };
    let (result, out) = after(&home, &request, "web1");
    result.unwrap();
    assert_eq!(out, "network main: made now, web1 is its first server\n");
    let other = Request { network: Some("empty".to_string()), place: None, ..Request::default() };
    let (result, out) = after(&home, &other, "web1");
    result.unwrap();
    assert_eq!(out.lines().last().unwrap(), "Next: azproxy deploy FOLDER --site HOST --network empty");
}

#[test]
fn a_failure_after_the_install_says_the_server_is_installed_and_the_same_command_finishes_it() {
    let (_dir, home) = home_with(&["web1"]);
    let home = home.with_lock_wait(std::time::Duration::from_millis(100)).with_program("azproxy test");
    let held = crate::home::Home::new(home.dir()).with_program("AzWorkspace 0.1.0").lock().unwrap();
    let request = Request { network: Some("main".to_string()), place: Some(Position::parse("1,2", None).unwrap()), ..Request::default() };
    let (result, out) = after(&home, &request, "web1");
    let failure = result.unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "mesh-not-joined"));
    assert!(failure.message.starts_with("web1 is installed, but the rest did not finish: the folder is in use by AzWorkspace 0.1.0"), "{}", failure.message);
    assert!(failure.message.ends_with("Run the same install command again: it brings the server into line as it is"), "{}", failure.message);
    assert_eq!(out, "");
    drop(held);
    let (result, _) = after(&home, &request, "web1");
    result.unwrap();
    assert_eq!(home.network("main").unwrap().members, ["web1"]);
}

#[test]
fn a_network_that_is_full_when_the_server_comes_is_said_after_the_install_with_the_place_kept() {
    let names: Vec<String> = (0..MAX_MEMBERS).map(|number| format!("web{number:02}")).collect();
    let mut refs: Vec<&str> = names.iter().map(String::as_str).collect();
    refs.push("late");
    let (_dir, home) = home_with(&refs);
    let mut full = Network::new("main").unwrap();
    for name in &names {
        full.add(name).unwrap();
    }
    home.save_network(&full).unwrap();
    let request = Request { network: Some("main".to_string()), place: Some(Position::parse("3,4", None).unwrap()), ..Request::default() };
    let (result, _) = after(&home, &request, "late");
    let failure = result.unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (2, "mesh-not-joined"));
    assert!(failure.message.contains("is installed, but the rest did not finish") && failure.message.contains("the most there can be"), "{}", failure.message);
    assert_eq!(home.place("late").unwrap().unwrap().coordinates(), "3,4", "the place was kept before the join was tried");
    assert_eq!(home.network("main").unwrap().members.len(), MAX_MEMBERS);
}

#[test]
fn only_a_place_is_kept_when_no_network_is_asked_for() {
    let (_dir, home) = home_with(&["web1"]);
    let request = Request { network: None, place: Some(Position::parse("48.1,11.5", Some("Munich")).unwrap()), ..Request::default() };
    let (result, out) = after(&home, &request, "web1");
    result.unwrap();
    assert_eq!(out, "place of web1: Munich (48.1,11.5)\n");
    assert!(home.network_names().is_empty());
    let (result, out) = after(&home, &Request::default(), "web1");
    result.unwrap();
    assert_eq!(out, "");
}

#[test]
fn the_picture_ranks_the_servers_by_the_distance_of_their_places_and_names_who_orders() {
    let (_dir, home) = home_with(&["us-east", "eu-west", "ap-south", "web4"]);
    let san_francisco = Position::parse("37.77,-122.42", Some("San Francisco")).unwrap();
    let frankfurt = Position::parse("50.11,8.68", Some("Frankfurt")).unwrap();
    let singapore = Position::parse("1.35,103.82", Some("Singapore")).unwrap();
    home.save_place("us-east", &san_francisco).unwrap();
    home.save_place("eu-west", &frankfurt).unwrap();
    home.save_place("ap-south", &singapore).unwrap();
    let shown = listing(&["us-east", "eu-west", "ap-south", "web4"], &["b.test", "a.test"]);
    let mesh = Mesh::new(&home, "main", &shown);
    let by = |name: &str| mesh.members.iter().find(|member| member.name == name).unwrap();
    assert_eq!(by("us-east").nearest, [("eu-west".to_string(), san_francisco.distance_km(&frankfurt)), ("ap-south".to_string(), san_francisco.distance_km(&singapore))]);
    let nearer = if frankfurt.distance_km(&singapore) < frankfurt.distance_km(&san_francisco) { "ap-south" } else { "us-east" };
    assert_eq!(by("eu-west").nearest[0].0, nearer);
    assert_eq!(by("web4").place, None);
    assert!(by("web4").nearest.is_empty());
    let names = ["us-east", "eu-west", "ap-south", "web4"];
    assert_eq!(mesh.orders, [("a.test".to_string(), orderer::orderer(&names, "a.test").unwrap().to_string()), ("b.test".to_string(), orderer::orderer(&names, "b.test").unwrap().to_string())]);
    let lines = mesh.lines();
    assert!(lines.contains(&format!("us-east    San Francisco (37.77,-122.42); nearest: eu-west {}, ap-south {}\n", km_text(san_francisco.distance_km(&frankfurt)), km_text(san_francisco.distance_km(&singapore)))), "{lines}");
    assert!(lines.contains("web4       no place given: azproxy install USER@HOST --name web4 --location LAT,LON\n"), "{lines}");
    assert!(lines.contains("Certificates are ordered: a.test by "), "{lines}");
    let json = mesh.to_json();
    assert_eq!(json["network"], "main");
    assert_eq!(json["members"][0]["name"], "us-east");
    assert_eq!(json["members"][0]["label"], "San Francisco");
    assert_eq!(json["members"][0]["location"]["lat"], 37.77);
    assert_eq!(json["members"][0]["location"]["lon"], -122.42);
    assert_eq!(json["members"][0]["location"]["text"], "37.77,-122.42");
    assert_eq!(json["members"][0]["nearest"][0]["name"], "eu-west");
    assert_eq!(json["members"][3]["location"], serde_json::Value::Null);
    assert_eq!(json["orders"]["a.test"], orderer::orderer(&names, "a.test").unwrap());
}

#[test]
fn a_network_without_places_or_sites_adds_no_lines_and_one_server_orders_nothing_to_rank() {
    let (_dir, home) = home_with(&["one", "two"]);
    assert_eq!(Mesh::new(&home, "main", &listing(&["one", "two"], &[])).lines(), "");
    let single = Mesh::new(&home, "main", &listing(&["one"], &["a.test"]));
    assert!(single.orders.is_empty(), "a network of one server has nobody to rank");
    assert_eq!(single.lines(), "");
    let pair = Mesh::new(&home, "main", &listing(&["one", "two"], &["a.test"]));
    assert_eq!(pair.lines().lines().count(), 1, "{}", pair.lines());
    assert!(pair.lines().starts_with("Certificates are ordered: a.test by "), "{}", pair.lines());
    assert_eq!(pair.to_json()["members"][0]["location"], serde_json::Value::Null);
}

#[test]
fn a_site_that_only_one_server_of_the_network_holds_is_ordered_by_that_server() {
    // Seen on two VPS: vps1 also serves wp.example.org of another network, and the picture said vps2 orders it.
    let (_dir, home) = home_with(&["vps1", "vps2"]);
    let mut shown = listing(&["vps1", "vps2"], &["both.test"]);
    let mut only = shown.proxies[0].sites.as_ref().unwrap()[0].clone();
    only.host = "wp.example.org".to_string();
    shown.proxies[0].sites.as_mut().unwrap().push(only);
    for _ in 0..2 {
        let mesh = Mesh::new(&home, "main", &shown);
        assert!(mesh.orders.contains(&("wp.example.org".to_string(), "vps1".to_string())), "{:?}", mesh.orders);
        assert!(mesh.orders.contains(&("both.test".to_string(), orderer::orderer(&["vps1", "vps2"], "both.test").unwrap().to_string())), "{:?}", mesh.orders);
        shown.proxies.reverse();
    }
}

#[test]
fn a_place_file_that_cannot_be_read_is_said_in_the_picture_and_does_not_stop_it() {
    let (_dir, home) = home_with(&["one", "two"]);
    home.save_place("two", &Position::parse("1,2", None).unwrap()).unwrap();
    std::fs::write(home.places_dir().join("one"), "azproxy-place 1\nlocation 99,2\n").unwrap();
    let mesh = Mesh::new(&home, "main", &listing(&["one", "two"], &[]));
    let lines = mesh.lines();
    assert!(lines.contains("one   the place file cannot be read ("), "{lines}");
    assert!(lines.contains("two   1,2\n"), "{lines}");
    assert!(mesh.to_json()["members"][0]["place_error"].is_string());
}

fn fake(host: &str) -> Vec<IpAddr> {
    match host {
        "pages.example.org" => vec!["192.0.2.10".parse().unwrap(), "2001:db8::1".parse().unwrap()],
        "elsewhere.example.org" => vec!["198.51.100.7".parse().unwrap()],
        "web2.example.org" => vec!["192.0.2.20".parse().unwrap()],
        _ => Vec::new(),
    }
}

fn pointing_of(home: &Home, host: &str, members: &[&str]) -> Pointing {
    let names: Vec<String> = members.iter().map(|name| (*name).to_string()).collect();
    Pointing::read(home, host, &names, fake).unwrap()
}

#[test]
fn a_name_points_at_the_servers_when_it_has_an_address_of_one_of_them() {
    let (_dir, home) = home_with(&["web1", "web2"]);
    // The login of a record is deploy@NAME.example.org: web1 is not known to the look-up, web2 is.
    let found = pointing_of(&home, "web2.example.org", &["web1", "web2"]);
    assert_eq!(found.servers[0], ("web1".to_string(), Vec::new()));
    assert_eq!(found.servers[1].1, ["192.0.2.20".parse::<IpAddr>().unwrap()]);
    assert!(found.points(), "the name of a server has its own address");
    assert!(!pointing_of(&home, "elsewhere.example.org", &["web1", "web2"]).points());
    assert!(!pointing_of(&home, "gone.example.org", &["web1", "web2"]).points(), "a name that has no address points nowhere");
    assert_eq!(Pointing::read(&home, "x.example.org", &["nope".to_string()], fake).unwrap_err().exit, 2);
}

#[test]
fn a_login_that_is_an_address_is_not_looked_up() {
    let (_dir, home) = home_with(&[]);
    home.save_record(&ProxyRecord { name: "direct".to_string(), login: "root@192.0.2.10".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![7; 32], link: crate::fixtures::link(7), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    let found = pointing_of(&home, "pages.example.org", &["direct"]);
    assert!(found.points());
    assert_eq!(found.servers, [("direct".to_string(), vec!["192.0.2.10".parse::<IpAddr>().unwrap()])]);
}

#[test]
fn the_words_for_a_name_that_points_nowhere_say_what_it_is_and_what_the_servers_are() {
    let (_dir, home) = home_with(&["web1", "web2"]);
    let words = pointing_of(&home, "elsewhere.example.org", &["web1", "web2"]).words("elsewhere.example.org");
    assert_eq!(words, "elsewhere.example.org is 198.51.100.7, and the servers are web1 (address not found); web2 192.0.2.20. Point the name at one of them (an A record, or an AAAA record for an IPv6 address)");
    let none = pointing_of(&home, "gone.example.org", &["web2"]).words("gone.example.org");
    assert!(none.starts_with("gone.example.org has no address, and the servers are web2 192.0.2.20."), "{none}");
}

fn row(certificate: Option<(&str, bool)>) -> SiteInfo {
    SiteInfo { certificate: certificate.map(|(state, ended)| CertificateInfo { state: state.to_string(), days_left: 60, ended, renewal: None, failing: false, shares: None }), ..site("pages.example.org") }
}

/// What the servers `servers` answered for the site of `row`: each with its row, or without one when the server does not have the site.
fn round_of(servers: Vec<(&str, Option<SiteInfo>)>) -> CertificateRound {
    let proxies = servers.into_iter().map(|(name, info)| ProxySites { proxy: name.to_string(), address: format!("{name}.example.org"), sites: Ok(info.into_iter().collect()), memory: None, peers: None, disk: None }).collect();
    Listing { proxies }.certificate_round("pages.example.org")
}

#[test]
fn the_deploy_orders_the_certificate_only_when_the_name_points_at_a_server_and_none_is_in_place() {
    let (_dir, home) = home_with(&["web2"]);
    let points = pointing_of(&home, "web2.example.org", &["web2"]);
    let away = pointing_of(&home, "elsewhere.example.org", &["web2"]);
    assert_eq!(certificate_step(None, &points, "web2.example.org"), CertificateStep::Order);
    for held in [None, Some(row(None)), Some(row(Some(("none", false)))), Some(row(Some(("serving", true))))] {
        let round = round_of(vec![("web2", held.clone())]);
        assert_eq!(certificate_step(Some(&round), &points, "web2.example.org"), CertificateStep::Order, "{held:?}");
    }
    let serving = round_of(vec![("web2", Some(row(Some(("serving", false)))))]);
    match certificate_step(Some(&serving), &points, "web2.example.org") {
        CertificateStep::InPlace(words) => assert_eq!(words, "certificate 60 days"),
        other => panic!("{other:?}"),
    }
    match certificate_step(Some(&serving), &away, "elsewhere.example.org") {
        CertificateStep::InPlace(_) => {}
        other => panic!("a certificate that is in place is kept whatever the name points at: {other:?}"),
    }
    match certificate_step(None, &away, "elsewhere.example.org") {
        CertificateStep::NotPointing(words) => assert!(words.starts_with("the certificate is not ordered yet. elsewhere.example.org is 198.51.100.7, and the servers are web2 192.0.2.20."), "{words}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_server_without_a_certificate_makes_the_deploy_order_even_when_another_server_has_one() {
    let (_dir, home) = home_with(&["web1", "web2"]);
    let points = pointing_of(&home, "web2.example.org", &["web1", "web2"]);
    let away = pointing_of(&home, "elsewhere.example.org", &["web1", "web2"]);
    let serving = || Some(row(Some(("serving", false))));
    let mut soon = row(Some(("serving", false)));
    soon.certificate.as_mut().unwrap().days_left = 45;
    // Both have one: the words are those of the one that ends first.
    let both = round_of(vec![("web1", serving()), ("web2", Some(soon))]);
    assert_eq!(both, CertificateRound { words: Some("certificate 45 days".to_string()), lacking: Vec::new() });
    assert_eq!(certificate_step(Some(&both), &away, "elsewhere.example.org"), CertificateStep::InPlace("certificate 45 days".to_string()));
    // One of two has a row without a certificate, or no row at all (a server that joined later): the deploy orders, and the order brings it to the others.
    for lacking in [Some(row(Some(("none", false)))), Some(row(None)), None] {
        let mixed = round_of(vec![("web1", serving()), ("web2", lacking.clone())]);
        assert_eq!(mixed, CertificateRound { words: Some("certificate 60 days".to_string()), lacking: vec!["web2".to_string()] }, "{lacking:?}");
        assert_eq!(certificate_step(Some(&mixed), &points, "web2.example.org"), CertificateStep::Order, "{lacking:?}");
        match certificate_step(Some(&mixed), &away, "elsewhere.example.org") {
            CertificateStep::NotPointing(words) => assert!(words.starts_with("web2 has no certificate while the others have one. elsewhere.example.org is "), "{words}"),
            other => panic!("{other:?}"),
        }
    }
    let two_lack = round_of(vec![("web1", None), ("web2", None)]);
    assert_eq!(two_lack, CertificateRound { words: None, lacking: vec!["web1".to_string(), "web2".to_string()] });
    // A server that could not be asked is not counted as one that has none.
    let proxies = vec![
        ProxySites { proxy: "web1".to_string(), address: "web1.example.org".to_string(), sites: Ok(vec![row(Some(("serving", false)))]), memory: None, peers: None, disk: None },
        ProxySites { proxy: "web2".to_string(), address: "web2.example.org".to_string(), sites: Err("the connection failed".to_string()), memory: None, peers: None, disk: None },
    ];
    let asked = Listing { proxies }.certificate_round("pages.example.org");
    assert_eq!(certificate_step(Some(&asked), &points, "web2.example.org"), CertificateStep::InPlace("certificate 60 days".to_string()));
}

#[test]
fn the_last_line_of_an_install_is_left_out_only_when_it_is_the_next_command() {
    assert_eq!(without_next("one\ntwo\nNext: azproxy status\n"), "one\ntwo\n");
    assert_eq!(without_next("one\nNext: x\ntwo\n"), "one\nNext: x\ntwo\n", "a Next: line that is not the last stays");
    assert_eq!(without_next("Next: only\n"), "");
    assert_eq!(without_next("one\ntwo\n"), "one\ntwo\n");
    assert_eq!(without_next(""), "");
    assert_eq!(without_next("no newline"), "no newline");
}

#[test]
fn a_server_joins_default_when_nobody_names_a_network_and_a_member_stays_where_it_is() {
    let (_dir, home) = home_with(&["web", "shop1"]);
    let of = |proxy: &str, words: &[&str]| Request::read(&parsed(words), &home).unwrap().or_default(&home, proxy).unwrap().network;
    assert_eq!(of("web", &["root@example.org"]).as_deref(), Some("default"));
    assert_eq!(of("web", &["root@example.org", "--network", "shop"]).as_deref(), Some("shop"));
    let mut shop = Network::new("shop").unwrap();
    shop.add("shop1").unwrap();
    home.save_network(&shop).unwrap();
    assert_eq!(of("shop1", &["root@example.org"]), None, "a second install of a server changes no network");
    assert_eq!(of("web", &["root@example.org"]).as_deref(), Some("default"), "the only network there is does not get a server that nobody put into it");
}

/// `web3` is in `shop`. A second install without `--network` must not give it the websites of `default`.
#[test]
fn a_network_that_cannot_be_read_stops_an_install_without_a_network_before_the_server_is_touched() {
    let (_dir, home) = home_with(&["web1", "web3"]);
    for (name, member) in [("default", "web1"), ("shop", "web3")] {
        let mut network = Network::new(name).unwrap();
        network.add(member).unwrap();
        home.save_network(&network).unwrap();
    }
    let request = Request::read(&parsed(&["root@web3"]), &home).unwrap();
    std::fs::write(home.networks_dir().join("shop"), "azproxy-network 1\nepoch 0\nmem").unwrap();
    for words in [vec!["root@web3"], vec!["root@web3", "--name", "web3"]] {
        let refused = Request::read(&parsed(&words), &home).unwrap_err();
        assert_eq!(refused.exit, 78, "{refused:?}");
        assert!(refused.message.contains(&home.networks_dir().join("shop").display().to_string()) && refused.message.contains("--network NAME"), "{}", refused.message);
    }
    // The file broke while the program was installed.
    assert_eq!(request.or_default(&home, "web3").unwrap_err().exit, 78);
    assert_eq!(home.network("default").unwrap().members, ["web1"]);
    // Whoever names the network knows where the server belongs.
    assert_eq!(Request::read(&parsed(&["root@web3", "--network", "default"]), &home).unwrap().network.as_deref(), Some("default"));
}

/// Another computer of the owner put `web3` into `shop`: only the signed list says so here.
#[cfg(feature = "install")]
#[test]
fn a_server_that_only_the_signed_list_of_a_network_names_does_not_join_default() {
    use crate::proxylist::{sign, Member, ProxyList};
    let (_dir, home) = home_with(&["web2", "web3"]);
    let mut shop = Network::new("shop").unwrap();
    shop.add("web2").unwrap();
    home.save_network(&shop).unwrap();
    let member = |name: &str, byte: u8| Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), link: crate::fixtures::link(byte), addresses: vec![format!("203.0.113.{byte}").parse().unwrap()], place: None, port: None };
    let list = ProxyList { network: "shop".to_string(), serial: 2, issued: 1_800_000_000, members: vec![member("web2", 5), member("web3", 7)] };
    let mut rng = azul_crypto::rng::OsRng;
    let signed = sign(&list, &crate::records::generate_control_key(&mut rng).unwrap().1, 1_800_000_000, &mut rng).unwrap();
    std::fs::create_dir_all(home.dir().join("lists")).unwrap();
    let path = home.dir().join("lists/shop.txt");
    std::fs::write(&path, signed).unwrap();
    let request = Request::read(&parsed(&["root@web3"]), &home).unwrap();
    assert_eq!(request.clone().or_default(&home, "web3").unwrap().network, None);
    std::fs::write(&path, "no list").unwrap();
    assert_eq!(request.or_default(&home, "web3").unwrap_err().code, "list-damaged");
}

#[test]
fn an_install_without_a_network_ends_in_default_and_the_next_command_needs_no_flag() {
    let (_dir, home) = home_with(&["web"]);
    let request = Request::read(&parsed(&["root@example.org"]), &home).unwrap().or_default(&home, "web").unwrap();
    let (result, out) = after(&home, &request, "web");
    result.unwrap();
    assert_eq!(out, "network default: made now, web is its first server\nNext: azproxy deploy FOLDER --site HOST\n");
    assert_eq!(home.network("default").unwrap().members, ["web"]);
}

#[test]
fn a_default_that_is_full_is_said_before_the_server_is_touched() {
    let names: Vec<String> = (0..MAX_MEMBERS).map(|number| format!("web{number:02}")).collect();
    let (_dir, home) = home_with(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let mut full = Network::new("default").unwrap();
    names.iter().for_each(|name| {
        full.add(name).unwrap();
    });
    home.save_network(&full).unwrap();
    assert_eq!(Request::read(&parsed(&["--name", "late"]), &home).unwrap_err().code, "sdt-network-full");
    Request::read(&parsed(&["--name", "web03"]), &home).unwrap();
}
