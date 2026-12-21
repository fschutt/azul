//! The tests of `acme_serve.rs`: the loop of a proxy that keeps its certificates by ACME, against the authority of `ca_test.rs`, with a
//! clock that the test sets and the answer of the proxy to the authority being the code of `acme_site.rs` itself (the fake authority
//! asks the `Responder` of each server, as a real one asks the listener on port 80).

use std::sync::{atomic::AtomicBool, Arc, Mutex};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::{testing::TempDir, HttpCall, HttpReply};

use super::*;
use crate::{
    acme_site::{note_of_site, Responder, DAY},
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
    let log = pass(&proxy, &authority, &limits(), NOW + 5 * DAY + 60, 6);
    assert!(log.iter().any(|line| line.contains("asking ca.test for a certificate: the certificate has come to its renewal point")), "a week before the end it asks: {log:?}");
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
    assert_eq!((state.outcome, state.failures, state.next), (acme_site::Outcome::Failed, 1, NOW + 3600));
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
    assert_eq!((state.outcome, state.failures, state.next), (acme_site::Outcome::Failed, 1, NOW + 3600));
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
    assert_eq!((state.outcome, state.failures, state.next), (acme_site::Outcome::Failed, 1, NOW + 3600));
    assert!(pass(&proxy, &authority, &limits(), NOW + 100, 2).is_empty(), "nothing before the wait is over");
    assert_eq!(authority.state.lock().unwrap().orders, 0);
    let log = pass(&proxy, &authority, &limits(), NOW + 3600, 3);
    assert!(log.iter().any(|line| line.contains("certificate issued")), "{log:?}");
    let state = State::load(&site);
    assert_eq!((state.outcome, state.failures, state.issued), (acme_site::Outcome::Issued, 0, NOW + 3600));
    let said = note_of_site(&site, &limits(), NOW + 3600, acme_site::held_of_site(&site, HOST, &limits(), NOW + 3600).as_ref()).unwrap();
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
        renewer.pass_with(now, &mut SeqRng::counting(u8::try_from(step).unwrap() + 1, 4096), &mut memory, &mut |line| log.push(line.to_string()));
    }
    std::fs::set_permissions(site.state_dir(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1, "one order in three passes that are a minute apart: {log:?}");
    assert_eq!(log.iter().filter(|line| line.contains("the state of this site cannot be written")).count(), 1, "said once: {log:?}");
    // A pass that has no memory of the one before orders again, which is what the loop did before the memory.
    let before = calls.load(std::sync::atomic::Ordering::SeqCst);
    renewer.pass(NOW + 180, &mut SeqRng::counting(9, 4096), &mut |_| {});
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), before + 1);
    // The wait is over (an hour after the first try) and the folder can be written again: the order is made and the state is on disk.
    renewer.pass_with(NOW + 3700, &mut SeqRng::counting(10, 4096), &mut memory, &mut |_| {});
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
                zone.push((made["name"].as_str().unwrap().to_string(), made["content"].as_str().unwrap().trim_matches('"').to_string()));
                serde_json::json!({})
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
    let handle = Arc::clone(authority);
    let connect = move |address: &str, _: u64| -> Result<Box<dyn Transport>, String> {
        if address == acme_dns::CLOUDFLARE_API {
            Ok(Box::new(ZoneApi(handle.state.lock().unwrap().zone.clone())))
        } else {
            Ok(Box::new(SharedCa(Arc::clone(&handle))))
        }
    };
    let mut log = Vec::new();
    Renewer { proxy, limits: &limits(), connect: &connect, sleep: &no_sleep }.pass(now, &mut SeqRng::counting(seed, 4096), &mut |line| log.push(line.to_string()));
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
    let authority = authority_of(&[]);
    let log = pass_dns(&proxy, &authority, NOW, 1);
    assert!(log.contains(&format!("shop.example.test: takes the certificate of {HOST}, which names it")), "{log:?}");
    let bundle = |site: &Store| std::fs::read(site.bundle_file()).ok();
    let first = bundle(&site_of(&proxy));
    assert!(first.is_some() && bundle(&shop) == first);
    assert_eq!(bundle(&own), Some(theirs.clone()), "a certificate that a person put there stays");
    assert_eq!(bundle(&other), None, "a host that the certificate does not name gets nothing");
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
