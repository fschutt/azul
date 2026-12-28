use std::net::TcpListener;

use azul_storage::testing::TempDir;

use super::*;
use crate::unit::Instance;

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
    assert_eq!(first.len(), 3);
    assert!(first[0].starts_with("BRIDGE_PUBLIC=") && first[0].len() == "BRIDGE_PUBLIC=".len() + 2 * Suite::DEFAULT.slot_public_bytes(), "{} characters", first[0].len());
    assert_eq!(first[1], format!("LINK_ID={}", crate::fixtures::link_of(&Store::new(&root))), "the key of the links is another one, and stays as well");
    assert_eq!(first[2], "AZ-STATE=changed");
    let mut second = Vec::new();
    keygen(&root, &mut second).unwrap();
    let second = lines(second);
    assert_eq!(second, [first[0].clone(), first[1].clone(), "AZ-STATE=unchanged".to_string()]);
    assert!(!first.join("\n").contains("slot") && !first.join("\n").contains("seed"), "the secret is never printed");
    let key = Store::new(&root).bridge_key().unwrap();
    assert_eq!(key.suite, Suite::DEFAULT, "a new key is made under the newest suite");
    assert_eq!(format!("BRIDGE_PUBLIC={}", hex(&key.slot_public())), first[0]);
}

#[test]
fn a_key_of_suite_one_is_announced_under_suite_three_and_nothing_else_changes() {
    let dir = TempDir::new("azproxy-commands");
    let root = dir.path().join("lib");
    let store = Store::new(&root);
    perm::make_private_dir(&root).unwrap();
    let old = BridgeKey::generate(Suite::V1, &mut azul_crypto::rng::OsRng).unwrap();
    perm::write_file(&store.bridge_key_file(), old.to_text().as_bytes(), 0o600, false).unwrap();
    store.link_key().unwrap();
    let mut out = Vec::new();
    keygen(&root, &mut out).unwrap();
    let out = lines(out);
    assert_eq!(out[2], "AZ-STATE=unchanged", "the key file stays what it was");
    let expected = Suite::DEFAULT.slot_public(&old.slot_secret).unwrap();
    assert_eq!(out[0], format!("BRIDGE_PUBLIC={}", hex(&expected)));
    assert_ne!(expected, old.slot_public(), "the public key of suite 3 is not the one of suite 1");
    assert_eq!(store.bridge_public().unwrap(), expected, "what the fingerprint of a record is made from");
    let again = store.bridge_key().unwrap();
    assert_eq!((again.suite, *again.slot_secret), (Suite::V1, *old.slot_secret), "the file is the one that was there");
}

#[test]
fn print_unit_prints_the_unit_and_refuses_a_bad_root() {
    let mut out = Vec::new();
    print_unit("/var/lib/azproxy", &Instance::default(), &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("ReadWritePaths=/var/lib/azproxy\n"));
    assert_eq!(print_unit("relative", &Instance::default(), &mut Vec::new()).unwrap_err().exit, 64);
}

#[test]
fn print_unit_of_an_instance_names_its_own_user_folder_and_settings() {
    let instance = Instance::new(Some("two")).unwrap();
    let mut out = Vec::new();
    print_unit("/var/lib/azproxy-two", &instance, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    for line in ["User=azproxy-two", "Group=azproxy-two", "ExecStart=/usr/local/bin/azproxy serve --config /etc/azproxy/azproxy-two.conf --root /var/lib/azproxy-two", "ReadWritePaths=/var/lib/azproxy-two"] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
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
    assert_eq!(lines(out), ["AZ-HTTP=503", "AZ-BYTES=0"]);
    let none = probe("127.0.0.1", port, "/", &mut Vec::new()).unwrap_err();
    assert_eq!((none.exit, none.code.as_str()), (75, "no-answer"));
    assert_eq!(probe("127.0.0.1", 1, "no slash", &mut Vec::new()).unwrap_err().exit, 64);
}

#[test]
fn probe_counts_the_bytes_of_a_page_behind_its_head() {
    for length in [0usize, 10, 4096, 100_000] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = std::io::Read::read(&mut stream, &mut [0u8; 512]).unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\nX: y\r\n\r\n").unwrap();
            stream.write_all(&vec![0xe4; length]).unwrap();
        });
        let mut out = Vec::new();
        probe("127.0.0.1", port, "/", &mut out).unwrap();
        server.join().unwrap();
        assert_eq!(lines(out), ["AZ-HTTP=200".to_string(), format!("AZ-BYTES={length}")]);
    }
}

/// The answers `script` (`+` good, `-` none), one every 200 ms; the restart is over before the answer number `sign`.
fn gap(script: &str, sign: usize) -> Gap {
    let at = std::cell::Cell::new(0);
    let start = std::time::Instant::now();
    let answers: Vec<char> = script.chars().collect();
    let mut good = || {
        let now = at.get();
        at.set(now + 1);
        Ok(answers.get(now).copied().unwrap_or('+') == '+')
    };
    gap_of(&mut good, &|| at.get() >= sign, &mut |_| {}, &mut || start + GAP_EVERY * u32::try_from(at.get()).unwrap()).unwrap()
}

#[test]
fn the_gap_of_a_restart_is_counted_until_ten_answers_are_good_again() {
    assert_eq!(gap("+++---", 4), Gap { asked: 16, failed: 3, longest: Duration::from_millis(800) });
    // good answers from before the restart do not end it
    assert_eq!(gap("++++++++++++++++++++-", 20), Gap { asked: 31, failed: 1, longest: Duration::from_millis(400) });
    let never = gap(&"-".repeat(10_000), 0);
    assert_eq!(never.asked, never.failed);
    assert!(never.longest >= GAP_AFTER && never.longest <= GAP_AFTER + GAP_EVERY * 2);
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

fn show(proxy: &Store, config: &Config, now: u64, only: Option<&str>) -> String {
    show_with(proxy, config, &Limits::default(), now, only)
}

fn show_with(proxy: &Store, config: &Config, limits: &Limits, now: u64, only: Option<&str>) -> String {
    let mut out = Vec::new();
    status(proxy, config, limits, now, only, &mut out).unwrap();
    lines(out).join("\n")
}

#[test]
fn status_prints_what_is_known_and_no_secret() {
    let dir = TempDir::new("azproxy-commands");
    let proxy = Store::new(dir.path());
    let config = Config { root: dir.path().to_path_buf(), ..Config::default() };
    let text = show(&proxy, &config, 1000, None);
    assert!(text.contains("listens on    127.0.0.1:8080") && text.contains("sites         0 (at most 16, setting sites)") && text.contains("none yet: run azproxy follow LINK --site HOST"), "{text}");
    let store = proxy.ensure_site("a.test").unwrap();
    let text = show(&proxy, &config, 1000, None);
    assert!(text.contains("site          a.test") && text.contains("nothing yet: run azproxy follow LINK --site a.test") && text.contains("no look yet"), "{text}");
    std::fs::write(store.place_file(), "azproxy-place 1\nlink /home/me/drive.json\nobject site.sdt\nfollow latest\n").unwrap();
    Status { checked: 940, state: State::Serving, version: 3, root: Some([5; 32]), note: "version 3 is live (4 files)".to_string() }.save(&store).unwrap();
    crate::status::save_publisher(&store, &[8; 32]).unwrap();
    keygen(dir.path(), &mut Vec::new()).unwrap();
    let text = show(&proxy, &config, 1000, None);
    assert!(text.contains("connected to  site.sdt on a drive link"), "{text}");
    assert!(text.contains("state         serving, version 3, looked 1 min ago"), "{text}");
    assert!(text.contains(&hex(&[5; 32])) && text.contains(&hex(&[8; 32])), "{text}");
    assert!(!text.contains("home/me") && !text.contains("secret") && !text.contains("slot"), "{text}");
}

#[test]
fn the_connections_that_are_open_are_shown_while_the_proxy_counts_them() {
    let dir = TempDir::new("azproxy-commands");
    let proxy = Store::new(dir.path());
    let config = Config { root: dir.path().to_path_buf(), ..Config::default() };
    assert!(!show(&proxy, &config, 1000, None).contains("connections"), "no count yet");
    crate::status::Connections { checked: 990, open: 5, addresses: vec![("203.0.113.7".to_string(), 3), ("2001:db8::/64".to_string(), 2)] }.save(&proxy).unwrap();
    let text = show(&proxy, &config, 1000, None);
    assert!(text.contains("connections   5 open now (at most 10000 for each listener, setting connections); the address with the most is 203.0.113.7 with 3 (no cap for one address: setting per-address)"), "{text}");
    let capped = Config { root: dir.path().to_path_buf(), ..Config::default() };
    let mut limits = Limits::default();
    limits.set("per-address", "8").unwrap();
    let text = show_with(&proxy, &capped, &limits, 1000, None);
    assert!(text.contains("(at most 8 for one address, setting per-address)"), "{text}");
    assert!(!show(&proxy, &config, 2000, None).contains("connections"), "the count of a proxy that stopped is not shown");
}

#[test]
fn every_site_has_its_own_block_and_a_named_site_is_the_only_one_shown() {
    let dir = TempDir::new("azproxy-commands");
    let proxy = Store::new(dir.path());
    let config = Config { root: dir.path().to_path_buf(), ..Config::default() };
    let (a, b) = (proxy.ensure_site("a.test").unwrap(), proxy.ensure_site("b.test").unwrap());
    Status { checked: 900, state: State::Serving, version: 1, root: Some([1; 32]), note: "first".to_string() }.save(&a).unwrap();
    Status { checked: 900, state: State::Refused, version: 7, root: Some([2; 32]), note: "second".to_string() }.save(&b).unwrap();
    let all = show(&proxy, &config, 1000, None);
    assert!(all.contains("sites         2 (at most 16, setting sites); memory for the pages 2048 MiB, 131072 KiB for each site at most"), "{all}");
    let (first, second) = (all.find("site          a.test").unwrap(), all.find("site          b.test").unwrap());
    assert!(first < second && all[first..second].contains("note          first") && all[second..].contains("state         refused, version 7"), "{all}");
    let only = show(&proxy, &config, 1000, Some("b.test"));
    assert!(only.contains("site          b.test") && !only.contains("a.test") && !only.contains("note          first"), "{only}");
    let mut out = Vec::new();
    let unknown = status(&proxy, &config, &Limits::default(), 1, Some("c.test"), &mut out).unwrap_err();
    assert_eq!(unknown.exit, 64);
    assert!(unknown.message.contains("no site c.test") && unknown.message.contains("a.test, b.test"), "{}", unknown.message);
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

    fn text(proxy: &Store, config: &Config, now: u64) -> String {
        super::show(proxy, config, now, None)
    }

    #[test]
    fn without_https_the_status_says_it_is_off_and_how_to_turn_it_on() {
        let dir = TempDir::new("azproxy-commands");
        let proxy = Store::new(dir.path());
        proxy.ensure_site("a.test").unwrap();
        let text = text(&proxy, &Config { root: dir.path().to_path_buf(), ..Config::default() }, 1000);
        assert!(text.contains("https         off: plain HTTP on this computer only (install --https-bind turns it on)"), "{text}");
        assert!(!text.contains("certificate"), "{text}");
    }

    #[test]
    fn with_https_the_status_says_where_it_listens_and_that_it_has_not_looked_yet() {
        let dir = TempDir::new("azproxy-commands");
        let proxy = Store::new(dir.path());
        proxy.ensure_site("a.test").unwrap();
        let text = text(&proxy, &config(&dir), 1000);
        assert!(text.contains("https         0.0.0.0:443, port 80 sends visitors to https; key exchange hybrid"), "{text}");
        assert!(text.contains("certificate   not looked at yet"), "{text}");
    }

    #[test]
    fn the_status_shows_the_certificate_its_days_the_note_and_the_handshakes_by_kind() {
        let dir = TempDir::new("azproxy-commands");
        let proxy = Store::new(dir.path());
        let store = proxy.ensure_site("a.test").unwrap();
        let now = 1_800_000_000;
        let mut cert = CertStatus { checked: now - 60, state: CertState::Serving, sha256: Some([0xab; 32]), not_after: now + 74 * 86_400 + 5, names: vec!["a.test".to_string(), "b.test".to_string(), "c.test".to_string()], policy: Policy::Hybrid, hybrid: 12, classical: 3, note: String::new() };
        cert.save(&store).unwrap();
        let shown = text(&proxy, &config(&dir), now);
        assert!(shown.contains("certificate   serving, 74 days left (until "), "{shown}");
        assert!(shown.contains("a.test and 2 more, sha256 abababababababab"), "{shown}");
        assert!(shown.contains("handshakes    12 with a hybrid post-quantum key exchange, 3 with a classical one, as of the last look 1 min ago. A client that knows no post-quantum group gets a classical one"), "{shown}");
        assert!(!shown.contains("cert note"), "{shown}");
        cert.state = CertState::Kept;
        cert.note = "the private key is not the key of the certificate".to_string();
        cert.classical = 0;
        cert.save(&store).unwrap();
        let shown = text(&proxy, &config(&dir), now);
        assert!(shown.contains("certificate   kept: the file holds one that was not taken, the old one serves, 74 days left"), "{shown}");
        assert!(shown.contains("cert note     the private key is not the key of the certificate"), "{shown}");
        assert!(shown.contains("12 with a hybrid post-quantum key exchange, 0 with a classical one, as of the last look 1 min ago\n"), "{shown}");
        cert.state = CertState::SelfSigned;
        cert.save(&store).unwrap();
        assert!(text(&proxy, &config(&dir), now).contains("certificate   self-signed: made by this server until a certificate is in place, a.test and 2 more"));
        cert.state = CertState::None;
        cert.sha256 = None;
        cert.not_after = 0;
        cert.names.clear();
        cert.save(&store).unwrap();
        assert!(text(&proxy, &config(&dir), now).contains("certificate   none yet: put one in place with azproxy cert"));
    }

    #[test]
    fn a_site_that_is_kept_by_acme_says_how_its_renewal_stands_on_the_line_cert_note_as_of_now() {
        use crate::acme_site::{Outcome, Settings, State as AcmeState};
        let dir = TempDir::new("azproxy-commands");
        let proxy = Store::new(dir.path());
        let store = proxy.ensure_site("a.test").unwrap();
        let now = 1_800_000_000;
        let cert = CertStatus { checked: now - 60, state: CertState::None, sha256: None, not_after: 0, names: Vec::new(), policy: Policy::Hybrid, hybrid: 0, classical: 0, note: "the file's own note".to_string() };
        cert.save(&store).unwrap();
        let shown = text(&proxy, &config(&dir), now);
        assert!(shown.contains("cert note     the file's own note") && !shown.contains("authority"), "a site that a person keeps has the note of the file: {shown}");
        let settings = Settings { directory: crate::acme::LETS_ENCRYPT.to_string(), contact: None, terms: None, way: crate::acme_site::Way::Http, names: Vec::new() };
        azdrive_cli::tools::perm::write_file(&store.acme_file(), settings.to_text().as_bytes(), 0o600, true).unwrap();
        let shown = text(&proxy, &config(&dir), now);
        assert!(shown.contains("cert note     no certificate yet: this proxy asks the authority for one now.") && !shown.contains("the file's own note"), "{shown}");
        AcmeState { outcome: Outcome::Failed, tried: now - 100, failures: 2, since: now - 3600, next: now + 7200, said: "the authority said no".to_string(), ..AcmeState::never() }.save(&store).unwrap();
        let shown = text(&proxy, &config(&dir), now);
        assert!(shown.contains("cert note     URGENT: no certificate. The authority did not give one 2 times since "), "{shown}");
        assert!(shown.contains("; last: \"the authority said no\". Next try in 2 h."), "{shown}");
        AcmeState { outcome: Outcome::Limit, tried: now - 100, next: now + 86_400, said: "too many certificates".to_string(), ..AcmeState::never() }.save(&store).unwrap();
        let shown = text(&proxy, &config(&dir), now);
        assert!(shown.contains("cert note     no certificate yet: waiting for the CA's weekly limit; last: \"too many certificates\"."), "{shown}");
    }

    #[test]
    fn a_damaged_certificate_status_is_a_config_failure() {
        let dir = TempDir::new("azproxy-commands");
        let proxy = Store::new(dir.path());
        let store = proxy.ensure_site("a.test").unwrap();
        std::fs::write(store.certificate_file(), "not a status").unwrap();
        let mut out = Vec::new();
        assert_eq!(status(&proxy, &config(&dir), &Limits::default(), 1, None, &mut out).unwrap_err().exit, 78);
    }
}
