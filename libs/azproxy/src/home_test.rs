use azul_storage::testing::TempDir;

use super::*;

fn record() -> ProxyRecord {
    ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 2222, key: PathBuf::from("/home/me/.ssh/id_ed25519"), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy 0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
}

#[test]
fn a_name_is_plain_and_short() {
    for good in ["web", "my-site.1", "a_b", "A", "1a", &"x".repeat(NAME_MAX)] {
        assert!(valid_name(good), "{good}");
    }
    for bad in ["", ".hidden", "-x", "_x", "a b", "a/b", "ü", &"x".repeat(NAME_MAX + 1)] {
        assert!(!valid_name(bad), "{bad:?}");
    }
}

#[test]
fn the_home_is_the_variable_then_the_config_folder_then_the_user_home() {
    assert_eq!(home_dir(Some("/h"), Some("/x"), Some("/u")), Some(PathBuf::from("/h")));
    assert_eq!(home_dir(None, Some("/x"), Some("/u")), Some(PathBuf::from("/x/azproxy")));
    assert_eq!(home_dir(Some(""), None, Some("/u")), Some(PathBuf::from("/u/.config/azproxy")));
    assert_eq!(home_dir(None, None, None), None);
}

#[test]
fn a_login_is_a_user_and_a_host_of_plain_characters() {
    assert_eq!(split_login("root@10.0.0.1").unwrap(), ("root", "10.0.0.1"));
    for bad in ["", "root", "@h", "u@", "-u@h", "u@-h", "u@h x", "u v@h", "u@h;rm", "u@::1", "a@b@c", "u@h\nx"] {
        assert_eq!(split_login(bad).unwrap_err().exit, 64, "{bad:?}");
    }
}

#[test]
fn a_record_round_trips_with_and_without_its_optional_lines() {
    let mut full = record();
    assert_eq!(ProxyRecord::parse("web", &full.to_text()).unwrap(), ProxyRecord { version: "azproxy_0.1.0".to_string(), ..full.clone() });
    full.object = Some("pages/site.sdt".to_string());
    full.drive = Some("bucket https://s3.example.org pages".to_string());
    full.publisher = Some([6; 32]);
    full.peer_port = Some(8080);
    assert!(!full.to_text().contains("mode"), "{}", full.to_text());
    full.mode = crate::unit::Mode::User;
    assert!(full.to_text().ends_with("peer-port 8080\nmode user\n"), "{}", full.to_text());
    let back = ProxyRecord::parse("web", &full.to_text()).unwrap();
    assert_eq!(back.peer_port, Some(8080));
    assert_eq!(back.mode, crate::unit::Mode::User);
    assert_eq!(back.server().unwrap().root(), "$HOME/.local/share/azproxy");
    for bad in ["mode system", "mode root", "mode "] {
        assert!(ProxyRecord::parse("web", &full.to_text().replace("mode user", bad)).is_err(), "{bad}");
    }
    assert_eq!((back.object.as_deref(), back.drive.as_deref(), back.publisher), (Some("pages/site.sdt"), Some("bucket https://s3.example.org pages"), Some([6; 32])));
    assert_eq!(full.address(), "example.org:8080");
    let good = full.to_text();
    for bad in ["drive nonsense", "drive bucket https://s3.example.org", "drive folder localhost"] {
        let text = good.replace("drive bucket https://s3.example.org pages", bad);
        assert!(ProxyRecord::parse("web", &text).is_err(), "{bad}");
    }
    for bad in ["peer-port 80", "peer-port 0", "peer-port x"] {
        let text = good.replace("peer-port 8080", bad);
        assert!(ProxyRecord::parse("web", &text).is_err(), "{bad}");
    }
}

#[test]
fn a_record_that_follows_a_link_keeps_the_address_and_a_bad_address_is_refused() {
    let mut full = record();
    full.object = Some("https://drive.azlin.io/l/abcdefghijkl".to_string());
    let back = ProxyRecord::parse("web", &full.to_text()).unwrap();
    assert_eq!(back.object.as_deref(), Some("https://drive.azlin.io/l/abcdefghijkl"));
    let good = record().to_text();
    for bad in ["http://example.org/l/abcdefghijkl", "https://drive.azlin.io/x/abcdefghijkl", "https://drive.azlin.io/l/abcdefghijkl#pk=00", "https://u@drive.azlin.io/l/abcdefghijkl"] {
        assert!(ProxyRecord::parse("web", &format!("{good}object {bad}\n")).is_err(), "{bad}");
    }
}

#[test]
fn a_login_that_ssh_would_read_as_an_option_is_refused_by_the_record_and_by_the_split() {
    let good = record().to_text();
    for login in ["-oProxyCommand=x@host", "deploy@-oProxyCommand=x", "deploy@host name", "deploy@.host"] {
        assert!(ProxyRecord::parse("web", &good.replacen("deploy@example.org", login, 1)).is_err(), "{login}");
        assert!(split_login(login).is_err(), "{login}");
    }
    assert_eq!(split_login("deploy@example.org").unwrap(), ("deploy", "example.org"));
}

#[test]
fn a_record_that_is_not_exactly_a_record_is_refused() {
    let good = record().to_text();
    for (what, text) in [
        ("login", good.replacen("deploy@example.org", "deploy", 1)),
        ("port", good.replacen("port 8080", "port 0", 1)),
        ("bind", good.replacen("bind 0.0.0.0", "bind localhost", 1)),
        ("key", good.replacen("bridge-public 04", "bridge-public 0g", 1)),
        ("extra", format!("{good}more 1\n")),
        ("header", good.replacen("record 1", "record 2", 1)),
        ("object", format!("{good}object ../x\n")),
    ] {
        assert!(ProxyRecord::parse("web", &text).is_err(), "{what}");
    }
}

#[test]
fn records_are_saved_listed_and_read_back_and_an_unknown_name_says_what_to_run() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path().join("home"));
    assert!(home.names().is_empty());
    let unknown = home.record("web").unwrap_err();
    assert_eq!((unknown.exit, unknown.code.as_str()), (2, "unknown-proxy"));
    assert!(unknown.message.contains("azproxy install USER@HOST"), "{}", unknown.message);
    home.save_record(&record()).unwrap();
    home.save_record(&ProxyRecord { name: "alpha".to_string(), ..record() }).unwrap();
    assert_eq!(home.names(), ["alpha", "web"]);
    assert_eq!(home.record("web").unwrap().ssh_port, 2222);
    assert_eq!(home.record("../web").unwrap_err().exit, 2);
    assert_eq!(home.save_record(&ProxyRecord { name: "bad name".to_string(), ..record() }).unwrap_err().exit, 64);
}

#[test]
fn a_record_azproxy_writes_is_read_by_the_reader_that_azdrive_uses() {
    use azul_crypto::rng::testing::SeqRng;
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    let mut full = record();
    full.object = Some("pages/site.sdt".to_string());
    full.drive = Some(azlin_sdt::proxy::folder_drive("example.org", "/srv/pages"));
    full.publisher = Some([6; 32]);
    for written in [record(), full] {
        home.save_record(&written).unwrap();
        let read = azlin_sdt::proxy::load(dir.path(), "web").unwrap();
        assert_eq!(
            (read.login.as_str(), read.bridge_public.clone(), read.object.as_deref(), read.drive.as_deref(), read.publisher, read.address()),
            (written.login.as_str(), written.bridge_public.clone(), written.object.as_deref(), written.drive.as_deref(), written.publisher, written.address())
        );
    }
    assert_eq!(azlin_sdt::proxy::proxies(dir.path()), home.names());
    let id = home.site_id("web", Some("a.test"), &mut SeqRng::counting(1, 16)).unwrap();
    assert_eq!(azlin_sdt::proxy::site_id(dir.path(), "web", Some("a.test"), &mut SeqRng::counting(9, 16)).unwrap(), id, "the id the command line made is the one the shared function finds");
}

#[test]
fn the_owner_key_is_made_on_demand_once_and_read_back() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    assert_eq!(home.owner_keys(false).unwrap_err().code, "no-owner-key");
    let made = home.owner_keys(true).unwrap();
    let again = home.owner_keys(false).unwrap();
    assert_eq!(made.publisher(), again.publisher());
    assert_eq!(home.owner_keys(true).unwrap().slot_public(), made.slot_public());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(home.owner_key_file(), fs::Permissions::from_mode(0o640)).unwrap();
        assert_eq!(home.owner_keys(false).unwrap_err().code, "file-too-open");
    }
}

#[test]
fn the_site_id_is_made_once_and_kept_for_the_proxy() {
    use azul_crypto::rng::testing::SeqRng;
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    let first = home.site_id("web", None, &mut SeqRng::counting(1, 16)).unwrap();
    assert_eq!(home.site_id("web", None, &mut SeqRng::counting(2, 16)).unwrap(), first);
    assert_ne!(home.site_id("other", None, &mut SeqRng::counting(3, 16)).unwrap(), first);
    assert_eq!(home.site_id("bad name", None, &mut SeqRng::counting(1, 16)).unwrap_err().exit, 64);
    std::fs::write(dir.path().join("sites/web"), "azproxy-site-id 1\nid 12\n").unwrap();
    assert_eq!(home.site_id("web", None, &mut SeqRng::counting(1, 16)).unwrap_err().exit, 78);
}

#[test]
fn every_site_of_a_proxy_has_an_id_of_its_own_and_a_name_that_is_no_host_has_none() {
    use azul_crypto::rng::testing::SeqRng;
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    let plain = home.site_id("web", None, &mut SeqRng::counting(1, 16)).unwrap();
    let a = home.site_id("web", Some("a.test"), &mut SeqRng::counting(2, 16)).unwrap();
    let b = home.site_id("web", Some("b.test"), &mut SeqRng::counting(3, 16)).unwrap();
    assert!(a != plain && b != plain && a != b);
    assert_eq!(home.site_id("web", Some("a.test"), &mut SeqRng::counting(9, 16)).unwrap(), a, "made once");
    assert_ne!(home.site_id("other", Some("a.test"), &mut SeqRng::counting(4, 16)).unwrap(), a, "the same host on another proxy is another site");
    for bad in ["../x", "A.test", "", "a b"] {
        assert_eq!(home.site_id("web", Some(bad), &mut SeqRng::counting(1, 16)).unwrap_err().exit, 64, "{bad:?}");
    }
    let long = format!("{}.test", "a".repeat(246));
    assert_eq!(home.site_id("web", Some(&long), &mut SeqRng::counting(1, 16)).unwrap_err().exit, 64, "a name that would not fit as a file name");
}

#[test]
fn a_record_of_an_instance_carries_its_name_last_and_a_bad_name_is_refused() {
    let first = record();
    assert!(!first.to_text().contains("instance"), "the record of the first proxy of a server is as it always was");
    assert_eq!(first.server().unwrap(), Instance::default());
    let mut full = record();
    full.publisher = Some([6; 32]);
    full.instance = Some("two".to_string());
    let text = full.to_text();
    assert!(text.ends_with(&format!("publisher {}\ninstance two\n", hex(&[6; 32]))), "{text}");
    let back = ProxyRecord::parse("web", &text).unwrap();
    assert_eq!(back.instance.as_deref(), Some("two"));
    assert_eq!(back.server().unwrap().service(), "azproxy-two.service");
    // The record of an instance with nothing after its address still has the name last.
    let plain = ProxyRecord { instance: Some("two".to_string()), ..record() };
    assert_eq!(ProxyRecord::parse("web", &plain.to_text()).unwrap().instance.as_deref(), Some("two"));
    for bad in ["Two", "2", "a--b", "a-", "x y", "a/b", "../x", &"x".repeat(25)] {
        assert!(ProxyRecord::parse("web", &text.replace("instance two", &format!("instance {bad}"))).is_err(), "{bad:?}");
    }
    let before_publisher = text.replace("instance two\n", "").replace("publisher ", "instance two\npublisher ");
    assert!(ProxyRecord::parse("web", &before_publisher).is_err(), "the instance line is the last one");
}

#[test]
fn a_record_azproxy_writes_for_an_instance_is_read_by_the_reader_that_azdrive_uses() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    home.save_record(&ProxyRecord { instance: Some("two".to_string()), ..record() }).unwrap();
    let read = azlin_sdt::proxy::load(dir.path(), "web").unwrap();
    assert_eq!(read.instance.as_deref(), Some("two"));
    assert_eq!(read.bridge_public, vec![4u8; 32]);
}

#[test]
fn a_home_keeps_its_networks_in_files_of_its_own() {
    use azul_crypto::rng::testing::SeqRng;
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    assert!(home.network_names().is_empty());
    let unknown = home.network("main").unwrap_err();
    assert_eq!((unknown.exit, unknown.code.as_str()), (2, "unknown-network"));
    assert!(unknown.message.contains("azproxy network create main"), "{}", unknown.message);
    let mut network = Network::new("main").unwrap();
    network.add("one").unwrap();
    home.save_network(&network).unwrap();
    assert_eq!(home.network("main").unwrap(), network);
    assert_eq!(home.network_names(), ["main"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(home.networks_dir().join("main")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(home.save_network(&Network { name: "bad name".to_string(), epoch: 0, members: Vec::new() }).unwrap_err().exit, 64);
    std::fs::write(home.networks_dir().join("main"), "azproxy-network 1\nepoch x\n").unwrap();
    assert_eq!(home.network("main").unwrap_err().exit, 78, "a file that is damaged is a config failure");
    let id = home.network_site_id("main", "a.test", &mut SeqRng::counting(1, 16)).unwrap();
    assert_eq!(home.network_site_id("main", "a.test", &mut SeqRng::counting(9, 16)).unwrap(), id, "made once");
    assert_ne!(home.network_site_id("main", "b.test", &mut SeqRng::counting(3, 16)).unwrap(), id);
    assert!(dir.path().join("network-sites/main@a.test").is_file());
    assert_eq!(home.network_site_id("main", "A B", &mut SeqRng::counting(1, 16)).unwrap_err().exit, 64);
}

fn entry() -> crate::servers::ServerEntry {
    use crate::servers::{KeyRef, ServerEntry};
    ServerEntry {
        name: "pages".to_string(),
        login: "root@pages.example.org".to_string(),
        ssh_port: 22,
        host_key: Some("SHA256:nThbg6kXUpJWGl7E1IGOCspRomTxdCARLviKw6E5SY8".to_string()),
        key: Some(KeyRef::File(PathBuf::from("/home/me/.ssh/id_ed25519"))),
        written_by: Some("AzWorkspace 0.1.0".to_string()),
    }
}

#[test]
fn the_servers_of_the_list_are_saved_listed_read_back_and_taken_out() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    assert!(home.server_names().is_empty());
    let failure = home.server("pages").unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "unknown-server"));
    assert!(failure.message.contains("azproxy install USER@HOST") && failure.message.contains("servers"), "{}", failure.message);
    home.save_server(&entry()).unwrap();
    assert_eq!(home.servers_dir(), dir.path().join("servers"));
    assert_eq!(home.server_names(), ["pages"]);
    assert_eq!(home.server("pages").unwrap(), entry());
    let mut changed = entry();
    changed.ssh_port = 2222;
    home.save_server(&changed).unwrap();
    assert_eq!(home.server("pages").unwrap().ssh_port, 2222);
    assert!(!crate::lock::held(dir.path()), "the lock is let go after each write");
    home.remove_server("pages").unwrap();
    assert!(home.server_names().is_empty());
    assert_eq!(home.remove_server("pages").unwrap_err().code, "unknown-server");
    assert_eq!(home.server("../x").unwrap_err().code, "unknown-server");
    let mut bad = entry();
    bad.login = "nobody".to_string();
    assert_eq!(home.save_server(&bad).unwrap_err().exit, exit::USAGE);
    assert!(home.server_names().is_empty(), "an entry that would not read back is not written");
    fs::create_dir_all(home.servers_dir()).unwrap();
    fs::write(home.servers_dir().join("broken"), "azproxy-server 1\nlogin x\n").unwrap();
    assert_eq!(home.server("broken").unwrap_err().exit, exit::CONFIG);
}

#[test]
fn a_write_to_the_folder_waits_for_the_program_that_holds_the_lock_and_then_says_who_it_is() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path()).with_program("azproxy test").with_lock_wait(Duration::from_millis(100));
    let app = Home::new(dir.path()).with_program("AzWorkspace 0.1.0");
    home.save_record(&record()).unwrap();
    let held = app.lock().unwrap();
    for failure in [home.save_record(&record()).unwrap_err(), home.save_server(&entry()).unwrap_err(), home.retire_record("web", 5).unwrap_err()] {
        assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "home-in-use"));
        assert_eq!(failure.message, format!("the folder is in use by AzWorkspace 0.1.0 (process {}); try again", std::process::id()));
    }
    assert_eq!(home.names(), ["web"], "the record was not taken out");
    assert!(home.server_names().is_empty(), "nothing was written");
    drop(held);
    home.retire_record("web", 5).unwrap();
    assert!(home.names().is_empty());
    assert!(!crate::lock::held(dir.path()));
}

#[test]
fn a_network_is_written_under_the_lock_too() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path()).with_lock_wait(Duration::from_millis(100));
    let held = home.lock().unwrap();
    let network = azlin_sdt::network::Network::new("main").unwrap();
    assert_eq!(home.save_network(&network).unwrap_err().code, "home-in-use");
    drop(held);
    home.save_network(&network).unwrap();
    assert_eq!(home.network_names(), ["main"]);
}

#[test]
fn the_place_of_a_proxy_is_kept_beside_its_record_and_goes_with_it_when_it_is_taken_out() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path().join("home"));
    home.save_record(&record()).unwrap();
    assert_eq!(home.place("web").unwrap(), None, "a proxy that was given no place has none");
    let place = Position::parse("37.77,-122.42", Some("San Francisco")).unwrap();
    home.save_place("web", &place).unwrap();
    assert_eq!(home.place("web").unwrap(), Some(place.clone()));
    let moved = Position::parse("50.11,8.68", None).unwrap();
    home.save_place("web", &moved).unwrap();
    assert_eq!(home.place("web").unwrap(), Some(moved), "a second place replaces the first");
    assert_eq!(home.save_place("bad name", &place).unwrap_err().exit, 64);
    assert_eq!(home.place("../web").unwrap(), None);
    home.retire_record("web", 7).unwrap();
    assert_eq!(home.place("web").unwrap(), None);
    assert!(dir.path().join("home/removed-proxies/web-7.place").is_file(), "the place is kept with the record that was taken out");
}

#[test]
fn a_damaged_place_file_is_a_config_failure_and_a_write_waits_for_the_lock() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path()).with_program("azproxy test").with_lock_wait(Duration::from_millis(100));
    let place = Position::parse("1,2", None).unwrap();
    home.save_place("web", &place).unwrap();
    std::fs::write(dir.path().join("places/web"), "azproxy-place 1\nlocation 95,2\n").unwrap();
    assert_eq!(home.place("web").unwrap_err().exit, 78);
    let held = Home::new(dir.path()).with_program("AzWorkspace 0.1.0").lock().unwrap();
    assert_eq!(home.save_place("web", &place).unwrap_err().code, "home-in-use");
    drop(held);
    home.save_place("web", &place).unwrap();
    assert_eq!(home.place("web").unwrap(), Some(place));
}

#[test]
fn programs_that_change_one_network_at_once_undo_nothing() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path());
    assert!(home.make_network(&Network::new("main").unwrap()).unwrap());
    assert!(!home.make_network(&Network::new("main").unwrap()).unwrap(), "one that is there is not made empty");
    std::thread::scope(|scope| {
        for at in 0..8 {
            let home = Home::new(dir.path());
            scope.spawn(move || home.change_network("main", |network| network.add(&format!("web{at}")).map_err(|error| proxy_failure(&error))).unwrap());
        }
    });
    assert_eq!(home.network("main").unwrap().members.len(), 8);
    assert!(home.change_network("main", |network| { network.members.clear(); Err::<(), _>(Failure::usage("no")) }).is_err());
    assert_eq!(home.network("main").unwrap().members.len(), 8, "a change that failed is not written");
}

#[test]
fn a_network_is_changed_by_one_program_after_the_other() {
    let dir = TempDir::new("azproxy-home");
    let home = Home::new(dir.path()).with_program("azproxy test").with_lock_wait(Duration::from_millis(1));
    let turn = home.turn("main").unwrap();
    let busy = home.turn("main").unwrap_err();
    assert!(busy.exit == 75 && busy.message.contains("the network main is being changed") && busy.message.contains("azproxy test"), "{}", busy.message);
    assert!(home.turn("other").is_ok() && home.lock().is_ok(), "other networks, and short writes, do not wait for it");
    drop(turn);
    assert!(home.turn("main").is_ok());
}
