use azlin_sdt::{keys::BRIDGE_HEADER, Suite};
use azul_storage::testing::TempDir;

use super::*;

fn root_of(byte: u8) -> [u8; 32] {
    [byte; 32]
}

#[test]
fn a_version_folder_sorts_by_version_and_names_its_root() {
    let low = version_name(2, &root_of(0xff));
    let high = version_name(10, &root_of(0x00));
    assert!(low < high, "{low} {high}");
    assert!(is_version_name(&low) && is_version_name(&high));
    assert_eq!(low, format!("00000000000000000002-{}", "ff".repeat(32)));
    for bad in ["", "current", "2-ab", "00000000000000000002-FF", &format!("0000000000000000000x-{}", "ab".repeat(32)), &format!("00000000000000000002-{}.partial", "ab".repeat(32))] {
        assert!(!is_version_name(bad), "{bad}");
    }
}

#[test]
fn the_folders_are_made_private_and_current_is_none_until_set() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path().join("state-root"));
    store.ensure().unwrap();
    assert!(store.state_dir().is_dir() && store.incoming_dir().is_dir() && store.versions_dir().is_dir());
    assert_eq!(store.current().unwrap(), None);
    store.ensure().unwrap();
}

#[test]
fn current_names_a_folder_that_is_there() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    let name = version_name(3, &root_of(1));
    store.set_current(&name).unwrap();
    assert_eq!(store.current().unwrap(), None, "the folder is not there yet");
    fs::create_dir(store.versions_dir().join(&name)).unwrap();
    assert_eq!(store.current().unwrap(), Some(store.versions_dir().join(&name)));
    let newer = version_name(4, &root_of(2));
    store.set_current(&newer).unwrap();
    assert_eq!(store.current().unwrap(), None);
}

#[test]
fn a_damaged_current_file_is_a_config_failure() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    fs::write(store.current_file(), "azproxy-current 1\ndir ../../etc\n").unwrap();
    assert_eq!(store.current().unwrap_err().exit, 78);
    fs::write(store.current_file(), "azproxy-current 2\ndir x\n").unwrap();
    assert_eq!(store.current().unwrap_err().code, "file-version");
}

#[test]
fn prune_keeps_the_newest_and_the_live_one_and_drops_half_decoded_folders() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    let names: Vec<String> = (1..=5).map(|n| version_name(n, &root_of(n as u8))).collect();
    for name in &names {
        fs::create_dir(store.versions_dir().join(name)).unwrap();
    }
    fs::create_dir(store.versions_dir().join(format!("{}.partial", names[4]))).unwrap();
    store.prune_with(2, &names[0], std::time::Duration::ZERO);
    let left = store.versions();
    assert_eq!(left, [names[0].clone(), names[3].clone(), names[4].clone()], "the live (oldest) one stays");
    assert!(!store.versions_dir().join(format!("{}.partial", names[4])).exists());
    store.prune(0, &names[4]);
    assert!(store.versions().contains(&names[4]), "at least one is kept");
}

#[test]
fn prune_leaves_a_young_half_decoded_folder_and_the_version_that_state_current_names() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    let names: Vec<String> = (1..=4).map(|n| version_name(n, &root_of(n as u8))).collect();
    for name in &names {
        fs::create_dir(store.versions_dir().join(name)).unwrap();
    }
    let partial = store.versions_dir().join(format!("{}.4242-7.partial", names[3]));
    fs::create_dir(&partial).unwrap();
    // Another process named the oldest version live while this one was about to prune it.
    store.set_current(&names[0]).unwrap();
    store.prune(1, &names[3]);
    assert!(partial.exists(), "a decode that began a moment ago is still running somewhere");
    assert_eq!(store.versions(), [names[0].clone(), names[3].clone()], "the live one and the one state/current names stay");
}

/// While the server makes the pages of a new version, visitors get the one before: its folder stays, however few are kept.
#[test]
fn prune_leaves_the_version_that_visitors_get() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    let names: Vec<String> = (1..=4).map(|n| version_name(n, &root_of(n as u8))).collect();
    for name in &names {
        fs::create_dir(store.versions_dir().join(name)).unwrap();
    }
    store.set_current(&names[3]).unwrap();
    let mut holder = crate::serving::Holder::take(&store).unwrap();
    holder.tell(crate::serving::Gives { live: Some((1, root_of(1))), next: Some((4, root_of(4))), share: None });
    store.prune(1, &names[3]);
    assert_eq!(store.versions(), [names[0].clone(), names[3].clone()]);
    drop(holder);
    store.prune(1, &names[3]);
    assert_eq!(store.versions(), [names[3].clone()], "no server runs");
}

#[test]
fn a_half_decoded_folder_of_a_process_that_is_running_is_kept_however_old_it_is_and_one_of_a_process_that_is_gone_is_not() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    let name = version_name(1, &root_of(1));
    let own = store.versions_dir().join(format!("{name}.{}-3.partial", std::process::id()));
    let gone = store.versions_dir().join(format!("{name}.4294967295-3.partial"));
    let nameless = store.versions_dir().join(format!("{name}.partial"));
    for folder in [&own, &gone, &nameless] {
        fs::create_dir(folder).unwrap();
        fs::create_dir(folder.join("f")).unwrap();
    }
    // Every folder is older than the grace of this call (none): a slow decode of the running process is still writing in its `f` folder.
    store.prune_with(5, &name, std::time::Duration::ZERO);
    assert!(own.join("f").is_dir(), "the process of this folder is running");
    assert!(!gone.exists(), "the process of this folder is gone");
    assert!(!nameless.exists(), "a folder that names no process goes by its age alone");
    // After a day the number may belong to another program: the folder goes.
    let old = std::time::SystemTime::now() - 2 * PARTIAL_ALIVE_GRACE;
    fs::File::open(&own).unwrap().set_modified(old).unwrap();
    store.prune_with(5, &name, std::time::Duration::ZERO);
    assert!(!own.exists(), "a folder older than {PARTIAL_ALIVE_GRACE:?} is taken away whatever its number says");
}

#[test]
fn the_process_of_a_half_decoded_folder_is_read_from_its_name() {
    assert_eq!(partial_process("00000000000000000002-ab.4242-7.partial"), Some(4242));
    assert_eq!(partial_process("00000000000000000002-ab.4242.partial"), Some(4242));
    assert_eq!(partial_process("00000000000000000002-ab.partial"), None);
    assert_eq!(partial_process("00000000000000000002-ab.x-7.partial"), None);
    assert_eq!(partial_process("2.4242-7"), None);
}

#[test]
fn the_bridge_key_is_read_from_a_private_file_only() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    assert_eq!(store.bridge_key().unwrap_err().exit, 2);
    let mut rng = azul_crypto::rng::OsRng;
    let key = BridgeKey::generate(Suite::DEFAULT, &mut rng).unwrap();
    perm::write_file(&store.bridge_key_file(), key.to_text().as_bytes(), 0o600, false).unwrap();
    let read = store.bridge_key().unwrap();
    assert_eq!(read.slot_public(), key.slot_public());
    assert!(key.to_text().starts_with(BRIDGE_HEADER));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(store.bridge_key_file(), fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(store.bridge_key().unwrap_err().code, "file-too-open");
    }
}

#[test]
fn a_place_is_read_and_a_missing_one_says_what_to_run() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    let error = store.place().unwrap_err();
    assert_eq!(error.code, "not-connected");
    assert!(error.message.contains("azproxy connect"), "{}", error.message);
    fs::write(store.place_file(), "azproxy-place 1\nfolder /srv/drive\nobject site.sdt\nfollow latest\n").unwrap();
    assert_eq!(store.place().unwrap().object, "site.sdt");
}

#[test]
fn a_site_name_is_a_host_name_in_lower_case_and_nothing_else() {
    for good in ["pages.example.org", "a", "a-b.c1", "127.0.0.1", "localhost"] {
        assert!(valid_site_name(good), "{good}");
    }
    for bad in ["", ".", "..", "a..b", "-a", "a-", ".a", "a.", "A.test", "a b", "a/b", "../a", "a:80", "[::1]", "ä.test", &"a".repeat(254)] {
        assert!(!valid_site_name(bad), "{bad:?}");
    }
    // the host of a public link is read by the same rule (apart from the one address in brackets), so a site and a link agree
    for name in ["pages.example.org", "a", "A.test", "a..b", "-a", "a:80", "", "localhost", "ä.test"] {
        assert_eq!(valid_site_name(name), crate::link::valid_host(name), "{name:?}");
    }
}

#[test]
fn a_site_has_a_folder_of_its_own_under_sites_and_the_key_stays_with_the_proxy() {
    let dir = TempDir::new("azproxy-store");
    let proxy = Store::new(dir.path().join("state"));
    assert!(proxy.site_names().is_empty(), "no folder at all is no site");
    assert_eq!(proxy.site("../x").unwrap_err().exit, 64);
    assert_eq!(proxy.ensure_site("A.test").unwrap_err().exit, 64);
    assert!(!proxy.sites_dir().exists(), "a bad name makes no folder");

    let a = proxy.ensure_site("a.test").unwrap();
    let b = proxy.ensure_site("b.test").unwrap();
    assert_eq!(a.root(), proxy.root().join("sites").join("a.test"));
    for site in [&a, &b] {
        assert!(site.state_dir().is_dir() && site.incoming_dir().is_dir() && site.versions_dir().is_dir());
    }
    assert_eq!(a.bridge_key_file(), proxy.bridge_key_file(), "one key for the proxy");
    assert_eq!(a.bridge_key_file(), proxy.root().join("bridge.key"));
    assert_eq!(a.bundle_file(), proxy.root().join("sites").join("a.test").join("tls").join("bundle.pem"));
    assert_ne!(a.place_file(), b.place_file());
    assert_eq!((a.site_name().as_deref(), b.site_name().as_deref(), proxy.site_name()), (Some("a.test"), Some("b.test"), None));
    // Files and folders that are not hosts are not sites.
    fs::write(proxy.sites_dir().join("a-file.test"), "x").unwrap();
    fs::create_dir(proxy.sites_dir().join("Not A Host")).unwrap();
    fs::create_dir(proxy.sites_dir().join(".hidden")).unwrap();
    assert_eq!(proxy.site_names(), ["a.test", "b.test"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(a.root()).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(proxy.sites_dir()).unwrap().permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn the_versions_of_one_site_are_not_touched_by_the_pruning_of_another() {
    let dir = TempDir::new("azproxy-store");
    let proxy = Store::new(dir.path().join("state"));
    let (a, b) = (proxy.ensure_site("a.test").unwrap(), proxy.ensure_site("b.test").unwrap());
    let names: Vec<String> = (1..=4).map(|version| version_name(version, &root_of(version as u8))).collect();
    for store in [&a, &b] {
        for name in &names {
            fs::create_dir_all(store.versions_dir().join(name)).unwrap();
        }
    }
    a.prune_with(2, &names[3], Duration::ZERO);
    assert_eq!(a.versions(), names[2..], "the newest two stay");
    assert_eq!(b.versions(), names, "the other site has all of its own");
}

#[test]
fn the_floor_is_zero_until_a_version_goes_live_and_only_goes_up_unless_it_is_set_exactly() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path().join("state-root"));
    store.ensure().unwrap();
    assert_eq!(store.floor().unwrap(), 0);
    store.note_floor(4, false).unwrap();
    store.note_floor(2, false).unwrap();
    assert_eq!(store.floor().unwrap(), 4, "an older version does not lower it");
    store.note_floor(7, false).unwrap();
    assert_eq!(store.floor().unwrap(), 7);
    store.note_floor(3, true).unwrap();
    assert_eq!(store.floor().unwrap(), 3, "the owner went back to an older version by a signed record, and the floor goes with it");
}

#[test]
fn a_damaged_floor_file_is_a_failure_and_not_a_floor_of_zero() {
    let dir = TempDir::new("azproxy-store");
    let store = Store::new(dir.path().join("state-root"));
    store.ensure().unwrap();
    store.note_floor(5, false).unwrap();
    for text in ["", "azproxy-floor 1\n", "azproxy-floor 1\nversion x\n", "azproxy-floor 1\nversion 5\nextra 1\n", "azproxy-floor 2\nversion 5\n"] {
        std::fs::write(store.floor_file(), text).unwrap();
        assert!(store.floor().is_err(), "{text:?}");
        assert!(store.note_floor(9, false).is_err(), "a damaged floor is not written over by a guess: {text:?}");
    }
}

#[test]
fn the_floor_of_a_site_is_kept_beside_the_sites_and_survives_the_removal_of_the_site() {
    let dir = TempDir::new("azproxy-store");
    let proxy = Store::new(dir.path().join("proxy"));
    let site = proxy.site("site.example.org").unwrap();
    site.ensure().unwrap();
    site.note_floor(6, false).unwrap();
    assert_eq!(site.floor_file(), proxy.sites_dir().join(".floors").join("site.example.org"));
    assert!(!proxy.site_names().iter().any(|name| name.starts_with('.')), "the folder of the floors is no site: {:?}", proxy.site_names());
    let again = proxy.site("site.example.org").unwrap();
    assert_eq!(again.floor().unwrap(), 6);
}

fn proxy() -> (TempDir, Store) {
    let dir = TempDir::new("azproxy-sites");
    let store = Store::new(dir.path().join("proxy"));
    (dir, store)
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
