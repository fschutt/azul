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
    link_sim::LinkSim,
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

    let sim = LinkSim::new();
    let runner = Runner { store: &store, limits: &limits, opener: &NoOpener, transport: &*sim, shared: &started.shared, keeper: None };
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
    serve(&store, &local(0), &limits, &NoOpener, &*LinkSim::new(), &clock, &stop, &mut |line| log.push(line.to_string())).unwrap();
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

mod https {
    use rustls::{pki_types::ServerName, ClientConnection, StreamOwned};

    use super::*;
    use crate::{
        certs::{self, State as CertState},
        config::Https,
        pki,
        tls::Policy,
    };

    const NOW: u64 = 1_800_000_000;

    fn https_config() -> Config {
        Config { bind: "127.0.0.1".to_string(), port: 0, https: Some(Https { bind: "127.0.0.1".to_string(), port: 0, redirect_port: Some(0), policy: Policy::Hybrid }), ..Config::default() }
    }

    fn secure_get(addr: SocketAddr, pki: &pki::Pki) -> (String, Vec<u8>) {
        let client = pki::client_config(pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
        let sock = TcpStream::connect(addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut stream = StreamOwned::new(ClientConnection::new(client, ServerName::try_from("example.test".to_string()).unwrap()).unwrap(), sock);
        stream.write_all(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n").unwrap();
        let mut text = Vec::new();
        let _ = stream.read_to_end(&mut text);
        (String::from_utf8_lossy(&text).into_owned(), stream.conn.peer_certificates().map(|chain| chain[0].as_ref().to_vec()).unwrap_or_default())
    }

    #[test]
    fn a_proxy_with_https_serves_it_redirects_to_it_and_takes_a_new_certificate_without_a_restart() {
        let dir = TempDir::new("azproxy-serve");
        let store = Store::new(dir.path().join("state"));
        store.ensure().unwrap();
        let first = pki::make_with(&["example.test"], pki::LONG, 1, 2);
        let second = pki::make_with(&["example.test"], pki::LONG, 1, 3);
        let limits = Limits::default();
        certs::import(&store, &certs::join_bundle(&first.chain_pem, &first.key_pem), &limits, Policy::Hybrid, NOW).unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let mut log = Vec::new();
        let started = start(&store, &https_config(), &limits, &clock, &mut |line| log.push(line.to_string())).unwrap();
        assert!(log.iter().any(|line| line.starts_with("certificate ") && line.contains("example.test")), "{log:?}");
        assert!(log.iter().any(|line| line.starts_with("listening on https://127.0.0.1:")), "{log:?}");
        let (https, redirect) = (started.https_addr.unwrap(), started.redirect_addr.unwrap());

        let (answer, leaf) = secure_get(https, &first);
        assert!(answer.starts_with("HTTP/1.1 503 ") && answer.contains("Strict-Transport-Security"), "{answer}");
        assert_eq!(leaf, first.leaf_der);
        let moved = get(redirect, "/a");
        assert!(moved.starts_with("HTTP/1.1 421 "), "the redirect needs a Host that the certificate names: {moved}");
        let mut raw = TcpStream::connect(redirect).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        raw.write_all(b"GET /a HTTP/1.1\r\nHost: example.test\r\n\r\n").unwrap();
        let mut text = String::new();
        let _ = raw.read_to_string(&mut text);
        assert!(text.contains(&format!("Location: https://example.test:{}/a\r\n", https.port())), "{text}");

        // The rotation: the file changes, the next look takes it, the next handshake shows it.
        certs::import(&store, &certs::join_bundle(&second.chain_pem, &second.key_pem), &limits, Policy::Hybrid, NOW).unwrap();
        let (status, line) = started.keeper.as_ref().unwrap().look(&store, &limits, NOW + 30);
        assert_eq!(status.state, CertState::Serving);
        assert!(line.is_some());
        assert_eq!(secure_get(https, &first).1, second.leaf_der);
        assert!(started.keeper.as_ref().unwrap().certificates.handshakes().0 >= 2);
        started.stop();
    }

    #[test]
    fn a_proxy_with_https_and_no_certificate_yet_starts_and_says_what_is_missing() {
        let dir = TempDir::new("azproxy-serve");
        let store = Store::new(dir.path().join("state"));
        let clock: Clock = Arc::new(|| NOW);
        let mut log = Vec::new();
        let started = start(&store, &https_config(), &Limits::default(), &clock, &mut |line| log.push(line.to_string())).unwrap();
        let status = crate::certs::CertStatus::load(&store).unwrap().unwrap();
        assert_eq!(status.state, CertState::None);
        assert!(status.note.contains("azproxy cert"), "{}", status.note);
        let mut raw = TcpStream::connect(started.redirect_addr.unwrap()).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        raw.write_all(b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n").unwrap();
        let mut text = String::new();
        let _ = raw.read_to_string(&mut text);
        assert!(text.starts_with("HTTP/1.1 503 "), "{text}");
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
