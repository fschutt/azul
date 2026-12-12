use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container, keyset, small_site, Keyset, SITE},
    place::{Place, Source},
};

struct Setup {
    dir: TempDir,
    store: Store,
    keys: Keyset,
    limits: Limits,
}

fn setup() -> Setup {
    let dir = TempDir::new("azproxy-push");
    let store = Store::new(dir.path().join("state"));
    store.ensure().unwrap();
    let keys = keyset();
    azdrive_cli::tools::perm::write_file(&store.bridge_key_file(), keys.bridge.to_text().as_bytes(), 0o600, true).unwrap();
    Setup { dir, store, keys, limits: Limits::default() }
}

impl Setup {
    fn file(&self, name: &str, version: u64, files: &[(&str, &[u8])]) -> std::path::PathBuf {
        let (bytes, _) = container(&self.keys, SITE, version, files);
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn accept(&self, file: &Path) -> Result<Accepted, Failure> {
        accept(&self.store, &self.limits, 500, file)
    }

    fn live(&self) -> Option<Site> {
        self.store.current().unwrap().map(|dir| Site::load(&dir).unwrap())
    }
}

#[test]
fn a_first_file_goes_live_and_the_status_says_it_was_pushed() {
    let setup = setup();
    let file = setup.file("one.sdt", 1, &small_site());
    assert_eq!(setup.accept(&file).unwrap(), Accepted::Live { version: 1, files: 4 });
    assert_eq!(setup.live().unwrap().version, 1);
    let status = Status::load(&setup.store).unwrap().unwrap();
    assert_eq!((status.state, status.version, status.checked), (State::Serving, 1, 500));
    assert!(status.note.contains("push"), "{}", status.note);
    assert!(file.is_file(), "the file that was given stays where it is");
}

#[test]
fn what_a_push_leaves_does_not_touch_what_the_follower_has_seen() {
    let setup = setup();
    Seen { size: 7, etag: Some("\"tag\"".to_string()), modified: None }.save(&setup.store).unwrap();
    setup.accept(&setup.file("one.sdt", 1, &small_site())).unwrap();
    assert_eq!(Seen::load(&setup.store).unwrap().etag.as_deref(), Some("\"tag\""));
}

#[test]
fn the_same_file_again_is_the_live_version_and_an_older_one_is_refused() {
    let setup = setup();
    let two = setup.file("two.sdt", 2, &small_site());
    setup.accept(&two).unwrap();
    assert_eq!(setup.accept(&two).unwrap(), Accepted::Same { version: 2 });
    let one = setup.file("one.sdt", 1, &small_site());
    let refused = setup.accept(&one).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "refused"));
    assert!(refused.message.contains("older") && refused.message.contains("refuse-older"), "{}", refused.message);
    assert_eq!(setup.live().unwrap().version, 2);
}

#[test]
fn an_older_file_is_taken_when_refuse_older_is_off() {
    let mut setup = setup();
    setup.limits.refuse_older = false;
    setup.accept(&setup.file("two.sdt", 2, &small_site())).unwrap();
    assert_eq!(setup.accept(&setup.file("one.sdt", 1, &small_site())).unwrap(), Accepted::Live { version: 1, files: 4 });
}

#[test]
fn the_publisher_of_the_place_file_is_the_only_one_a_push_accepts() {
    let setup = setup();
    let place = Place { source: Source::Folder("/srv/drive".into()), object: "a.sdt".to_string(), publisher: Some([7; 32]) };
    std::fs::write(setup.store.place_file(), place.to_text()).unwrap();
    let refused = setup.accept(&setup.file("one.sdt", 1, &small_site())).unwrap_err();
    assert!(refused.message.contains("sdt-reject-signer"), "{}", refused.message);
    assert!(setup.live().is_none());
}

#[test]
fn a_file_for_another_key_and_a_file_that_is_no_container_are_refused_with_a_sentence() {
    let setup = setup();
    let other = keyset();
    let (bytes, _) = container(&other, SITE, 1, &small_site());
    let foreign = setup.dir.path().join("foreign.sdt");
    std::fs::write(&foreign, bytes).unwrap();
    assert!(setup.accept(&foreign).unwrap_err().message.contains("sdt-key-no-slot"));
    let junk = setup.dir.path().join("junk.sdt");
    std::fs::write(&junk, b"this is not a container, and it is not small enough to be cut short by the head size alone: ".repeat(200)).unwrap();
    assert!(setup.accept(&junk).unwrap_err().message.contains("sdt-reject"));
    assert!(setup.live().is_none());
}

#[test]
fn a_file_that_is_not_there_and_a_proxy_without_its_key_are_failures_that_name_the_thing() {
    let setup = setup();
    let missing = setup.accept(&setup.dir.path().join("none.sdt")).unwrap_err();
    assert_eq!(missing.exit, 74);
    let bare = TempDir::new("azproxy-push-bare");
    let store = Store::new(bare.path().join("state"));
    let failure = accept(&store, &Limits::default(), 1, &setup.file("one.sdt", 1, &small_site())).unwrap_err();
    assert!(failure.message.contains("bridge.key"), "{}", failure.message);
}

#[test]
fn the_report_is_one_line() {
    let setup = setup();
    let mut out = Vec::new();
    accept_report(&setup.store, &setup.limits, 1, &setup.file("one.sdt", 3, &small_site()), &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "accepted: version 3 is live (4 files)\n");
}

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::rng::testing::SeqRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        home::{Home, ProxyRecord},
        push::remote_push::{accept_script, checked_size, push_remote, stage_script},
        scripted::{output, Scripted},
    };

    fn record() -> ProxyRecord {
        ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: [4; 32], version: "azproxy_0.1.0".to_string(), object: None, publisher: None }
    }

    fn pushed(answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>, file: &Path, cap: u64) -> (Result<(), Failure>, Scripted, String, String) {
        let dir = TempDir::new("azproxy-push-home");
        let home = Home::new(dir.path());
        home.save_record(&record()).unwrap();
        let ssh = Scripted::new(1).answering(answers);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let result = push_remote(&ssh, &home, "web", file, &["container-bytes=1000000".to_string()], cap, &mut SeqRng::new(&[0x11; 16]), &mut out, &mut err);
        (result, ssh, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    #[test]
    fn the_script_runs_accept_as_the_user_of_the_proxy_and_cleans_up() {
        let script = accept_script("/tmp/azlin-stage.azproxy-1", "/var/lib/azproxy", &["container-bytes=1000000".to_string()]);
        assert!(script.contains("AS='runuser -u azproxy --'") && script.contains("AS='sudo -n -u azproxy'"), "{script}");
        assert!(script.contains("accept \"$ROOT/incoming/push.sdt\" --root \"$ROOT\" --limit 'container-bytes=1000000'") || script.contains("--limit container-bytes=1000000"), "{script}");
        assert!(script.contains("trap '$SUDO rm -rf \"$STAGE\"' EXIT") && script.contains("rm -f \"$ROOT/incoming/push.sdt\""), "{script}");
        assert!(script.contains("AZ-ERROR=not-installed"));
        assert!(stage_script("/tmp/azlin-stage.azproxy-1").contains("mkdir -m 0700"));
    }

    #[test]
    fn a_file_the_proxy_took_is_reported_with_its_sentence() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        let (result, ssh, out, err) = pushed(vec![output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=0\nAZ-NOTE=accepted: version 1 is live (4 files)\nAZ-STATE=changed\n", "")], &file, 1 << 28);
        result.unwrap();
        assert_eq!(out, "web: accepted: version 1 is live (4 files)\nNext: azproxy status --proxy web\n");
        assert!(err.contains("[1/3]") && err.contains("[2/3]") && err.contains("[3/3]"), "{err}");
        let copies = ssh.copies();
        assert_eq!(copies.len(), 1);
        assert!(copies[0].1.starts_with("/tmp/azlin-stage.azproxy-") && copies[0].1.ends_with("/push.sdt"), "{copies:?}");
        assert_eq!(ssh.scripts().len(), 2);
    }

    #[test]
    fn a_refusal_and_another_failure_are_told_apart() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        let (refused, ..) = pushed(vec![output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=2\nAZ-NOTE=azproxy: the file is version 1 and version 2 is live: an older version is refused\nAZ-STATE=changed\n", "")], &file, 1 << 28);
        let refused = refused.unwrap_err();
        assert_eq!(refused.exit, 2);
        assert!(refused.message.contains("an older version is refused") && !refused.message.contains("azproxy: the file"), "{}", refused.message);
        let (failed, ..) = pushed(vec![output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=74\nAZ-NOTE=azproxy: the disk is full\nAZ-STATE=changed\n", "")], &file, 1 << 28);
        let failed = failed.unwrap_err();
        assert_eq!(failed.exit, 1);
        assert!(failed.message.contains("74") && failed.message.contains("the disk is full"), "{}", failed.message);
    }

    #[test]
    fn a_proxy_that_is_not_installed_stops_the_push() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        let (result, ..) = pushed(vec![output(0, "STAGE=ok\n", ""), output(40, "", "AZ-ERROR=not-installed\n")], &file, 1 << 28);
        assert_eq!(result.unwrap_err().code, "not-installed");
    }

    #[test]
    fn a_file_over_the_cap_a_link_and_a_folder_are_refused_before_anything_is_sent() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        assert!(checked_size(&file, 10).unwrap_err().message.contains("--limit container-bytes"));
        assert_eq!(checked_size(&setup.dir.path().join("none"), 10).unwrap_err().exit, 74);
        assert_eq!(checked_size(setup.dir.path(), 10).unwrap_err().code, "push-not-a-file");
        let (result, ssh, ..) = pushed(Vec::new(), &file, 10);
        assert_eq!(result.unwrap_err().code, "push-too-big");
        assert!(ssh.scripts().is_empty() && ssh.copies().is_empty(), "nothing was sent");
        #[cfg(unix)]
        {
            let link = setup.dir.path().join("link.sdt");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert_eq!(checked_size(&link, 1 << 20).unwrap_err().code, "push-not-a-file");
        }
    }
}
