use std::net::TcpListener;

use azul_storage::testing::TempDir;

use super::*;

fn lines(bytes: Vec<u8>) -> Vec<String> {
    String::from_utf8(bytes).unwrap().lines().map(str::to_string).collect()
}

#[test]
fn keygen_makes_the_key_once_and_prints_the_same_public_half_after() {
    let dir = TempDir::new("azproxy-commands");
    let root = dir.path().join("lib");
    let mut first = Vec::new();
    keygen(&root, &mut first).unwrap();
    let first = lines(first);
    assert_eq!(first.len(), 2);
    assert!(first[0].starts_with("BRIDGE_PUBLIC=") && first[0].len() == "BRIDGE_PUBLIC=".len() + 64, "{first:?}");
    assert_eq!(first[1], "AZ-STATE=changed");
    let mut second = Vec::new();
    keygen(&root, &mut second).unwrap();
    let second = lines(second);
    assert_eq!(second, [first[0].clone(), "AZ-STATE=unchanged".to_string()]);
    assert!(!first.join("\n").contains("slot"), "the secret is never printed");
    let key = Store::new(&root).bridge_key().unwrap();
    assert_eq!(format!("BRIDGE_PUBLIC={}", hex(&key.slot_public())), first[0]);
}

#[test]
fn print_unit_prints_the_unit_and_refuses_a_bad_root() {
    let mut out = Vec::new();
    print_unit("/var/lib/azproxy", &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("ReadWritePaths=/var/lib/azproxy\n"));
    assert_eq!(print_unit("relative", &mut Vec::new()).unwrap_err().exit, 64);
}

#[test]
fn probe_reads_the_status_of_whatever_answers_and_fails_when_nothing_does() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 512];
        let count = std::io::Read::read(&mut stream, &mut buffer).unwrap();
        assert!(buffer[..count].starts_with(b"GET /x HTTP/1.0\r\n"));
        stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\n\r\n").unwrap();
    });
    let mut out = Vec::new();
    probe("127.0.0.1", port, "/x", &mut out).unwrap();
    server.join().unwrap();
    assert_eq!(lines(out), ["AZ-HTTP=503"]);
    let none = probe("127.0.0.1", port, "/", &mut Vec::new()).unwrap_err();
    assert_eq!((none.exit, none.code.as_str()), (75, "no-answer"));
    assert_eq!(probe("127.0.0.1", 1, "no slash", &mut Vec::new()).unwrap_err().exit, 64);
}

#[test]
fn a_connection_that_answers_something_else_is_no_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 512];
        let _ = std::io::Read::read(&mut stream, &mut buffer).unwrap();
        stream.write_all(b"SSH-2.0-OpenSSH_9.0\r\n").unwrap();
    });
    let error = probe("127.0.0.1", port, "/", &mut Vec::new()).unwrap_err();
    server.join().unwrap();
    assert!(error.message.contains("not HTTP"), "{}", error.message);
}

#[test]
fn ago_says_the_largest_unit() {
    assert_eq!(ago(100, 90), "10 s ago");
    assert_eq!(ago(1000, 100), "15 min ago");
    assert_eq!(ago(80_000, 100), "22 h ago");
    assert_eq!(ago(100_000, 100), "1 d ago");
    assert_eq!(ago(1_000_000, 100), "11 d ago");
    assert_eq!(ago(5, 10), "0 s ago");
}

#[test]
fn status_prints_what_is_known_and_no_secret() {
    let dir = TempDir::new("azproxy-commands");
    let store = Store::new(dir.path());
    store.ensure().unwrap();
    let config = Config { root: dir.path().to_path_buf(), ..Config::default() };
    let mut out = Vec::new();
    status(&store, &config, 1000, &mut out).unwrap();
    let text = lines(out).join("\n");
    assert!(text.contains("listens on    127.0.0.1:8080") && text.contains("nothing yet: run azproxy follow LINK") && text.contains("no look yet"), "{text}");
    std::fs::write(store.place_file(), "azproxy-place 1\nlink /home/me/drive.json\nobject site.sdt\nfollow latest\n").unwrap();
    Status { checked: 940, state: State::Serving, version: 3, root: Some([5; 32]), note: "version 3 is live (4 files)".to_string() }.save(&store).unwrap();
    crate::status::save_publisher(&store, &[8; 32]).unwrap();
    keygen(dir.path(), &mut Vec::new()).unwrap();
    let mut out = Vec::new();
    status(&store, &config, 1000, &mut out).unwrap();
    let text = lines(out).join("\n");
    assert!(text.contains("connected to  site.sdt on a drive link"), "{text}");
    assert!(text.contains("state         serving, version 3, looked 1 min ago"), "{text}");
    assert!(text.contains(&hex(&[5; 32])) && text.contains(&hex(&[8; 32])), "{text}");
    assert!(!text.contains("home/me") && !text.contains("secret") && !text.contains("slot"), "{text}");
}

mod https {
    use super::*;
    use crate::{
        certs::{CertStatus, State as CertState},
        config::Https,
        tls::Policy,
    };

    fn config(dir: &TempDir) -> Config {
        Config { root: dir.path().to_path_buf(), https: Some(Https { bind: "0.0.0.0".to_string(), port: 443, redirect_port: Some(80), policy: Policy::Hybrid }), ..Config::default() }
    }

    fn text(store: &Store, config: &Config, now: u64) -> String {
        let mut out = Vec::new();
        status(store, config, now, &mut out).unwrap();
        lines(out).join("\n")
    }

    #[test]
    fn without_https_the_status_says_it_is_off_and_how_to_turn_it_on() {
        let dir = TempDir::new("azproxy-commands");
        let store = Store::new(dir.path());
        store.ensure().unwrap();
        let text = text(&store, &Config { root: dir.path().to_path_buf(), ..Config::default() }, 1000);
        assert!(text.contains("https         off: plain HTTP on this computer only (install --https-bind turns it on)"), "{text}");
        assert!(!text.contains("certificate"), "{text}");
    }

    #[test]
    fn with_https_the_status_says_where_it_listens_and_that_it_has_not_looked_yet() {
        let dir = TempDir::new("azproxy-commands");
        let store = Store::new(dir.path());
        store.ensure().unwrap();
        let text = text(&store, &config(&dir), 1000);
        assert!(text.contains("https         0.0.0.0:443, port 80 sends visitors to https; key exchange hybrid"), "{text}");
        assert!(text.contains("certificate   not looked at yet"), "{text}");
    }

    #[test]
    fn the_status_shows_the_certificate_its_days_the_note_and_the_handshakes_by_kind() {
        let dir = TempDir::new("azproxy-commands");
        let store = Store::new(dir.path());
        store.ensure().unwrap();
        let now = 1_800_000_000;
        let mut cert = CertStatus { checked: now - 60, state: CertState::Serving, sha256: Some([0xab; 32]), not_after: now + 74 * 86_400 + 5, names: vec!["a.test".to_string(), "b.test".to_string(), "c.test".to_string()], policy: Policy::Hybrid, hybrid: 12, classical: 3, note: String::new() };
        cert.save(&store).unwrap();
        let shown = text(&store, &config(&dir), now);
        assert!(shown.contains("certificate   serving, 74 days left (until "), "{shown}");
        assert!(shown.contains("a.test and 2 more, sha256 abababababababab"), "{shown}");
        assert!(shown.contains("handshakes    12 with a hybrid post-quantum key exchange, 3 with a classical one (a client that knows no post-quantum group gets a classical one)"), "{shown}");
        assert!(!shown.contains("cert note"), "{shown}");
        cert.state = CertState::Kept;
        cert.note = "the private key is not the key of the certificate".to_string();
        cert.classical = 0;
        cert.save(&store).unwrap();
        let shown = text(&store, &config(&dir), now);
        assert!(shown.contains("certificate   kept: the file holds one that was not taken, the old one serves, 74 days left"), "{shown}");
        assert!(shown.contains("cert note     the private key is not the key of the certificate"), "{shown}");
        assert!(shown.contains("12 with a hybrid post-quantum key exchange, 0 with a classical one\n") || shown.ends_with("0 with a classical one"), "{shown}");
        cert.state = CertState::None;
        cert.sha256 = None;
        cert.not_after = 0;
        cert.names.clear();
        cert.save(&store).unwrap();
        assert!(text(&store, &config(&dir), now).contains("certificate   none yet: put one in place with azproxy cert"));
    }

    #[test]
    fn a_damaged_certificate_status_is_a_config_failure() {
        let dir = TempDir::new("azproxy-commands");
        let store = Store::new(dir.path());
        store.ensure().unwrap();
        std::fs::write(store.certificate_file(), "not a status").unwrap();
        let mut out = Vec::new();
        assert_eq!(status(&store, &config(&dir), 1, &mut out).unwrap_err().exit, 78);
    }
}
