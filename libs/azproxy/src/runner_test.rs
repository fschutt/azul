use std::{path::PathBuf, sync::Arc};

use azdrive_cli::{link::DriveLink, upload::Handle};
use azul_storage::{testing::TempDir, Credentials, Drive, LocalDrive};

use super::*;
use crate::{
    fixtures::{authored, container, container_ending, keyset, put, small_site, SITE},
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
    sim: Arc<LinkSim>,
}

fn setup() -> Setup {
    let dir = TempDir::new("azproxy-runner");
    let store = Store::new(dir.path().join("state"));
    store.ensure().unwrap();
    Setup { dir, store, limits: Limits::default(), shared: Shared::new(None), sim: LinkSim::new() }
}

impl Setup {
    fn runner(&self) -> Runner<'_> {
        Runner { store: &self.store, limits: &self.limits, opener: &NoOpener, transport: &*self.sim, shared: &self.shared, keeper: None, memory: None }
    }

    fn drive_root(&self) -> PathBuf {
        self.dir.path().join("drive")
    }

    fn connect(&self) {
        std::fs::create_dir_all(self.drive_root()).unwrap();
        let place = Place { source: Source::Folder(self.drive_root()), object: "site.sdt".to_string(), publisher: None };
        std::fs::write(self.store.place_file(), place.to_text()).unwrap();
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
fn a_drive_that_cannot_be_opened_is_down() {
    let setup = setup();
    setup.connect();
    std::fs::remove_dir_all(setup.drive_root()).unwrap();
    let pass = setup.runner().step(2);
    assert_eq!(pass.status.state, State::Down);
    assert!(pass.status.note.contains("is not there"), "{}", pass.status.note);
}

#[test]
fn a_connected_proxy_goes_live_hands_the_site_to_the_listener_and_follows_the_next_version() {
    let setup = setup();
    setup.connect();
    let keys = keyset();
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

fn follow_link(setup: &Setup, keys: &crate::fixtures::Keyset) {
    let link = crate::link::PublicLink { origin: "https://sim.test".to_string(), id: "abcdefghijkl".to_string() };
    let place = Place { source: Source::Url(link), object: String::new(), publisher: Some(keys.owner.publisher()) };
    std::fs::write(setup.store.place_file(), place.to_text()).unwrap();
}

#[test]
fn a_proxy_that_follows_a_link_goes_live_and_asks_with_the_tag_the_next_time() {
    let setup = setup();
    let keys = keyset();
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
    let keys = keyset();
    let write = |name: &str, version: u64| {
        let (bytes, _) = container(&keys, SITE, version, &small_site());
        let path = setup.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    crate::push::accept(&setup.store, &setup.limits, 1, &write("one.sdt", 1), crate::push::Put::AsSet).unwrap();
    let pass = setup.runner().step(2);
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{:?}", pass.status);
    assert!(pass.status.note.contains("pushed"), "{}", pass.status.note);
    assert_eq!(setup.shared.get().unwrap().version, 1);
    crate::push::accept(&setup.store, &setup.limits, 3, &write("two.sdt", 2), crate::push::Put::AsSet).unwrap();
    let _ = setup.runner().step(4);
    assert_eq!(setup.shared.get().unwrap().version, 2);
}

/// A version whose pages are being made is named by the plan or by `state/current`. When neither names it any more, the site does not wait for
/// it: it looks at its place again.
#[test]
fn a_version_that_is_held_back_and_that_nobody_names_any_more_is_let_go() {
    use crate::plan::{Mode, Plan, Rollout};
    let setup = setup();
    let keys = keyset();
    let push = |version: u64| {
        let (bytes, written) = container(&keys, SITE, version, &small_site());
        let path = setup.dir.path().join(format!("{version}.sdt"));
        std::fs::write(&path, bytes).unwrap();
        crate::push::accept(&setup.store, &setup.limits, version, &path, crate::push::Put::AsSet).unwrap();
        written.root
    };
    let one = push(1);
    let _ = setup.runner().step(2);
    let staged = |rollout: Option<Rollout>| Plan { mode: Mode::Staged, rollout, grants: Vec::new() }.save(&setup.store).unwrap();
    staged(None);
    let two = push(2);
    // An app could run here, and the new version has pages to make.
    let socket = crate::runner_says::socket_for(setup.store.proxy_root());
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    std::fs::write(&socket, b"").unwrap();
    let site = Arc::new(Site::load(&setup.store.version_dir(&two).unwrap()).unwrap());
    setup.shared.kept.open(&site);
    setup.shared.kept.set_rules(&two, crate::kept::rules::Rules::rows(&[], crate::kept::rules::Again::Every(100), &["/a"], 0));
    let live = || setup.shared.get().unwrap().version;
    let held = || setup.shared.kept.next().map(|(next, _)| next.version);
    staged(Some(Rollout { new: two, old: Some(one), percent: 100, issued: 5 }));
    let pass = setup.runner().step(4);
    assert_eq!((live(), held()), (1, Some(2)), "{}", pass.status.note);
    assert!(pass.status.note.contains("made ready"), "{}", pass.status.note);
    // The rollout is taken out of the plan by hand, and `state/current` still names the first one.
    Plan::default().save(&setup.store).unwrap();
    let pass = setup.runner().step(5);
    assert_eq!((live(), held()), (1, None));
    assert!(!pass.status.note.contains("made ready"), "{}", pass.status.note);
}

#[test]
fn run_takes_a_pushed_file_within_seconds_even_with_a_long_poll_interval() {
    let mut setup = setup();
    setup.limits.poll_seconds = 3600;
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = setup.dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let clock: Clock = Arc::new(|| 1);
    thread::scope(|scope| {
        scope.spawn(|| setup.runner().run(&clock, &stop, &mut |_| {}));
        thread::sleep(Duration::from_millis(300));
        crate::push::accept(&setup.store, &setup.limits, 1, &file, crate::push::Put::AsSet).unwrap();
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

/// `azproxy site remove` moves the folder away while the loop of the site runs. The loop sees at once that the live version is gone: it must not
/// look then, because the status it writes would make the folder again, and the site would stay on the server with nothing in it.
#[test]
fn a_folder_that_is_moved_away_while_the_site_runs_is_not_made_again() {
    let setup = setup();
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = setup.dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&setup.store, &setup.limits, 1, &file, crate::push::Put::AsSet).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let clock: Clock = Arc::new(|| 1);
    let away = setup.dir.path().join("moved-away");
    let mut back = false;
    thread::scope(|scope| {
        scope.spawn(|| setup.runner().run(&clock, &stop, &mut |_| {}));
        for _ in 0..60 {
            if setup.store.status_file().is_file() {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        thread::sleep(Duration::from_millis(300));
        std::fs::rename(setup.store.root(), &away).unwrap();
        for _ in 0..10 {
            thread::sleep(Duration::from_millis(100));
            back |= setup.store.root().exists();
        }
        stop.store(true, Ordering::SeqCst);
    });
    assert!(away.join("state").is_dir(), "the site ran before");
    assert!(!back, "the loop made the folder of the site again");
}

#[test]
fn a_live_version_whose_signed_end_has_passed_is_shown_as_expired_though_the_look_finds_nothing_new() {
    let setup = setup();
    let keys = keyset();
    let (bytes, _) = container_ending(&keys, &authored(""), SITE, 1, &small_site(), 1_000, Some(4_000_000_000));
    let file = setup.dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&setup.store, &setup.limits, 1, &file, crate::push::Put::AsSet).unwrap();
    let before = setup.runner().step(3_999_999_000);
    assert_eq!((before.status.state, before.status.version), (State::Serving, 1), "{:?}", before.status);
    assert_eq!(setup.shared.get().unwrap().until(), Some(4_000_000_000));
    // The place has no newer file (a link server that keeps saying 304 looks like this); the end of the signed file is what tells.
    let after = setup.runner().step(4_000_000_100);
    assert_eq!((after.status.state, after.status.version), (State::Expired, 1), "{:?}", after.status);
    for word in ["version 1 is live", "signed end passed", "1 min ago", "azproxy deploy", "the last look:"] {
        assert!(after.status.note.contains(word), "{word}: {}", after.status.note);
    }
    assert_eq!(setup.shared.get().unwrap().version, 1, "the version keeps answering: the proxy has no other");
    assert_eq!(Status::load(&setup.store).unwrap().unwrap().state, State::Expired, "the status file says it as well");
    let exactly = setup.runner().step(4_000_000_000);
    assert_eq!(exactly.status.state, State::Expired, "the end second itself is over");
}

#[test]
fn a_version_with_no_signed_end_is_never_shown_as_expired() {
    let setup = setup();
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = setup.dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&setup.store, &setup.limits, 1, &file, crate::push::Put::AsSet).unwrap();
    let pass = setup.runner().step(9_000_000_000);
    assert_eq!(pass.status.state, State::Serving, "{:?}", pass.status);
    assert_eq!(setup.shared.get().unwrap().until(), None);
}

#[test]
fn the_sentence_for_an_expired_version_names_the_end_and_how_long_ago() {
    let note = expired_note(4, 1_000_000, 1_000_000 + 3 * 86_400, "the place has no new file");
    assert!(note.starts_with("version 4 is live and its signed end passed 3 d ago ("), "{note}");
    assert!(note.contains("1970") && note.ends_with("the last look: the place has no new file"), "{note}");
}

#[test]
fn the_look_waits_80_to_120_percent_of_the_poll_time_and_not_the_same_for_every_proxy() {
    let setup = setup();
    let waits: Vec<u64> = (0..200).map(|round| setup.limits.wait_spread(0, round)).collect();
    assert!(waits.iter().all(|wait| (48..=72).contains(wait)), "{waits:?}");
    assert!(waits.iter().min() < waits.iter().max(), "the waits differ");
    let by_proxy: std::collections::HashSet<u64> = (0..20).map(|n| setup.limits.wait_spread(0, crate::limits::seed_of(&setup.dir.path().join(format!("proxy-{n}")), 0))).collect();
    assert!(by_proxy.len() > 3, "proxies that started together do not look in step: {by_proxy:?}");
}

/// A site of a proxy with one live version whose bodies were evicted, as the loop of the site has it.
fn evicted(dir: &TempDir, body: usize) -> (Store, Shared) {
    let store = Store::new(dir.path().join("proxy")).ensure_site(crate::fixtures::HOST).unwrap();
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", &vec![b'x'; body])]);
    let opened = crate::fixtures::open(bytes, &keys);
    let folder = store.versions_dir().join(crate::store::version_name(1, &opened.root()));
    crate::fixtures::decode(&opened, &folder).unwrap();
    let shared = Shared::new(Some(Site::load_with_budget(&folder, 0).unwrap()));
    assert_eq!(shared.memory_usage().1, 0);
    (store, shared)
}

#[test]
fn a_site_that_is_pinned_while_it_runs_gets_its_bodies() {
    let dir = TempDir::new("azproxy-refill");
    let (store, shared) = evicted(&dir, 5000);
    let (limits, pool, sim) = (Limits::default(), crate::memory::MemoryPool::default(), LinkSim::new());
    let runner = Runner { store: &store, limits: &limits, opener: &NoOpener, transport: &*sim, shared: &shared, keeper: None, memory: Some(&pool) };
    assert!(!runner.refill(10_000), "nobody asked for it");
    let before = runner.stamp();
    shared.set_pinned(true);
    assert_ne!(runner.stamp(), before, "the wait of the loop ends when the pin changes");
    assert!(runner.refill(10_000));
    assert_eq!(shared.memory_usage().1, 5000);
    assert!(!runner.refill(10_000), "it has them");
}

#[test]
fn a_site_that_was_evicted_comes_back_when_visitors_ask_and_there_is_room() {
    let dir = TempDir::new("azproxy-refill");
    let (store, shared) = evicted(&dir, 5000);
    let shared = Arc::new(shared);
    let (limits, sim) = (Limits::default(), LinkSim::new());
    shared.touch(10_000);
    let full = crate::memory::MemoryPool::from_bytes(2_000, 0);
    full.register(crate::fixtures::HOST, false, &shared);
    let look = |pool: &crate::memory::MemoryPool, now: u64| Runner { store: &store, limits: &limits, opener: &NoOpener, transport: &*sim, shared: &shared, keeper: None, memory: Some(pool) }.refill(now);
    assert!(!look(&full, 10_001), "no room");
    let roomy = crate::memory::MemoryPool::default();
    roomy.register(crate::fixtures::HOST, false, &shared);
    assert!(!look(&roomy, 10_001 + REFILL_HIT_SECONDS), "the last visitor was long ago");
    assert!(look(&roomy, 10_001));
    assert_eq!(shared.memory_usage().1, 5000);
}

#[test]
fn a_site_whose_version_cannot_be_loaded_gets_the_next_one() {
    let mut setup = setup();
    setup.connect();
    let keys = keyset();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    put(&setup.drive_root(), "site.sdt", &bytes, 1_700_000_010);
    let _ = setup.runner().step(1);
    let (bytes, _) = container(&keys, SITE, 2, &small_site());
    put(&setup.drive_root(), "site.sdt", &bytes, 1_700_000_020);
    // The proxy starts anew.
    setup.shared = Shared::new(None);
    let (stop, clock): (AtomicBool, Clock) = (AtomicBool::new(false), Arc::new(|| 2));
    let mut lines: Vec<String> = Vec::new();
    setup.runner().run(&clock, &stop, &mut |line| {
        lines.push(line.to_string());
        if line.starts_with("serving: version 2: ") || lines.len() > 20 {
            stop.store(true, Ordering::SeqCst);
        }
        assert!(!line.starts_with("live at the start: version 1 "), "a fault for the test");
    });
    assert!(lines[1].contains("runner_test.rs:") && lines.last().unwrap().starts_with("serving: version 2: "), "{lines:?}");
    assert_eq!(setup.shared.get().unwrap().version, 2);
}
