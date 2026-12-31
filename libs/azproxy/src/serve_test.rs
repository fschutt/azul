use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::Mutex,
    time::Duration,
};

use azdrive_cli::{link::DriveLink, upload::Handle};
use azul_storage::{testing::TempDir, Credentials};

use super::*;
use crate::{
    fixtures::{container, keyset, put, small_site, Keyset, SITE},
    link::PublicLink,
    link_sim::{Fault, LinkSim},
    place::{Place, Source},
    status::{State, Status},
};

struct NoOpener;

impl Opener for NoOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &std::path::Path) -> Result<Box<dyn Handle>, String> {
        Err("link-bad:config".to_string())
    }
}

fn get(addr: SocketAddr, path: &str) -> String {
    ask(addr, &format!("GET {path} HTTP/1.0\r\n\r\n"))
}

fn get_host(addr: SocketAddr, host: &str, path: &str) -> String {
    ask(addr, &format!("GET {path} HTTP/1.0\r\nHost: {host}\r\n\r\n"))
}

fn ask(addr: SocketAddr, raw: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(raw.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    out
}

/// Most of these tests have all of the server in one folder.
fn start(proxy: &Store, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str)) -> Result<Started, Failure> {
    super::start(&NetworkRoom::of_test(proxy), config, limits, clock, log)
}

fn start_with(proxy: &Store, config: &Config, limits: &Limits, clock: &Clock, log: &mut dyn FnMut(&str), patience: Option<Duration>, word: &dyn Fn()) -> Result<Started, Failure> {
    super::start_with(&NetworkRoom::of_test(proxy), config, limits, clock, log, patience, word)
}

#[allow(clippy::too_many_arguments)]
fn serve(proxy: &Store, config: &Config, limits: &Limits, opener: &(dyn Opener + Sync), transport: &dyn Transport, clock: &Clock, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<(), Failure> {
    super::serve(&NetworkRoom::of_test(proxy), config, limits, opener, transport, clock, stop, log)
}

fn local(config_port: u16) -> Config {
    Config { bind: "127.0.0.1".to_string(), port: config_port, ..Config::default() }
}

/// A folder of a proxy, with its key.
fn proxy_with_key(dir: &TempDir, keys: &Keyset) -> Store {
    let proxy = Store::new(dir.path().join("state"));
    perm::make_private_dir(proxy.root()).unwrap();
    perm::write_file(&proxy.bridge_key_file(), keys.bridge.to_text().as_bytes(), 0o600, true).unwrap();
    proxy
}

#[test]
fn a_proxy_answers_503_until_the_first_look_and_then_serves_the_site_without_a_restart() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let store = proxy.ensure_site("pages.test").unwrap();
    let drive = dir.path().join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    std::fs::write(store.place_file(), Place { source: Source::Folder(drive.clone()), object: "site.sdt".to_string(), publisher: None }.to_text()).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let limits = Limits::default();
    let mut log = Vec::new();
    let started = start(&proxy, &local(0), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line == "pages.test: no live version at the start"), "{log:?}");
    assert!(get(started.addr, "/").starts_with("HTTP/1.1 503 "));

    let run = started.fleet.run("pages.test").expect("the site runs");
    let sim = LinkSim::new();
    let runner = Runner { store: &run.store, limits: &limits, opener: &NoOpener, transport: &*sim, shared: &run.shared, keeper: None, memory: None };
    assert_eq!(runner.step(1).status.state, State::Waiting);
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    put(&drive, "site.sdt", &bytes, 1_700_000_050);
    assert_eq!(runner.step(2).status.state, State::Serving);
    let page = get(started.addr, "/");
    assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.ends_with("<h1>front</h1>"), "{page}");
    assert!(get(started.addr, "/docs").starts_with("HTTP/1.1 301 "));
    assert!(get(started.addr, "/nope").ends_with("<h1>not here</h1>"));
    started.stop();

    // A restart answers with what was verified before, before the first look.
    let mut log = Vec::new();
    let again = start(&proxy, &local(0), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line.starts_with("pages.test: live at the start: version 1 (4 files)")), "{log:?}");
    assert!(get(again.addr, "/style.css").ends_with("body{margin:0}"));
    again.stop();
}

#[test]
fn while_a_version_is_not_loaded_a_pause_of_any_name_holds_for_its_site_and_no_longer() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let store = proxy.ensure_site("pages.test").unwrap();
    proxy.ensure_site("empty.test").unwrap();
    let limits = Limits::default();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&store, &limits, 1, &file, crate::push::Put::AsSet).unwrap();
    let word = crate::pause::Pause { network: "main".to_string(), origin: crate::fixtures::ORIGIN, host: "www.other.test".to_string(), paused: true, issued: 1_799_999_000 };
    let folder = proxy.root().join("pauses");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("www.other.test.txt"), format!("{}sig 00\n", word.body())).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let mut lazy = start_with(&proxy, &local(0), &limits, &clock, &mut |_| {}, Some(std::time::Duration::ZERO), &|| {}).unwrap();
    let run = lazy.fleet.run("pages.test").expect("the site runs");
    // the site could be the paused one under another name: nobody sees it, and its runner hears it before the version is announced
    lazy.fleet.scan(&mut |_| {});
    assert!(run.shared.get().is_none() && run.shared.is_paused());
    assert!(!lazy.fleet.run("empty.test").expect("it runs").shared.is_paused(), "a site without a version waits for nothing");
    run.shared.set_arc(Arc::new(load_current(&run.store, &limits, &mut |_| {}).expect("the version")));
    lazy.fleet.scan(&mut |_| {});
    assert!(!run.shared.is_paused() && get(lazy.addr, "/").starts_with("HTTP/1.1 200 "));
    lazy.stop();
}

#[test]
fn the_ports_of_a_proxy_that_serves_open_when_its_sites_are_loaded_and_not_much_later() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let store = proxy.ensure_site("pages.test").unwrap();
    let limits = Limits::default();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&store, &limits, 1, &file, crate::push::Put::AsSet).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);

    // The start for a test or a tool loads at once: the first request is answered from the live version.
    let mut log = Vec::new();
    let eager = start(&proxy, &local(0), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line.starts_with("pages.test: live at the start: version 1")), "{log:?}");
    assert!(get(eager.addr, "/").starts_with("HTTP/1.1 200 "));
    eager.stop();

    // `serve` loads side by side, and the ports open after that.
    let mut log = Vec::new();
    let served = start_with(&proxy, &local(0), &limits, &clock, &mut |line| log.push(line.to_string()), Some(Duration::from_secs(60)), &|| {}).unwrap();
    let place = |start: &str| log.iter().position(|line| line.starts_with(start)).unwrap_or_else(|| panic!("no {start}: {log:?}"));
    assert!(place("pages.test: live at the start: version 1 (4 files)") < place("listening on http://"), "{log:?}");
    assert!(get(served.addr, "/").starts_with("HTTP/1.1 200 "));
    served.stop();

    // A site that is not loaded when the time is up answers 503 with Retry-After until its own thread has loaded the version.
    let mut log = Vec::new();
    let lazy = start_with(&proxy, &local(0), &limits, &clock, &mut |line| log.push(line.to_string()), Some(Duration::ZERO), &|| {}).unwrap();
    assert!(!log.iter().any(|line| line.contains("live at the start")), "{log:?}");
    let waiting = get(lazy.addr, "/");
    assert!(waiting.starts_with("HTTP/1.1 503 ") && waiting.contains("Retry-After:"), "{waiting}");
    let run = lazy.fleet.run("pages.test").expect("the site runs");
    assert!(run.shared.get().is_none());
    let sim = LinkSim::new();
    let runner = Runner { store: &run.store, limits: &limits, opener: &NoOpener, transport: &*sim, shared: &run.shared, keeper: None, memory: None };
    let stop = std::sync::atomic::AtomicBool::new(true);
    let mut said = Vec::new();
    runner.run(&clock, &stop, &mut |line| said.push(line.to_string()));
    assert!(said.iter().any(|line| line.starts_with("live at the start: version 1 (4 files)")), "{said:?}");
    let page = get(lazy.addr, "/");
    assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.ends_with("<h1>front</h1>"), "{page}");
    lazy.stop();
}

/// Before the first request it is known where an app runs: else one goes to the runner of this server although the app runs on another.
#[test]
fn the_other_servers_are_known_when_the_ports_open() {
    let dir = TempDir::new("azproxy-serve");
    let proxy = proxy_with_key(&dir, &keyset());
    proxy.ensure_site("pages.test").unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let started = start_with(&proxy, &local(0), &Limits::default(), &clock, &mut |_| {}, Some(Duration::from_secs(60)), &|| {}).unwrap();
    assert!(started.fleet.sites.hub().is_some() && started.fleet.run("pages.test").unwrap().shared.hub().is_some());
    started.stop();
}

#[test]
fn a_pause_of_one_site_does_not_close_another_one_when_the_ports_open() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let limits = Limits::default();
    for host in ["pages.test", "paused.test"] {
        let store = proxy.ensure_site(host).unwrap();
        let (bytes, _) = container(&keys, SITE, 1, &small_site());
        let file = dir.path().join(format!("{host}.sdt"));
        std::fs::write(&file, bytes).unwrap();
        crate::push::accept(&store, &limits, 1, &file, crate::push::Put::AsSet).unwrap();
    }
    let word = crate::pause::Pause { network: "main".to_string(), origin: crate::fixtures::ORIGIN, host: "paused.test".to_string(), paused: true, issued: 1_799_999_000 };
    let folder = proxy.root().join("pauses");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("paused.test.txt"), format!("{}sig 00\n", word.body())).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let mut log = Vec::new();
    let started = start_with(&proxy, &local(0), &limits, &clock, &mut |line| log.push(line.to_string()), Some(Duration::from_secs(60)), &|| {}).unwrap();
    // without another look at the folders: the first visitor may come now
    let paused = |host: &str| started.fleet.run(host).expect("it runs").shared.is_paused();
    assert!(!paused("pages.test") && paused("paused.test"));
    assert!(log.iter().any(|line| line.starts_with("paused.test: paused")) && !log.iter().any(|line| line.starts_with("pages.test: paused")), "{log:?}");
    started.stop();
}

/// `state/current` may still name a version that the owner has taken back to 0 percent: nobody gets it after a start, also not when its site is
/// loaded late, or when the version before it is not there any more.
#[test]
fn a_version_that_is_held_back_is_never_shown_after_a_start() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let store = proxy.ensure_site("pages.test").unwrap();
    let limits = Limits::default();
    let mut roots = Vec::new();
    for (version, page) in [(1, "<h1>one</h1>"), (2, "<h1>two</h1>")] {
        let (bytes, written) = container(&keys, SITE, version, &[("index.html", page.as_bytes())]);
        let file = dir.path().join(format!("{version}.sdt"));
        std::fs::write(&file, bytes).unwrap();
        crate::push::accept(&store, &limits, version, &file, crate::push::Put::AsSet).unwrap();
        roots.push(written.root);
    }
    let names_two = store.current().unwrap().unwrap();
    assert_eq!(Some(names_two.clone()), store.version_dir(&roots[1]));
    let rollout = crate::plan::Rollout { new: roots[1], old: Some(roots[0]), percent: 0, issued: 1_800_000_000 };
    crate::plan::Plan { mode: crate::plan::Mode::Staged, rollout: Some(rollout), grants: Vec::new() }.save(&store).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);

    // A site that is loaded late: its plan comes with its version, and not at a look after it.
    let current = std::fs::read(store.current_file()).unwrap();
    let late = Shared::new(None);
    load_first(&store, &limits, &late, None, &mut |_| {});
    assert_eq!(late.get().map(|site| site.version), Some(1));

    std::fs::write(store.current_file(), &current).unwrap();
    let mut log = Vec::new();
    let started = start_with(&proxy, &local(0), &limits, &clock, &mut |line| log.push(line.to_string()), Some(Duration::from_secs(60)), &|| {}).unwrap();
    let page = get(started.addr, "/");
    assert!(page.starts_with("HTTP/1.1 200 ") && page.ends_with("<h1>one</h1>"), "{page} {log:?}");
    started.stop();

    std::fs::write(store.current_file(), &current).unwrap();
    std::fs::remove_dir_all(store.version_dir(&roots[0]).unwrap()).unwrap();
    let (alone, mut log) = (Shared::new(None), Vec::new());
    load_first(&store, &limits, &alone, None, &mut |line| log.push(line.to_string()));
    assert!(alone.get().is_none() && log.iter().any(|line| line.contains("held back")), "{log:?}");
    // and not at the looks that follow, which put a version in place that `state/current` names
    let sim = LinkSim::new();
    let _ = Runner { store: &store, limits: &limits, opener: &NoOpener, transport: &*sim, shared: &alone, keeper: None, memory: None }.step(1_800_000_001);
    assert!(alone.get().is_none(), "version {:?}", alone.get().map(|site| site.version));
}

/// A site that is loaded late: its browsers hear the owner's word as soon as it is there, and not a moment later. For that moment the switch would be on and
/// the number of the clean start 0, and the next answer would have every browser start clean once more.
#[test]
fn the_word_to_the_browsers_is_there_before_the_site_is() {
    use crate::webclient::switch::{self, Order, Switch, Told};
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let store = proxy_with_key(&dir, &keys).ensure_site("pages.test").unwrap();
    let limits = Limits::default();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"<h1>one</h1>".as_slice())]);
    let file = dir.path().join("1.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&store, &limits, 1, &file, crate::push::Put::AsSet).unwrap();
    switch::take(&store, Order::Set(Switch::Off), 1_800_000_000).unwrap();
    let told = switch::take(&store, Order::Clean, 1_800_000_001).unwrap();
    assert_eq!(told, Told { switch: Switch::Off, clean: 1_800_000_001 });
    let (late, mut heard) = (Shared::new(None), Vec::new());
    load_first(&store, &limits, &late, None, &mut |line| heard.push((line.to_string(), late.get().is_some(), late.desk.told())));
    assert!(late.get().is_some() && heard.iter().any(|(line, there, _)| line.starts_with("live at the start") && !there), "{heard:?}");
    assert!(heard.iter().all(|(_, _, word)| *word == told), "{heard:?}");
}

/// A preview is loaded in the thread of its site: it is open when the ports are, and a site that takes long keeps nobody waiting. systemd gets
/// a word after each step, so a slow start is not taken for a program that hangs.
#[test]
fn the_previews_are_open_when_the_ports_are_and_a_slow_site_holds_up_nothing() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let limits = Limits::default();
    let store = proxy.ensure_site("pages.test").unwrap();
    let mut roots = Vec::new();
    for version in [1, 2] {
        let (bytes, written) = container(&keys, SITE, version, &small_site());
        let file = dir.path().join(format!("{version}.sdt"));
        std::fs::write(&file, bytes).unwrap();
        crate::push::accept(&store, &limits, version, &file, if version == 2 { crate::push::Put::Staged } else { crate::push::Put::AsSet }).unwrap();
        roots.push(written.root);
    }
    let grant = crate::plan::Grant { root: roots[1], token: [7; crate::plan::HASH_BYTES], until: 1_900_000_000 };
    crate::plan::Plan { mode: crate::plan::Mode::Staged, rollout: None, grants: vec![grant] }.save(&store).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let words = std::cell::Cell::new(0);
    let started = start_with(&proxy, &local(0), &limits, &clock, &mut |_| {}, Some(Duration::from_secs(60)), &|| words.set(words.get() + 1)).unwrap();
    let picture = started.fleet.run("pages.test").unwrap().shared.picture();
    assert_eq!(picture.previews.iter().map(|preview| preview.site.version).collect::<Vec<_>>(), [2]);
    assert!(words.get() >= 3, "{} words", words.get());
    started.stop();

    let mut fleet = Fleet::new(&NetworkRoom::of_test(&proxy), &local(0), &limits, &clock, true, &mut |_| {});
    let _ = fleet.scan(&mut |_| {});
    let run = fleet.run("pages.test").unwrap();
    let slow = run.shared.loads.lock().unwrap();
    let began = std::time::Instant::now();
    let _ready = opening::load(fleet, Some(Duration::from_millis(100)), &mut |_| {}).place(crate::config::NetworkPages::USUAL, &clock, &mut |_| {}).settle(&mut |_| {});
    assert!(run.shared.get().is_none() && began.elapsed() < Duration::from_secs(30), "{:?}", began.elapsed());
    drop(slow);
}

/// The numbers of a site are written every few seconds by the loop of the server, which looks at the folders after that.
#[test]
fn the_numbers_of_a_site_that_was_taken_away_do_not_make_its_folder_again() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let store = proxy.ensure_site("pages.test").unwrap();
    let limits = Limits::default();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let file = dir.path().join("one.sdt");
    std::fs::write(&file, bytes).unwrap();
    crate::push::accept(&store, &limits, 1, &file, crate::push::Put::AsSet).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let started = start(&proxy, &local(0), &limits, &clock, &mut |_| {}).unwrap();
    assert!(get(started.addr, "/").starts_with("HTTP/1.1 200 "));
    let run = started.fleet.run("pages.test").expect("the site runs");
    let memory = started.fleet.sites.memory().snapshot(1_800_000_000);
    crate::autoback::tick(&run, &memory, 1_800_000_000, &mut |_| {}).unwrap();
    assert!(store.traffic_file().is_file(), "a site that is there has its numbers written");
    std::fs::rename(store.root(), dir.path().join("away")).unwrap();
    // Much later, so that the numbers are due again.
    crate::autoback::tick(&run, &memory, 1_800_100_000, &mut |_| {}).unwrap();
    assert!(!store.root().exists());
    started.stop();
}

#[test]
fn a_proxy_with_no_site_yet_says_so_and_answers_503() {
    let dir = TempDir::new("azproxy-serve");
    let proxy = Store::new(dir.path().join("state"));
    let clock: Clock = Arc::new(|| 5);
    let mut log = Vec::new();
    let started = start(&proxy, &local(0), &Limits::default(), &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line == "no site yet: run azproxy follow LINK --site HOST"), "{log:?}");
    assert!(get(started.addr, "/").starts_with("HTTP/1.1 503 "));
    started.stop();
}

#[test]
fn serve_runs_until_stopped_and_stops_the_listener() {
    let dir = TempDir::new("azproxy-serve");
    let proxy = Store::new(dir.path().join("state"));
    proxy.ensure_site("pages.test").unwrap();
    let clock: Clock = Arc::new(|| 5);
    let limits = Limits { poll_seconds: 5, ..Limits::default() };
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let timer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        flag.store(true, Ordering::SeqCst);
    });
    let mut log = Vec::new();
    serve(&proxy, &local(0), &limits, &NoOpener, &*LinkSim::new(), &clock, &stop, &mut |line| log.push(line.to_string())).unwrap();
    timer.join().unwrap();
    assert!(log.iter().any(|line| line.starts_with("listening on http://127.0.0.1:")), "{log:?}");
    assert!(log.iter().any(|line| line.starts_with("pages.test: waiting: version 0: ")), "{log:?}");
}

#[test]
fn a_site_that_comes_while_the_server_runs_answers_before_its_deploy_is_over() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let limits = Limits::default();
    let stop = AtomicBool::new(false);
    let lines = Mutex::new(Vec::<String>::new());
    let (config, sim) = (local(0), LinkSim::new());
    thread::scope(|scope| {
        let running = scope.spawn(|| serve(&proxy, &config, &limits, &NoOpener, &*sim, &clock, &stop, &mut |line| lines.lock().unwrap().push(line.to_string())));
        let mut addr = None;
        for _ in 0..200 {
            addr = lines.lock().unwrap().iter().find_map(|line| line.strip_prefix("listening on http://")?.split('/').next()?.parse::<SocketAddr>().ok());
            if addr.is_some() && crate::serving::runs(&proxy) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let addr = addr.expect("the proxy said where it listens");
        // Several, at different times of the second in which the folders are looked at.
        let mut seen = Vec::new();
        for number in 1..=6 {
            let host = format!("n{number}.test");
            let store = proxy.ensure_site(&host).unwrap();
            let bytes = container(&keys, SITE, 1, &small_site()).0;
            let file = dir.path().join(format!("{host}.sdt"));
            std::fs::write(&file, bytes).unwrap();
            let mut out = Vec::new();
            crate::push::accept_report(&store, &limits, 1_800_000_000, &file, crate::push::Put::AsSet, &mut out).unwrap();
            seen.push((String::from_utf8(out).unwrap(), get_host(addr, &host, "/").starts_with("HTTP/1.1 200 ")));
            thread::sleep(Duration::from_millis(130));
        }
        stop.store(true, Ordering::SeqCst);
        running.join().unwrap().unwrap();
        assert!(seen.iter().all(|(said, answers)| said == "accepted: version 1 is live (4 files)\n" && *answers), "{seen:?}");
    });
}

#[test]
fn a_live_version_that_cannot_be_loaded_is_left_out_with_a_line_in_the_log() {
    let dir = TempDir::new("azproxy-serve");
    let proxy = Store::new(dir.path().join("state"));
    let store = proxy.ensure_site("pages.test").unwrap();
    let name = crate::store::version_name(1, &[3; 32]);
    std::fs::create_dir_all(store.versions_dir().join(&name)).unwrap();
    store.set_current(&name).unwrap();
    let clock: Clock = Arc::new(|| 5);
    let mut log = Vec::new();
    let started = start(&proxy, &local(0), &Limits::default(), &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line.starts_with("pages.test: ") && line.contains("cannot be loaded and is left out")), "{log:?}");
    assert!(get(started.addr, "/").starts_with("HTTP/1.1 503 "));
    started.stop();
}

#[test]
fn the_folders_of_the_sites_are_looked_at_again_and_a_site_that_comes_or_goes_is_started_or_taken_out() {
    let dir = TempDir::new("azproxy-serve");
    let proxy = Store::new(dir.path().join("state"));
    proxy.ensure_site("a.test").unwrap();
    let clock: Clock = Arc::new(|| 5);
    let mut log = Vec::new();
    let mut fleet = Fleet::new(&NetworkRoom::of_test(&proxy), &local(0), &Limits::default(), &clock, false, &mut |_| {});
    let (added, gone) = fleet.scan(&mut |line| log.push(line.to_string()));
    assert_eq!((added.len(), gone.len()), (1, 0));
    assert_eq!(fleet.sites.hosts(), ["a.test"]);
    let (added, gone) = fleet.scan(&mut |line| log.push(line.to_string()));
    assert_eq!((added.len(), gone.len()), (0, 0), "a look at the same folders starts nothing");
    assert!(!fleet.has_news());
    thread::sleep(Duration::from_millis(20)); // the date of a folder is that of a tick of the system
    proxy.ensure_site("b.test").unwrap();
    assert!(fleet.has_news());
    let (added, _) = fleet.scan(&mut |line| log.push(line.to_string()));
    assert_eq!(added.iter().map(|run| run.host.as_str()).collect::<Vec<_>>(), ["b.test"]);
    std::fs::remove_dir_all(proxy.sites_dir().join("a.test")).unwrap();
    let (added, gone) = fleet.scan(&mut |line| log.push(line.to_string()));
    assert_eq!((added.len(), gone.iter().map(|run| run.host.as_str()).collect::<Vec<_>>()), (0, vec!["a.test"]));
    assert_eq!(fleet.sites.hosts(), ["b.test"]);
    assert!(log.iter().any(|line| line == "a.test: the folder of the site is gone: it is not served any more"), "{log:?}");
}

#[test]
fn the_most_sites_is_the_setting_and_the_ones_over_it_are_said_once_and_started_when_there_is_room() {
    let dir = TempDir::new("azproxy-serve");
    let proxy = Store::new(dir.path().join("state"));
    for host in ["a.test", "b.test", "c.test"] {
        proxy.ensure_site(host).unwrap();
    }
    let limits = Limits { sites: 2, ..Limits::default() };
    let clock: Clock = Arc::new(|| 5);
    let mut log = Vec::new();
    let mut fleet = Fleet::new(&NetworkRoom::of_test(&proxy), &local(0), &limits, &clock, false, &mut |_| {});
    fleet.scan(&mut |line| log.push(line.to_string()));
    fleet.scan(&mut |line| log.push(line.to_string()));
    assert_eq!(fleet.sites.hosts(), ["a.test", "b.test"]);
    let said: Vec<&String> = log.iter().filter(|line| line.starts_with("c.test: not served")).collect();
    assert_eq!(said.len(), 1, "{log:?}");
    assert!(said[0].contains("2 sites already") && said[0].contains("setting sites"), "{}", said[0]);
    std::fs::remove_dir_all(proxy.sites_dir().join("a.test")).unwrap();
    let (added, _) = fleet.scan(&mut |line| log.push(line.to_string()));
    assert_eq!(added.iter().map(|run| run.host.as_str()).collect::<Vec<_>>(), ["c.test"], "there is room again");
}

#[test]
fn a_site_that_fails_does_not_stop_the_others() {
    let dir = TempDir::new("azproxy-serve");
    let keys = keyset();
    let proxy = proxy_with_key(&dir, &keys);
    let sim = LinkSim::new();
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    let owner = keys.owner.publisher();
    // a: the link is down. b: a good file. c: a file that the key pinned for its link did not sign.
    for (host, id, publisher) in [("a.test", "aaaaaaaaaaaa", owner), ("b.test", "bbbbbbbbbbbb", owner), ("c.test", "cccccccccccc", [9u8; 32])] {
        let store = proxy.ensure_site(host).unwrap();
        let link = PublicLink { origin: "https://sim.test".to_string(), id: id.to_string() };
        std::fs::write(store.place_file(), Place { source: Source::Url(link), object: String::new(), publisher: Some(publisher) }.to_text()).unwrap();
        sim.put(id, &bytes);
    }
    sim.fault("aaaaaaaaaaaa", Fault::Status(503));
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let limits = Limits::default();
    let config = local(0);
    let lines = Mutex::new(Vec::<String>::new());
    let stop = AtomicBool::new(false);
    let (result, seen) = thread::scope(|scope| {
        let running = scope.spawn(|| serve(&proxy, &config, &limits, &NoOpener, &*sim, &clock, &stop, &mut |line| lines.lock().unwrap().push(line.to_string())));
        let mut addr = None;
        let mut page = String::new();
        for _ in 0..200 {
            if addr.is_none() {
                addr = lines.lock().unwrap().iter().find_map(|line| line.strip_prefix("listening on http://")?.split('/').next()?.parse::<SocketAddr>().ok());
            }
            if let Some(addr) = addr {
                page = get_host(addr, "b.test", "/");
                if page.starts_with("HTTP/1.1 200 ") {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
        let addr = addr.expect("the proxy said where it listens");
        let seen = (page, get_host(addr, "a.test", "/"), get_host(addr, "c.test", "/"), get_host(addr, "nobody.test", "/"));
        stop.store(true, Ordering::SeqCst);
        (running.join().unwrap(), seen)
    });
    result.unwrap();
    assert!(seen.0.ends_with("<h1>front</h1>"), "site b is served although a and c fail: {}", seen.0);
    assert!(seen.1.starts_with("HTTP/1.1 503 "), "a: {}", seen.1);
    assert!(seen.2.starts_with("HTTP/1.1 503 "), "c: {}", seen.2);
    assert!(seen.3.starts_with("HTTP/1.1 421 "), "a host that is no site: {}", seen.3);
    let state = |host: &str| Status::load(&proxy.site(host).unwrap()).unwrap().unwrap().state;
    assert_eq!((state("a.test"), state("b.test"), state("c.test")), (State::Down, State::Serving, State::Refused));
    let log = lines.lock().unwrap().join("\n");
    for expected in ["a.test: down: version 0: ", "b.test: serving: version 1: ", "c.test: refused: version 0: "] {
        assert!(log.contains(expected), "{expected:?} is not in\n{log}");
    }
}

mod https {
    use rustls::{pki_types::{pem::PemObject, CertificateDer, ServerName}, ClientConnection, StreamOwned};

    use super::*;
    use crate::{
        certs::{self, CertStatus, State as CertState},
        config::Https,
        pki,
        tls::Policy,
    };

    const NOW: u64 = 1_800_000_000;

    fn https_config() -> Config {
        Config { bind: "127.0.0.1".to_string(), port: 0, https: Some(Https { bind: "127.0.0.1".to_string(), port: 0, redirect_port: Some(0), policy: Policy::Hybrid }), ..Config::default() }
    }

    fn secure_get(addr: SocketAddr, pki: &pki::Pki) -> (String, Vec<u8>) {
        secure_get_as(addr, pki, "example.test")
    }

    fn secure_get_as(addr: SocketAddr, pki: &pki::Pki, host: &str) -> (String, Vec<u8>) {
        let client = pki::client_config(pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
        let sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut stream = StreamOwned::new(ClientConnection::new(client, ServerName::try_from(host.to_string()).unwrap()).unwrap(), sock);
        let _ = stream.write_all(format!("GET / HTTP/1.1\r\nConnection: close\r\nHost: {host}\r\n\r\n").as_bytes());
        let mut text = Vec::new();
        let _ = stream.read_to_end(&mut text);
        (String::from_utf8_lossy(&text).into_owned(), stream.conn.peer_certificates().map(|chain| chain[0].as_ref().to_vec()).unwrap_or_default())
    }

    #[test]
    fn a_proxy_with_https_serves_it_redirects_to_it_and_takes_a_new_certificate_without_a_restart() {
        let dir = TempDir::new("azproxy-serve");
        let proxy = Store::new(dir.path().join("state"));
        let store = proxy.ensure_site("example.test").unwrap();
        let first = pki::make_with(&["example.test"], pki::LONG, 1, 2);
        let second = pki::make_with(&["example.test"], pki::LONG, 1, 3);
        let limits = Limits::default();
        certs::import(&store, &certs::join_bundle(&first.chain_pem, &first.key_pem), &limits, Policy::Hybrid, NOW).unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let mut log = Vec::new();
        let started = start(&proxy, &https_config(), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
        assert!(log.iter().any(|line| line.starts_with("example.test: certificate ") && line.contains("for example.test")), "{log:?}");
        assert!(log.iter().any(|line| line.starts_with("listening on https://127.0.0.1:")), "{log:?}");
        let (https, redirect) = (started.https_addr.unwrap(), started.redirect_addr.unwrap());

        let (answer, leaf) = secure_get(https, &first);
        assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Strict-Transport-Security"), "{answer}");
        assert_eq!(leaf, first.leaf_der);
        let moved = get(redirect, "/a");
        assert!(moved.starts_with("HTTP/1.1 200 ") && moved.contains("No site for this address") && !moved.contains("Location:"), "the redirect needs a Host that is a site: {moved}");
        let mut raw = TcpStream::connect(redirect).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        raw.write_all(b"GET /a HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").unwrap();
        let mut text = String::new();
        let _ = raw.read_to_string(&mut text);
        assert!(text.contains(&format!("Location: https://example.test:{}/a\r\n", https.port())), "{text}");

        // The rotation: the file changes, the next look takes it, the next handshake shows it.
        certs::import(&store, &certs::join_bundle(&second.chain_pem, &second.key_pem), &limits, Policy::Hybrid, NOW).unwrap();
        let run = started.fleet.run("example.test").unwrap();
        let (status, line) = run.keeper.as_ref().unwrap().look(&store, &limits, NOW + 30);
        assert_eq!(status.state, CertState::Serving);
        assert!(line.is_some());
        assert_eq!(secure_get(https, &first).1, second.leaf_der);
        assert!(started.fleet.certificates.as_ref().unwrap().handshakes("example.test").0 >= 2);
        started.stop();
    }

    #[test]
    fn two_sites_have_each_their_certificate_and_a_certificate_that_names_another_host_is_not_taken() {
        let dir = TempDir::new("azproxy-serve");
        let proxy = Store::new(dir.path().join("state"));
        let (a, b) = (proxy.ensure_site("a.test").unwrap(), proxy.ensure_site("b.test").unwrap());
        let (pki_a, pki_b) = (pki::make(&["a.test"], pki::LONG, 1), pki::make(&["b.test"], pki::LONG, 5));
        let limits = Limits::default();
        certs::import(&a, &certs::join_bundle(&pki_a.chain_pem, &pki_a.key_pem), &limits, Policy::Hybrid, NOW).unwrap();
        // The file of b is the certificate of a: put there by hand, as a wrong copy would be.
        perm::make_private_dir(&b.tls_dir()).unwrap();
        perm::write_file(&b.bundle_file(), &certs::join_bundle(&pki_a.chain_pem, &pki_a.key_pem), 0o600, true).unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let mut log = Vec::new();
        let started = start(&proxy, &https_config(), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
        assert!(log.iter().any(|line| line.starts_with("b.test: the certificate file is not taken: ") && line.contains("not for b.test")), "{log:?}");
        let table = started.fleet.certificates.as_ref().unwrap();
        assert_eq!(table.get("b.test").unwrap().facts.names, ["b.test"], "b has its self-signed pair in the table");
        assert_eq!(CertStatus::load(&b).unwrap().unwrap().state, CertState::SelfSigned);
        let https = started.https_addr.unwrap();
        assert_eq!(secure_get_as(https, &pki_a, "a.test").1, pki_a.leaf_der);
        let (answer, leaf) = secure_get_as(https, &pki_a, "b.test");
        assert!(leaf.is_empty() && answer.is_empty(), "a visitor who trusts the authority refuses the self-signed pair of b.test: {answer}");
        // The right certificate for b is taken at the next look.
        certs::import(&b, &certs::join_bundle(&pki_b.chain_pem, &pki_b.key_pem), &limits, Policy::Hybrid, NOW).unwrap();
        let (status, _) = started.fleet.run("b.test").unwrap().keeper.as_ref().unwrap().look(&b, &limits, NOW + 30);
        assert_eq!(status.state, CertState::Serving);
        assert_eq!(secure_get_as(https, &pki_b, "b.test").1, pki_b.leaf_der);
        started.stop();
    }

    #[test]
    fn a_site_that_goes_takes_its_certificate_out_of_the_table() {
        let dir = TempDir::new("azproxy-serve");
        let proxy = Store::new(dir.path().join("state"));
        let store = proxy.ensure_site("example.test").unwrap();
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        certs::import(&store, &certs::join_bundle(&pki.chain_pem, &pki.key_pem), &Limits::default(), Policy::Hybrid, NOW).unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let mut fleet = Fleet::new(&NetworkRoom::of_test(&proxy), &https_config(), &Limits::default(), &clock, false, &mut |_| {});
        fleet.scan(&mut |_| {});
        assert_eq!(fleet.certificates.as_ref().unwrap().hosts(), ["example.test"]);
        std::fs::remove_dir_all(store.root()).unwrap();
        fleet.scan(&mut |_| {});
        assert!(fleet.certificates.as_ref().unwrap().hosts().is_empty() && fleet.sites.is_empty());
    }

    #[test]
    fn a_proxy_with_https_and_no_certificate_yet_answers_with_a_self_signed_pair_and_says_what_is_missing() {
        let dir = TempDir::new("azproxy-serve");
        let proxy = Store::new(dir.path().join("state"));
        let store = proxy.ensure_site("example.test").unwrap();
        // The client of this test looks at the dates with the clock of this computer.
        let clock: Clock = Arc::new(crate::clock::now);
        let mut log = Vec::new();
        let started = start(&proxy, &https_config(), &Limits::default(), &clock, &mut |line| log.push(line.to_string())).unwrap();
        let status = CertStatus::load(&store).unwrap().unwrap();
        assert_eq!(status.state, CertState::SelfSigned);
        assert!(status.note.contains("azproxy cert --site example.test"), "{}", status.note);
        // A client that trusts exactly the pair of the server (its certificate is its own authority) gets the page of the site over HTTPS.
        let own = std::fs::read(crate::selfsigned::file(&store)).unwrap();
        let leaf = CertificateDer::pem_slice_iter(&own).next().unwrap().unwrap().to_vec();
        assert_eq!(status.sha256, Some(azul_crypto::compat::sha256(&leaf)));
        let trusting = pki::Pki { ca_der: leaf.clone(), leaf_der: leaf.clone(), chain_pem: Vec::new(), key_pem: Vec::new() };
        let (answer, shown) = secure_get_as(started.https_addr.unwrap(), &trusting, "example.test");
        assert_eq!(shown, leaf);
        assert!(answer.starts_with("HTTP/1.1 503 "), "the site has no version yet, and says so over HTTPS: {answer}");
        let mut raw = TcpStream::connect(started.redirect_addr.unwrap()).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        raw.write_all(b"GET / HTTP/1.1\r\nConnection: close\r\nHost: example.test\r\n\r\n").unwrap();
        let mut text = String::new();
        let _ = raw.read_to_string(&mut text);
        assert!(text.starts_with("HTTP/1.1 308 "), "HTTPS answers, so plain HTTP leads there: {text}");
        assert!(get(started.addr, "/").starts_with("HTTP/1.1 503 "), "the plain listener on this computer answers all the same");
        started.stop();
    }

    #[test]
    fn a_taken_https_port_is_a_failure_at_the_start_and_nothing_is_left_listening() {
        let dir = TempDir::new("azproxy-serve");
        let store = Store::new(dir.path().join("state"));
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut config = https_config();
        config.https.as_mut().unwrap().port = taken.local_addr().unwrap().port();
        let clock: Clock = Arc::new(|| NOW);
        let error = start(&store, &config, &Limits::default(), &clock, &mut |_| {}).err().unwrap();
        assert_eq!(error.exit, 74);
    }

    #[test]
    fn a_plain_listener_on_a_public_address_is_refused_even_when_https_is_on() {
        let dir = TempDir::new("azproxy-serve");
        let store = Store::new(dir.path().join("state"));
        let mut config = https_config();
        config.bind = "0.0.0.0".to_string();
        let clock: Clock = Arc::new(|| NOW);
        assert_eq!(start(&store, &config, &Limits::default(), &clock, &mut |_| {}).err().unwrap().code, "plain-http-public");
    }
}

#[test]
fn a_disk_that_stays_full_is_said_once_and_once_more_when_it_is_over() {
    let mut trouble = Trouble::new("the files");
    assert_eq!(trouble.note(Ok(())), None);
    let lines: Vec<String> = (0..100).filter_map(|_| trouble.note(Err("no space left".to_string()))).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("no space left"));
    assert_eq!(trouble.note(Ok(())).as_deref(), Some("the files are written again"));
    assert_eq!(trouble.note(Ok(())), None);
}

#[test]
fn the_main_loop_goes_on_while_a_disk_hangs_and_says_so_once() {
    let seen = |now: u64| Seen { now, connections: Connections { checked: now, open: 0, addresses: Vec::new() }, memory: crate::memory::MemoryPool::new(&Limits::default()).snapshot(now), runs: Vec::new() };
    // The thread that writes hangs at the disk: nobody takes what comes.
    let (mut to_the_disk, hanging) = ToTheDisk::new();
    let lines: Vec<String> = (0..20).filter_map(|now| to_the_disk.hand(seen(now))).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("the disk has not taken the last ones yet"), "{lines:?}");
    // The disk answers again, and the files are the ones of the proxy.
    let dir = TempDir::new("azproxy-hang");
    let store = Store::new(dir.path().join("proxy"));
    assert_eq!(hanging.recv().unwrap().now, 0);
    assert!(to_the_disk.hand(seen(20)).unwrap().contains("written again"));
    drop(to_the_disk);
    write_what_was_seen(&store, &hanging, &mut Trouble::new("the files"), &mut |line| panic!("{line}"));
    assert_eq!(Connections::load_fresh(&store, 20).unwrap().checked, 20);
}

/// RED when the log has a line for every turn of the loop while a disk hangs, or none at all.
#[test]
fn a_look_at_the_folders_that_hangs_is_said_once_and_once_more_when_it_is_over() {
    let began = Instant::now();
    let mut looks = Looks::new(began);
    let lines: Vec<String> = (0..300).filter_map(|second| looks.wait(began + Duration::from_secs(second))).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("has not answered for 60 s"), "{lines:?}");
    let answers = began + Duration::from_secs(300);
    assert!(looks.over(answers).unwrap().contains("looked at again"));
    assert_eq!(looks.over(answers + Duration::from_secs(1)), None);
    assert_eq!(looks.wait(answers + Duration::from_secs(60)), None, "counted from the last look, not from the first");
    assert!(looks.wait(answers + Duration::from_secs(61)).is_some());
}

/// RED when a site that comes or goes is not told to the main loop, or is told in every look.
#[test]
fn the_looks_say_each_site_that_comes_or_goes_once_and_end_with_the_program() {
    let dir = TempDir::new("azproxy-looks");
    let proxy = Store::new(dir.path().join("state"));
    let clock: Clock = Arc::new(|| 5);
    let mut started = start(&proxy, &local(0), &Limits::default(), &clock, &mut |_| {}).unwrap();
    proxy.ensure_site("pages.test").unwrap();
    let (stop, (says, looks)) = (AtomicBool::new(false), mpsc::channel());
    let of = |runs: &[Arc<SiteRun>]| runs.iter().map(|run| run.host.clone()).collect::<Vec<_>>();
    thread::scope(|scope| {
        let (fleet, flag, folder) = (&mut started.fleet, &stop, &proxy);
        let thread = scope.spawn(move || look_at_folders(fleet, folder, flag, &says, &mut |_| {}));
        let (mut came, mut went, mut removed) = (Vec::new(), Vec::new(), false);
        for _ in 0..200 {
            let Look::Done { added, gone, runs } = looks.recv_timeout(Duration::from_secs(20)).unwrap() else { panic!("the server is where it was") };
            came.extend(of(&added));
            went.extend(of(&gone));
            if !removed && of(&runs) == ["pages.test"] {
                removed = true;
                // Aside and not removed: the thread can write to it at this moment.
                std::fs::rename(proxy.sites_dir().join("pages.test"), dir.path().join("aside")).unwrap();
            }
            if !went.is_empty() {
                assert!(runs.is_empty());
                break;
            }
        }
        assert_eq!((came, went), (vec!["pages.test".to_string()], vec!["pages.test".to_string()]));
        stop.store(true, Ordering::SeqCst);
        thread.join().unwrap();
        while looks.try_recv().is_ok() {}
        assert!(matches!(looks.try_recv(), Err(mpsc::TryRecvError::Disconnected)), "the main loop sees that no look comes any more");
    });
    started.stop();
}

#[test]
fn a_damaged_list_of_pinned_sites_is_said_at_the_start() {
    let dir = TempDir::new("azproxy-pinned");
    let store = Store::new(dir.path().join("proxy"));
    store.ensure().unwrap();
    std::fs::create_dir_all(store.root().join("control")).unwrap();
    std::fs::write(crate::memory::pinned_file(&store), "not a list\n").unwrap();
    let mut said = Vec::new();
    let clock: Clock = Arc::new(|| 1);
    let config = Config::default();
    let fleet = Fleet::new(&NetworkRoom::of_test(&store), &config, &Limits::default(), &clock, true, &mut |line| said.push(line.to_string()));
    assert!(fleet.pinned.is_empty());
    assert!(said.len() == 1 && said[0].contains("pinned.txt is damaged"), "{said:?}");
}

#[test]
fn a_site_with_a_fault_is_looked_at_again_after_a_pause_and_ends_when_the_proxy_ends() {
    let stop = AtomicBool::new(false);
    let mut looks = 0;
    let mut said = Vec::new();
    follow(
        &stop,
        &mut |log| {
            looks += 1;
            log(&format!("look {looks}"));
            assert!(looks > 1, "a fault for the test");
        },
        &mut |line| said.push(line.to_string()),
    );
    assert_eq!((looks, said.len()), (2, 3), "{said:?}");
    assert!(said[1].contains("serve_test.rs:") && said[1].ends_with("the next one is in 1 s"), "{said:?}");
    // The end of the proxy does not wait for the pause.
    let began = Instant::now();
    let mut faults = 0;
    follow(
        &stop,
        &mut |_| {
            faults += 1;
            if faults == 3 {
                stop.store(true, Ordering::SeqCst);
            }
            panic!("a fault for the test")
        },
        &mut |_| {},
    );
    assert!(faults == 3 && began.elapsed() < Duration::from_secs(6), "{faults} {:?}", began.elapsed());
}

/// The owner moves a server that runs to another network. The visitors get the copy from before until the site is published there, and then the new one, without a
/// restart in between: this test starts the program anew in the new folder, as the service manager does after a move, and looks at the folders from then on.
#[test]
fn after_a_move_the_copy_of_before_answers_until_the_site_is_published_in_the_network_of_now() {
    let dir = TempDir::new("azproxy-serve");
    let base = rooms::Base::new(dir.path().join("state"));
    let _first = base.begin(&mut azul_crypto::rng::OsRng).unwrap();
    let keys = keyset();
    let before = base.enter(rooms::Whose::Network([1; 16]), rooms::PATIENCE, &|_| Ok(())).unwrap();
    perm::write_file(&before.bridge_key_file(), keys.bridge.to_text().as_bytes(), 0o600, true).unwrap();
    let limits = Limits::default();
    let publish = |store: &Store, version: u64, page: &[u8]| {
        let (bytes, _) = container(&keys, SITE, version, &[("index.html", page)]);
        let file = dir.path().join("site.sdt");
        std::fs::write(&file, bytes).unwrap();
        crate::push::accept(&store.ensure_site("pages.test").unwrap(), &limits, 1, &file, crate::push::Put::AsSet).unwrap();
    };
    publish(&before, 7, b"the page of before");
    let now = base.enter(rooms::Whose::Network([2; 16]), rooms::PATIENCE, &|_| Ok(())).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let mut log = Vec::new();
    let mut started = super::start(&now, &local(0), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(get_host(started.addr, "pages.test", "/").ends_with("the page of before"), "{log:?}");
    let shown = |started: &Started| started.fleet.sites.get("pages.test").unwrap();
    assert!(shown(&started).of_before().is_some() && shown(&started).hub().is_none());
    assert!(started.fleet.sites.hub().unwrap().site("pages.test").is_none(), "the other servers of the network of now see no site of before");

    // Paused in the network of now, where the site is not published yet.
    let pauses = now.room_root().join("pauses");
    std::fs::create_dir_all(&pauses).unwrap();
    std::fs::write(pauses.join("pages.test.txt"), "nobody can read this pause").unwrap();
    let _ = started.fleet.scan(&mut |_| {});
    assert!(get_host(started.addr, "pages.test", "/").starts_with("HTTP/1.1 503 "));
    std::fs::remove_file(pauses.join("pages.test.txt")).unwrap();

    publish(&now, 1, b"the page of now");
    let (added, gone) = started.fleet.scan(&mut |line| log.push(line.to_string()));
    assert_eq!((added.len(), gone.len()), (1, 1), "{log:?}");
    assert!(get_host(started.addr, "pages.test", "/").ends_with("the page of now"));
    assert!(shown(&started).of_before().is_none());
    // The new site breaks, and it is taken away: the one of before stays away.
    std::fs::remove_dir_all(now.site("pages.test").unwrap().root()).unwrap();
    let (added, gone) = started.fleet.scan(&mut |_| {});
    assert_eq!((added.len(), gone.len()), (0, 1));
    assert!(started.fleet.sites.get("pages.test").is_none());
    started.stop();
}
