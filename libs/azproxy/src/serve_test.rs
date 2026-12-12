use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::atomic::Ordering,
    time::Duration,
};

use azdrive_cli::{link::DriveLink, upload::Handle};
use azul_storage::{testing::TempDir, Credentials};

use super::*;
use crate::{
    fixtures::{container, keyset, put, small_site, SITE},
    place::{Place, Source},
    status::State,
};

struct NoOpener;

impl Opener for NoOpener {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &std::path::Path) -> Result<Box<dyn Handle>, String> {
        Err("link-bad:config".to_string())
    }
}

fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream.write_all(format!("GET {path} HTTP/1.0\r\n\r\n").as_bytes()).unwrap();
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    out
}

fn local(config_port: u16) -> Config {
    Config { bind: "127.0.0.1".to_string(), port: config_port, ..Config::default() }
}

#[test]
fn a_proxy_answers_503_until_the_first_look_and_then_serves_the_site_without_a_restart() {
    let dir = TempDir::new("azproxy-serve");
    let store = Store::new(dir.path().join("state"));
    let keys = keyset();
    store.ensure().unwrap();
    azdrive_cli::tools::perm::write_file(&store.bridge_key_file(), keys.bridge.to_text().as_bytes(), 0o600, true).unwrap();
    let drive = dir.path().join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    std::fs::write(store.place_file(), Place { source: Source::Folder(drive.clone()), object: "site.sdt".to_string(), publisher: None }.to_text()).unwrap();
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let limits = Limits::default();
    let mut log = Vec::new();
    let started = start(&store, &local(0), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line == "no live version at the start"), "{log:?}");
    assert!(get(started.addr, "/").starts_with("HTTP/1.1 503 "));

    let runner = Runner { store: &store, limits: &limits, opener: &NoOpener, shared: &started.shared, keeper: None };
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
    let again = start(&store, &local(0), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line.starts_with("live at the start: version 1 (4 files)")), "{log:?}");
    assert!(get(again.addr, "/style.css").ends_with("body{margin:0}"));
    again.stop();
}

#[test]
fn serve_runs_until_stopped_and_stops_the_listener() {
    let dir = TempDir::new("azproxy-serve");
    let store = Store::new(dir.path().join("state"));
    let clock: Clock = Arc::new(|| 5);
    let mut limits = Limits::default();
    limits.poll_seconds = 5;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let timer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        flag.store(true, Ordering::SeqCst);
    });
    let mut log = Vec::new();
    serve(&store, &local(0), &limits, &NoOpener, &clock, &stop, &mut |line| log.push(line.to_string())).unwrap();
    timer.join().unwrap();
    assert!(log.iter().any(|line| line.starts_with("listening on http://127.0.0.1:")), "{log:?}");
    assert!(log.iter().any(|line| line.starts_with("waiting: version 0: ")), "{log:?}");
}

#[test]
fn a_live_version_that_cannot_be_loaded_is_left_out_with_a_line_in_the_log() {
    let dir = TempDir::new("azproxy-serve");
    let store = Store::new(dir.path().join("state"));
    store.ensure().unwrap();
    let name = crate::store::version_name(1, &[3; 32]);
    std::fs::create_dir_all(store.versions_dir().join(&name)).unwrap();
    store.set_current(&name).unwrap();
    let clock: Clock = Arc::new(|| 5);
    let mut log = Vec::new();
    let started = start(&store, &local(0), &Limits::default(), &clock, &mut |line| log.push(line.to_string())).unwrap();
    assert!(log.iter().any(|line| line.contains("cannot be loaded and is left out")), "{log:?}");
    assert!(get(started.addr, "/").starts_with("HTTP/1.1 503 "));
    started.stop();
}
