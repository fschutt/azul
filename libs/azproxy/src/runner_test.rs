use std::{path::PathBuf, sync::Arc};

use azdrive_cli::{link::DriveLink, upload::Handle};
use azlin_sdt::BridgeKey;
use azul_storage::{testing::TempDir, Credentials, Drive, LocalDrive};

use super::*;
use crate::{
    fixtures::{container, keyset, put, small_site, SITE},
    link_sim::LinkSim,
    place::{Place, Source},
    site::Site,
};

struct NoOpener;

impl Opener for NoOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &std::path::Path) -> Result<Box<dyn Handle>, String> {
        Err("link-bad:config".to_string())
    }
}

struct Setup {
    dir: TempDir,
    store: Store,
    limits: Limits,
    shared: Shared,
    key: BridgeKey,
    sim: Arc<LinkSim>,
}

fn setup() -> Setup {
    let dir = TempDir::new("azproxy-runner");
    let store = Store::new(dir.path().join("state"));
    store.ensure().unwrap();
    Setup { dir, store, limits: Limits::default(), shared: Shared::new(None), key: keyset().bridge, sim: LinkSim::new() }
}

impl Setup {
    fn runner(&self) -> Runner<'_> {
        Runner { store: &self.store, limits: &self.limits, opener: &NoOpener, transport: &*self.sim, shared: &self.shared, keeper: None }
    }

    fn drive_root(&self) -> PathBuf {
        self.dir.path().join("drive")
    }

    fn connect(&self) {
        std::fs::create_dir_all(self.drive_root()).unwrap();
        let place = Place { source: Source::Folder(self.drive_root()), object: "site.sdt".to_string(), publisher: None };
        std::fs::write(self.store.place_file(), place.to_text()).unwrap();
    }

    fn write_key(&self) {
        azdrive_cli::tools::perm::write_file(&self.store.bridge_key_file(), self.key.to_text().as_bytes(), 0o600, true).unwrap();
    }
}

#[test]
fn a_proxy_that_is_not_connected_waits_and_says_what_to_run() {
    let setup = setup();
    let pass = setup.runner().step(10);
    assert_eq!(pass.status.state, State::Waiting);
    assert!(pass.status.note.contains("azproxy connect"), "{}", pass.status.note);
    assert_eq!(Status::load(&setup.store).unwrap().unwrap().checked, 10);
}

#[test]
fn a_proxy_without_its_key_or_with_a_drive_that_cannot_be_opened_is_down() {
    let setup = setup();
    setup.connect();
    let pass = setup.runner().step(1);
    assert_eq!(pass.status.state, State::Down);
    assert!(pass.status.note.contains("bridge.key"), "{}", pass.status.note);
    setup.write_key();
    std::fs::remove_dir_all(setup.drive_root()).unwrap();
    assert!(setup.runner().step(2).status.note.contains("is not there"));
}

#[test]
fn a_connected_proxy_goes_live_hands_the_site_to_the_listener_and_follows_the_next_version() {
    let setup = setup();
    setup.connect();
    setup.write_key();
    let keys = crate::fixtures::Keyset { owner: azlin_sdt::OwnerKeys::generate(azlin_sdt::Suite::DEFAULT, &mut azul_crypto::rng::OsRng).unwrap(), bridge: BridgeKey::from_text(&setup.key.to_text()).unwrap() };
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    put(&setup.drive_root(), "site.sdt", &bytes, 1_700_000_010);
    assert!(setup.shared.get().is_none());
    let pass = setup.runner().step(1);
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{}", pass.status.note);
    assert_eq!(setup.shared.get().unwrap().version, 1);
    let (bytes, _) = container(&keys, SITE, 2, &[("index.html", b"two")]);
    put(&setup.drive_root(), "site.sdt", &bytes, 1_700_000_020);
    let _ = setup.runner().step(2);
    let live: std::sync::Arc<Site> = setup.shared.get().unwrap();
    assert_eq!((live.version, live.files().len()), (2, 1));
    let drive = LocalDrive::without_manifest(setup.drive_root());
    assert!(drive.head("site.sdt").is_ok());
}

#[test]
fn run_looks_until_it_is_stopped_and_logs_a_change_once() {
    let mut setup = setup();
    setup.limits.poll_seconds = 5;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let timer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(600));
        flag.store(true, Ordering::SeqCst);
    });
    let clock: Clock = Arc::new(|| 1);
    let mut lines: Vec<String> = Vec::new();
    setup.runner().run(&clock, &stop, &mut |line| lines.push(line.to_string()));
    timer.join().unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("waiting: version 0: "), "{lines:?}");
}

fn keys_of(setup: &Setup) -> crate::fixtures::Keyset {
    crate::fixtures::Keyset { owner: azlin_sdt::OwnerKeys::generate(azlin_sdt::Suite::DEFAULT, &mut azul_crypto::rng::OsRng).unwrap(), bridge: BridgeKey::from_text(&setup.key.to_text()).unwrap() }
}

fn follow_link(setup: &Setup, keys: &crate::fixtures::Keyset) {
    let link = crate::link::PublicLink { origin: "https://sim.test".to_string(), id: "abcdefghijkl".to_string() };
    let place = Place { source: Source::Url(link), object: String::new(), publisher: Some(keys.owner.publisher()) };
    std::fs::write(setup.store.place_file(), place.to_text()).unwrap();
}

#[test]
fn a_proxy_that_follows_a_link_goes_live_and_asks_with_the_tag_the_next_time() {
    let setup = setup();
    setup.write_key();
    let keys = keys_of(&setup);
    follow_link(&setup, &keys);
    let pass = setup.runner().step(1);
    assert_eq!(pass.status.state, State::Waiting, "{:?}", pass.status);
    assert!(pass.status.note.contains("404"), "{}", pass.status.note);
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    setup.sim.put("abcdefghijkl", &bytes);
    let pass = setup.runner().step(2);
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{:?}", pass.status);
    assert_eq!(setup.shared.get().unwrap().version, 1);
    let _ = setup.runner().step(3);
    assert_eq!(setup.sim.seen().last().unwrap().status, 304);
}

#[test]
fn the_wait_after_a_failed_look_doubles_up_to_backoff_seconds_and_a_good_look_starts_over() {
    let mut setup = setup();
    setup.limits.poll_seconds = 60;
    setup.limits.backoff_seconds = 900;
    let waits: Vec<u64> = [0, 1, 2, 3, 4, 5, 6, 40, u32::MAX].iter().map(|failures| setup.runner().wait_seconds(*failures)).collect();
    assert_eq!(waits, [60, 60, 120, 240, 480, 900, 900, 900, 900]);
    setup.limits.backoff_seconds = 10;
    assert_eq!(setup.runner().wait_seconds(3), 60, "a backoff under the poll interval never makes the wait shorter than it");
}

#[test]
fn a_file_that_was_pushed_goes_live_without_a_place_and_the_next_one_replaces_it() {
    let setup = setup();
    setup.write_key();
    let keys = keys_of(&setup);
    let write = |name: &str, version: u64| {
        let (bytes, _) = container(&keys, SITE, version, &small_site());
        let path = setup.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    crate::push::accept(&setup.store, &setup.limits, 1, &write("one.sdt", 1)).unwrap();
    let pass = setup.runner().step(2);
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{:?}", pass.status);
    assert!(pass.status.note.contains("pushed"), "{}", pass.status.note);
    assert_eq!(setup.shared.get().unwrap().version, 1);
    crate::push::accept(&setup.store, &setup.limits, 3, &write("two.sdt", 2)).unwrap();
    let _ = setup.runner().step(4);
    assert_eq!(setup.shared.get().unwrap().version, 2);
}

#[test]
fn run_takes_a_pushed_file_within_seconds_even_with_a_long_poll_interval() {
    let mut setup = setup();
    setup.limits.poll_seconds = 3600;
    setup.write_key();
    let keys = keys_of(&setup);
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = setup.dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let clock: Clock = Arc::new(|| 1);
    thread::scope(|scope| {
        scope.spawn(|| setup.runner().run(&clock, &stop, &mut |_| {}));
        thread::sleep(Duration::from_millis(300));
        crate::push::accept(&setup.store, &setup.limits, 1, &file).unwrap();
        for _ in 0..60 {
            if setup.shared.get().is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        stop.store(true, Ordering::SeqCst);
    });
    assert_eq!(setup.shared.get().expect("the pushed version went live").version, 1);
}
