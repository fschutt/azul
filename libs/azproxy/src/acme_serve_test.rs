//! The tests of `acme_serve.rs`: the loop of a proxy that keeps its certificates by ACME, against the authority of `ca_test.rs`, with a
//! clock that the test sets and the answer of the proxy to the authority being the code of `acme_site.rs` itself (the fake authority
//! asks the `Responder` of each server, as a real one asks the listener on port 80).

use std::sync::{atomic::AtomicBool, Arc, Mutex};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::{testing::TempDir, HttpCall, HttpReply};

use super::*;
use crate::{
    acme_site::{note_of_site, Responder, Wanted, DAY},
    ca::{ca, Ca, Prover, SharedCa, Zone, DIRECTORY, HOST, NOW},
    pki,
};

fn no_sleep(_: u64) {}

fn account() -> Es256Key {
    Es256Key::from_secret(&[7u8; 32]).unwrap()
}

fn settings() -> Settings {
    Settings { directory: DIRECTORY.to_string(), contact: None, terms: Some("https://ca.test/terms.pdf".to_string()), way: crate::acme_site::Way::Http, names: Vec::new() }
}

/// A server that the owner's command has set up: the account key and its thumbprint, the settings of the site.
fn server(dir: &TempDir, name: &str) -> Store {
    let proxy = Store::new(dir.path().join(name));
    let site = proxy.ensure_site(HOST).unwrap();
    perm::make_private_dir(&proxy.acme_dir()).unwrap();
    perm::write_file(&proxy.acme_account_file(), acme::key_pem(&account()).as_bytes(), 0o600, true).unwrap();
    perm::write_file(&proxy.acme_thumbprint_file(), format!("{}\n", acme::thumbprint(&account())).as_bytes(), 0o600, true).unwrap();
    perm::write_file(&site.acme_file(), settings().to_text().as_bytes(), 0o600, true).unwrap();
    proxy
}

/// An authority whose proof asks the servers' answers: the first server that answers wins (the authority reaches any of them).
fn authority_of(servers: &[&Store]) -> Arc<Ca> {
    let zone: Zone = Arc::new(Mutex::new(Vec::new()));
    let made = Arc::new(ca(&zone));
    let responders: Vec<Responder> = servers.iter().map(|server| Responder::new(server)).collect();
    let prover: Prover = Arc::new(move |host, token| responders.iter().find_map(|responder| responder.answer(host, token)));
    made.with(|state| {
        state.http_prover = Some(prover);
        state.valid = (NOW - DAY, NOW + 89 * DAY);
    });
    made
}

/// One pass of a proxy at the time `now`: the lines of its log.
fn pass(proxy: &Store, authority: &Arc<Ca>, limits: &Limits, now: u64, seed: u8) -> Vec<String> {
    let handle = Arc::clone(authority);
    let connect = move |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Ok(Box::new(SharedCa(Arc::clone(&handle)))) };
    let mut log = Vec::new();
    let renewer = Renewer { proxy, limits, connect: &connect, sleep: &no_sleep };
    renewer.pass(now, &mut SeqRng::counting(seed, 4096), &mut |line| log.push(line.to_string()));
    log
}

fn site_of(proxy: &Store) -> Store {
    proxy.site(HOST).unwrap()
}

/// Puts a certificate for the host in the folder of the site: it was valid `valid`.
fn certificate_in(proxy: &Store, valid: (u64, u64), seed: u8) -> Vec<u8> {
    let pki = pki::make(&[HOST], valid, seed);
    let bundle = certs::join_bundle(&pki.chain_pem, &pki.key_pem);
    let site = site_of(proxy);
    perm::make_private_dir(&site.tls_dir()).unwrap();
    perm::write_file(&site.bundle_file(), &bundle, 0o600, true).unwrap();
    bundle
}

fn limits() -> Limits {
    Limits::default()
}

#[test]
fn a_site_without_a_certificate_asks_the_authority_and_the_certificate_is_put_in_place() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log[0].starts_with("www.example.test: asking ca.test for a certificate: there is no certificate yet"), "{log:?}");
    assert!(log[1].starts_with("www.example.test: certificate issued: 89 days, put in place as "), "{log:?}");
    assert!(authority.problems().is_empty(), "{:?}", authority.problems());
    let site = site_of(&proxy);
    let bytes = std::fs::read(site.bundle_file()).unwrap();
    let loaded = certs::check(&bytes, &limits(), Policy::Hybrid, NOW, Some(HOST)).unwrap();
    assert!(loaded.names_host(HOST));
    let state = State::load(&site);
    assert_eq!((state.outcome, state.tried, state.issued, state.failures), (acme_site::Outcome::Issued, NOW, NOW, 0));
    assert_eq!(authority.state.lock().unwrap().orders, 1);
    let again = pass(&proxy, &authority, &limits(), NOW + 60, 2);
    assert!(again.is_empty(), "a certificate with 90 days left is left alone: {again:?}");
    assert_eq!(authority.state.lock().unwrap().orders, 1);
}

#[test]
fn a_server_that_takes_the_certificate_does_not_ask_at_its_place_in_the_window_and_asks_a_week_before_the_end() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "taker");
    let site = site_of(&proxy);
    perm::write_file(&site.acme_orderer_file(), b"web2\n", 0o600, true).unwrap();
    // 12 days left of 90: a server that orders for itself has its place in the window behind it (a third of the life is 30 days, and the
    // place is within the first two weeks of those)
    let valid = (NOW - 78 * DAY, NOW + 12 * DAY);
    certificate_in(&proxy, valid, 3);
    let alone = server(&dir, "alone");
    certificate_in(&alone, valid, 3);
    let log = pass(&alone, &authority_of(&[&alone]), &limits(), NOW, 4);
    assert!(log.iter().any(|line| line.contains("the certificate has come to its renewal point")), "{log:?}");
    let authority = authority_of(&[&proxy]);
    let log = pass(&proxy, &authority, &limits(), NOW, 4);
    assert!(log.is_empty(), "the server that takes it waits for the certificate of web2: {log:?}");
    assert_eq!(authority.state.lock().unwrap().orders, 0);
    let log = pass(&proxy, &authority, &limits(), NOW + 5 * DAY - 60, 5);
    assert!(log.is_empty(), "one minute before the last chance: {log:?}");
    let log = pass(&proxy, &authority, &limits(), NOW + 6 * DAY, 6);
    assert!(log.iter().any(|line| line.contains("asking ca.test for a certificate: the certificate has come to its renewal point")), "within the day after that, at a time of its own, it asks: {log:?}");
    assert_eq!(authority.state.lock().unwrap().orders, 1);
}

#[test]
fn a_server_that_takes_the_certificate_and_has_none_asks_as_a_server_that_orders_for_itself() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "taker");
    perm::write_file(&site_of(&proxy).acme_orderer_file(), b"web2\n", 0o600, true).unwrap();
    let authority = authority_of(&[&proxy]);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log.iter().any(|line| line.contains("there is no certificate yet")), "{log:?}");
    assert_eq!(authority.state.lock().unwrap().orders, 1);
}

#[test]
fn the_status_note_of_a_server_that_takes_the_certificate_says_who_orders() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "taker");
    let site = site_of(&proxy);
    perm::write_file(&site.acme_orderer_file(), b"web2\n", 0o600, true).unwrap();
    certificate_in(&proxy, (NOW - 10 * DAY, NOW + 80 * DAY), 3);
    let held = acme_site::held_of_site(&site, HOST, &limits(), NOW);
    let sentence = note_of_site(&site, &limits(), NOW, held.as_ref()).unwrap();
    assert!(sentence.contains("web2 orders this certificate"), "{sentence}");
}

#[test]
fn the_files_are_private_and_the_account_key_is_in_no_line_of_the_log_nor_in_the_state() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    let site = site_of(&proxy);
    let shown = format!("{}\n{}", log.join("\n"), std::fs::read_to_string(site.acme_state_file()).unwrap());
    let key = acme::key_pem(&account());
    for line in key.lines() {
        assert!(!shown.contains(line), "a line of the account key is shown: {line}");
    }
    assert!(!shown.contains("PRIVATE KEY"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&site.bundle_file()), 0o600);
        assert_eq!(mode(&site.tls_dir()), 0o700);
        assert_eq!(mode(&site.acme_state_file()), 0o600);
        assert_eq!(mode(&proxy.acme_account_file()), 0o600);
        assert_eq!(mode(&proxy.acme_dir()), 0o700);
    }
}

#[test]
fn the_authority_may_ask_any_server_of_the_network_and_one_that_cannot_answer_fails_the_order() {
    let dir = TempDir::new("azproxy-acme-serve");
    let first = server(&dir, "one");
    let second = server(&dir, "two");
    // The authority reaches the second server only: the first, which orders, is not asked. The answer is the same everywhere.
    let authority = authority_of(&[&second]);
    let log = pass(&first, &authority, &limits(), NOW, 1);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    // A server that has no settings and no account answers nothing: the order of another server, which the authority asks it for, fails
    // with the authority's words and is tried again after an hour.
    let bare = Store::new(dir.path().join("three"));
    bare.ensure_site(HOST).unwrap();
    let silent = authority_of(&[&bare]);
    let fresh = server(&dir, "four");
    let log = pass(&fresh, &silent, &limits(), NOW, 4);
    assert!(log.iter().any(|line| line.contains("no certificate:") && line.contains("Invalid response: 404")), "{log:?}");
    let state = State::load(&site_of(&fresh));
    assert_eq!((state.outcome, state.failures), (acme_site::Outcome::Failed, 1));
    assert!((NOW + 3600..NOW + 4500).contains(&state.next), "an hour, and up to a quarter of it more: {}", state.next);
}

#[test]
fn a_try_that_gets_no_answer_ends_with_a_line_that_says_so_and_waits_before_the_next() {
    struct Silent;
    impl Transport for Silent {
        fn send(&self, _: &HttpCall) -> Result<HttpReply, String> {
            Err("timeout: global".to_string())
        }
    }
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let silent = |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Ok(Box::new(Silent)) };
    let mut log = Vec::new();
    Renewer { proxy: &proxy, limits: &limits(), connect: &silent, sleep: &no_sleep }.pass(NOW, &mut SeqRng::counting(1, 4096), &mut |line| log.push(line.to_string()));
    assert_eq!(log.len(), 2, "the line that says what is asked is followed by the line that says how it went: {log:?}");
    assert!(log[0].contains(": asking ca.test for a certificate"), "{log:?}");
    assert!(log[1].contains(": no certificate: ca.test: waiting for the directory of the authority: no answer in 30 s (try 1 since "), "{log:?}");
    let state = State::load(&site_of(&proxy));
    assert_eq!((state.outcome, state.failures), (acme_site::Outcome::Failed, 1));
    assert!((NOW + 3600..NOW + 4500).contains(&state.next), "an hour, and up to a quarter of it more: {}", state.next);
    let mut later = Vec::new();
    Renewer { proxy: &proxy, limits: &limits(), connect: &silent, sleep: &no_sleep }.pass(NOW + 100, &mut SeqRng::counting(2, 4096), &mut |line| later.push(line.to_string()));
    assert!(later.is_empty(), "nothing before the wait is over: {later:?}");
}

#[test]
fn a_failed_try_is_tried_again_after_the_wait_and_a_success_clears_the_failures() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let down = |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Err("connection refused".to_string()) };
    let mut log = Vec::new();
    Renewer { proxy: &proxy, limits: &limits(), connect: &down, sleep: &no_sleep }.pass(NOW, &mut SeqRng::counting(1, 4096), &mut |line| log.push(line.to_string()));
    assert!(log[1].contains("no certificate: the connection to the authority cannot be made: connection refused (try 1 since "), "{log:?}");
    let site = site_of(&proxy);
    let state = State::load(&site);
    assert_eq!((state.outcome, state.failures), (acme_site::Outcome::Failed, 1));
    assert!((NOW + 3600..NOW + 4500).contains(&state.next), "an hour, and up to a quarter of it more: {}", state.next);
    assert!(pass(&proxy, &authority, &limits(), NOW + 100, 2).is_empty(), "nothing before the wait is over");
    assert_eq!(authority.state.lock().unwrap().orders, 0);
    let log = pass(&proxy, &authority, &limits(), NOW + 4500, 3);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    let state = State::load(&site);
    assert_eq!((state.outcome, state.failures, state.issued), (acme_site::Outcome::Issued, 0, NOW + 4500));
    let said = note_of_site(&site, &limits(), NOW + 4500, acme_site::held_of_site(&site, HOST, &limits(), NOW + 4500).as_ref()).unwrap();
    assert!(said.contains("renews it by itself"), "{said}");
}

#[test]
fn a_rate_limit_is_waited_out_and_is_no_failure_and_the_status_says_so() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    authority.with(|state| {
        state.rate_limited = true;
        state.rate_limit_retry_after = Some("172800");
    });
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log[1].starts_with("www.example.test: the authority's limit: "), "{log:?}");
    let site = site_of(&proxy);
    let state = State::load(&site);
    assert_eq!((state.outcome, state.failures, state.next), (acme_site::Outcome::Limit, 0, NOW + 2 * DAY), "the wait is the authority's own");
    let said = note_of_site(&site, &limits(), NOW, None).unwrap();
    assert!(said.starts_with("no certificate yet: waiting for the CA's weekly limit"), "{said}");
    let (words, failing) = acme_site::short_of_site(&site, NOW).unwrap();
    assert_eq!((words.as_str(), failing), ("waiting for the CA's weekly limit", false), "a waiting server is not a row to look at");
    assert!(pass(&proxy, &authority, &limits(), NOW + DAY, 2).is_empty());
    authority.with(|state| state.rate_limited = false);
    let log = pass(&proxy, &authority, &limits(), NOW + 2 * DAY, 3);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
}

#[test]
fn a_certificate_that_has_come_to_its_renewal_point_is_asked_for_again_with_a_new_key() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let old = certificate_in(&proxy, (NOW - 80 * DAY, NOW + 10 * DAY), 5);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log[0].contains("the certificate has come to its renewal point"), "{log:?}");
    let new = std::fs::read(site_of(&proxy).bundle_file()).unwrap();
    assert_ne!(new, old);
    let loaded = certs::check(&new, &limits(), Policy::Hybrid, NOW, Some(HOST)).unwrap();
    assert_eq!(loaded.days_left(NOW), 89);
    let state = State::load(&site_of(&proxy));
    assert_eq!((state.outcome, state.issued), (acme_site::Outcome::Issued, NOW));
}

#[test]
fn a_certificate_with_time_left_is_not_asked_for_and_renew_days_sets_the_point() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    certificate_in(&proxy, (NOW - 40 * DAY, NOW + 50 * DAY), 5);
    assert!(pass(&proxy, &authority, &limits(), NOW, 1).is_empty(), "50 of 90 days left: not yet");
    assert_eq!(authority.state.lock().unwrap().orders, 0);
    let mut sixty = limits();
    sixty.renew_days = 60;
    let log = pass(&proxy, &authority, &sixty, NOW + 5 * DAY, 2);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "renew-days 60 and 45 days left (the first try is at most a week before the end): {log:?}");
}

#[test]
fn the_window_of_the_authority_is_asked_for_once_and_decides_the_time_when_it_has_come() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    authority.with(|state| {
        state.ari = true;
        state.ari_window = Some(("2027-01-20T00:00:00Z", "2027-01-21T00:00:00Z"));
    });
    certificate_in(&proxy, (NOW - 10 * DAY, NOW + 80 * DAY), 6);
    let id = acme::certificate_id(&pki::authority_key_of(6), &[2]);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].starts_with("www.example.test: the authority suggests renewing between 2027-01-20 00:00 UTC and 2027-01-21 00:00 UTC"), "{log:?}");
    assert!(authority.log().contains(&format!("GET /renewal/{id}")), "{:?}", authority.log());
    let asked = authority.log().iter().filter(|line| line.starts_with("GET /renewal/")).count();
    assert!(pass(&proxy, &authority, &limits(), NOW + 3600, 2).is_empty());
    assert_eq!(authority.log().iter().filter(|line| line.starts_with("GET /renewal/")).count(), asked, "the answer is kept until its own time to look again");
    let start = crate::der::rfc3339("2027-01-20T00:00:00Z").unwrap();
    let log = pass(&proxy, &authority, &limits(), start - 3600 - 10, 3);
    assert!(!log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    let log = pass(&proxy, &authority, &limits(), start + DAY + 10, 4);
    assert!(log.iter().any(|line| line.contains("the certificate has come to its renewal point")), "after the end of the window the server asks: {log:?}");
    let state = State::load(&site_of(&proxy));
    assert_eq!(state.outcome, acme_site::Outcome::Issued);
}

#[test]
fn renew_days_is_the_persons_word_and_the_window_is_not_asked_for() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    authority.with(|state| {
        state.ari = true;
        state.ari_window = Some(("2027-01-20T00:00:00Z", "2027-01-21T00:00:00Z"));
    });
    certificate_in(&proxy, (NOW - 10 * DAY, NOW + 80 * DAY), 6);
    let mut thirty = limits();
    thirty.renew_days = 30;
    assert!(pass(&proxy, &authority, &thirty, NOW, 1).is_empty());
    assert!(!authority.log().iter().any(|line| line.contains("renewal")), "{:?}", authority.log());
}

#[test]
fn a_request_for_a_certificate_now_is_taken_once_and_a_limit_holds_it_back() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    certificate_in(&proxy, (NOW - 10 * DAY, NOW + 80 * DAY), 6);
    let site = site_of(&proxy);
    perm::write_file(&site.acme_now_file(), b"", 0o600, true).unwrap();
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log[0].contains("it was asked for"), "{log:?}");
    assert!(!site.acme_now_file().exists(), "the request is taken away when it is read");
    assert!(pass(&proxy, &authority, &limits(), NOW + 60, 2).is_empty(), "and it is one request, not a standing order");
    authority.with(|state| {
        state.rate_limited = true;
        state.rate_limit_retry_after = Some("7200");
    });
    perm::write_file(&site.acme_now_file(), b"", 0o600, true).unwrap();
    let log = pass(&proxy, &authority, &limits(), NOW + 120, 3);
    assert!(log.iter().any(|line| line.contains("the authority's limit")), "{log:?}");
    perm::write_file(&site.acme_now_file(), b"", 0o600, true).unwrap();
    assert!(pass(&proxy, &authority, &limits(), NOW + 600, 4).is_empty(), "asking again would only be refused again");
    assert!(site.acme_now_file().exists(), "the request waits for the limit");
}

#[test]
fn the_first_try_is_held_back_by_the_hold_file_for_ten_minutes_and_only_when_it_says_a_time_that_can_be() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let site = site_of(&proxy);
    perm::write_file(&site.acme_hold_file(), format!("{NOW}\n").as_bytes(), 0o600, true).unwrap();
    assert!(held_back(&site, NOW) && held_back(&site, NOW + HOLD_SECONDS - 1));
    assert!(!held_back(&site, NOW + HOLD_SECONDS), "the hold ends by itself: a command that never finished does not keep a server from asking");
    assert!(pass(&proxy, &authority, &limits(), NOW + 10, 1).is_empty(), "a server that is held asks nothing");
    assert_eq!(authority.state.lock().unwrap().orders, 0);
    assert!(!held_back(&site, NOW - 1), "a time in the future holds nothing back");
    for bad in ["", "soon\n", "-5\n", "99999999999999999999999"] {
        perm::write_file(&site.acme_hold_file(), bad.as_bytes(), 0o600, true).unwrap();
        assert!(!held_back(&site, NOW), "{bad:?}");
    }
    std::fs::remove_file(site.acme_hold_file()).unwrap();
    assert!(pass(&proxy, &authority, &limits(), NOW + 20, 2).iter().any(|line| line.contains("certificate issued")), "the hold is gone: the server asks");
}

#[test]
fn settings_that_are_damaged_are_a_failed_state_with_the_reason_said_once() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let site = site_of(&proxy);
    perm::write_file(&site.acme_file(), b"azproxy-acme 1\ndirectory http://plain.test/\n", 0o600, true).unwrap();
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].contains("the ACME settings are not usable"), "{log:?}");
    assert_eq!(State::load(&site).outcome, acme_site::Outcome::Failed);
    assert!(pass(&proxy, &authority, &limits(), NOW + 10, 2).is_empty(), "the same words are not written again at every pass");
    assert_eq!(authority.state.lock().unwrap().orders, 0);
}

#[test]
fn a_proxy_without_the_account_key_says_which_command_makes_it() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    std::fs::remove_file(proxy.acme_account_file()).unwrap();
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log.iter().any(|line| line.contains("azproxy cert www.example.test --acme")), "{log:?}");
    assert_eq!(authority.state.lock().unwrap().orders, 0, "nothing was sent without the key");
    assert_eq!(State::load(&site_of(&proxy)).outcome, acme_site::Outcome::Failed);
}

#[test]
fn a_certificate_of_another_host_than_the_site_is_not_taken() {
    struct Wrong(Arc<Ca>);
    impl Transport for Wrong {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            let mut reply = self.0.send(call)?;
            if call.url.ends_with("/cert/1") {
                reply.body = pki::make(&["other.example.test"], pki::LONG, 1).chain_pem;
            }
            Ok(reply)
        }
    }
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let handle = Arc::clone(&authority);
    let connect = move |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Ok(Box::new(Wrong(Arc::clone(&handle)))) };
    let mut log = Vec::new();
    Renewer { proxy: &proxy, limits: &limits(), connect: &connect, sleep: &no_sleep }.pass(NOW, &mut SeqRng::counting(1, 4096), &mut |line| log.push(line.to_string()));
    assert!(log.iter().any(|line| line.contains("no certificate:")), "{log:?}");
    assert!(!site_of(&proxy).bundle_file().exists(), "a certificate that would not serve is not put in place");
}

#[test]
fn six_servers_that_order_for_the_same_name_and_the_sixth_waits_for_the_weekly_limit() {
    let dir = TempDir::new("azproxy-acme-serve");
    let servers: Vec<Store> = (0..6).map(|n| server(&dir, &format!("s{n}"))).collect();
    let authority = authority_of(&servers.iter().collect::<Vec<_>>());
    for (n, proxy) in servers.iter().enumerate() {
        if n == 5 {
            authority.with(|state| {
                state.rate_limited = true;
                state.rate_limit_retry_after = Some("86400");
            });
        }
        let log = pass(proxy, &authority, &limits(), NOW, u8::try_from(n).unwrap() + 1);
        let issued = log.iter().any(|line| line.contains("certificate issued"));
        assert_eq!(issued, n < 5, "server {n}: {log:?}");
    }
    let last = site_of(&servers[5]);
    assert_eq!(State::load(&last).outcome, acme_site::Outcome::Limit);
    let said = note_of_site(&last, &limits(), NOW, None).unwrap();
    assert!(said.contains("waiting for the CA's weekly limit") && said.contains("Next try in 24 h"), "{said}");
    authority.with(|state| state.rate_limited = false);
    let log = pass(&servers[5], &authority, &limits(), NOW + DAY, 9);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "it asks again by itself: {log:?}");
}

#[test]
fn the_loop_runs_a_pass_and_stops_when_it_is_told_to() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let handle = Arc::clone(&authority);
    let connect = move |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Ok(Box::new(SharedCa(Arc::clone(&handle)))) };
    let renewer = Renewer { proxy: &proxy, limits: &limits(), connect: &connect, sleep: &no_sleep };
    let stop = AtomicBool::new(false);
    let clock: Clock = Arc::new(|| NOW);
    let mut lines = Vec::new();
    renewer.run(&clock, &stop, &mut |line| {
        lines.push(line.to_string());
        if line.contains("certificate issued") {
            stop.store(true, Ordering::SeqCst);
        }
    });
    assert!(lines.iter().any(|line| line.contains("certificate issued")), "{lines:?}");
    let before = authority.log().len();
    renewer.run(&clock, &stop, &mut |_| {});
    assert_eq!(authority.log().len(), before, "a loop that is told to stop first does nothing");
}

#[test]
fn the_transport_to_a_real_authority_is_made_for_an_address_and_not_for_words() {
    assert!(connect_real("https://acme-v02.api.letsencrypt.org/directory", NOW, None).is_ok());
    assert!(connect_real("no address", NOW, None).is_err());
    assert!(connect_real("https://acme-v02.api.letsencrypt.org/directory", NOW, Some(std::path::Path::new("/nonexistent/roots.pem"))).is_ok(), "a file that is not there is no root");
}

#[test]
fn the_file_of_test_roots_is_named_only_in_a_build_with_the_feature() {
    let named = test_roots_file(std::path::Path::new("/state/acme"));
    assert_eq!(named.is_some(), cfg!(feature = "acme-test-roots"));
    if let Some(path) = named {
        assert_eq!(path.parent(), Some(std::path::Path::new("/state/acme")));
    }
}

#[cfg(unix)]
#[test]
fn a_state_folder_that_cannot_be_written_does_not_make_the_next_pass_order_again_at_once() {
    use std::{os::unix::fs::PermissionsExt, sync::atomic::AtomicUsize};
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    std::fs::create_dir_all(site.state_dir()).unwrap();
    std::fs::set_permissions(site.state_dir(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let calls = AtomicUsize::new(0);
    let down = |_: &str, _: u64| -> Result<Box<dyn Transport>, String> {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err("connection refused".to_string())
    };
    let renewer = Renewer { proxy: &proxy, limits: &limits(), connect: &down, sleep: &no_sleep };
    let mut memory = Memory::default();
    let mut log = Vec::new();
    for (step, now) in [NOW, NOW + 60, NOW + 120].into_iter().enumerate() {
        renewer.pass_with(&|| now, &mut SeqRng::counting(u8::try_from(step).unwrap() + 1, 4096), &mut memory, &mut |line| log.push(line.to_string()));
    }
    std::fs::set_permissions(site.state_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "one order in three passes that are a minute apart: {log:?}");
    assert_eq!(log.iter().filter(|line| line.contains("the state of this site cannot be written")).count(), 1, "said once: {log:?}");
    // A pass that has no memory of the one before orders again, which is what the loop did before the memory.
    let before = calls.load(std::sync::atomic::Ordering::SeqCst);
    renewer.pass(NOW + 180, &mut SeqRng::counting(9, 4096), &mut |_| {});
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), before + 1);
    // The wait is over (an hour and a quarter after the first try) and the folder can be written again: the order is made and the state is on disk.
    renewer.pass_with(&|| NOW + 4600, &mut SeqRng::counting(10, 4096), &mut memory, &mut |_| {});
    assert_eq!(State::load(&site).failures, 2, "the failures of the memory were kept on: the first try and this one");
}

#[test]
fn a_state_file_that_is_damaged_is_a_try_that_failed_just_now_and_is_written_again() {
    use std::sync::atomic::AtomicUsize;
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    std::fs::create_dir_all(site.state_dir()).unwrap();
    std::fs::write(site.acme_state_file(), b"azproxy-acme 1\nthis is not a state\n").unwrap();
    let calls = AtomicUsize::new(0);
    let down = |_: &str, _: u64| -> Result<Box<dyn Transport>, String> {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err("connection refused".to_string())
    };
    let renewer = Renewer { proxy: &proxy, limits: &limits(), connect: &down, sleep: &no_sleep };
    let mut log = Vec::new();
    renewer.pass(NOW, &mut SeqRng::counting(1, 4096), &mut |line| log.push(line.to_string()));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0, "a state that cannot be read is no state of never having tried: {log:?}");
    assert!(log.iter().any(|line| line.contains("is damaged")), "{log:?}");
    let state = State::load(&site);
    assert_eq!((state.outcome, state.failures, state.next), (acme_site::Outcome::Failed, 1, NOW + 3600), "the file is whole again");
    renewer.pass(NOW + 3600, &mut SeqRng::counting(2, 4096), &mut |_| {});
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "the order comes when the wait is over");
}

#[test]
fn the_state_file_is_read_as_a_state_nothing_or_a_sentence_that_names_the_file() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    assert_eq!(State::read(&site), Ok(None));
    let mut state = State::never();
    state.failed(NOW, "no answer");
    std::fs::create_dir_all(site.state_dir()).unwrap();
    state.save(&site).unwrap();
    assert_eq!(State::read(&site), Ok(Some(state)));
    std::fs::write(site.acme_state_file(), [0xff, 0xfe]).unwrap();
    let why = State::read(&site).unwrap_err();
    assert!(why.contains("acme") && why.contains("is not text"), "{why}");
}

// ---------------------------------------------------------------------------------------------------------------------------
// The proof over DNS, further names, and the sites that share a certificate.
// ---------------------------------------------------------------------------------------------------------------------------

/// The API of the DNS host over the zone that the authority reads: one zone `example.test`; a record is deleted by its text.
struct ZoneApi(Zone);

impl Transport for ZoneApi {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let mut zone = self.0.lock().unwrap();
        let path = call.url.strip_prefix(acme_dns::CLOUDFLARE_API).ok_or("another address")?;
        let result = match call.method {
            azul_storage::Method::Get if path.starts_with("/zones?name=") => {
                if path.ends_with("=example.test") {
                    serde_json::json!([{ "id": "z1", "name": "example.test" }])
                } else {
                    serde_json::json!([])
                }
            }
            azul_storage::Method::Post => {
                let made: serde_json::Value = serde_json::from_slice(&call.body).unwrap();
                let record = (made["name"].as_str().unwrap().to_string(), made["content"].as_str().unwrap().trim_matches('"').to_string());
                if zone.contains(&record) {
                    let refused = serde_json::json!({ "success": false, "errors": [{ "code": 81058, "message": "An identical record already exists." }] });
                    return Ok(HttpReply { status: 400, headers: Vec::new(), body: refused.to_string().into_bytes() });
                }
                zone.push(record);
                serde_json::json!({ "id": format!("r{}", zone.len() - 1) })
            }
            azul_storage::Method::Get => zone.iter().enumerate().map(|(index, (name, text))| serde_json::json!({ "id": format!("r{index}"), "type": "TXT", "name": name, "content": text, "comment": "azlin" })).collect(),
            _ => {
                let index: usize = path.rsplit('r').next().unwrap().parse().unwrap();
                zone[index] = ("gone".to_string(), String::new());
                serde_json::json!({})
            }
        };
        Ok(HttpReply { status: 200, headers: Vec::new(), body: serde_json::json!({ "success": true, "result": result }).to_string().into_bytes() })
    }
}

/// One pass whose connections are the authority and the DNS host of its zone.
fn pass_dns(proxy: &Store, authority: &Arc<Ca>, now: u64, seed: u8) -> Vec<String> {
    pass_dns_waiting(proxy, authority, now, seed, &no_sleep)
}

fn pass_dns_waiting(proxy: &Store, authority: &Arc<Ca>, now: u64, seed: u8, sleep: &(dyn Fn(u64) + Sync)) -> Vec<String> {
    let handle = Arc::clone(authority);
    let connect = move |address: &str, _: u64| -> Result<Box<dyn Transport>, String> {
        if address == acme_dns::CLOUDFLARE_API {
            Ok(Box::new(ZoneApi(handle.state.lock().unwrap().zone.clone())))
        } else {
            Ok(Box::new(SharedCa(Arc::clone(&handle))))
        }
    };
    let mut log = Vec::new();
    Renewer { proxy, limits: &limits(), connect: &connect, sleep }.pass(now, &mut SeqRng::counting(seed, 4096), &mut |line| log.push(line.to_string()));
    log
}

const WILD: &str = "*.example.test";

fn wildcard_server(dir: &TempDir) -> Store {
    let proxy = server(dir, "one");
    let site = site_of(&proxy);
    let settings = Settings { way: Way::Dns, names: vec![WILD.to_string()], ..settings() };
    perm::write_file(&site.acme_file(), settings.to_text().as_bytes(), 0o600, true).unwrap();
    acme_dns::Config::cloudflare(b"tok-secret".to_vec(), 30).unwrap().save(&site).unwrap();
    proxy
}

#[test]
fn a_wildcard_is_proven_over_dns_by_the_server_itself_and_renewed_without_a_person() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let authority = authority_of(&[]);
    let log = pass_dns(&proxy, &authority, NOW, 1);
    assert!(log.iter().any(|line| line.contains("certificate issued: 89 days")), "{log:?}");
    assert!(authority.problems().is_empty(), "{:?}", authority.problems());
    let site = site_of(&proxy);
    let first = std::fs::read(site.bundle_file()).unwrap();
    assert_eq!(certs::check(&first, &limits(), Policy::Hybrid, NOW, Some(HOST)).unwrap().facts.names, [WILD], "www.example.test is one of the names of the wildcard");
    assert!(pass_dns(&proxy, &authority, NOW + DAY, 2).is_empty());
    // A third of the lifetime before the end and the spread of the servers after it: the same server asks again, with the token it has.
    authority.with(|state| state.valid = (NOW + 80 * DAY, NOW + 170 * DAY));
    let log = pass_dns(&proxy, &authority, NOW + 82 * DAY, 3);
    assert!(log.iter().any(|line| line.contains("has come to its renewal point")) && log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    assert_ne!(std::fs::read(site.bundle_file()).unwrap(), first);
    assert_eq!(authority.state.lock().unwrap().orders, 2);
    let zone = authority.state.lock().unwrap().zone.clone();
    assert!(zone.lock().unwrap().iter().all(|(name, _)| name == "gone"), "no record is left in the zone");
    assert!(!format!("{log:?}{}", std::fs::read_to_string(site.acme_state_file()).unwrap()).contains("tok-secret"));
}

#[test]
fn a_server_without_what_writes_the_record_fails_the_try_and_says_how_to_give_it() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    std::fs::remove_file(acme_dns::file(&site_of(&proxy))).unwrap();
    let authority = authority_of(&[]);
    let log = pass_dns(&proxy, &authority, NOW, 1);
    assert!(log.iter().any(|line| line.contains("--dns-01 cloudflare --token -")), "{log:?}");
    assert_eq!(State::load(&site_of(&proxy)).failures, 1);
    assert!(authority.log().is_empty(), "the authority was not asked");
}

#[test]
fn a_certificate_goes_to_the_sites_it_names_that_have_none_and_follows_every_renewal() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let (shop, own, other) = (proxy.ensure_site("shop.example.test").unwrap(), proxy.ensure_site("own.example.test").unwrap(), proxy.ensure_site("shop.other.test").unwrap());
    let theirs = pki::make(&["own.example.test"], (NOW - DAY, NOW + 300 * DAY), 5);
    let theirs = certs::join_bundle(&theirs.chain_pem, &theirs.key_pem);
    certs::import(&own, &theirs, &limits(), Policy::Hybrid, NOW).unwrap();
    // A site that is kept by ACME itself, and whose own try fails here (nothing answers over HTTP).
    let kept = proxy.ensure_site("kept.example.test").unwrap();
    perm::write_file(&kept.acme_file(), settings().to_text().as_bytes(), 0o600, true).unwrap();
    let authority = authority_of(&[]);
    let log = pass_dns(&proxy, &authority, NOW, 1);
    assert!(log.contains(&format!("shop.example.test: takes the certificate of {HOST}, which names it")), "{log:?}");
    let bundle = |site: &Store| std::fs::read(site.bundle_file()).ok();
    let first = bundle(&site_of(&proxy));
    assert!(first.is_some() && bundle(&shop) == first);
    assert_eq!(bundle(&own), Some(theirs.clone()), "a certificate that a person put there stays");
    assert_eq!(bundle(&other), None, "a host that the certificate does not name gets nothing");
    assert_eq!(bundle(&kept), None, "a site that asks for its own certificate waits for that one");
    let held = acme_site::held_of_site(&shop, "shop.example.test", &limits(), NOW);
    let note = note_of_site(&shop, &limits(), NOW, held.as_ref()).unwrap();
    assert!(note.starts_with("89 days left, serving. It is the certificate of www.example.test"), "{note}");
    assert_eq!(acme_site::short_of_site(&shop, NOW), Some(("comes with www.example.test".to_string(), false)));
    // The renewal goes there too.
    authority.with(|state| state.valid = (NOW + 80 * DAY, NOW + 170 * DAY));
    pass_dns(&proxy, &authority, NOW + 82 * DAY, 3);
    assert!(bundle(&shop) != first && bundle(&shop) == bundle(&site_of(&proxy)));
    // A certificate that is put there by hand is the site's own from then on.
    let mine = pki::make(&["shop.example.test"], (NOW - DAY, NOW + 300 * DAY), 6);
    let mine = certs::join_bundle(&mine.chain_pem, &mine.key_pem);
    certs::import(&shop, &mine, &limits(), Policy::Hybrid, NOW + 82 * DAY).unwrap();
    pass_dns(&proxy, &authority, NOW + 83 * DAY, 4);
    assert_eq!(bundle(&shop), Some(mine));
}

/// A second site of the proxy of [`wildcard_server`], `example.test`, that is on ACME over HTTP with the further names `names`.
fn second_site(proxy: &Store, names: &[&str]) -> Store {
    let site = proxy.ensure_site("example.test").unwrap();
    let with = Settings { names: names.iter().map(|name| (*name).to_string()).collect(), ..settings() };
    perm::write_file(&site.acme_file(), with.to_text().as_bytes(), 0o600, true).unwrap();
    site
}

#[test]
fn a_shared_certificate_follows_the_site_it_came_from_and_no_third_one_that_names_the_host_too() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let shop = proxy.ensure_site("shop.example.test").unwrap();
    let authority = authority_of(&[&proxy]);
    pass_dns(&proxy, &authority, NOW, 1);
    let first = std::fs::read(site_of(&proxy).bundle_file()).unwrap();
    assert_eq!(std::fs::read(shop.bundle_file()).unwrap(), first);
    let second = second_site(&proxy, &["shop.example.test"]);
    let log: Vec<String> = (0..3).flat_map(|step| pass_dns(&proxy, &authority, NOW + 100 + 10 * step, 2)).collect();
    let bytes = std::fs::read(second.bundle_file()).unwrap();
    assert!(certs::check(&bytes, &limits(), Policy::Hybrid, NOW + 100, Some("shop.example.test")).is_ok(), "the third certificate is there and names the host");
    assert_eq!(std::fs::read(shop.bundle_file()).unwrap(), first);
    assert!(!log.iter().any(|line| line.contains("takes the certificate of")), "not for a moment either: {log:?}");
}

#[test]
fn a_file_that_does_not_name_a_site_or_that_was_made_by_hand_is_not_shared_with_it() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let (site, shop) = (site_of(&proxy), proxy.ensure_site("shop.example.test").unwrap());
    let authority = authority_of(&[]);
    authority.with(|state| state.offer_dns = false);
    let good = pki::make(&[HOST], (NOW - DAY, NOW + 300 * DAY), 6);
    let made = crate::selfsigned::make("shop.example.test", NOW, &mut SeqRng::counting(9, 256)).unwrap();
    // The settings name the shop, and the certificate that serves until the order is done does not, or is its own issuer.
    for (name, bundle) in [("another host", certs::join_bundle(&good.chain_pem, &good.key_pem)), ("made by hand", made)] {
        perm::make_private_dir(&site.tls_dir()).unwrap();
        perm::write_file(&site.bundle_file(), &bundle, 0o600, true).unwrap();
        let log = pass_dns(&proxy, &authority, NOW, 1);
        assert!(!shop.bundle_file().exists() && !Origin::file(&shop).exists(), "{name}: {log:?}");
    }
}

#[test]
fn renew_days_longer_than_the_certificate_lives_does_not_order_at_every_pass() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    let ninety = Limits { renew_days: 90, ..limits() };
    authority.with(|state| state.valid = (NOW, NOW + 64 * DAY));
    for hour in 0..(21 * 24) {
        pass(&proxy, &authority, &ninety, NOW + hour * 3600, 1);
    }
    assert_eq!(orders(&authority), 1, "a third of its lifetime is 21 days and 8 hours");
    // Two thirds before the end, and at most 14 days later: the place of the server.
    authority.with(|state| state.valid = (NOW + 36 * DAY, NOW + 100 * DAY));
    pass(&proxy, &authority, &ninety, NOW + 36 * DAY, 2);
    assert_eq!(orders(&authority), 2);
}

#[test]
fn a_certificate_of_six_days_is_ordered_when_two_of_them_are_left_and_not_at_every_pass() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    authority.with(|state| state.valid = (NOW, NOW + 6 * DAY));
    pass(&proxy, &authority, &limits(), NOW, 1);
    for step in 1..=(24 * 3 + 20) {
        pass(&proxy, &authority, &limits(), NOW + step * 3600, 2);
    }
    assert_eq!(orders(&authority), 1, "3 days and 20 hours");
    authority.with(|state| state.valid = (NOW + 4 * DAY, NOW + 10 * DAY));
    pass(&proxy, &authority, &limits(), NOW + 4 * DAY + 60, 3);
    assert_eq!(orders(&authority), 2);
}

#[test]
fn the_further_names_over_http_are_answered_by_their_sites_and_in_one_certificate() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let second = proxy.ensure_site("example.test").unwrap();
    let with = Settings { names: vec!["example.test".to_string()], ..settings() };
    perm::write_file(&site_of(&proxy).acme_file(), with.to_text().as_bytes(), 0o600, true).unwrap();
    let authority = authority_of(&[&proxy]);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    let bytes = std::fs::read(second.bundle_file()).unwrap();
    assert_eq!(certs::check(&bytes, &limits(), Policy::Hybrid, NOW, Some("example.test")).unwrap().facts.names, [HOST, "example.test"]);
}

/// What `azproxy cert HOST --acme --root` puts in place for these settings.
fn request(proxy: &Store, settings: Settings, dns: Option<acme_dns::Config>, now: u64) -> bool {
    let plan = crate::acme_owner::Plan { dns, ..crate::acme_owner::Plan::new(HOST, settings, &account(), false, 30).unwrap() };
    crate::acme_owner::install_local(proxy, &plan, now).unwrap()
}

fn token() -> Option<acme_dns::Config> {
    Some(acme_dns::Config::cloudflare(b"tok-secret".to_vec(), 30).unwrap())
}

fn orders(authority: &Arc<Ca>) -> u32 {
    authority.state.lock().unwrap().orders
}

#[test]
fn a_new_name_for_a_site_that_has_its_certificate_is_ordered_at_once_and_the_same_request_again_orders_nothing() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[&proxy]);
    pass_dns(&proxy, &authority, NOW, 1);
    assert_eq!(orders(&authority), 1);
    let wild = Settings { way: Way::Dns, names: vec![WILD.to_string()], ..settings() };
    assert!(request(&proxy, wild.clone(), token(), NOW + 3600));
    let log = pass_dns(&proxy, &authority, NOW + 3610, 2);
    assert!(log.iter().any(|line| line.contains("it was asked for")) && log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    let bundle = std::fs::read(site_of(&proxy).bundle_file()).unwrap();
    assert!(certs::check(&bundle, &limits(), Policy::Hybrid, NOW + 3610, Some("shop.example.test")).is_ok(), "the wildcard is in the certificate that is in place now");
    for day in 1..20 {
        assert!(!request(&proxy, wild.clone(), token(), NOW + day * DAY));
        pass_dns(&proxy, &authority, NOW + day * DAY + 10, 3);
    }
    assert_eq!(orders(&authority), 2);
    // Another token is tried now, and not at the renewal in two months.
    let other = acme_dns::Config::cloudflare(b"tok-other".to_vec(), 30).unwrap();
    assert!(request(&proxy, wild, Some(other), NOW + 20 * DAY));
}

#[test]
fn a_file_that_was_made_by_hand_is_replaced_at_once_when_the_site_is_put_on_acme() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    std::fs::remove_file(site.acme_file()).unwrap();
    let hand_made = crate::selfsigned::make(HOST, NOW, &mut SeqRng::counting(9, 256)).unwrap();
    certs::import(&site, &hand_made, &limits(), Policy::Hybrid, NOW).unwrap();
    let authority = authority_of(&[]);
    // The first try fails: the file stays, the wait is an hour, and the same command asks again without it.
    authority.with(|state| state.offer_dns = false);
    let dns = Settings { way: Way::Dns, ..settings() };
    assert!(request(&proxy, dns.clone(), token(), NOW));
    pass_dns(&proxy, &authority, NOW + 10, 1);
    assert_eq!((State::load(&site).failures, orders(&authority)), (1, 1));
    assert_eq!(std::fs::read(site.bundle_file()).unwrap(), hand_made);
    pass_dns(&proxy, &authority, NOW + 600, 2);
    assert_eq!(orders(&authority), 1);
    authority.with(|state| state.offer_dns = true);
    assert!(request(&proxy, dns.clone(), token(), NOW + 700));
    pass_dns(&proxy, &authority, NOW + 710, 3);
    assert_eq!(orders(&authority), 2);
    assert!(!acme_site::held_of_site(&site, HOST, &limits(), NOW + 710).unwrap().self_issued);
    assert!(!request(&proxy, dns, token(), NOW + 800));
}

#[test]
fn a_hand_made_file_on_a_site_that_is_on_acme_already_does_not_stand_for_its_certificate() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let hand_made = crate::selfsigned::make(HOST, NOW, &mut SeqRng::counting(9, 256)).unwrap();
    perm::write_file(&site_of(&proxy).bundle_file(), &hand_made, 0o600, true).unwrap();
    let authority = authority_of(&[&proxy]);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log[0].contains("there is no certificate yet") && log[1].contains("certificate issued"), "{log:?}");
}

#[test]
fn the_proof_over_dns_after_a_failed_one_over_http_does_not_wait_for_the_failed_one() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    // No server answers over HTTP: the authority does not reach port 80.
    let authority = authority_of(&[]);
    pass_dns(&proxy, &authority, NOW, 1);
    assert_eq!(State::load(&site_of(&proxy)).failures, 1);
    assert!(request(&proxy, Settings { way: Way::Dns, ..settings() }, token(), NOW + 30));
    let log = pass_dns(&proxy, &authority, NOW + 40, 2);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
}

#[test]
fn two_servers_of_one_account_that_ask_at_one_moment_do_not_take_each_others_record_away() {
    let dir = TempDir::new("azproxy-acme-serve");
    let other = TempDir::new("azproxy-acme-serve");
    let (one, two) = (wildcard_server(&dir), wildcard_server(&other));
    let authority = authority_of(&[]);
    // The second server runs its whole order while the first waits for its record: the authority gives both the same proof. The order of
    // the first is another one of this authority of a test, so what is looked at is the zone.
    let zone = authority.state.lock().unwrap().zone.clone();
    let seen = Mutex::new(Vec::new());
    let handle = Arc::clone(&authority);
    let connect = move |address: &str, _: u64| -> Result<Box<dyn Transport>, String> {
        if address == acme_dns::CLOUDFLARE_API {
            Ok(Box::new(ZoneApi(handle.state.lock().unwrap().zone.clone())))
        } else {
            Ok(Box::new(SharedCa(Arc::clone(&handle))))
        }
    };
    let there = || zone.lock().unwrap().iter().filter(|(name, _)| name != "gone").count();
    let nested = |seconds: u64| {
        if seconds == 30 && seen.lock().unwrap().is_empty() {
            seen.lock().unwrap().push(there());
            let log = pass_dns(&two, &authority, NOW, 7);
            assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
            seen.lock().unwrap().push(there());
        }
    };
    Renewer { proxy: &one, limits: &limits(), connect: &connect, sleep: &nested }.pass(NOW, &mut SeqRng::counting(1, 4096), &mut |_| {});
    assert_eq!(seen.into_inner().unwrap(), [1, 1], "the record of the first is there before and after the order of the second");
    assert_eq!(there(), 0, "and the first took it away");
}

#[test]
fn a_hold_that_comes_while_another_site_waits_for_its_record_holds_the_next_site_back() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let first = proxy.ensure_site("a.example.test").unwrap();
    perm::write_file(&first.acme_file(), Settings { way: Way::Dns, ..settings() }.to_text().as_bytes(), 0o600, true).unwrap();
    token().unwrap().save(&first).unwrap();
    let authority = authority_of(&[&proxy]);
    let handle = Arc::clone(&authority);
    let connect = move |address: &str, _: u64| -> Result<Box<dyn Transport>, String> {
        if address == acme_dns::CLOUDFLARE_API {
            Ok(Box::new(ZoneApi(handle.state.lock().unwrap().zone.clone())))
        } else {
            Ok(Box::new(SharedCa(Arc::clone(&handle))))
        }
    };
    let time = std::sync::atomic::AtomicU64::new(NOW);
    let hold = site_of(&proxy).acme_hold_file();
    // The command for the second site arrives in the middle of the wait of the first.
    let sleep = |seconds: u64| {
        let now = time.fetch_add(seconds, Ordering::SeqCst) + seconds;
        if seconds == 30 {
            std::fs::write(&hold, format!("{}\n", now - 5)).unwrap();
        }
    };
    let mut log = Vec::new();
    Renewer { proxy: &proxy, limits: &limits(), connect: &connect, sleep: &sleep }.pass_with(&|| time.load(Ordering::SeqCst), &mut SeqRng::counting(1, 4096), &mut Memory::default(), &mut |line| log.push(line.to_string()));
    assert!(log.iter().any(|line| line.starts_with("a.example.test: certificate issued")), "{log:?}");
    assert!(!log.iter().any(|line| line.starts_with(HOST)), "the other servers do not have the settings yet: {log:?}");
}

#[test]
fn an_authority_is_not_asked_for_a_certificate_that_cannot_be_kept() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    // A folder that takes no file, as on a full disk: a file stands where the folder of the certificate belongs.
    std::fs::write(site.tls_dir(), b"").unwrap();
    let authority = authority_of(&[&proxy]);
    let log = pass(&proxy, &authority, &limits(), NOW, 1);
    assert!(log.iter().any(|line| line.contains("the authority was not asked, because a certificate could not be kept")), "{log:?}");
    assert_eq!((orders(&authority), State::load(&site).failures), (0, 1));
    std::fs::remove_file(site.tls_dir()).unwrap();
    let log = pass(&proxy, &authority, &limits(), NOW + 2 * 3600, 2);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    assert_eq!(std::fs::read_dir(site.tls_dir()).unwrap().count(), 1, "the bundle and nothing of the test for room");
}

#[test]
fn a_file_that_an_older_program_put_on_a_site_that_shares_a_certificate_is_not_overwritten() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let shop = proxy.ensure_site("shop.example.test").unwrap();
    let authority = authority_of(&[]);
    pass_dns(&proxy, &authority, NOW, 1);
    assert_eq!(std::fs::read(shop.bundle_file()).unwrap(), std::fs::read(site_of(&proxy).bundle_file()).unwrap());
    let mine = pki::make(&["shop.example.test"], (NOW - DAY, NOW + 300 * DAY), 6);
    let mine = certs::join_bundle(&mine.chain_pem, &mine.key_pem);
    // An older `cert --cert` writes the bundle and does not know the line about the origin.
    perm::write_file(&shop.bundle_file(), &mine, 0o600, true).unwrap();
    pass_dns(&proxy, &authority, NOW + 10, 2);
    assert_eq!(std::fs::read(shop.bundle_file()).unwrap(), mine);
}

#[test]
fn the_server_waits_for_its_record_before_the_authority_looks_and_says_when_one_is_left_in_the_zone() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let authority = authority_of(&[]);
    let zone = authority.state.lock().unwrap().zone.clone();
    let waits = Mutex::new(Vec::new());
    let log = pass_dns_waiting(&proxy, &authority, NOW, 1, &|seconds| waits.lock().unwrap().push((seconds, zone.lock().unwrap().len())));
    assert_eq!(waits.lock().unwrap()[0], (30, 1), "the seconds of the file, when the record is there: {log:?}");
    assert!(!log.iter().any(|line| line.contains("may still be in the zone")), "{log:?}");
    struct Refusing(ZoneApi);
    impl Transport for Refusing {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            if call.method == azul_storage::Method::Delete { Err("no answer".to_string()) } else { self.0.send(call) }
        }
    }
    let connect = |address: &str, _: u64| -> Result<Box<dyn Transport>, String> { if address == acme_dns::CLOUDFLARE_API { Ok(Box::new(Refusing(ZoneApi(zone.clone())))) } else { Ok(Box::new(SharedCa(Arc::clone(&authority)))) } };
    std::fs::write(site_of(&proxy).acme_now_file(), "").unwrap();
    let mut log = Vec::new();
    Renewer { proxy: &proxy, limits: &limits(), connect: &connect, sleep: &no_sleep }.pass(NOW + 60, &mut SeqRng::counting(5, 4096), &mut |line| log.push(line.to_string()));
    assert!(log.iter().any(|line| line.starts_with("www.example.test: the record _acme-challenge.example.test may still be in the zone: Cloudflare did not answer")), "{log:?}");
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
}

#[test]
fn a_site_that_is_removed_while_the_authority_is_asked_does_not_come_back() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let site = site_of(&proxy);
    let graveyard = proxy.sites_dir().join(".removed");
    std::fs::create_dir_all(&graveyard).unwrap();
    let grave = graveyard.join(format!("{HOST}-1"));
    let authority = authority_of(&[]);
    // `site remove` while the server waits for its record.
    let log = pass_dns_waiting(&proxy, &authority, NOW, 1, &|seconds| if seconds == 30 { std::fs::rename(site.root(), &grave).unwrap() });
    assert!(log.iter().any(|line| line.contains("its certificate is not put in place")), "{log:?}");
    assert!(!site.root().exists(), "no folder, so no site that answers for the host");
    // The token stands in the kept folder until the next pass.
    let token = grave.join("acme-dns.txt");
    assert!(token.exists());
    let log = pass_dns(&proxy, &authority, NOW + 10, 2);
    assert!(log.len() == 1 && log[0].starts_with("deleted ") && !token.exists() && grave.join("acme.txt").exists(), "{log:?}");
    assert!(pass_dns(&proxy, &authority, NOW + 20, 3).is_empty());
}

/// A request for the wildcard on a site that has a good certificate over HTTP, one minute after that one.
fn wildcard_asked(dir: &TempDir) -> (Store, Arc<Ca>) {
    let proxy = server(dir, "one");
    let authority = authority_of(&[&proxy]);
    pass_dns(&proxy, &authority, NOW, 1);
    assert_eq!(orders(&authority), 1);
    assert!(request(&proxy, Settings { way: Way::Dns, names: vec![WILD.to_string()], ..settings() }, token(), NOW + 60));
    (proxy, authority)
}

fn serves_the_wildcard(proxy: &Store, now: u64) -> bool {
    let bundle = std::fs::read(site_of(proxy).bundle_file()).unwrap();
    certs::check(&bundle, &limits(), Policy::Hybrid, now, Some("shop.example.test")).is_ok()
}

#[test]
fn a_request_whose_first_try_fails_is_tried_again_after_the_wait_while_the_old_certificate_is_good() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    authority.with(|state| state.offer_dns = false);
    pass_dns(&proxy, &authority, NOW + 70, 2);
    assert!(State::load(&site).failures == 1 && !site.acme_now_file().exists() && Request::is_open(&site));
    authority.with(|state| state.offer_dns = true);
    assert!(pass_dns(&proxy, &authority, NOW + 600, 3).is_empty(), "the wait is an hour");
    assert_eq!(Wanted::of(&site, HOST, &Settings::load(&site).unwrap(), &limits(), NOW + 600), Wanted::Again, "nobody is told that it is done");
    let log = pass_dns(&proxy, &authority, NOW + 70 + 4500, 4);
    assert!(log.iter().any(|line| line.contains("it was asked for and is not there yet")) && serves_the_wildcard(&proxy, NOW + 4570), "{log:?}");
    assert!(!Request::is_open(&site));
    let before = orders(&authority);
    for day in 1..20 {
        pass_dns(&proxy, &authority, NOW + day * DAY, 5);
    }
    assert_eq!(orders(&authority), before, "a request that is fulfilled is over");
}

#[test]
fn a_request_that_meets_the_weekly_limit_is_made_when_the_limit_is_over() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    authority.with(|state| (state.rate_limited, state.rate_limit_retry_after) = (true, Some("172800")));
    pass_dns(&proxy, &authority, NOW + 70, 2);
    assert_eq!(State::load(&site_of(&proxy)).outcome, acme_site::Outcome::Limit);
    authority.with(|state| state.rate_limited = false);
    assert!(pass_dns(&proxy, &authority, NOW + DAY, 3).is_empty());
    pass_dns(&proxy, &authority, NOW + 2 * DAY + 100, 4);
    assert!(serves_the_wildcard(&proxy, NOW + 2 * DAY + 100) && !Request::is_open(&site_of(&proxy)));
}

#[test]
fn a_request_that_a_restart_cut_off_is_made_by_the_proxy_that_comes_up() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    // What the pass had done when it was cut off: the request is taken, and no state is written.
    Request::take(&site).unwrap();
    let log = pass_dns(&proxy, &authority, NOW + 90, 2);
    assert!(log.iter().any(|line| line.contains("certificate issued")) && serves_the_wildcard(&proxy, NOW + 90), "{log:?}");
}

#[test]
fn the_same_request_during_the_order_is_fulfilled_by_it_and_another_one_is_not() {
    for (another, wanted_orders) in [(false, 2), (true, 3)] {
        let dir = TempDir::new("azproxy-acme-serve");
        let (proxy, authority) = wildcard_asked(&dir);
        let site = site_of(&proxy);
        let names = if another { vec![WILD.to_string(), "example.test".to_string()] } else { vec![WILD.to_string()] };
        // The command comes again while the server waits for its record.
        pass_dns_waiting(&proxy, &authority, NOW + 70, 2, &|seconds| {
            if seconds == 30 {
                assert!(request(&proxy, Settings { way: Way::Dns, names: names.clone(), ..settings() }, token(), NOW + 90), "it is not there yet");
            }
        });
        assert_eq!(Request::is_open(&site), another);
        pass_dns(&proxy, &authority, NOW + 200, 3);
        pass_dns(&proxy, &authority, NOW + 300, 4);
        assert_eq!((orders(&authority), Request::is_open(&site)), (wanted_orders, false), "another: {another}");
        let bundle = std::fs::read(site.bundle_file()).unwrap();
        assert_eq!(certs::check(&bundle, &limits(), Policy::Hybrid, NOW + 300, Some("example.test")).is_ok(), another);
    }
}

#[test]
fn a_token_that_comes_during_an_order_is_tried_with_an_order_of_its_own() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    let before = orders(&authority);
    pass_dns_waiting(&proxy, &authority, NOW + 70, 2, &|seconds| {
        if seconds == 30 {
            let other = acme_dns::Config::cloudflare(b"tok-other".to_vec(), 30).unwrap();
            assert!(request(&proxy, Settings::load(&site).unwrap(), Some(other), NOW + 90));
        }
    });
    assert!(Request::is_open(&site) && orders(&authority) == before + 1, "the certificate there is was made with the token before");
    pass_dns(&proxy, &authority, NOW + 200, 3);
    pass_dns(&proxy, &authority, NOW + 300, 4);
    assert_eq!((orders(&authority), Request::is_open(&site)), (before + 2, false));
}

#[test]
fn an_order_for_other_settings_than_the_ones_that_are_there_now_does_not_end_the_request() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, _authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    let before = Request::settings(&site);
    // A pass took the request before the settings of the command were there: they come while its order runs.
    std::fs::rename(site.acme_now_file(), Request::open_file(&site)).unwrap();
    let more = Settings { names: vec![WILD.to_string(), "b.test".to_string()], ..Settings::load(&site).unwrap() };
    perm::write_file(&site.acme_file(), more.to_text().as_bytes(), 0o600, true).unwrap();
    Request::fulfilled(&site, &before);
    assert!(Request::open_file(&site).exists());
    Request::fulfilled(&site, &Request::settings(&site));
    assert!(!Request::is_open(&site));
}

#[test]
fn a_request_stays_while_a_command_is_still_writing() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    // The hold and the request of a second command are there, its settings are not.
    pass_dns_waiting(&proxy, &authority, NOW + 70, 2, &|seconds| {
        if seconds == 30 {
            std::fs::write(site.acme_hold_file(), format!("{}\n", NOW + 95)).unwrap();
            std::fs::write(site.acme_now_file(), "").unwrap();
        }
    });
    assert!(serves_the_wildcard(&proxy, NOW + 70) && site.acme_now_file().exists() && !Request::open_file(&site).exists());
}

#[test]
fn a_request_that_cannot_be_kept_is_not_ordered_at_every_pass() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    // The name of the request that is open is taken by a folder with something in it: the request cannot be moved there.
    std::fs::create_dir_all(Request::open_file(&site).join("x")).unwrap();
    let mut said = 0;
    for step in 0..5 {
        said += pass_dns(&proxy, &authority, NOW + 70 + 10 * step, 2).iter().filter(|line| line.contains("the request cannot be kept")).count();
    }
    assert_eq!((orders(&authority), said), (1, 1));
}

#[test]
fn servers_that_failed_at_one_moment_try_again_at_different_ones() {
    let down = |_: &str, _: u64| -> Result<Box<dyn Transport>, String> { Err("connection refused".to_string()) };
    let nexts: std::collections::BTreeSet<u64> = ["one", "two", "three"]
        .iter()
        .map(|name| {
            let dir = TempDir::new("azproxy-acme-serve");
            let proxy = server(&dir, name);
            Renewer { proxy: &proxy, limits: &limits(), connect: &down, sleep: &no_sleep }.pass(NOW, &mut SeqRng::counting(1, 4096), &mut |_| {});
            State::load(&site_of(&proxy)).next
        })
        .collect();
    assert!(nexts.len() == 3 && nexts.iter().all(|next| *next > NOW + 3600), "{nexts:?}");
}

#[test]
fn a_copy_of_a_shared_certificate_that_was_cut_off_is_made_again() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = wildcard_server(&dir);
    let shop = proxy.ensure_site("shop.example.test").unwrap();
    let authority = authority_of(&[]);
    pass_dns(&proxy, &authority, NOW, 1);
    let old = std::fs::read(shop.bundle_file()).unwrap();
    authority.with(|state| state.valid = (NOW + 80 * DAY, NOW + 170 * DAY));
    pass_dns(&proxy, &authority, NOW + 82 * DAY, 2);
    let new = std::fs::read(shop.bundle_file()).unwrap();
    assert_ne!(new, old);
    // The line about the origin was written and the certificate was not.
    std::fs::write(shop.bundle_file(), &old).unwrap();
    pass_dns(&proxy, &authority, NOW + 82 * DAY + 10, 3);
    assert_eq!(std::fs::read(shop.bundle_file()).unwrap(), new);
}

#[test]
fn a_site_that_is_kept_by_acme_takes_a_certificate_of_a_person_and_no_hand_made_one() {
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    let before = std::fs::read(site.bundle_file()).unwrap();
    let hand_made = crate::selfsigned::make(HOST, NOW, &mut SeqRng::counting(9, 256)).unwrap();
    let refused = certs::import(&site, &hand_made, &limits(), Policy::Hybrid, NOW + 65).unwrap_err();
    assert!(refused.code == "certificate-on-acme" && refused.message.contains("azproxy acme off www.example.test"), "{}", refused.message);
    assert!(std::fs::read(site.bundle_file()).unwrap() == before && Request::is_open(&site), "nothing was changed");
    let mine = pki::make(&[HOST], (NOW - DAY, NOW + 300 * DAY), 6);
    let mine = certs::join_bundle(&mine.chain_pem, &mine.key_pem);
    certs::import(&site, &mine, &limits(), Policy::Hybrid, NOW + 65).unwrap();
    pass_dns(&proxy, &authority, NOW + 70, 3);
    assert_eq!(std::fs::read(site.bundle_file()).unwrap(), mine, "a request from before is over: the person put another one there");
}

// ---- reviewer 1 of ci-wip/https-renew-2: each test asserts the fault ----

/// The site has its certificate (89 days). Then a wildcard and a token are asked for; `trouble` is what the authority does to that try.
fn r1_changed_request_that_does_not_come_through(trouble: impl FnOnce(&mut crate::ca::State), mend: impl FnOnce(&mut crate::ca::State), name: &str) {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    let authority = authority_of(&[&proxy]);
    pass_dns(&proxy, &authority, NOW, 1);
    assert_eq!(orders(&authority), 1);
    authority.with(trouble);
    let wild = Settings { way: Way::Dns, names: vec![WILD.to_string()], ..settings() };
    assert!(request(&proxy, wild.clone(), token(), NOW + 3600));
    let log = pass_dns(&proxy, &authority, NOW + 3610, 2);
    println!("R1 {name} the try: {log:?}");
    let after = orders(&authority);
    let state = State::load(&site);
    let told = |now: u64| note_of_site(&site, &limits(), now, acme_site::held_of_site(&site, HOST, &limits(), now).as_ref()).unwrap();
    println!("R1 {name} right after: {}", told(NOW + 3615));
    assert!(state.next > NOW + 3610 && state.next < NOW + 8 * DAY);
    // What was in the way is gone a minute later. The proxy passes every hour for 55 days.
    authority.with(mend);
    let mut said = Vec::new();
    for hour in 2..55 * 24 {
        said.extend(pass_dns(&proxy, &authority, NOW + hour * 3600, 3));
    }
    println!("R1 {name} 55 days of passes said: {said:?}; orders {} -> {}", after, orders(&authority));
    println!("R1 {name} after 10 days: {}", told(NOW + 10 * DAY));
    println!("R1 {name} after 54 days: {}; row {:?}", told(NOW + 54 * DAY), acme_site::short_of_site(&site, NOW + 54 * DAY));
    assert_eq!(orders(&authority), after, "never tried again");
    let bundle = std::fs::read(site.bundle_file()).unwrap();
    assert_eq!(certs::check(&bundle, &limits(), Policy::Hybrid, NOW + 54 * DAY, Some(HOST)).unwrap().facts.names, [HOST], "the wildcard never came");
}

#[test]
fn r1_a_new_name_whose_first_try_fails_is_not_tried_again_for_two_months() {
    r1_changed_request_that_does_not_come_through(|state| state.offer_dns = false, |state| state.offer_dns = true, "failed");
}

#[test]
fn r1_a_new_name_that_meets_the_weekly_limit_is_not_asked_for_when_the_limit_is_over() {
    r1_changed_request_that_does_not_come_through(
        |state| {
            state.rate_limited = true;
            state.rate_limit_retry_after = Some("172800");
        },
        |state| state.rate_limited = false,
        "limit",
    );
}

#[test]
fn r1_a_proxy_that_ends_during_the_order_forgets_the_request_and_the_command_then_says_done() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    let authority = authority_of(&[&proxy]);
    pass_dns(&proxy, &authority, NOW, 1);
    // The same names, another authority (from the staging service to the real one, say) and the proof over DNS.
    let real = Settings { way: Way::Dns, ..settings() };
    assert!(request(&proxy, real.clone(), token(), NOW + 3600));
    // The service is restarted (an update) while it waits for its record.
    let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pass_dns_waiting(&proxy, &authority, NOW + 3610, 2, &|seconds| if seconds == 30 { panic!("the service ends here") })));
    assert!(cut.is_err());
    let after = orders(&authority);
    assert!(!site.acme_now_file().exists() && !site.acme_state_file().exists());
    let mut said = Vec::new();
    for hour in 2..55 * 24 {
        said.extend(pass_dns(&proxy, &authority, NOW + hour * 3600, 3));
    }
    println!("R1 cut: {said:?} orders {after} -> {}", orders(&authority));
    assert_eq!(orders(&authority), after, "nobody asks again");
    assert_eq!(acme_site::Wanted::of(&site, HOST, &real, &limits(), NOW + DAY), acme_site::Wanted::Nothing);
    assert!(!request(&proxy, real, token(), NOW + DAY), "and the same command again orders nothing: it takes the old certificate for the new one");
}

#[test]
fn r1_a_request_that_still_waits_is_reported_as_done() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    let authority = authority_of(&[&proxy]);
    pass(&proxy, &authority, &limits(), NOW, 1);
    // From one authority to another: the certificate in place is the old one's (the staging service has no trust in a browser).
    let other = Settings { directory: acme::LETS_ENCRYPT.to_string(), ..settings() };
    assert!(request(&proxy, other, None, NOW + 60), "the authority is to be asked");
    assert!(site.acme_now_file().exists(), "and was not asked yet");
    // What the step Go of the command prints when its wait is over before the renewer came to it.
    let now = Settings::load(&site).unwrap();
    let word = acme_site::Wanted::of(&site, HOST, &now, &limits(), NOW + 400).word();
    let note = note_of_site(&site, &limits(), NOW + 400, acme_site::held_of_site(&site, HOST, &limits(), NOW + 400).as_ref()).unwrap();
    let answer = format!("AZ-ACME-CERT=serving, 89 days left\nAZ-ACME-NOTE={note}\nAZ-ACME-DONE={word}\nAZ-ACME-OUTCOME=\nAZ-SITE={HOST}\n");
    let reported = crate::acme_owner::Reported::read(&answer);
    println!("R1 waits: word {word}, good {}, {}", reported.good(), reported.words("web1"));
    assert!(reported.good(), "exit status 0 with the certificate of the authority before");
}

#[test]
fn r1_the_same_command_again_during_an_order_makes_a_second_order() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let authority = authority_of(&[]);
    let wild = Settings { way: Way::Dns, names: vec![WILD.to_string()], ..settings() };
    std::fs::remove_file(site_of(&proxy).acme_file()).unwrap();
    assert!(request(&proxy, wild.clone(), token(), NOW));
    // The person types the command again while the server waits for its record.
    let log = pass_dns_waiting(&proxy, &authority, NOW + 10, 1, &|seconds| if seconds == 30 { request(&proxy, wild.clone(), token(), NOW + 20); });
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    let log = pass_dns(&proxy, &authority, NOW + 60, 2);
    println!("R1 twice: {log:?} orders {}", orders(&authority));
    assert_eq!(orders(&authority), 2, "the certificate that was asked for was there");
}

#[test]
fn r1_a_self_signed_file_that_a_person_puts_on_a_site_on_acme_is_gone_at_the_next_pass() {
    let dir = TempDir::new("azproxy-acme-serve");
    let proxy = server(&dir, "one");
    let site = site_of(&proxy);
    let authority = authority_of(&[&proxy]);
    pass(&proxy, &authority, &limits(), NOW, 1);
    let mine = crate::selfsigned::make(HOST, NOW, &mut SeqRng::counting(9, 256)).unwrap();
    certs::import(&site, &mine, &limits(), Policy::Hybrid, NOW + 60).unwrap();
    let log = pass(&proxy, &authority, &limits(), NOW + 70, 2);
    println!("R1 hand: {log:?}");
    assert_eq!(orders(&authority), 2);
    assert_ne!(std::fs::read(site.bundle_file()).unwrap(), mine);
}

// ---- second look, https-renew-8 ----

#[test]
fn q2_every_lifetime_and_every_setting_has_its_order_after_a_third_and_before_the_end() {
    const HOUR: u64 = 3600;
    let mut bad = Vec::new();
    for (word, life, back) in [("90 d", 90 * DAY, HOUR), ("64 d", 64 * DAY, HOUR), ("45 d", 45 * DAY, HOUR), ("30 d", 30 * DAY, HOUR), ("21 d", 21 * DAY, HOUR), ("20 d", 20 * DAY, HOUR), ("8 d", 8 * DAY, HOUR), ("6 d 16 h", 160 * HOUR, HOUR), ("1 d", DAY, 60), ("1 h", HOUR, 60), ("10 min", 600, 0), ("2 min", 120, 0)] {
        let held = Held { not_before: NOW - back, not_after: NOW - back + life, serial: vec![1], authority_key: Some(vec![7; 20]), self_issued: false };
        for renew_days in [0u64, 1, 6, 7, 8, 15, 21, 30, 45, 60, 64, 90] {
            let limits = Limits { renew_days, ..limits() };
            let (mut first, mut last, mut take) = (u64::MAX, 0, (u64::MAX, 0));
            for seed in 0..200u8 {
                let due = acme_site::first_try(&[seed, 7], &limits, &held, &State::never());
                (first, last) = (first.min(due), last.max(due));
                let due = acme_site::taking_due(&[seed, 7], &held);
                take = (take.0.min(due), take.1.max(due));
            }
            let hours = |time: u64| (time as f64 - NOW as f64) / 3600.0;
            if matches!(renew_days, 0 | 1 | 90) {
                println!("Q2 {word:>8} renew-days {renew_days:>2}: orders {:.2} h to {:.2} h after the issue, takers {:.2} to {:.2}, end {:.2}", hours(first), hours(last), hours(take.0), hours(take.1), hours(held.not_after));
            }
            for (what, from, to) in [("orders", first, last), ("takes", take.0, take.1)] {
                if from <= NOW || from + 30 < held.not_before + life / 3 || to >= held.not_after || held.not_after - to < life / 60 {
                    bad.push(format!("{what} {word} {renew_days}: {:.2} {:.2}", hours(from), hours(to)));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[cfg(unix)]
#[test]
fn q3_an_open_request_in_a_state_folder_that_cannot_be_written_any_more() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    Request::take(&site).unwrap();
    std::fs::set_permissions(site.state_dir(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let handle = Arc::clone(&authority);
    let connect = move |address: &str, _: u64| -> Result<Box<dyn Transport>, String> {
        if address == acme_dns::CLOUDFLARE_API { Ok(Box::new(ZoneApi(handle.state.lock().unwrap().zone.clone()))) } else { Ok(Box::new(SharedCa(Arc::clone(&handle)))) }
    };
    let (mut memory, mut log) = (Memory::default(), Vec::new());
    for step in 0..6u8 {
        let now = NOW + 70 + 10 * u64::from(step);
        Renewer { proxy: &proxy, limits: &limits(), connect: &connect, sleep: &no_sleep }.pass_with(&|| now, &mut SeqRng::counting(step + 2, 4096), &mut memory, &mut |line| log.push(line.to_string()));
    }
    std::fs::set_permissions(site.state_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    println!("Q3 folder: orders {} (1 before) in 6 passes: {log:?}", orders(&authority));
}

#[test]
fn q3_a_request_never_stays_open_once_a_certificate_came_for_what_is_asked() {
    // The settings change during each of three orders in a row; then nothing changes any more.
    let dir = TempDir::new("azproxy-acme-serve");
    let (proxy, authority) = wildcard_asked(&dir);
    let site = site_of(&proxy);
    for (step, name) in ["example.test", "a.b.example.test", "c.d.example.test"].into_iter().enumerate() {
        let names = vec![WILD.to_string(), name.to_string()];
        let at = NOW + 100 + 100 * step as u64;
        pass_dns_waiting(&proxy, &authority, at, 2, &|seconds| if seconds == 30 { request(&proxy, Settings { way: Way::Dns, names: names.clone(), ..settings() }, token(), at + 20); });
        assert!(Request::is_open(&site));
    }
    let before = orders(&authority);
    for step in 0..20 {
        let log = pass_dns(&proxy, &authority, NOW + 1000 + 10 * step, 3);
        if !log.is_empty() { println!("Q3 pass {step}: {log:?}"); }
    }
    println!("Q3 three changes: orders {before} -> {}, open {}", orders(&authority), Request::is_open(&site));
    assert_eq!((orders(&authority), Request::is_open(&site)), (before + 1, false));
}
