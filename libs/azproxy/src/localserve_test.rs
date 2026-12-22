use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::fixtures::{container, keyset, SITE};

const NOW: u64 = 1_800_000_000;

fn bench() -> (TempDir, Home, std::path::PathBuf) {
    let dir = TempDir::new("azproxy-localserve");
    let home = Home::new(dir.path().join("home"));
    let folder = dir.path().join("site");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("azproxy.json"), "{\"format\": 3, \"site\": {\"name\": \"Local\", \"hosts\": [\"local.test\"], \"kind\": \"static\"}}").unwrap();
    std::fs::write(folder.join("index.html"), b"<h1>local</h1>").unwrap();
    (dir, home, folder)
}

#[test]
fn the_address_is_this_computers_by_default_the_networks_with_lan_and_a_public_one_only_when_said() {
    let lan: IpAddr = "192.168.1.20".parse().unwrap();
    assert_eq!(choose_bind(false, false, None, None).unwrap(), ("127.0.0.1".to_string(), Exposure::ThisComputer));
    assert_eq!(choose_bind(true, false, None, Some(lan)).unwrap(), ("192.168.1.20".to_string(), Exposure::LocalNetwork));
    assert_eq!(choose_bind(true, false, Some("10.0.0.7"), Some(lan)).unwrap().0, "10.0.0.7", "an address that was named wins");
    assert_eq!(choose_bind(false, false, Some("::1"), None).unwrap().1, Exposure::ThisComputer);
    assert_eq!(choose_bind(false, false, Some("fd00::1"), None).unwrap().1, Exposure::LocalNetwork);
    let nothing = choose_bind(true, false, None, None).unwrap_err();
    assert_eq!((nothing.exit, nothing.code.as_str()), (2, "no-lan-address"));
    for bind in ["8.8.8.8", "0.0.0.0", "2001:db8::1"] {
        let refused = choose_bind(true, false, Some(bind), Some(lan)).unwrap_err();
        assert_eq!((refused.exit, refused.code.as_str()), (2, "plain-http-public"), "{bind}");
        assert!(refused.message.contains("--public"), "{}", refused.message);
        assert_eq!(choose_bind(false, true, Some(bind), None).unwrap().1, Exposure::Public, "{bind}");
    }
    assert_eq!(choose_bind(false, false, Some("pages.example.org"), None).unwrap_err().exit, 64);
}

#[test]
fn a_listener_is_refused_an_address_its_exposure_does_not_allow() {
    use crate::config::check_exposed_bind;
    assert!(check_exposed_bind("127.0.0.1", Exposure::ThisComputer).is_ok());
    assert_eq!(check_exposed_bind("192.168.1.20", Exposure::ThisComputer).unwrap_err().code, "plain-http-public");
    assert!(check_exposed_bind("192.168.1.20", Exposure::LocalNetwork).is_ok() && check_exposed_bind("::1", Exposure::LocalNetwork).is_ok());
    assert_eq!(check_exposed_bind("203.0.113.5", Exposure::LocalNetwork).unwrap_err().code, "plain-http-public");
    assert!(check_exposed_bind("203.0.113.5", Exposure::Public).is_ok());
}

#[test]
fn a_folder_is_packed_with_the_owner_key_of_this_computer_and_is_live_as_the_site_local() {
    let (_dir, home, folder) = bench();
    let prepared = prepare(&home, &folder, "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap();
    assert!(prepared.packed && prepared.files == 1 && prepared.version > 0, "{prepared:?}");
    assert_eq!((prepared.config.bind.as_str(), prepared.config.port, prepared.config.exposure), ("127.0.0.1", 8080, Exposure::ThisComputer));
    assert!(prepared.store.site(LOCAL_SITE).unwrap().current().unwrap().is_some());
    // The same page again with an older clock, and a changed page: nothing here is a release, so neither is refused.
    std::fs::write(folder.join("index.html"), b"<h1>changed</h1>").unwrap();
    let again = prepare(&home, &folder, "127.0.0.1", Exposure::ThisComputer, 8080, NOW - 100, &mut OsRng).unwrap();
    assert!(again.version < prepared.version, "{again:?}");
    // The file it made is a file that this computer can take as it is.
    let file = pages::local_state(&home).join("page.sdt");
    let from_file = prepare(&home, &file, "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap();
    assert!(!from_file.packed && from_file.files == 1, "{from_file:?}");
}

#[test]
fn a_file_that_another_key_signed_is_served_for_a_look_and_a_file_of_the_first_form_names_the_command_that_converts_it() {
    let (dir, home, folder) = bench();
    prepare(&home, &folder, "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap();
    let (bytes, _) = container(&keyset(), SITE, 1, &[("index.html", "x".as_bytes())]);
    let file = dir.path().join("other.sdt");
    std::fs::write(&file, bytes).unwrap();
    let served = prepare(&home, &file, "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap();
    assert!(!served.packed && served.files == 1, "{served:?}");
    let old = dir.path().join("old.sdt");
    let mut head = azlin_sdt::prelude::MAGIC.to_vec();
    head.extend_from_slice(&[0u8; 64]);
    std::fs::write(&old, head).unwrap();
    let refused = prepare(&home, &old, "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap_err();
    assert_eq!(refused.exit, 2, "{refused:?}");
    assert!(refused.message.contains("azproxy package OLD.sdt NEW.sdt --site HOST"), "{}", refused.message);
    let missing = prepare(&home, &dir.path().join("none.sdt"), "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap_err();
    assert_ne!(missing.exit, 0);
}

#[test]
fn a_folder_without_a_site_file_is_refused_with_the_command_that_writes_one() {
    let (dir, home, _folder) = bench();
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("index.html"), b"x").unwrap();
    let refused = prepare(&home, &plain, "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap_err();
    assert_eq!(refused.exit, 2, "{refused:?}");
    assert!(refused.message.contains("template init"), "{}", refused.message);
}

#[test]
fn the_banner_says_what_this_is_where_to_open_it_and_ends_with_what_to_type() {
    let (_dir, home, folder) = bench();
    for (exposure, bind, first, open) in [
        (Exposure::ThisComputer, "127.0.0.1", "for a look on this computer", "Open on this computer:  http://127.0.0.1:8080/\n"),
        (Exposure::LocalNetwork, "192.168.1.20", "It is for debugging", "Open on this network:  http://192.168.1.20:8080/\n"),
        (Exposure::Public, "203.0.113.5", "PUBLIC", "Open at:  http://203.0.113.5:8080/\n"),
        (Exposure::ThisComputer, "::1", "for a look", "Open on this computer:  http://[::1]:8080/\n"),
    ] {
        let prepared = prepare(&home, &folder, bind, exposure, 8080, NOW, &mut OsRng).unwrap();
        let text = banner("site", &prepared, 8080);
        assert!(text.starts_with("This serves site ") && !text.contains("throw-away") && text.lines().next().unwrap().contains(first), "{text}");
        assert!(text.contains(open) && text.contains("1 files, version "), "{text}");
        assert!(text.lines().last().unwrap().starts_with("Next: "), "{text}");
    }
}

/// The folder that a desktop program writes of itself (`AZ_BACKEND=App.sdt`): it is served as it is, and nobody has to find out by pressing
/// that a button does nothing.
#[test]
fn an_app_that_packed_itself_is_served_and_its_idle_controls_are_said() {
    use azlin_sdt::{appdesc::IdleControl, appdesc_write::write_app_folder};
    let (dir, home, _) = bench();
    let mut app = crate::site::tests::lifted_app();
    let control = |name: &str| IdleControl { route: "/".to_string(), control: format!("button {name:?}"), callback: String::new() };
    app.idle_controls = vec![control("Save"), control("Open")];
    let folder = dir.path().join("App.sdt.folder");
    write_app_folder(&app, &folder, &azlin_sdt::Limits::default()).unwrap();
    let prepared = prepare(&home, &folder, "127.0.0.1", Exposure::ThisComputer, 8080, NOW, &mut OsRng).unwrap();
    let said = banner("App.sdt.folder", &prepared, 8080);
    assert!(said.contains("2 controls do nothing in the browser yet."), "{said}");
    let mut out = Vec::new();
    crate::commands::status(&prepared.store, &prepared.config, &prepared.limits, NOW, None, &mut out).unwrap();
    let said = String::from_utf8(out).unwrap();
    assert!(said.contains("controls      2 controls do nothing in the browser yet"), "{said}");
}
