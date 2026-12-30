use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::suite::Suite;

fn record(object: Option<&str>, publisher: Option<&str>) -> String {
    let mut text = format!("{RECORD_HEADER}\nlogin deploy@example.org\nssh-port 2222\nkey /home/me/.ssh/id_ed25519\nbind 0.0.0.0\nport 8080\nbridge-public {}\nversion azproxy_0.1.0\n", "04".repeat(32));
    if let Some(object) = object {
        text.push_str(&format!("object {object}\n"));
    }
    if let Some(publisher) = publisher {
        text.push_str(&format!("publisher {publisher}\n"));
    }
    text
}

fn save(home: &Path, name: &str, text: &str) {
    fs::create_dir_all(home.join("proxies")).unwrap();
    fs::write(home.join("proxies").join(name), text).unwrap();
}

#[test]
fn a_name_is_one_plain_part_of_a_path_and_a_host_is_lower_case() {
    for good in ["web", "my-site.1", "a_b", "A"] {
        assert!(plain_part(good), "{good}");
    }
    for bad in ["", ".hidden", "-x", "a b", "a/b", "..", "ü", &"x".repeat(254)] {
        assert!(!plain_part(bad), "{bad:?}");
    }
    for good in ["pages.example.org", "a", "a-b.c1", "127.0.0.1"] {
        assert!(valid_host(good), "{good}");
    }
    for bad in ["", "A.test", "a b", "-a", "a-", ".a", "a.", "a..b", "a:80", "[::1]", "a/b", &"a".repeat(HOST_MAX + 1)] {
        assert!(!valid_host(bad), "{bad:?}");
    }
}

#[test]
fn an_object_is_a_plain_name_in_a_drive_and_a_record_with_another_is_refused() {
    for good in ["site.sdt", "pages/site.sdt", "a b/c.sdt", &"x".repeat(OBJECT_MAX)] {
        assert!(plain_object(good), "{good:?}");
    }
    for bad in ["", "/site.sdt", "a//b", "./a", "a/../b", "../a", "a/.", ".azlin/x", "a\u{7}b", &"x".repeat(OBJECT_MAX + 1)] {
        assert!(!plain_object(bad), "{bad:?}");
    }
    for bad in ["../../etc/passwd", "/abs/path", "a//b"] {
        let error = read_target("web", &record(Some(bad), None)).unwrap_err();
        assert_eq!(error.code, "sdt-record", "{bad}");
        assert!(error.detail.contains("bad object"), "{}", error.detail);
    }
}

#[test]
fn the_identity_of_a_drive_is_one_text_wherever_it_is_written() {
    assert_eq!(bucket_drive("https://S3.Example.org/", "pages"), "bucket https://s3.example.org pages");
    assert_eq!(bucket_drive(" https://s3.example.org ", " pages "), bucket_drive("https://s3.example.org/", "pages"));
    assert_eq!(folder_drive("127.0.0.1", "/srv/pages/"), "folder localhost /srv/pages");
    assert_eq!(folder_drive("LOCALHOST", "/srv/pages"), folder_drive("[::1]", "/srv/pages"));
    assert_eq!(folder_drive("Example.org", "/srv/my pages"), "folder example.org /srv/my pages");
    assert_eq!(folder_drive("localhost", "/"), "folder localhost /");
    assert_ne!(folder_drive("example.org", "/srv/pages"), folder_drive("localhost", "/srv/pages"), "the same path on another computer is another drive");
    assert!(is_this_computer("127.0.0.1") && is_this_computer("::1") && is_this_computer("Localhost") && !is_this_computer("example.org"));
    for good in ["bucket https://s3.example.org pages", "folder localhost /srv/my pages", "folder example.org /"] {
        assert!(valid_drive(good), "{good}");
    }
    let long = format!("folder h /{}", "x".repeat(DRIVE_MAX));
    for bad in ["", "bucket https://x", "bucket https://x a b", "folder host", "volume a b", "bucket a\u{7} b", "folder  /x", long.as_str()] {
        assert!(!valid_drive(bad), "{bad:?}");
    }
}

#[test]
fn a_record_carries_the_drive_between_the_object_and_the_publisher() {
    let with = |drive: &str| record(Some("pages/site.sdt"), Some(&"06".repeat(32))).replace("object pages/site.sdt\n", &format!("object pages/site.sdt\n{drive}\n"));
    let read = read_target("web", &with("drive bucket https://s3.example.org pages")).unwrap();
    assert_eq!(read.drive.as_deref(), Some("bucket https://s3.example.org pages"));
    assert_eq!((read.object.as_deref(), read.publisher), (Some("pages/site.sdt"), Some([6; 32])));
    assert_eq!(read_target("web", &record(Some("pages/site.sdt"), None)).unwrap().drive, None, "a record of an earlier azproxy has none");
    for bad in ["drive nonsense", "drive bucket https://s3.example.org", "drive folder localhost"] {
        let error = read_target("web", &with(bad)).unwrap_err();
        assert_eq!(error.code, "sdt-record", "{bad}");
        assert!(error.detail.contains("bad drive"), "{}", error.detail);
    }
    let late = record(Some("pages/site.sdt"), Some(&"06".repeat(32))) + "drive bucket https://s3.example.org pages\n";
    assert!(read_target("web", &late).is_err(), "the lines keep their order");
}

#[test]
fn the_home_is_the_variable_then_the_config_folder_then_the_user_home() {
    assert_eq!(home_dir(Some("/h"), Some("/x"), Some("/u")), Some(PathBuf::from("/h")));
    assert_eq!(home_dir(None, Some("/x"), Some("/u")), Some(PathBuf::from("/x/azproxy")));
    assert_eq!(home_dir(Some(""), None, Some("/u")), Some(PathBuf::from("/u/.config/azproxy")));
    assert_eq!(home_dir(None, None, None), None);
}

#[test]
fn a_record_is_read_with_and_without_its_optional_lines() {
    let plain = read_target("web", &record(None, None)).unwrap();
    assert_eq!((plain.name.as_str(), plain.login.as_str(), plain.port, plain.bridge_public.clone(), plain.object.as_deref(), plain.publisher), ("web", "deploy@example.org", 8080, vec![4u8; 32], None, None));
    assert_eq!(plain.address(), "example.org:8080");
    assert!(!plain.follows_a_link());
    let full = read_target("web", &record(Some("pages/site.sdt"), Some(&"06".repeat(32)))).unwrap();
    assert_eq!((full.object.as_deref(), full.publisher), (Some("pages/site.sdt"), Some([6; 32])));
    assert!(!full.follows_a_link());
    let link = read_target("web", &record(Some("https://drive.azlin.io/l/abcdefghijkl"), None)).unwrap();
    assert!(link.follows_a_link());
}

#[test]
fn the_key_of_a_proxy_is_the_public_key_of_a_suite_and_a_key_of_any_other_size_is_refused() {
    let with = |digits: usize| record(None, None).replace(&"04".repeat(32), &"04".repeat(digits));
    assert_eq!(read_target("web", &with(32)).unwrap().bridge_public.len(), 32, "suite 1");
    let large = read_target("web", &with(Suite::V3.slot_public_bytes())).unwrap();
    assert_eq!(large.bridge_public, vec![4u8; Suite::V3.slot_public_bytes()], "suite 3");
    assert!(with(Suite::V3.slot_public_bytes()).len() < MAX_FILE_BYTES, "a record of a proxy of suite 3 is under the cap of a record");
    for digits in [1usize, 31, 33, 64, Suite::V3.slot_public_bytes() - 1, Suite::V3.slot_public_bytes() + 1] {
        let error = read_target("web", &with(digits)).unwrap_err();
        assert_eq!(error.code, "sdt-record", "{digits} bytes");
        assert!(error.detail.contains("bad bridge-public"), "{}", error.detail);
    }
}

#[test]
fn a_record_that_is_not_exactly_the_shape_is_refused_with_a_sentence() {
    let good = record(None, None);
    let cases: Vec<(String, &str)> = vec![
        (good.replace("azproxy-record 1", "azproxy-record 2"), "another version"),
        (good.replace("azproxy-record 1", "something 1"), "not a file of this kind"),
        (good.replace("login deploy@example.org", "login nobody"), "bad login"),
        (good.replace("ssh-port 2222", "ssh-port 0"), "bad ssh-port"),
        (good.replace("port 8080", "port 99999"), "bad port"),
        (good.replace(&"04".repeat(32), "04"), "bad bridge-public"),
        (good.replace("bind 0.0.0.0\nport 8080\n", "port 8080\nbind 0.0.0.0\n"), "expected \"bind\""),
        (format!("{good}surprise 1\n"), "does not know"),
        (format!("{good}publisher nothex\n"), "bad publisher"),
        (good.replace("version azproxy_0.1.0\n", ""), "ends before"),
        ("x".repeat(MAX_FILE_BYTES + 1), "over"),
        (String::new(), "line 1 should be"),
    ];
    for (text, word) in cases {
        let error = read_target("web", &text).unwrap_err();
        assert_eq!(error.code, "sdt-record", "{word}");
        assert!(error.detail.contains(word), "{word}: {}", error.detail);
    }
}

#[test]
fn a_login_that_ssh_would_read_as_an_option_and_a_bind_that_is_no_address_are_refused() {
    let good = record(None, None);
    assert!(read_target("web", &good).is_ok());
    for login in ["-oProxyCommand=x@host", "deploy@-oProxyCommand=x", "deploy@.host", "de ploy@host", "deploy@ho st", "@host", "deploy@", "a@b@c", "deploy@host;x"] {
        let error = read_target("web", &good.replace("deploy@example.org", login)).unwrap_err();
        assert_eq!((error.code, error.detail.contains("bad login")), ("sdt-record", true), "{login}");
    }
    let long_user = format!("{}@host", "u".repeat(33));
    assert!(read_target("web", &good.replace("deploy@example.org", &long_user)).is_err());
    for bind in ["localhost", "-oProxy", "0.0.0", "0.0.0.0:80", ""] {
        let error = read_target("web", &good.replace("bind 0.0.0.0", &format!("bind {bind}"))).unwrap_err();
        assert_eq!(error.code, "sdt-record", "{bind:?}");
    }
    for bind in ["127.0.0.1", "::", "::1", "2001:db8::1"] {
        assert!(read_target("web", &good.replace("bind 0.0.0.0", &format!("bind {bind}"))).is_ok(), "{bind}");
    }
}

#[test]
fn a_proxy_is_loaded_by_its_name_and_a_missing_one_says_what_to_run() {
    let dir = TempDir::new("sdt-proxy");
    save(dir.path(), "web", &record(Some("pages/site.sdt"), None));
    let target = load(dir.path(), "web").unwrap();
    assert_eq!(target.object.as_deref(), Some("pages/site.sdt"));
    for name in ["nope", "../web", "", ".hidden"] {
        let error = load(dir.path(), name).unwrap_err();
        assert_eq!(error.code, "sdt-no-proxy", "{name:?}");
        assert!(error.detail.contains("azproxy install --ssh"), "{}", error.detail);
    }
    save(dir.path(), "broken", "not a record\n");
    assert_eq!(load(dir.path(), "broken").unwrap_err().code, "sdt-record");
    save(dir.path(), "huge", &"x".repeat(MAX_FILE_BYTES + 1));
    assert_eq!(load(dir.path(), "huge").unwrap_err().code, "sdt-record");
}

#[test]
fn the_proxies_are_listed_sorted_and_a_name_that_is_none_is_left_out() {
    let dir = TempDir::new("sdt-proxy");
    assert!(proxies(dir.path()).is_empty());
    for name in ["zeta", "alpha", "mid.1"] {
        save(dir.path(), name, &record(None, None));
    }
    save(dir.path(), ".hidden", &record(None, None));
    assert_eq!(proxies(dir.path()), ["alpha", "mid.1", "zeta"]);
}

#[test]
fn the_site_id_is_made_once_and_kept_for_the_proxy() {
    let dir = TempDir::new("sdt-proxy");
    let first = site_id(dir.path(), "web", None, &mut SeqRng::counting(1, 16)).unwrap();
    assert_eq!(site_id(dir.path(), "web", None, &mut SeqRng::counting(2, 16)).unwrap(), first);
    assert_ne!(site_id(dir.path(), "other", None, &mut SeqRng::counting(3, 16)).unwrap(), first);
    assert_eq!(site_id(dir.path(), "bad name", None, &mut SeqRng::counting(1, 16)).unwrap_err().code, "sdt-name");
    let text = fs::read_to_string(dir.path().join("sites/web")).unwrap();
    assert_eq!(text, format!("{SITE_HEADER}\nid {}\n", hex(&first)));
    fs::write(dir.path().join("sites/web"), "azproxy-site-id 1\nid 12\n").unwrap();
    let error = site_id(dir.path(), "web", None, &mut SeqRng::counting(1, 16)).unwrap_err();
    assert_eq!(error.code, "sdt-site-file");
    assert!(error.detail.contains("32 hexadecimal digits"), "{}", error.detail);
    fs::write(dir.path().join("sites/web"), "something\n").unwrap();
    assert_eq!(site_id(dir.path(), "web", None, &mut SeqRng::counting(1, 16)).unwrap_err().code, "sdt-site-file");
}

#[test]
fn every_site_of_a_proxy_has_an_id_of_its_own_and_a_name_that_is_no_host_has_none() {
    let dir = TempDir::new("sdt-proxy");
    let plain = site_id(dir.path(), "web", None, &mut SeqRng::counting(1, 16)).unwrap();
    let a = site_id(dir.path(), "web", Some("a.test"), &mut SeqRng::counting(2, 16)).unwrap();
    let b = site_id(dir.path(), "web", Some("b.test"), &mut SeqRng::counting(3, 16)).unwrap();
    assert!(a != plain && b != plain && a != b);
    assert_eq!(site_id(dir.path(), "web", Some("a.test"), &mut SeqRng::counting(9, 16)).unwrap(), a, "made once");
    assert_ne!(site_id(dir.path(), "other", Some("a.test"), &mut SeqRng::counting(4, 16)).unwrap(), a, "the same host on another proxy is another site");
    for bad in ["../x", "A.test", "", "a b"] {
        assert_eq!(site_id(dir.path(), "web", Some(bad), &mut SeqRng::counting(1, 16)).unwrap_err().code, "sdt-site-name", "{bad:?}");
    }
    let long = format!("{}.test", "a".repeat(246));
    assert_eq!(site_id(dir.path(), "web", Some(&long), &mut SeqRng::counting(1, 16)).unwrap_err().code, "sdt-site-name", "a name that would not fit as a file name");
    // The name of the proxy alone is longer than both may be together.
    let refused = site_id(dir.path(), &"p".repeat(250), Some("a.test"), &mut SeqRng::counting(1, 16)).unwrap_err();
    assert!(refused.code == "sdt-site-name" && refused.detail.contains("not more than 0 characters"), "{refused:?}");
}

#[cfg(unix)]
#[test]
fn the_id_file_and_its_folder_are_for_the_owner_only_and_no_part_file_is_left() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("sdt-proxy");
    site_id(dir.path(), "web", None, &mut SeqRng::counting(1, 16)).unwrap();
    let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir.path().join("sites")), 0o700);
    assert_eq!(mode(dir.path().join("sites/web")), 0o600);
    let names: Vec<String> = fs::read_dir(dir.path().join("sites")).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(names, ["web"]);
}

#[test]
fn an_instance_is_a_short_plain_name_and_a_record_may_carry_it_last() {
    for good in ["a", "two", "web-2", "a1", &"x".repeat(INSTANCE_MAX)] {
        assert!(valid_instance(good), "{good}");
    }
    for bad in ["", "A", "1a", "-a", "a-", "a--b", "a_b", "a.b", "a b", "ü", "a/b", "../x", "a\nb", &"x".repeat(INSTANCE_MAX + 1)] {
        assert!(!valid_instance(bad), "{bad:?}");
    }
    let text = format!("{}instance two\n", record(None, Some(&"05".repeat(32))));
    assert_eq!(read_target("web", &text).unwrap().instance.as_deref(), Some("two"));
    assert_eq!(read_target("web", &record(None, None)).unwrap().instance, None);
    for bad in ["Two", "a b", "../x", "-x"] {
        let error = read_target("web", &format!("{}instance {bad}\n", record(None, None))).unwrap_err();
        assert!(error.detail.contains("bad instance"), "{bad}: {}", error.detail);
    }
}

#[test]
fn a_record_that_azproxy_writes_with_a_peer_port_and_a_mode_is_read() {
    let text = format!("{}instance two\npeer-port 8080\nmode user\n", record(None, None));
    assert_eq!(read_target("web", &text).unwrap().instance.as_deref(), Some("two"));
    assert!(read_target("web", &format!("{}peer-port 8080\n", record(None, None))).is_ok());
    assert!(read_target("web", &format!("{}mode user\n", record(None, None))).is_ok());
    for (line, what) in [("peer-port 80", "bad peer-port"), ("peer-port 0", "bad peer-port"), ("mode root", "bad mode"), ("mode system", "bad mode")] {
        let error = read_target("web", &format!("{}{line}\n", record(None, None))).unwrap_err();
        assert!(error.detail.contains(what), "{line}: {}", error.detail);
    }
}

#[test]
fn the_site_id_of_a_host_is_made_once_and_kept_whatever_proxy_serves_it() {
    let dir = TempDir::new("sdt-proxy");
    let first = host_site_id(dir.path(), "docs.example.org", &mut SeqRng::counting(1, 16)).unwrap();
    assert_eq!(host_site_id(dir.path(), "docs.example.org", &mut SeqRng::counting(9, 16)).unwrap(), first, "made once");
    assert_ne!(host_site_id(dir.path(), "blog.example.org", &mut SeqRng::counting(3, 16)).unwrap(), first);
    assert!(dir.path().join("sites").join("@docs.example.org").is_file());
    for bad in ["", "Docs.Example.org", "a b", "x/y"] {
        assert_eq!(host_site_id(dir.path(), bad, &mut SeqRng::counting(1, 16)).unwrap_err().code, "sdt-site-name", "{bad:?}");
    }
    assert_eq!(host_site_id(dir.path(), &format!("{}.org", "a".repeat(220)), &mut SeqRng::counting(1, 16)).unwrap_err().code, "sdt-site-name");
}

#[test]
fn a_host_that_a_proxy_or_a_network_holds_an_id_for_keeps_that_id() {
    let dir = TempDir::new("sdt-proxy");
    let held = site_id(dir.path(), "web", Some("docs.example.org"), &mut SeqRng::counting(5, 16)).unwrap();
    assert_eq!(host_site_id(dir.path(), "docs.example.org", &mut SeqRng::counting(1, 16)).unwrap(), held, "the id of the older file is adopted");
    assert!(dir.path().join("sites").join("@docs.example.org").is_file());
    let from_network = TempDir::new("sdt-proxy");
    let net = crate::network::network_site_id(from_network.path(), "main", "blog.example.org", &mut SeqRng::counting(6, 16)).unwrap();
    assert_eq!(host_site_id(from_network.path(), "blog.example.org", &mut SeqRng::counting(1, 16)).unwrap(), net);
}

#[test]
fn a_host_with_two_different_ids_is_refused_naming_the_files() {
    let dir = TempDir::new("sdt-proxy");
    site_id(dir.path(), "web", Some("docs.example.org"), &mut SeqRng::counting(5, 16)).unwrap();
    site_id(dir.path(), "web2", Some("docs.example.org"), &mut SeqRng::counting(7, 16)).unwrap();
    let error = host_site_id(dir.path(), "docs.example.org", &mut SeqRng::counting(1, 16)).unwrap_err();
    assert_eq!(error.code, "sdt-site-ambiguous");
    assert!(error.detail.contains("web@docs.example.org") && error.detail.contains("web2@docs.example.org"), "{error}");
    assert!(error.detail.contains("@docs.example.org, then package again"), "{error}");
    assert!(!dir.path().join("sites").join("@docs.example.org").exists());
    let same = site_id(dir.path(), "web3", Some("blog.example.org"), &mut SeqRng::counting(8, 16)).unwrap();
    std::fs::copy(dir.path().join("sites").join("web3@blog.example.org"), dir.path().join("sites").join("web4@blog.example.org")).unwrap();
    assert_eq!(host_site_id(dir.path(), "blog.example.org", &mut SeqRng::counting(1, 16)).unwrap(), same, "two files with one id are no conflict");
}

#[test]
fn the_kept_id_file_of_a_host_is_read_strictly() {
    let dir = TempDir::new("sdt-proxy");
    std::fs::create_dir_all(dir.path().join("sites")).unwrap();
    std::fs::write(dir.path().join("sites").join("@docs.example.org"), "azproxy-site-id 1\nid xyz\n").unwrap();
    assert_eq!(host_site_id(dir.path(), "docs.example.org", &mut SeqRng::counting(1, 16)).unwrap_err().code, "sdt-site-file");
}
