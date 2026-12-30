use azul_storage::testing::TempDir;

use super::*;

const LINK: &str = r#"{"version":1,"drive":"team","endpoint":"https://s3.example.org","region":"eu","bucket":"b","path_style":true,"credentials":{"access_key_id":"AKID","secret_access_key":"SECRET-KEY","session_token":"TOKEN","expire":4102444800}}"#;

fn write(path: &Path, text: &str) {
    perm::write_file(path, text.as_bytes(), 0o600, true).unwrap();
}

fn place_file(dir: &TempDir, source: &str) -> PathBuf {
    let path = dir.path().join("place.txt");
    std::fs::write(&path, format!("azproxy-place 1\n{source}\nobject pages/site.sdt\nfollow latest\n")).unwrap();
    path
}

#[test]
fn a_folder_place_is_sent_as_it_is_and_a_publisher_can_be_added() {
    let dir = TempDir::new("azproxy-connect");
    let place = place_file(&dir, "folder /srv/drive");
    let bundle = prepare(&place, Path::new("/var/lib/azproxy/drive.json"), 100, Some([9; 32])).unwrap();
    assert!(bundle.drive_json.is_none());
    assert_eq!(bundle.place.publisher, Some([9; 32]));
    assert_eq!(bundle.place.source, Source::Folder("/srv/drive".into()));
    assert_eq!(summary(&bundle.place), format!("pages/site.sdt on a folder, publisher {}", hex(&[9; 32])));
}

#[test]
fn a_link_place_carries_its_credentials_inline_and_points_at_the_drive_file_of_the_server() {
    let dir = TempDir::new("azproxy-connect");
    let link = dir.path().join("drive.json");
    write(&link, LINK);
    let place = place_file(&dir, &format!("link {}", link.display()));
    let bundle = prepare(&place, Path::new("/var/lib/azproxy/drive.json"), 100, None).unwrap();
    assert_eq!(bundle.place.source, Source::Link("/var/lib/azproxy/drive.json".into()));
    let json: serde_json::Value = serde_json::from_str(bundle.drive_json.as_ref().unwrap()).unwrap();
    assert_eq!(json["endpoint"], "https://s3.example.org");
    assert_eq!(json["credentials"]["access_key_id"], "AKID");
    assert_eq!(json["credentials"]["session_token"], "TOKEN");
    assert_eq!(json["credentials"]["expire"], 4_102_444_800u64);
    assert!(azdrive_cli::link::DriveLink::parse(bundle.drive_json.as_ref().unwrap().as_bytes()).is_ok(), "the server can read what is sent");
    assert_eq!(bundle.drive.as_deref(), Some("bucket https://s3.example.org b"), "the bucket the link names is the drive of the record");
}

#[test]
fn a_credentials_file_is_read_here_and_sent_inline() {
    let dir = TempDir::new("azproxy-connect");
    let creds = dir.path().join("creds.json");
    write(&creds, r#"{"access_key_id":"FILEKEY","secret_access_key":"FILESECRET","expire":4102444800}"#);
    let link = dir.path().join("drive.json");
    write(&link, &format!(r#"{{"version":1,"endpoint":"https://s3.example.org","bucket":"b","credentials_file":"{}"}}"#, creds.display()));
    let json = link_json(&link, 100).unwrap();
    assert!(json.contains("FILEKEY") && !json.contains("credentials_file"), "{}", &*json);
}

#[test]
fn credentials_that_have_ended_and_a_link_that_is_open_to_others_are_refused_before_anything_is_sent() {
    let dir = TempDir::new("azproxy-connect");
    let link = dir.path().join("drive.json");
    write(&link, &LINK.replace("4102444800", "50"));
    assert_eq!(link_json(&link, 100).unwrap_err().code, "credentials-expired");
    assert_eq!(link_json(&dir.path().join("none.json"), 1).unwrap_err().exit, 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        write(&link, LINK);
        std::fs::set_permissions(&link, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(link_json(&link, 100).unwrap_err().code, "file-too-open");
    }
}

#[test]
fn connecting_on_this_computer_writes_the_files_and_forgets_the_old_looks() {
    let dir = TempDir::new("azproxy-connect");
    let store = Store::new(dir.path().join("state"));
    store.ensure().unwrap();
    std::fs::write(store.seen_file(), "old").unwrap();
    std::fs::write(store.status_file(), "old").unwrap();
    let link = dir.path().join("drive.json");
    write(&link, LINK);
    let place = place_file(&dir, &format!("link {}", link.display()));
    let bundle = prepare(&place, &store.drive_file(), 100, None).unwrap();
    connect_local(&store, &bundle).unwrap();
    assert_eq!(store.place().unwrap().source, Source::Link(store.drive_file()));
    assert!(std::fs::read_to_string(store.drive_file()).unwrap().contains("AKID"));
    assert!(!store.seen_file().exists() && !store.status_file().exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(store.drive_file()).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn the_drive_file_of_a_site_on_a_server_is_in_the_folder_of_the_site_and_needs_its_name() {
    assert_eq!(server_drive_file(&Instance::default(), Some("pages.test")).unwrap(), PathBuf::from("/var/lib/azproxy/now/sites/pages.test/drive.json"));
    assert_eq!(server_drive_file(&Instance::default(), None).unwrap_err().exit, 64);
    assert_eq!(server_drive_file(&Instance::default(), Some("../x")).unwrap_err().exit, 64);
    assert_eq!(server_drive_file(&Instance::default(), Some("Pages.test")).unwrap_err().exit, 64);
}

#[test]
fn a_publisher_is_64_hex_digits() {
    assert_eq!(parse_publisher(&"ab".repeat(32)).unwrap(), [0xab; 32]);
    assert_eq!(parse_publisher("abc").unwrap_err().exit, 64);
}

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::rng::testing::SeqRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        connect::remote_connect::{connect_remote, connect_script, HOME_IN_PLACE},
        home::{Home, ProxyRecord},
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn record() -> ProxyRecord {
        ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    fn folder_bundle(object: &str) -> Bundle {
        Bundle { place: Place { source: Source::Folder("/srv/drive".into()), object: object.to_string(), publisher: None }, drive_json: None, drive: None }
    }

    #[test]
    fn a_service_of_the_user_gets_its_home_written_into_the_place_and_one_of_the_system_does_not() {
        let user = Instance::default().in_mode(crate::unit::Mode::User);
        let script = connect_script(&folder_bundle("a.sdt"), Some("pages.test"), &user, &mut SeqRng::new(&[0xab; 64])).unwrap();
        assert!(script.contains(HOME_IN_PLACE) && script.contains("systemctl --user restart azproxy.service") && script.contains("BIN=$HOME/.local/bin/azproxy"), "{script}");
        assert!(script.find(HOME_IN_PLACE).unwrap() < script.find("az_put 0600 \"$ROOM/sites/$SITE/place.txt\"").unwrap(), "{script}");
        assert!(!connect_script(&folder_bundle("a.sdt"), Some("pages.test"), &Instance::default(), &mut SeqRng::new(&[0xab; 64])).unwrap().contains("place.home"));
        // The lines run: a home with the characters sed reads as its own is written as it is.
        let dir = azul_storage::testing::TempDir::new("home-in-place");
        std::fs::write(dir.path().join("place"), "azproxy-place 1\nlink $HOME/.local/share/azproxy/sites/a/drive.json\n").unwrap();
        let home = "/home/a&b|c\\d";
        let ran = std::process::Command::new("sh").arg("-c").arg(HOME_IN_PLACE).env("TMP", dir.path()).env("HOME", home).status().unwrap();
        assert!(ran.success());
        let text = std::fs::read_to_string(dir.path().join("place")).unwrap();
        assert_eq!(text, format!("azproxy-place 1\nlink {home}/.local/share/azproxy/sites/a/drive.json\n"));
    }

    #[test]
    fn the_script_carries_the_files_in_here_documents_and_never_in_an_argument() {
        let bundle = Bundle { drive_json: Some(Zeroizing::new("{\"x\":1}".to_string())), ..folder_bundle("a.sdt") };
        let script = connect_script(&bundle, Some("pages.test"), &Instance::default(), &mut SeqRng::new(&[0xab; 64])).unwrap();
        assert!(script.contains("<<'AZPROXY_END_ABABABABABABABAB'\nazproxy-place 1\nfolder /srv/drive\nobject a.sdt\nfollow latest\nAZPROXY_END_ABABABABABABABAB\n"), "{script}");
        assert!(script.contains("{\"x\":1}\n"));
        assert!(script.contains("az_put 0600 \"$ROOM/sites/$SITE/drive.json\" < \"$TMP/drive\""));
        assert!(script.contains("systemctl restart azproxy.service"));
        assert!(script.contains("AZ-ERROR=not-installed"));
        assert!(script.contains("SITE=pages.test\n") && script.contains("az_put 0600 \"$ROOM/sites/$SITE/place.txt\" < \"$TMP/place\""), "{script}");
        assert!(script.contains("status --root \"$ROOT\" --site \"$SITE\""), "{script}");
        assert!(!script.contains("$ROOT/place.txt") && !script.contains("$ROOT/drive.json"), "nothing is written outside the folder of the site: {script}");
    }

    #[test]
    fn without_a_name_the_script_finds_the_only_site_on_the_server_and_a_bad_name_is_no_script() {
        let script = connect_script(&folder_bundle("a.sdt"), None, &Instance::default(), &mut SeqRng::new(&[0xab; 64])).unwrap();
        assert!(script.contains("ls -1 \"$ROOM/sites\"") && script.contains("AZ-ERROR=site-needed"), "{script}");
        assert_eq!(connect_script(&folder_bundle("a.sdt"), Some("a b"), &Instance::default(), &mut SeqRng::new(&[0xab; 64])).unwrap_err().exit, 64);
        assert_eq!(connect_script(&folder_bundle("a.sdt"), Some("$(reboot)"), &Instance::default(), &mut SeqRng::new(&[0xab; 64])).unwrap_err().exit, 64);
    }

    #[test]
    fn a_marker_that_is_in_the_text_is_not_used() {
        let bundle = folder_bundle("AZPROXY_END_ABABABABABABABAB");
        let mut bytes = vec![0xab; 8];
        bytes.extend_from_slice(&[0xcd; 8]);
        let script = connect_script(&bundle, None, &Instance::default(), &mut SeqRng::new(&bytes)).unwrap();
        assert!(script.contains("<<'AZPROXY_END_CDCDCDCDCDCDCDCD'"), "{script}");
    }

    fn setup(answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>) -> (TempDir, Home, Scripted) {
        let dir = TempDir::new("azproxy-connect");
        let home = Home::new(dir.path());
        home.save_record(&record()).unwrap();
        let ssh = Scripted::new(1).answering(answers);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        (dir, home, ssh)
    }

    #[test]
    fn a_proxy_that_serves_after_the_first_look_is_connected_and_remembered() {
        let (_dir, home, ssh) = setup(vec![output(0, "AZ-STATUS=serving, version 1, looked 0 s ago\nAZ-NOTE=version 1 is live (2 files)\nAZ-STATE=changed\n", "")]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        connect_remote(&ssh, &home, "web", None, &folder_bundle("pages/site.sdt"), &mut azul_crypto::rng::OsRng, &mut out, &mut err).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("connected web to pages/site.sdt on a folder\n"), "{out}");
        assert!(out.contains("status: serving, version 1, looked 0 s ago (version 1 is live (2 files))"), "{out}");
        assert_eq!(out.lines().last(), Some("Next: open http://example.org:8080/"));
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("[1/3]") && err.contains("[2/3]") && err.contains("[3/3]"), "{err}");
        assert_eq!(home.record("web").unwrap().object.as_deref(), Some("pages/site.sdt"));
        assert_eq!(ssh.scripts().len(), 1);
    }

    #[test]
    fn the_record_keeps_the_drive_the_object_is_in_and_a_folder_of_the_server_is_not_a_folder_of_this_computer() {
        let (_dir, home, ssh) = setup(vec![output(0, "AZ-STATUS=serving, version 1, looked 0 s ago\nAZ-STATE=changed\n", "")]);
        connect_remote(&ssh, &home, "web", None, &folder_bundle("pages/site.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap();
        let record = home.record("web").unwrap();
        assert_eq!(record.drive.as_deref(), Some("folder example.org /srv/drive"));
        assert_ne!(record.drive, Some(azlin_sdt::proxy::folder_drive("localhost", "/srv/drive")));
        let (_dir, home, ssh) = setup(vec![output(0, "AZ-STATUS=serving, version 1, looked 0 s ago\nAZ-STATE=changed\n", "")]);
        let bundle = Bundle { drive: Some(String::from("bucket https://s3.example.org b")), ..folder_bundle("pages/site.sdt") };
        let bundle = Bundle { place: Place { source: Source::Link("/var/lib/azproxy/drive.json".into()), ..bundle.place }, ..bundle };
        connect_remote(&ssh, &home, "web", None, &bundle, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap();
        assert_eq!(home.record("web").unwrap().drive.as_deref(), Some("bucket https://s3.example.org b"));
    }

    #[test]
    fn the_site_is_in_the_words_and_the_next_line_names_it() {
        let (_dir, home, ssh) = setup(vec![output(0, "AZ-STATUS=serving, version 1, looked 0 s ago\nAZ-SITE=pages.test\nAZ-STATE=changed\n", "")]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        connect_remote(&ssh, &home, "web", Some("pages.test"), &folder_bundle("pages/site.sdt"), &mut azul_crypto::rng::OsRng, &mut out, &mut err).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("connected web to pages/site.sdt on a folder (site pages.test)\n"), "{out}");
        assert_eq!(out.lines().last(), Some("Next: open http://pages.test:8080/"));
        assert!(ssh.scripts()[0].contains("SITE=pages.test"), "{}", ssh.scripts()[0]);
        let (_dir, home, ssh) = setup(Vec::new());
        let error = connect_remote(&ssh, &home, "web", Some("Pages.Test"), &folder_bundle("a.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(error.exit, 64);
        assert!(ssh.scripts().is_empty(), "nothing was sent for a bad name");
        let (_dir, home, ssh) = setup(vec![output(44, "", "AZ-ERROR=site-needed\n")]);
        let error = connect_remote(&ssh, &home, "web", None, &folder_bundle("a.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(error.code, "site-needed");
    }

    #[test]
    fn a_refused_file_and_a_place_that_is_down_are_failures_with_the_reason() {
        let (_d1, home, ssh) = setup(vec![output(0, "AZ-STATUS=refused, version 0, looked 0 s ago\nAZ-NOTE=the signature of the footer is not valid (sdt-reject-signature)\nAZ-STATE=changed\n", "")]);
        let refused = connect_remote(&ssh, &home, "web", None, &folder_bundle("a.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(refused.exit, 2);
        assert!(refused.message.contains("sdt-reject-signature"), "{}", refused.message);
        assert_eq!(home.record("web").unwrap().object, None, "a refused connection is not remembered");
        let (_d2, home, ssh) = setup(vec![output(0, "AZ-STATUS=down, version 0, looked 0 s ago\nAZ-NOTE=the credential has expired\nAZ-STATE=changed\n", "")]);
        let down = connect_remote(&ssh, &home, "web", None, &folder_bundle("a.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(down.exit, 75);
    }

    #[test]
    fn a_proxy_that_is_not_installed_an_unknown_proxy_and_an_unpinned_host_stop_before_or_at_the_first_script() {
        let (_d, home, ssh) = setup(vec![output(40, "", "AZ-ERROR=not-installed\n")]);
        let error = connect_remote(&ssh, &home, "web", None, &folder_bundle("a.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(error.code, "not-installed");
        let unknown = connect_remote(&ssh, &home, "nope", None, &folder_bundle("a.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(unknown.code, "unknown-proxy");
        let dir = TempDir::new("azproxy-connect");
        let fresh = Home::new(dir.path());
        fresh.save_record(&record()).unwrap();
        let ssh = Scripted::new(1);
        let unpinned = connect_remote(&ssh, &fresh, "web", None, &folder_bundle("a.sdt"), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(unpinned.code, "host-key-unconfirmed");
        assert!(ssh.scripts().is_empty(), "nothing was sent to a server that was not confirmed");
    }
}

#[cfg(feature = "install")]
mod instance {
    use azul_crypto::rng::testing::SeqRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        connect::remote_connect::{connect_remote, connect_script},
        home::{Home, ProxyRecord},
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn two() -> Instance {
        Instance::new(Some("two")).unwrap()
    }

    fn bundle() -> Bundle {
        Bundle { place: Place { source: Source::Folder("/srv/drive".into()), object: "a.sdt".to_string(), publisher: None }, drive_json: None, drive: None }
    }

    #[test]
    fn the_script_of_an_instance_uses_its_own_folder_user_service_and_settings() {
        let script = connect_script(&bundle(), Some("pages.test"), &two(), &mut SeqRng::new(&[0xab; 64])).unwrap();
        for line in ["ROOT=/var/lib/azproxy-two\n", "AS='runuser -u azproxy-two --'", "az_put 0600 \"$ROOM/sites/$SITE/place.txt\" < \"$TMP/place\"", "systemctl restart azproxy-two.service", "status --config /etc/azproxy/azproxy-two.conf --root \"$ROOT\" --site \"$SITE\""] {
            assert!(script.contains(line), "{line:?}\n{script}");
        }
        for never in ["azproxy.service", "ROOT=/var/lib/azproxy\n", "-o azproxy -g", "azproxy.conf"] {
            assert!(!script.contains(never), "{never:?} is a name of the first proxy\n{script}");
        }
    }

    #[test]
    fn the_drive_file_of_an_instance_is_in_its_own_folder() {
        assert_eq!(server_drive_file(&two(), Some("pages.test")).unwrap(), PathBuf::from("/var/lib/azproxy-two/now/sites/pages.test/drive.json"));
    }

    #[test]
    fn connecting_an_instance_sends_its_names_and_keeps_its_name_in_the_record() {
        let dir = TempDir::new("azproxy-connect");
        let home = Home::new(dir.path());
        home.save_record(&ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8081, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: Some("two".to_string()), peer_port: None, mode: crate::unit::Mode::System }).unwrap();
        let ssh = Scripted::new(1).answering(vec![output(0, "AZ-STATUS=serving, version 1, looked 0 s ago\nAZ-STATE=changed\n", "")]);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        connect_remote(&ssh, &home, "web", Some("pages.test"), &bundle(), &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()).unwrap();
        let sent = &ssh.scripts()[0];
        assert!(sent.contains("ROOT=/var/lib/azproxy-two\n") && sent.contains("systemctl restart azproxy-two.service"), "{sent}");
        let record = home.record("web").unwrap();
        assert_eq!((record.instance.as_deref(), record.object.as_deref()), (Some("two"), Some("a.sdt")));
    }
}
