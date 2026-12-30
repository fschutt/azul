use azul_storage::testing::TempDir;

use super::*;
use crate::site::Site;
use crate::{
    fixtures::{container, container_ending, keyset, small_site, Keyset, SITE},
    plan::{Mode, Plan},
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

    /// A file built at `built_at` that is to be taken no later than `until`.
    fn file_ending(&self, name: &str, version: u64, built_at: u64, until: u64) -> std::path::PathBuf {
        let (bytes, _) = container_ending(&self.keys, &crate::fixtures::authored(""), SITE, version, &small_site(), built_at, Some(until));
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// Changes a byte of a file of the live version on the disk, so that the version no longer loads and its head still reads.
    fn damage_live(&self) {
        let dir = self.store.current().unwrap().unwrap();
        std::fs::write(dir.join("f").join("0"), b"damaged").unwrap();
        assert!(Site::load(&dir).is_err() && crate::site::Live::read(&dir).is_ok());
    }

    fn accept(&self, file: &Path) -> Result<Accepted, Failure> {
        self.accept_at(500, file)
    }

    /// The same, when the clock says `now`.
    fn accept_at(&self, now: u64, file: &Path) -> Result<Accepted, Failure> {
        accept(&self.store, &self.limits, now, file, crate::push::Put::AsSet)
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
fn a_file_that_another_key_signed_is_taken_when_no_key_is_pinned_and_a_file_that_is_no_zip_is_refused_with_a_sentence() {
    let setup = setup();
    let junk = setup.dir.path().join("junk.sdt");
    std::fs::write(&junk, b"this is not a .sdt file, and it is not small enough to be cut short by the head size alone: ".repeat(200)).unwrap();
    let refused = setup.accept(&junk).unwrap_err();
    assert!(refused.message.contains("sdt-zip"), "{}", refused.message);
    assert!(setup.live().is_none());
    // the first file pins the key that signed it: a file that another key signs is refused from then on
    let first = setup.file("one.sdt", 1, &small_site());
    setup.accept(&first).unwrap();
    let other = keyset();
    let (bytes, _) = container(&other, SITE, 2, &small_site());
    let foreign = setup.dir.path().join("foreign.sdt");
    std::fs::write(&foreign, bytes).unwrap();
    assert!(setup.accept(&foreign).unwrap_err().message.contains("sdt-reject-signer"));
    assert_eq!(setup.live().unwrap().version, 1);
}

#[test]
fn a_file_that_is_not_there_is_a_failure_that_names_it() {
    let setup = setup();
    let missing = setup.accept(&setup.dir.path().join("none.sdt")).unwrap_err();
    assert_eq!(missing.exit, 74);
    assert!(missing.message.contains("none.sdt"), "{}", missing.message);
}

#[test]
fn a_file_of_the_first_form_is_refused_with_the_command_that_converts_it() {
    let setup = setup();
    let path = setup.dir.path().join("old.sdt");
    let mut bytes = azlin_sdt::prelude::MAGIC.to_vec();
    bytes.extend_from_slice(&[0u8; 64]);
    std::fs::write(&path, bytes).unwrap();
    let failure = setup.accept(&path).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (2, "refused"));
    assert!(failure.message.contains("azproxy package OLD.sdt NEW.sdt --site HOST") && failure.message.contains("(sdt-old-form)"), "{}", failure.message);
}

#[test]
fn a_file_of_the_kind_wasix_is_refused_with_the_reason() {
    let setup = setup();
    let keys = &setup.keys;
    let run = "\n[run]\nruntime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407\" }\ncommand = [\"php\", \"-S\", \"127.0.0.1:${PORT}\"]\n";
    let text = crate::fixtures::authored(run).replace("kind = \"static\"", "kind = \"wasix\"");
    let (bytes, _) = crate::fixtures::container_with(keys, &text, SITE, 1, &small_site());
    let path = setup.dir.path().join("app.sdt");
    std::fs::write(&path, bytes).unwrap();
    let failure = setup.accept(&path).unwrap_err();
    assert_eq!(failure.exit, 2, "{}", failure.message);
    assert!(failure.message.contains("kind wasix needs the app runner, and this proxy has none") && failure.message.contains("azproxy install --runner"), "{}", failure.message);
}

/// The runner starts only programs that listen: the person hears it at `accept`, not from the log of an app that never came up.
#[test]
fn a_program_that_listens_on_no_port_is_refused_before_it_is_live() {
    let setup = setup();
    let run = "\n[run]\nruntime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407\" }\ncommand = [\"php\", \"job.php\"]\nserver = false\n";
    let text = crate::fixtures::authored(run).replace("kind = \"static\"", "kind = \"wasix\"");
    let (bytes, _) = crate::fixtures::container_with(&setup.keys, &text, SITE, 1, &small_site());
    let path = setup.dir.path().join("app.sdt");
    std::fs::write(&path, bytes).unwrap();
    std::fs::write(setup.store.root().join("azrun.sock"), b"").unwrap();
    let refused = accept(&setup.store.ensure_site(crate::fixtures::HOST).unwrap(), &setup.limits, 500, &path, crate::push::Put::AsSet).unwrap_err();
    assert_eq!(refused.exit, 2, "{}", refused.message);
    assert!(refused.message.contains("server = false") && refused.message.contains("sdt-run-no-port"), "{}", refused.message);
}

/// A file of the kind wasix for the site `HOST`, and the store of that site in the real layout (`state/sites/HOST`).
fn wasix_in_a_site(setup: &Setup) -> (std::path::PathBuf, Store) {
    let run = "\n[run]\nruntime = { tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407\" }\ncommand = [\"php\", \"-S\", \"127.0.0.1:${PORT}\"]\n";
    let text = crate::fixtures::authored(run).replace("kind = \"static\"", "kind = \"wasix\"");
    let (bytes, _) = crate::fixtures::container_with(&setup.keys, &text, SITE, 1, &small_site());
    let path = setup.dir.path().join("app.sdt");
    std::fs::write(&path, bytes).unwrap();
    (path, setup.store.ensure_site(crate::fixtures::HOST).unwrap())
}

#[test]
fn the_runner_of_a_site_is_looked_for_at_the_folder_of_the_proxy_and_not_at_the_folder_of_the_site() {
    let setup = setup();
    let (path, site) = wasix_in_a_site(&setup);
    let refused = accept(&site, &setup.limits, 500, &path, crate::push::Put::AsSet).unwrap_err();
    let wanted = setup.store.root().join("azrun.sock");
    assert!(refused.message.contains(&format!("there is no socket at {}", wanted.display())), "{}", refused.message);
    std::fs::write(&wanted, b"").unwrap();
    assert!(accept(&site, &setup.limits, 500, &path, crate::push::Put::AsSet).is_ok(), "the socket of the proxy is the runner of its sites");
}

#[test]
fn a_runner_that_this_user_cannot_reach_is_refused_with_the_group_to_join() {
    use std::os::unix::fs::PermissionsExt;
    let setup = setup();
    let (path, site) = wasix_in_a_site(&setup);
    // The socket is seen through a link into a folder that keeps this user out, as the folder of the runner keeps out a user that is not in
    // its group (mode 0750, group azrun).
    let closed = setup.dir.path().join("closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::write(closed.join("azrun.sock"), b"").unwrap();
    std::os::unix::fs::symlink(closed.join("azrun.sock"), setup.store.root().join("azrun.sock")).unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let result = accept(&site, &setup.limits, 500, &path, crate::push::Put::AsSet);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
    if result.is_ok() {
        // A user that no folder keeps out (root) reaches it.
        return;
    }
    let refused = result.unwrap_err();
    assert_eq!(refused.exit, 2, "{}", refused.message);
    assert!(refused.message.contains("the app runner is there") && refused.message.contains("cannot reach its socket") && refused.message.contains("group azrun"), "{}", refused.message);
}

#[test]
fn a_staged_accept_keeps_the_first_file_and_shows_it_to_nobody() {
    let setup = setup();
    let file = setup.file("one.sdt", 1, &small_site());
    let accepted = accept(&setup.store, &setup.limits, 500, &file, crate::push::Put::Staged).unwrap();
    assert_eq!(accepted, Accepted::Staged { version: 1, files: 4, holds: crate::app_database::Holds::Nothing });
    assert_eq!(crate::plan::Plan::load(&setup.store).unwrap().mode, crate::plan::Mode::Staged);
    assert!(setup.live().is_none(), "nothing is live until a deploy gives the version a share");
}

#[test]
fn the_report_is_one_line() {
    let setup = setup();
    let mut out = Vec::new();
    accept_report(&setup.store, &setup.limits, 1, &setup.file("one.sdt", 3, &small_site()), crate::push::Put::AsSet, &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "accepted: version 3 is in place (4 files); azproxy does not run for it here, and gives it to visitors when it starts\n");
    assert_eq!(describe_taken(&Accepted::Live { version: 3, files: 4 }, crate::serving::Taken::Answers), "accepted: version 3 is live (4 files)");
}

mod race {
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicBool, Ordering},
        thread,
        time::Duration,
    };

    use azdrive_cli::{
        link::DriveLink,
        transport::UreqTransport,
        upload::{Handle, Opener},
    };
    use azul_storage::Credentials;

    use super::*;
    use crate::{
        link::PublicLink,
        link_sim::{HttpSim, LinkSim},
        runner::Runner,
        server::Shared,
    };

    const ID: &str = "abcdefghijkl";

    struct NoOpener;

    impl Opener for NoOpener {
        fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &std::path::Path) -> Result<Box<dyn Handle>, String> {
            Err("link-bad:config".to_string())
        }
    }

    /// A push of each version while the follower of the link, in another thread, looks at the link over a real socket
    /// as fast as it can. Every version is on the link and pushed: the two take the same file at the same moment.
    #[test]
    fn a_loop_of_pushes_during_the_polls_of_a_link_leaves_the_live_version_whole_and_the_newest() {
        let setup = setup();
        let sim = LinkSim::new();
        let server = HttpSim::start(&sim);
        let link = PublicLink { origin: format!("http://{}", server.addr), id: ID.to_string() };
        std::fs::write(setup.store.place_file(), Place { source: Source::Url(link), object: String::new(), publisher: Some(setup.keys.owner.publisher()) }.to_text()).unwrap();
        let shared = Shared::new(None);
        let transport = UreqTransport::new();
        let runner = || Runner { store: &setup.store, limits: &setup.limits, opener: &NoOpener, transport: &transport, shared: &shared, keeper: None, memory: None };
        let rounds = 12u64;
        let stop = AtomicBool::new(false);
        let mut failed: Vec<String> = Vec::new();
        let passes = thread::scope(|scope| {
            let poller = scope.spawn(|| {
                let mut passes = Vec::new();
                let mut now = 1_000;
                while !stop.load(Ordering::SeqCst) {
                    now += 1;
                    let pass = runner().step(now);
                    passes.push((pass.status.state, pass.status.note));
                    thread::sleep(Duration::from_millis(1));
                }
                passes
            });
            for version in 1..=rounds {
                let page = format!("<h1>{version}</h1>");
                let (bytes, _) = container(&setup.keys, SITE, version, &[("index.html", page.as_bytes())]);
                let file: PathBuf = setup.dir.path().join(format!("push-{version}.sdt"));
                std::fs::write(&file, &bytes).unwrap();
                sim.put(ID, &bytes);
                if let Err(failure) = setup.accept(&file) {
                    failed.push(format!("push of version {version}: {}: {}", failure.code, failure.message));
                }
            }
            stop.store(true, Ordering::SeqCst);
            poller.join().unwrap()
        });
        assert!(failed.is_empty(), "{failed:?}");
        let down: Vec<&(State, String)> = passes.iter().filter(|(state, _)| *state == State::Down).collect();
        assert!(down.is_empty(), "a look could not do its work: {:?}", down.first());
        assert!(passes.len() > 3, "the follower looked {} times", passes.len());
        // Whoever was last, the newest version is the live one, and it is whole: every file is there and reads back.
        let _ = runner().step(9_999);
        let live = setup.live().expect("a version is live");
        assert_eq!(live.version, rounds);
        assert_eq!(shared.get().expect("the follower took it").version, rounds);
        let index = live.get("index.html").expect("the page has its index");
        assert_eq!(std::fs::read(live.dir().join("f").join(index.number.to_string())).unwrap(), format!("<h1>{rounds}</h1>").into_bytes());
        // Nothing half-made is left in the folder of the versions, and the newest versions are kept.
        let names = setup.store.versions();
        assert!(names.len() <= setup.limits.versions_kept && names.contains(&live.dir().file_name().unwrap().to_string_lossy().to_string()), "{names:?}");
        let partial: Vec<String> = std::fs::read_dir(setup.store.versions_dir()).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).filter(|name| name.ends_with(".partial")).collect();
        assert!(partial.is_empty(), "{partial:?}");
    }

    /// The same file taken by two threads at once: both end well, and the folder of the version is one whole folder.
    #[test]
    fn the_same_file_taken_twice_at_once_gives_one_whole_version() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        for _ in 0..8 {
            let results = thread::scope(|scope| {
                let (a, b) = (scope.spawn(|| setup.accept(&file)), scope.spawn(|| setup.accept(&file)));
                (a.join().unwrap(), b.join().unwrap())
            });
            assert!(results.0.is_ok() && results.1.is_ok(), "{results:?}");
            let live = setup.live().unwrap();
            assert_eq!((live.version, live.files().len()), (1, 4));
            for entry in live.files() {
                assert!(live.open(entry).is_ok());
            }
        }
    }

    /// A file that is older than the live one is refused when it comes second, whatever its thread saw before.
    #[test]
    fn an_older_file_that_comes_after_a_newer_one_is_refused_and_the_newer_stays() {
        let setup = setup();
        let old = setup.file("old.sdt", 1, &small_site());
        let new = setup.file("new.sdt", 2, &small_site());
        setup.accept(&new).unwrap();
        let refused = setup.accept(&old).unwrap_err();
        assert_eq!(refused.code, "refused");
        assert_eq!(setup.live().unwrap().version, 2);
    }
}

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::rng::testing::SeqRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        home::{Home, ProxyRecord},
        push::remote_push::{accept_script, checked_size, hosts_of, meta_in, push_remote, stage_script},
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn record() -> ProxyRecord {
        ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    fn pushed(answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>, file: &Path, cap: u64) -> (Result<(), Failure>, Scripted, String, String) {
        pushed_to(answers, None, file, cap)
    }

    fn pushed_to(answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>, site: Option<&str>, file: &Path, cap: u64) -> (Result<(), Failure>, Scripted, String, String) {
        let dir = TempDir::new("azproxy-push-home");
        let home = Home::new(dir.path());
        home.save_record(&record()).unwrap();
        let ssh = Scripted::new(1).answering(answers);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let result = push_remote(&ssh, &home, "web", site, file, &["container-bytes=1000000".to_string()], cap, crate::push::Put::AsSet, &mut SeqRng::new(&[0x11; 16]), &mut out, &mut err);
        (result, ssh, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    #[test]
    fn the_script_runs_accept_as_the_user_of_the_proxy_and_cleans_up() {
        let script = accept_script("/tmp/azlin-stage.azproxy-1", &Instance::default(), Some("pages.test"), &["container-bytes=1000000".to_string()], crate::push::Put::AsSet).unwrap();
        assert!(script.contains("AS='runuser -u azproxy --'") && script.contains("AS='sudo -n -u azproxy'"), "{script}");
        assert!(script.contains("SITE=pages.test\n"), "{script}");
        assert!(script.contains("accept \"$ROOM/sites/$SITE/incoming/push-1.sdt\" --root \"$ROOT\" --site \"$SITE\" --limit 'container-bytes=1000000'") || script.contains("--limit container-bytes=1000000"), "{script}");
        assert!(script.contains("trap '$SUDO rm -rf \"$STAGE\"' EXIT") && script.contains("az_rm \"$ROOM/sites/$SITE/incoming/push-1.sdt\""), "{script}");
        assert!(script.contains("AZ-ERROR=not-installed"));
        let only = accept_script("/tmp/azlin-stage.azproxy-1", &Instance::default(), None, &[], crate::push::Put::AsSet).unwrap();
        assert!(only.contains("AZ-ERROR=site-needed") && only.contains("ls -1 \"$ROOM/sites\""), "without a name it is the only folder of the proxy: {only}");
        assert_eq!(accept_script("/tmp/s", &Instance::default(), Some("../etc"), &[], crate::push::Put::AsSet).unwrap_err().exit, 64, "a name that is no host is no part of a script");
        assert!(stage_script("/tmp/azlin-stage.azproxy-1").contains("mkdir -m 0700"));
        assert!(!script.contains("--staged"), "{script}");
    }

    #[test]
    fn two_pushes_to_one_site_use_two_names_for_the_file_the_server_reads() {
        let first = accept_script("/tmp/azlin-stage.azproxy-1a2b", &Instance::default(), Some("pages.test"), &[], crate::push::Put::AsSet).unwrap();
        let second = accept_script("/tmp/azlin-stage.azproxy-9f8e", &Instance::default(), Some("pages.test"), &[], crate::push::Put::AsSet).unwrap();
        assert!(first.contains("incoming/push-1a2b.sdt") && !first.contains("push-9f8e"), "{first}");
        assert!(second.contains("incoming/push-9f8e.sdt") && !second.contains("push-1a2b"), "{second}");
    }

    #[test]
    fn a_first_file_that_is_to_be_kept_back_says_so_to_accept() {
        let script = accept_script("/tmp/azlin-stage.azproxy-1", &Instance::default(), Some("pages.test"), &[], crate::push::Put::Staged).unwrap();
        assert!(script.contains("--site \"$SITE\" --staged"), "{script}");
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

    #[test]
    fn the_hosts_of_a_file_are_read_under_the_limits_that_were_given() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        assert_eq!(hosts_of(&meta_in(&file, &[], 1 << 28).unwrap()), [crate::fixtures::HOST]);
        assert!(meta_in(&file, &["entries=1".to_string()], 1 << 28).is_err(), "a limit of the command counts here as it does on the server");
    }

    #[test]
    fn the_site_the_script_says_it_used_is_in_the_words_and_in_the_next_command() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        let (result, ssh, out, _) = pushed_to(vec![output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=0\nAZ-NOTE=accepted: version 1 is live (4 files)\nAZ-SITE=pages.test\nAZ-STATE=changed\n", "")], Some("pages.test"), &file, 1 << 28);
        result.unwrap();
        assert_eq!(out, "web (site pages.test): accepted: version 1 is live (4 files)\nNext: azproxy status --proxy web --site pages.test\n");
        assert!(ssh.scripts()[1].contains("SITE=pages.test"), "the name was put into the script");
        // The only site of a proxy is found on the server: its name comes back.
        let (result, _, out, _) = pushed(vec![output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=0\nAZ-NOTE=accepted\nAZ-SITE=only.test\nAZ-STATE=changed\n", "")], &file, 1 << 28);
        result.unwrap();
        assert!(out.contains("(site only.test)") && out.ends_with("--site only.test\n"), "{out}");
        // A word of the server that is no host name is not printed.
        let (result, _, out, _) = pushed(vec![output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=0\nAZ-NOTE=accepted\nAZ-SITE=x; rm -rf /\nAZ-STATE=changed\n", "")], &file, 1 << 28);
        result.unwrap();
        assert_eq!(out, "web: accepted\nNext: azproxy status --proxy web\n");
    }

    #[test]
    fn a_proxy_with_several_sites_and_none_named_and_a_name_that_is_no_host_stop_the_push() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        let (result, ..) = pushed(vec![output(0, "STAGE=ok\n", ""), output(44, "", "AZ-ERROR=site-needed\n")], &file, 1 << 28);
        let failure = result.unwrap_err();
        assert_eq!(failure.code, "site-needed");
        assert!(failure.message.contains("--site HOST"), "{}", failure.message);
        let (result, ssh, ..) = pushed_to(Vec::new(), Some("Not A Host"), &file, 1 << 28);
        assert_eq!(result.unwrap_err().exit, 64);
        assert!(ssh.scripts().is_empty() && ssh.copies().is_empty(), "nothing was sent for a bad name");
        let (result, ..) = pushed_to(vec![output(0, "STAGE=ok\n", ""), output(45, "", "AZ-ERROR=sites-full\n")], Some("new.test"), &file, 1 << 28);
        assert_eq!(result.unwrap_err().code, "sites-full");
    }
}

#[cfg(feature = "install")]
mod instance {
    use azul_crypto::rng::testing::SeqRng;
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        home::{Home, ProxyRecord},
        push::remote_push::{accept_script, push_remote},
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn two() -> Instance {
        Instance::new(Some("two")).unwrap()
    }

    #[test]
    fn the_script_of_an_instance_runs_accept_as_its_own_user_in_its_own_folder_with_its_own_settings() {
        let script = accept_script("/tmp/azlin-stage.azproxy-1", &two(), Some("pages.test"), &[], crate::push::Put::AsSet).unwrap();
        for line in ["AS='runuser -u azproxy-two --'", "AS='sudo -n -u azproxy-two'", "ROOT='/var/lib/azproxy-two'\n", "az_dir \"$ROOM/sites\"", "accept \"$ROOM/sites/$SITE/incoming/push-1.sdt\" --config /etc/azproxy/azproxy-two.conf --root \"$ROOT\" --site \"$SITE\""] {
            assert!(script.contains(line), "{line:?}\n{script}");
        }
        for never in ["u azproxy --", "u azproxy'", "ROOT='/var/lib/azproxy'\n", "azproxy.conf"] {
            assert!(!script.contains(never), "{never:?} is a name of the first proxy\n{script}");
        }
    }

    #[test]
    fn a_push_to_an_instance_reaches_the_server_with_its_names() {
        let setup = setup();
        let file = setup.file("one.sdt", 1, &small_site());
        let dir = TempDir::new("azproxy-push-home");
        let home = Home::new(dir.path());
        home.save_record(&ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8081, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: Some("two".to_string()), peer_port: None, mode: crate::unit::Mode::System }).unwrap();
        let ssh = Scripted::new(1).answering(vec![output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=0\nAZ-NOTE=accepted: version 1 is live (4 files)\nAZ-STATE=changed\n", "")]);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        push_remote(&ssh, &home, "web", Some("pages.test"), &file, &[], 1 << 28, crate::push::Put::AsSet, &mut SeqRng::new(&[0x11; 16]), &mut Vec::new(), &mut Vec::new()).unwrap();
        // It went to one site, whatever other hosts the file has.
        let known = |site: &str| crate::visitor::known::of(&home, site).unwrap();
        assert_eq!((known("pages.test"), known(crate::fixtures::HOST)), (Some(crate::visitor::known::Known::Out), None));
        let sent = &ssh.scripts()[1];
        assert!(sent.contains("ROOT='/var/lib/azproxy-two'\n") && sent.contains("runuser -u azproxy-two --") && sent.contains("--config /etc/azproxy/azproxy-two.conf"), "{sent}");
    }
}

#[test]
fn a_file_whose_signed_end_has_passed_is_refused_and_one_with_a_later_end_is_taken() {
    let setup = setup();
    let over = setup.file_ending("over.sdt", 1, 1_000, 2_000);
    let refused = setup.accept_at(2_500, &over).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "refused"));
    assert!(refused.message.contains("sdt-expired") && refused.message.contains("valid until"), "{}", refused.message);
    assert!(setup.live().is_none() && setup.store.floor().unwrap() == 0);
    let later = setup.file_ending("later.sdt", 1, 1_000, 4_000_000_000);
    assert_eq!(setup.accept_at(2_500, &later).unwrap(), Accepted::Live { version: 1, files: 4 });
    // The end is signed into each file: a second file with an end that has passed is refused the same way.
    let again = setup.file_ending("again.sdt", 2, 1_000, 3_000);
    assert!(setup.accept_at(3_500, &again).unwrap_err().message.contains("sdt-expired"));
    assert_eq!(setup.live().unwrap().version, 1, "the live version keeps answering");
}

#[test]
fn the_same_file_is_the_live_version_still_when_its_end_has_passed_while_it_was_live() {
    let setup = setup();
    let until = 10_000;
    let file = setup.file_ending("short.sdt", 1, 1_000, until);
    assert_eq!(setup.accept_at(until - 1_000, &file).unwrap(), Accepted::Live { version: 1, files: 4 });
    assert_eq!(setup.accept_at(until + 500, &file).unwrap(), Accepted::Same { version: 1 }, "a look at the same file after its end leaves the live version as it is");
    let next = setup.file_ending("next.sdt", 2, 1_000, until);
    assert!(setup.accept_at(until + 500, &next).unwrap_err().message.contains("sdt-expired"), "another file with that end is refused");
    assert_eq!(setup.live().unwrap().version, 1);
}

#[test]
fn a_live_version_with_a_damaged_file_is_repaired_by_the_same_file_and_does_not_block_a_newer_one() {
    let setup = setup();
    let one = setup.file("one.sdt", 1, &small_site());
    setup.accept(&one).unwrap();
    setup.damage_live();
    assert_eq!(setup.accept(&one).unwrap(), Accepted::Live { version: 1, files: 4 }, "the same file is taken again, not called the live version");
    assert_eq!(setup.live().unwrap().version, 1, "the folder loads again");
    setup.damage_live();
    let two = setup.file("two.sdt", 2, &small_site());
    assert_eq!(setup.accept(&two).unwrap(), Accepted::Live { version: 2, files: 4 }, "a newer file is not stopped by the damaged one");
    assert_eq!(setup.live().unwrap().version, 2);
}

#[test]
fn a_live_version_whose_head_cannot_be_read_is_compared_with_the_floor() {
    let setup = setup();
    setup.accept(&setup.file("two.sdt", 2, &small_site())).unwrap();
    assert_eq!(setup.store.floor().unwrap(), 2, "a version that went live is the floor");
    let dir = setup.store.current().unwrap().unwrap();
    std::fs::write(dir.join(crate::site::META_FILE), b"not a head").unwrap();
    let older = setup.accept(&setup.file("one.sdt", 1, &small_site())).unwrap_err();
    assert!(older.message.contains("made version 2 live before") && older.message.contains("refuse-older"), "{}", older.message);
    assert_eq!(setup.accept(&setup.file("two-again.sdt", 2, &small_site())).unwrap(), Accepted::Live { version: 2, files: 4 }, "the version of the floor is taken: it repairs");
    assert_eq!(setup.live().unwrap().version, 2);
    std::fs::remove_file(setup.store.current_file()).unwrap();
    assert!(setup.accept(&setup.file("one-again.sdt", 1, &small_site())).unwrap_err().message.contains("made version 2 live before"), "no live version at all: the floor holds as well");
    let mut open = setup;
    open.limits.refuse_older = false;
    assert_eq!(open.accept(&open.file("one-last.sdt", 1, &small_site())).unwrap(), Accepted::Live { version: 1, files: 4 });
}

#[test]
fn a_push_that_is_refused_leaves_the_mode_of_the_site_as_it_was_and_one_that_is_taken_with_staged_sets_it() {
    let setup = setup();
    setup.accept(&setup.file("two.sdt", 2, &small_site())).unwrap();
    let refused = accept(&setup.store, &setup.limits, 500, &setup.file("one.sdt", 1, &small_site()), crate::push::Put::Staged).unwrap_err();
    assert_eq!(refused.exit, 2);
    assert_eq!(Plan::load(&setup.store).unwrap().mode, Mode::Auto, "a refused file does not stage the site");
    let staged = accept(&setup.store, &setup.limits, 500, &setup.file("three.sdt", 3, &small_site()), crate::push::Put::Staged).unwrap();
    assert_eq!(staged, Accepted::Staged { version: 3, files: 4, holds: crate::app_database::Holds::Nothing });
    assert_eq!(Plan::load(&setup.store).unwrap().mode, Mode::Staged);
    assert_eq!(setup.live().unwrap().version, 2, "nobody sees the staged version");
    assert_eq!(setup.store.floor().unwrap(), 2, "a version that is staged is not live: the floor stays");
}

#[test]
fn a_wasix_file_on_a_proxy_without_the_runner_has_a_code_of_its_own() {
    assert_eq!(refusal_code("kind wasix needs the app runner, and this proxy has none (there is no socket at /run/azrun/azrun.sock): put it on the server with azproxy install --runner (sdt-kind-wasix)"), NO_RUNNER);
    assert_eq!(refusal_code("the file is too big (sdt-reject-files)"), "refused");
}

#[test]
fn a_file_of_another_publisher_names_the_command_that_frees_the_site() {
    let note = "the file is signed by the publisher 8c04 and this site is pinned to 1525 (sdt-reject-signer)";
    let words = refused_words(note, "vps1", Some("static.example.org"));
    assert!(words.starts_with("the proxy refused the file: the file is signed by the publisher 8c04"), "{words}");
    assert!(words.contains("azproxy site remove static.example.org --proxy vps1 --yes") && words.ends_with("then deploy again"), "{words}");
    assert_eq!(refused_words("the file is too big (sdt-reject-files)", "vps1", None), "the proxy refused the file: the file is too big (sdt-reject-files)");
}
