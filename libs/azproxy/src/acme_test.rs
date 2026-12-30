//! The tests of `acme.rs`: against a certificate authority that is made here (`ca_test.rs`), never against a real one.

use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
    time::Duration,
};

use azdrive_cli::tools::exit;
use azul_crypto::{
    compat::{es256_verify_der, sha256},
    rng::testing::SeqRng,
};
use azul_storage::{testing::TempDir, CallLimits, HttpCall, HttpReply, Method, RequestTimeout, Transport};

use super::*;
use crate::{ca::*, pki};

const SCOPE: &str = "main";

/// The zone and the hook that writes to it.
struct Hook {
    zone: Zone,
    calls: Vec<String>,
    fail_present: bool,
    publish: bool,
}

impl DnsHook for Hook {
    fn present(&mut self, host: &str, value: &str) -> Result<(), Failure> {
        self.calls.push(format!("present {host} {value}"));
        if self.fail_present {
            return Err(Failure::new(exit::FAILED, "dns-hook-failed", "the hook failed"));
        }
        if self.publish {
            self.zone.lock().unwrap().push((record_name(host), value.to_string()));
        }
        Ok(())
    }

    fn cleanup(&mut self, host: &str, value: &str) -> Result<(), Failure> {
        self.calls.push(format!("cleanup {host} {value}"));
        self.zone.lock().unwrap().retain(|(name, text)| !(*name == record_name(host) && text == value));
        Ok(())
    }
}

struct Bench {
    ca: Ca,
    zone: Zone,
    account: Es256Key,
    certificate_key: Es256Key,
}

fn bench() -> Bench {
    let zone: Zone = Arc::new(Mutex::new(Vec::new()));
    Bench { ca: ca(&zone), zone, account: Es256Key::from_secret(&[7u8; 32]).unwrap(), certificate_key: Es256Key::from_secret(&[9u8; 32]).unwrap() }
}

impl Bench {
    fn hook(&self) -> Hook {
        Hook { zone: self.zone.clone(), calls: Vec::new(), fail_present: false, publish: true }
    }

    fn settings(&self) -> Settings {
        Settings { directory: DIRECTORY.to_string(), email: Some("owner@example.test".to_string()), agree_terms: true, dns_wait: 7 }
    }

    /// One whole request with the hook, and what was written on `err` and the seconds that were waited.
    fn issue(&self, settings: Settings, hook: &mut Hook) -> (Result<Vec<u8>, Failure>, String, Vec<u64>) {
        let sleeps = RefCell::new(Vec::new());
        let record = |seconds: u64| sleeps.borrow_mut().push(seconds);
        let mut err = Vec::new();
        let result = Client::new(&self.ca, &self.account, settings, &record).and_then(|mut client| client.issue(&only(HOST), &self.certificate_key, Proof::Dns01(hook), &mut err));
        (result, String::from_utf8(err).unwrap(), sleeps.into_inner())
    }
}

fn only(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

fn limits() -> Limits {
    Limits::default()
}

// -------------------------------------------------------------------------------------------------------------------------
// The client against the authority.
// -------------------------------------------------------------------------------------------------------------------------

#[test]
fn a_certificate_is_issued_for_a_host_with_the_proof_in_the_zone() {
    let bench = bench();
    let mut hook = bench.hook();
    let (result, err, sleeps) = bench.issue(bench.settings(), &mut hook);
    let chain = result.unwrap();
    assert!(bench.ca.problems().is_empty(), "{:?}", bench.ca.problems());
    let bundle = certs::join_bundle(&chain, key_pem(&bench.certificate_key).as_bytes());
    let loaded = certs::check(&bundle, &limits(), Policy::Hybrid, NOW, Some(HOST)).unwrap();
    assert!(loaded.names_host(HOST), "the certificate names the host");
    assert!(loaded.days_left(NOW) > 1000);
    let value = record_value(TOKEN, &bench.account);
    assert_eq!(hook.calls, vec![format!("present {HOST} {value}"), format!("cleanup {HOST} {value}")], "the record is put in the zone, and taken away again");
    assert!(bench.zone.lock().unwrap().is_empty(), "nothing is left in the zone");
    assert_eq!(value.len(), 43, "base64url of a SHA-256 hash");
    assert_eq!(
        bench.ca.log(),
        [
            "GET /directory",
            "HEAD /nonce",
            "POST /new-acct jwk",
            "POST /new-order kid",
            "POST /authz/1 kid",
            "POST /chall/1 kid",
            "POST /authz/1 kid",
            "POST /authz/1 kid",
            "POST /authz/1 kid",
            "POST /order/1 kid",
            "POST /finalize/1 kid",
            "POST /order/1 kid",
            "POST /order/1 kid",
            "POST /cert/1 kid",
        ],
        "the account is made with the key itself, every later request is signed for the account, and one nonce is asked for: each answer brings the next"
    );
    assert_eq!(sleeps, vec![7, POLL_SECONDS, POLL_SECONDS, POLL_SECONDS], "the wait after the record, two looks that say pending, the order that is processing");
    for step in ["[1/5]", "[2/5]", "[3/5]", "[4/5]", "[5/5]"] {
        assert!(err.contains(step), "{err}");
    }
    assert!(!err.contains("PRIVATE KEY") && !err.contains(&base64url(bench.account.secret().expose())), "no key is shown: {err}");
}

#[test]
fn one_certificate_for_a_host_and_its_wildcard_has_both_records_in_the_zone_before_the_authority_looks() {
    let bench = bench();
    let mut hook = bench.hook();
    let sleeps = RefCell::new(Vec::new());
    let record = |seconds: u64| sleeps.borrow_mut().push((seconds, bench.zone.lock().unwrap().len()));
    let names = names_of("example.test", &["*.example.test".to_string(), "www.other.test".to_string()]).unwrap();
    assert_eq!(names, ["example.test", "*.example.test", "www.other.test"]);
    let mut err = Vec::new();
    let chain = Client::new(&bench.ca, &bench.account, bench.settings(), &record).unwrap().issue(&names, &bench.certificate_key, Proof::Dns01(&mut hook), &mut err).unwrap();
    assert!(bench.ca.problems().is_empty(), "{:?}", bench.ca.problems());
    assert_eq!(sleeps.borrow()[0], (7, 3), "one wait, when all three records are there");
    let value = |index: usize| record_value(&token_of(TOKEN, index), &bench.account);
    assert_eq!(
        hook.calls,
        [
            format!("present example.test {}", value(0)),
            format!("present example.test {}", value(1)),
            format!("present www.other.test {}", value(2)),
            format!("cleanup example.test {}", value(0)),
            format!("cleanup example.test {}", value(1)),
            format!("cleanup www.other.test {}", value(2)),
        ],
        "the wildcard is proven at the name without its star"
    );
    assert!(bench.zone.lock().unwrap().is_empty());
    let bundle = certs::join_bundle(&chain, key_pem(&bench.certificate_key).as_bytes());
    for host in ["example.test", "shop.example.test", "www.other.test"] {
        assert!(certs::check(&bundle, &limits(), Policy::Hybrid, NOW, Some(host)).is_ok(), "{host}");
    }
    assert!(certs::check(&bundle, &limits(), Policy::Hybrid, NOW, Some("a.shop.example.test")).is_err(), "a wildcard is one label");
}

#[test]
fn a_record_that_cannot_be_put_takes_the_ones_before_it_away_and_nothing_is_looked_at() {
    struct Second(Hook);
    impl DnsHook for Second {
        fn present(&mut self, host: &str, value: &str) -> Result<(), Failure> {
            self.0.fail_present = self.0.calls.len() == 1;
            self.0.present(host, value)
        }
        fn cleanup(&mut self, host: &str, value: &str) -> Result<(), Failure> {
            self.0.cleanup(host, value)
        }
    }
    let bench = bench();
    let mut hook = Second(bench.hook());
    let names = names_of("example.test", &["*.example.test".to_string()]).unwrap();
    let failure = Client::new(&bench.ca, &bench.account, bench.settings(), &|_| {}).unwrap().issue(&names, &bench.certificate_key, Proof::Dns01(&mut hook), &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!(failure.code, "dns-hook-failed");
    let kinds: Vec<&str> = hook.0.calls.iter().map(|call| call.split(' ').next().unwrap()).collect();
    assert_eq!(kinds, ["present", "present", "cleanup", "cleanup"]);
    let mut first = bench.hook();
    first.fail_present = true;
    assert!(Client::new(&bench.ca, &bench.account, bench.settings(), &|_| {}).unwrap().issue(&names, &bench.certificate_key, Proof::Dns01(&mut first), &mut Vec::<u8>::new()).is_err());
    assert_eq!(first.calls.len(), 2, "the second record is not tried after the first one failed: {:?}", first.calls);
    assert!(bench.zone.lock().unwrap().is_empty() && !bench.ca.log().iter().any(|line| line.contains("/chall/")));
}

#[test]
fn the_names_of_a_certificate_are_each_once_and_none_that_a_wildcard_has() {
    let names = |more: &[&str]| names_of("shop.example.test", &more.iter().map(|name| (*name).to_string()).collect::<Vec<_>>());
    assert_eq!(names(&[]).unwrap(), ["shop.example.test"]);
    assert_eq!(names(&["shop.example.test", "www.example.test", "www.example.test"]).unwrap(), ["shop.example.test", "www.example.test"]);
    assert_eq!(names(&["*.example.test", "example.test"]).unwrap(), ["*.example.test", "example.test"], "an authority refuses a host beside the wildcard that has it");
    for bad in ["localhost", "*.*.example.test", "a*.example.test", "*", "Upper.test", ""] {
        assert_eq!(names(&[bad]).unwrap_err().exit, exit::USAGE, "{bad:?}");
    }
    let many: Vec<String> = (0..NAMES_MAX).map(|n| format!("n{n}.example.test")).collect();
    assert!(names_of("shop.example.test", &many).unwrap_err().message.contains("1 to 16 names"));
}

#[test]
fn a_wildcard_is_never_ordered_with_the_proof_over_http() {
    let bench = bench();
    let failure = Client::new(&bench.ca, &bench.account, bench.settings(), &|_| {}).unwrap().issue(&only("*.example.test"), &bench.certificate_key, Proof::Http01, &mut Vec::<u8>::new()).unwrap_err();
    assert!(failure.exit == exit::USAGE && failure.message.contains("--dns-01"), "{}", failure.message);
    assert!(bench.ca.log().is_empty(), "nothing was sent");
}

#[test]
fn the_request_is_signed_as_a_jws_that_the_authority_checks_with_the_key_of_the_account() {
    let bench = bench();
    let mut hook = bench.hook();
    let (result, _, _) = bench.issue(bench.settings(), &mut hook);
    result.unwrap();
    assert_eq!(bench.ca.problems(), Vec::<String>::new(), "every signature verified, every url and alg was right");
    let state = bench.ca.state.lock().unwrap();
    assert_eq!(state.account_public.as_deref(), Some(&bench.account.public_sec1()[..]));
}

#[test]
fn a_nonce_that_is_not_taken_is_asked_again_with_the_nonce_that_came_back() {
    let bench = bench();
    bench.ca.with(|state| state.bad_nonces = 3);
    let mut hook = bench.hook();
    let (result, _, _) = bench.issue(bench.settings(), &mut hook);
    result.unwrap();
    assert!(bench.ca.problems().is_empty(), "{:?}", bench.ca.problems());
    let accounts = bench.ca.log().iter().filter(|line| line.starts_with("POST /new-acct")).count();
    assert_eq!(accounts, 1, "the three answers badNonce are not in the log of requests that were taken");
}

#[test]
fn more_bad_nonces_than_the_retries_are_a_failure_that_says_what_the_authority_said() {
    let bench = bench();
    bench.ca.with(|state| state.bad_nonces = BAD_NONCE_RETRIES + 5);
    let mut hook = bench.hook();
    let (result, _, _) = bench.issue(bench.settings(), &mut hook);
    let failure = result.unwrap_err();
    assert_eq!(failure.code, "acme-refused");
    assert!(failure.message.contains("badNonce") && failure.message.contains("anti-replay"), "{}", failure.message);
    assert!(hook.calls.is_empty(), "the record is only put in the zone when the order is made");
}

#[test]
fn a_rate_limit_is_a_try_later_with_the_words_of_the_authority() {
    let bench = bench();
    bench.ca.with(|state| state.rate_limited = true);
    let mut hook = bench.hook();
    let (result, _, _) = bench.issue(bench.settings(), &mut hook);
    let failure = result.unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "acme-rate-limited"));
    assert!(failure.message.contains("too many certificates") && failure.message.contains("Try later"), "{}", failure.message);
}

#[test]
fn the_terms_of_service_need_the_word_of_the_person() {
    let bench = bench();
    let mut hook = bench.hook();
    let mut settings = bench.settings();
    settings.agree_terms = false;
    let (result, _, _) = bench.issue(settings, &mut hook);
    let failure = result.unwrap_err();
    assert_eq!(failure.exit, exit::USAGE);
    assert!(failure.message.contains("--accept-terms") && failure.message.contains("https://ca.test/terms.pdf"), "{}", failure.message);
    assert!(!bench.ca.log().iter().any(|line| line.contains("new-acct")), "no account is made without the word: {:?}", bench.ca.log());
}

#[test]
fn an_authority_without_terms_needs_no_agreement() {
    let bench = bench();
    bench.ca.with(|state| state.terms = None);
    let mut hook = bench.hook();
    let mut settings = bench.settings();
    settings.agree_terms = false;
    settings.email = None;
    let (result, _, _) = bench.issue(settings, &mut hook);
    result.unwrap();
}

#[test]
fn a_record_that_is_not_in_the_zone_is_a_refusal_with_the_reason_as_words_and_the_hook_is_asked_to_clean_up() {
    let bench = bench();
    let mut hook = bench.hook();
    hook.publish = false;
    let (result, err, _) = bench.issue(bench.settings(), &mut hook);
    let failure = result.unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "acme-invalid"));
    assert!(failure.message.contains("No TXT record found at _acme-challenge.www.example.test second line"), "the newline and the bell became spaces: {:?}", failure.message);
    assert!(!failure.message.contains('\u{7}') && !failure.message.contains('\n'));
    assert!(hook.calls.iter().any(|call| call.starts_with("cleanup ")), "{:?}", hook.calls);
    assert!(!err.contains("[4/5]"), "no request is sent for a host that was not proven: {err}");
    assert!(!bench.ca.log().iter().any(|line| line.contains("finalize")));
}

#[test]
fn a_hook_that_fails_stops_the_request_before_the_authority_is_told_to_look() {
    let bench = bench();
    let mut hook = bench.hook();
    hook.fail_present = true;
    let (result, _, sleeps) = bench.issue(bench.settings(), &mut hook);
    assert_eq!(result.unwrap_err().code, "dns-hook-failed");
    assert!(hook.calls.iter().any(|call| call.starts_with("cleanup ")), "a record that may be half there is asked to go: {:?}", hook.calls);
    assert!(!bench.ca.log().iter().any(|line| line.contains("chall")), "{:?}", bench.ca.log());
    assert!(sleeps.is_empty());
}

#[test]
fn an_authority_with_no_dns_challenge_is_a_refusal_that_lists_what_it_offers() {
    let bench = bench();
    bench.ca.with(|state| state.offer_dns = false);
    let mut hook = bench.hook();
    let (result, _, _) = bench.issue(bench.settings(), &mut hook);
    let failure = result.unwrap_err();
    assert_eq!(failure.code, "acme-no-challenge");
    assert!(failure.message.contains("http-01"), "{}", failure.message);
    assert!(hook.calls.is_empty());
}

#[test]
fn an_authorization_that_stays_pending_is_given_up_after_the_looks_and_the_record_is_taken_away() {
    let bench = bench();
    bench.ca.with(|state| state.pending_looks = u32::MAX);
    let mut hook = bench.hook();
    let mut settings = bench.settings();
    settings.dns_wait = 0;
    let (result, _, sleeps) = bench.issue(settings, &mut hook);
    let failure = result.unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "acme-timeout"));
    assert_eq!(sleeps.len(), (MAX_POLLS - 1) as usize);
    assert!(sleeps.iter().all(|seconds| *seconds == POLL_SECONDS));
    assert!(hook.calls.last().unwrap().starts_with("cleanup "));
}

#[test]
fn a_retry_after_of_the_authority_sets_the_wait_between_one_and_the_cap() {
    let bench = bench();
    bench.ca.with(|state| state.retry_after = Some("999"));
    let mut hook = bench.hook();
    let mut settings = bench.settings();
    settings.dns_wait = 0;
    let (result, _, sleeps) = bench.issue(settings.clone(), &mut hook);
    result.unwrap();
    assert_eq!(&sleeps[..2], &[RETRY_AFTER_MAX, RETRY_AFTER_MAX], "a wait of 999 seconds is the cap: {sleeps:?}");
    let other = self::bench();
    other.ca.with(|state| state.retry_after = Some("0"));
    let mut hook = other.hook();
    let (result, _, sleeps) = other.issue(settings, &mut hook);
    result.unwrap();
    assert_eq!(&sleeps[..2], &[1, 1], "0 is one second, never a busy loop: {sleeps:?}");
}

#[test]
fn the_wait_after_the_record_is_at_most_the_cap() {
    let bench = bench();
    let mut hook = bench.hook();
    let mut settings = bench.settings();
    settings.dns_wait = u64::MAX;
    let (result, _, sleeps) = bench.issue(settings, &mut hook);
    result.unwrap();
    assert_eq!(sleeps[0], DNS_WAIT_MAX);
}

#[test]
fn a_directory_that_is_not_https_or_an_address_that_cannot_be_one_is_refused_before_anything_is_sent() {
    let bench = bench();
    for directory in ["http://ca.test/directory", "ftp://ca.test/", "https://ca.test/dir ectory", "https://ca.test/\u{e9}"] {
        let mut settings = bench.settings();
        settings.directory = directory.to_string();
        let sleep = |_: u64| {};
        let failure = Client::new(&bench.ca, &bench.account, settings, &sleep).err().unwrap();
        assert_eq!(failure.exit, exit::USAGE, "{directory}");
    }
    for email in ["nobody", "a b@example.test", "a,b@example.test", "a\"b@example.test"] {
        let mut settings = bench.settings();
        settings.email = Some(email.to_string());
        let sleep = |_: u64| {};
        assert_eq!(Client::new(&bench.ca, &bench.account, settings, &sleep).err().unwrap().exit, exit::USAGE, "{email}");
    }
    assert!(bench.ca.log().is_empty());
}

#[test]
fn a_directory_without_the_three_addresses_is_not_an_acme_directory() {
    struct Odd(&'static str);
    impl Transport for Odd {
        fn send(&self, _: &HttpCall) -> Result<HttpReply, String> {
            Ok(HttpReply { status: 200, headers: vec![], body: self.0.as_bytes().to_vec() })
        }
    }
    let account = Es256Key::from_secret(&[7u8; 32]).unwrap();
    let sleep = |_: u64| {};
    for body in ["{}", "not json", "{\"newNonce\":\"https://x.test/n\",\"newAccount\":\"https://x.test/a\"}", "{\"newNonce\":\"http://x.test/n\",\"newAccount\":\"https://x.test/a\",\"newOrder\":\"https://x.test/o\"}"] {
        let odd = Odd(body);
        let settings = Settings { directory: DIRECTORY.to_string(), email: None, agree_terms: true, dns_wait: 0 };
        let mut hook = Hook { zone: Arc::new(Mutex::new(Vec::new())), calls: Vec::new(), fail_present: false, publish: true };
        let key = Es256Key::from_secret(&[9u8; 32]).unwrap();
        let failure = Client::new(&odd, &account, settings, &sleep).unwrap().issue(&only(HOST), &key, Proof::Dns01(&mut hook), &mut Vec::<u8>::new()).unwrap_err();
        assert_eq!(failure.code, "acme-directory", "{body}");
    }
}

#[test]
fn an_authority_that_cannot_be_reached_is_a_try_later_that_names_the_host() {
    struct Down;
    impl Transport for Down {
        fn send(&self, _: &HttpCall) -> Result<HttpReply, String> {
            Err("connection refused\nsecond line".to_string())
        }
    }
    let account = Es256Key::from_secret(&[7u8; 32]).unwrap();
    let key = Es256Key::from_secret(&[9u8; 32]).unwrap();
    let sleep = |_: u64| {};
    let settings = Settings { directory: DIRECTORY.to_string(), email: None, agree_terms: true, dns_wait: 0 };
    let mut hook = Hook { zone: Arc::new(Mutex::new(Vec::new())), calls: Vec::new(), fail_present: false, publish: true };
    let failure = Client::new(&Down, &account, settings, &sleep).unwrap().issue(&only(HOST), &key, Proof::Dns01(&mut hook), &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "acme-unreachable"));
    assert!(failure.message.starts_with("ca.test cannot be reached: connection refused second line"), "{}", failure.message);
}

#[test]
fn an_authority_that_gives_no_answer_in_time_is_a_try_later_that_names_the_host_and_what_was_waited_for() {
    struct Silent;
    impl Transport for Silent {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            assert_eq!(call.limits, CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(7)), ..CallLimits::json() }, "the time of the client is the time of the request");
            Err("timeout: global".to_string())
        }
    }
    let account = Es256Key::from_secret(&[7u8; 32]).unwrap();
    let key = Es256Key::from_secret(&[9u8; 32]).unwrap();
    let sleep = |_: u64| {};
    let settings = Settings { directory: DIRECTORY.to_string(), email: None, agree_terms: true, dns_wait: 0 };
    let failure = Client::new(&Silent, &account, settings, &sleep).unwrap().with_request_time(Duration::from_secs(7)).issue(&only(HOST), &key, Proof::Http01, &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "acme-timeout"));
    assert_eq!(failure.message, "ca.test: waiting for the directory of the authority: no answer in 7 s");
}

#[test]
fn a_request_after_the_directory_that_gets_no_answer_names_what_was_waited_for_and_the_time_of_a_request_is_thirty_seconds() {
    struct SilentNonce<'a>(&'a Ca);
    impl Transport for SilentNonce<'_> {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            if call.method == Method::Head {
                return Err("timeout: recv response".to_string());
            }
            self.0.send(call)
        }
    }
    let bench = bench();
    let sleep = |_: u64| {};
    let silent = SilentNonce(&bench.ca);
    let failure = Client::new(&silent, &bench.account, bench.settings(), &sleep).unwrap().issue(&only(HOST), &bench.certificate_key, Proof::Http01, &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "acme-timeout"));
    assert_eq!(failure.message, "ca.test: waiting for a nonce: no answer in 30 s");
    assert_eq!(REQUEST_SECONDS, 30);
}

#[test]
fn a_host_that_cannot_be_in_a_certificate_is_refused_before_anything_is_sent() {
    let bench = bench();
    for host in ["", "localhost", "127.0.0.1", "UPPER.example.test", "a b.example.test", "-a.example.test", "a..example.test", "*.*.example.test", "*.test", "a.example.test.", "a;b.example.test", "ex\u{e4}mple.test"] {
        let mut hook = bench.hook();
        let sleeps = RefCell::new(Vec::<u64>::new());
        let record = |seconds: u64| sleeps.borrow_mut().push(seconds);
        let failure = Client::new(&bench.ca, &bench.account, bench.settings(), &record).unwrap().issue(&only(host), &bench.certificate_key, Proof::Dns01(&mut hook), &mut Vec::<u8>::new()).unwrap_err();
        assert_eq!(failure.exit, exit::USAGE, "{host:?}");
    }
    assert!(bench.ca.log().is_empty());
    let long_label = format!("{}.example.test", "a".repeat(64));
    assert!(!valid_name(&long_label));
    assert!(valid_name(&format!("{}.example.test", "a".repeat(63))));
    assert!(!valid_name(&format!("{}.test", "a.".repeat(130))), "more than 253 bytes");
}

// -------------------------------------------------------------------------------------------------------------------------
// Keys, JWK, the request, base64.
// -------------------------------------------------------------------------------------------------------------------------

/// The key of RFC 7515, appendix A.3 (ES256): `d` and the coordinates the RFC publishes.
const RFC_D: &str = "jpsQnnGQmL-YBIffH1136cspYG6-0iY7X1fCE9-E9LI";
const RFC_X: &str = "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU";
const RFC_Y: &str = "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0";

#[test]
fn the_jwk_of_the_key_of_rfc_7515_a_3_has_its_published_coordinates_in_the_canonical_form() {
    let key = Es256Key::from_secret(&unbase64(RFC_D, true).unwrap()).unwrap();
    let canonical = format!("{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{RFC_X}\",\"y\":\"{RFC_Y}\"}}");
    assert_eq!(jwk(&key), canonical, "the members are crv, kty, x, y, without white space");
    assert_eq!(thumbprint(&key), base64url(&sha256(canonical.as_bytes())));
    assert_eq!(thumbprint(&key).len(), 43);
}

#[test]
fn the_text_of_the_record_is_the_hash_of_the_token_and_the_thumbprint() {
    let key = Es256Key::from_secret(&unbase64(RFC_D, true).unwrap()).unwrap();
    let expected = base64url(&sha256(format!("abc.{}", thumbprint(&key)).as_bytes()));
    assert_eq!(record_value("abc", &key), expected);
    assert_ne!(record_value("abd", &key), expected);
    assert_eq!(record_name("a.example.test"), "_acme-challenge.a.example.test");
}

#[test]
fn a_key_is_written_as_pkcs8_pem_and_read_back_whole() {
    let key = Es256Key::from_secret(&[5u8; 32]).unwrap();
    let text = key_pem(&key);
    assert!(text.starts_with("-----BEGIN PRIVATE KEY-----\n") && text.ends_with("-----END PRIVATE KEY-----\n"));
    assert!(text.lines().all(|line| line.len() <= 64));
    let der = pem_der(&text, "PRIVATE KEY").unwrap();
    assert_eq!(der.len(), PKCS8_LEN);
    assert_eq!(&der[..3], &[0x30, 0x81, 0x87], "a sequence of 135 bytes");
    let back = key_from_pem(&text, "the test key").unwrap();
    assert_eq!(back.public_sec1(), key.public_sec1());
    assert_eq!(back.secret().expose(), &[5u8; 32]);
}

#[test]
fn text_that_is_not_a_key_of_this_program_is_refused_by_name() {
    let key = Es256Key::from_secret(&[5u8; 32]).unwrap();
    let mut der = pkcs8(&key).to_vec();
    let good = pem("PRIVATE KEY", &der).to_string();
    let wrong_public = {
        let last = der.len() - 1;
        der[last] ^= 1;
        pem("PRIVATE KEY", &der).to_string()
    };
    der.truncate(100);
    let cases: Vec<(String, &str)> = vec![
        (String::new(), "empty"),
        ("hello".to_string(), "words"),
        (good.replace("PRIVATE KEY", "CERTIFICATE"), "another label"),
        (wrong_public, "a public key that the secret does not make"),
        (pem("PRIVATE KEY", &der).to_string(), "cut short"),
        (good.replace('A', "!"), "not base64"),
    ];
    for (text, why) in cases {
        let failure = key_from_pem(&text, "the file x").err().unwrap_or_else(|| panic!("{why} was taken"));
        assert_eq!((failure.exit, failure.code.as_str()), (exit::INTEGRITY, "acme-key"), "{why}");
        assert!(failure.message.starts_with("the file x is not a key that azproxy wrote"), "{}", failure.message);
    }
}

#[test]
fn the_certificate_request_is_a_pkcs10_signed_by_its_own_key_for_the_host() {
    let key = Es256Key::from_secret(&[9u8; 32]).unwrap();
    let csr = certificate_request(&key, &only(HOST)).unwrap();
    let read = read_csr(&csr);
    assert_eq!(read.public, key.public_sec1().to_vec());
    assert!(es256_verify_der(&read.public, &read.info, &read.signature));
    assert!(read.attributes.windows(HOST.len()).any(|window| window == HOST.as_bytes()));
    assert!(read.subject.windows(HOST.len()).any(|window| window == HOST.as_bytes()), "the common name is the host");
    let mut changed = read.info.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert!(!es256_verify_der(&read.public, &changed, &read.signature), "the signature covers the whole of the request");
}

#[test]
fn a_host_over_64_bytes_has_no_common_name_and_the_request_still_names_it() {
    let key = Es256Key::from_secret(&[9u8; 32]).unwrap();
    let host = format!("{}.{}.{}.example.test", "a".repeat(40), "b".repeat(40), "c".repeat(40));
    assert!(valid_name(&host) && host.len() > 64);
    let read = read_csr(&certificate_request(&key, &only(&host)).unwrap());
    assert_eq!(read.subject, Vec::<u8>::new(), "an empty name");
    assert!(read.attributes.windows(host.len()).any(|window| window == host.as_bytes()));
    assert!(es256_verify_der(&read.public, &read.info, &read.signature), "long lengths are encoded and signed right");
}

#[test]
fn base64_is_padded_for_pem_and_url_safe_for_a_jws() {
    let vectors: [(&[u8], &str); 7] = [(b"", ""), (b"f", "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v"), (b"foob", "Zm9vYg=="), (b"fooba", "Zm9vYmE="), (b"foobar", "Zm9vYmFy")];
    for (bytes, text) in vectors {
        assert_eq!(base64(bytes), text);
        assert_eq!(unbase64(text, false).unwrap(), bytes);
    }
    assert_eq!(base64(&[0xfb, 0xff, 0xfe]), "+//+");
    assert_eq!(base64url(&[0xfb, 0xff, 0xfe]), "-__-");
    assert_eq!(unbase64("-__-", true).unwrap(), vec![0xfb, 0xff, 0xfe]);
    assert_eq!(unbase64("+//+", false).unwrap(), vec![0xfb, 0xff, 0xfe]);
    assert_eq!(unbase64("Zm9v\nYmFy\n", false).unwrap(), b"foobar", "a PEM body has line breaks");
    assert_eq!(unbase64("Zg", false).unwrap(), b"f", "padding that is left out is taken");
    for (text, url) in [("+//+", true), ("-__-", false), ("Z", true), ("Zg=", false), ("Zg==Zg==", false), ("Zm9v=", false), ("Zm 9v", true), ("Z*==", false), ("Zg===", false)] {
        assert_eq!(unbase64(text, url), None, "{text:?} {url}");
    }
}

// -------------------------------------------------------------------------------------------------------------------------
// The command of the person.
// -------------------------------------------------------------------------------------------------------------------------

#[cfg(unix)]
mod command {
    use std::{os::unix::fs::PermissionsExt, path::Path};

    use super::*;

    /// A script in `dir` that writes what it is called with to `log` and then does `then`.
    fn script(dir: &Path, name: &str, then: &str) -> PathBuf {
        let path = dir.join(name);
        let log = dir.join(format!("{name}.log"));
        std::fs::write(&path, format!("#!/bin/sh\nprintf '%s|' \"$@\" >> '{}'\nprintf '\\n' >> '{}'\n{then}\n", log.display(), log.display())).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// A script that was just written may be busy for an instant when another test starts a process at the same moment (the file
    /// was open for writing in the process that was being made): the start is tried again.
    fn run(hook: &mut CommandHook, present: bool, host: &str, value: &str) -> Result<(), Failure> {
        for _ in 0..20 {
            let result = if present { hook.present(host, value) } else { hook.cleanup(host, value) };
            match &result {
                Err(failure) if failure.code == "dns-hook-start" && failure.message.contains("busy") => std::thread::sleep(Duration::from_millis(100)),
                _ => return result,
            }
        }
        if present { hook.present(host, value) } else { hook.cleanup(host, value) }
    }

    #[test]
    fn the_hook_gets_the_action_the_host_and_the_value_as_three_words() {
        let dir = TempDir::new("azproxy-acme-hook");
        let program = script(dir.path(), "hook.sh", "exit 0");
        let mut hook = CommandHook::new(&program);
        run(&mut hook, true, HOST, "Abc-_123").unwrap();
        run(&mut hook, false, HOST, "Abc-_123").unwrap();
        let log = std::fs::read_to_string(dir.path().join("hook.sh.log")).unwrap();
        assert_eq!(log, format!("present|{HOST}|Abc-_123|\ncleanup|{HOST}|Abc-_123|\n"));
    }

    #[test]
    fn a_hook_is_known_by_its_words_and_so_is_the_shell_that_ends_it() {
        let program = Path::new("/opt/hook.sh");
        for words in ["/opt/hook.sh present example.test abc", "/opt/hook.sh cleanup example.test abc", "/bin/sh /opt/hook.sh present example.test abc", "/usr/bin/python3 -I /opt/hook.sh cleanup example.test abc"] {
            assert!(runs_hook(words, program), "{words}");
        }
        for words in ["", "/opt/hook.sh", "/opt/hook.sh present", "/opt/hook.sh other example.test abc", "/home/opt/hook.sh present example.test abc", "/opt/hook.shx present example.test abc", "sh -i"] {
            assert!(!runs_hook(words, program), "{words}");
        }
        assert!(ends_hook("/bin/sh -c kill -9 -$0 4321"));
        for words in ["/bin/sh -c kill -9 -$0 ", "/bin/sh -c kill -9 -$0 4321; id", "/bin/sh -c kill -9 -$0", "/bin/sh -c id", "sh -c kill -9 -$0 4321"] {
            assert!(!ends_hook(words), "{words}");
        }
    }

    /// The words that the kernel has for the two processes are the ones that are looked for: a hook that takes too long, and the shell that ends it.
    #[test]
    #[cfg(target_os = "linux")]
    fn the_words_of_a_running_hook_are_the_ones_that_are_looked_for() {
        let dir = TempDir::new("azproxy-acme-hook");
        let program = script(dir.path(), "hook.sh", &format!("tr '\\0' ' ' < /proc/$$/cmdline > '{}'", dir.path().join("words").display()));
        run(&mut CommandHook::new(&program), true, HOST, "Abc-_123").unwrap();
        let words = std::fs::read_to_string(dir.path().join("words")).unwrap();
        assert!(runs_hook(words.trim_end(), &program), "{words}");
    }

    #[test]
    fn a_value_with_shell_characters_is_one_word_and_nothing_is_run_by_a_shell() {
        let dir = TempDir::new("azproxy-acme-hook");
        let program = script(dir.path(), "hook.sh", "exit 0");
        let marker = dir.path().join("pwned");
        let value = format!("x; touch {} #", marker.display());
        let mut hook = CommandHook::new(&program);
        run(&mut hook, true, HOST, &value).unwrap();
        assert!(!marker.exists(), "the value is an argument and not a command");
        let log = std::fs::read_to_string(dir.path().join("hook.sh.log")).unwrap();
        assert!(log.starts_with(&format!("present|{HOST}|x; touch ")), "{log}");
    }

    #[test]
    fn a_host_that_is_no_host_name_never_starts_the_command() {
        let dir = TempDir::new("azproxy-acme-hook");
        let program = script(dir.path(), "hook.sh", "exit 0");
        let mut hook = CommandHook::new(&program);
        for host in ["", "a b.example.test", "a;b.example.test", "$(id).example.test", "UP.example.test", "-x.example.test", "a\nb.example.test", "../x.example.test", "localhost"] {
            let failure = hook.present(host, "value").unwrap_err();
            assert_eq!(failure.exit, exit::USAGE, "{host:?}");
        }
        assert!(!dir.path().join("hook.sh.log").exists(), "the command was not started");
    }

    #[test]
    fn a_command_that_fails_is_a_failure_with_its_status_and_the_record_it_did_not_manage() {
        let dir = TempDir::new("azproxy-acme-hook");
        let program = script(dir.path(), "hook.sh", "exit 3");
        let mut hook = CommandHook::new(&program);
        let failure = run(&mut hook, true, HOST, "v").unwrap_err();
        assert_eq!(failure.code, "dns-hook-failed");
        assert!(failure.message.contains("ended with status 3") && failure.message.contains("_acme-challenge.www.example.test was not put in the zone"), "{}", failure.message);
        let failure = run(&mut hook, false, HOST, "v").unwrap_err();
        assert!(failure.message.contains("was not taken away"), "{}", failure.message);
    }

    #[test]
    fn a_command_that_does_not_end_is_stopped_and_the_failure_says_how_long_it_had() {
        let dir = TempDir::new("azproxy-acme-hook");
        let program = script(dir.path(), "hook.sh", "exec sleep 30");
        let mut hook = CommandHook::new(&program);
        hook.timeout = Duration::from_millis(400);
        let start = Instant::now();
        let failure = run(&mut hook, true, HOST, "v").unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(10), "it was stopped and not waited for");
        assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "dns-hook-timeout"));
        assert!(failure.message.contains("did not end in 0 seconds") || failure.message.contains("seconds and was stopped"), "{}", failure.message);
    }

    #[test]
    fn a_command_that_is_a_bare_name_is_never_looked_up_in_path() {
        let lookup = |_: &str| None;
        for program in ["hook.sh", "hook", "sh"] {
            let failure = CommandHook::from_flags(program, &[], &lookup).unwrap_err();
            assert_eq!(failure.exit, exit::USAGE, "{program}");
            assert!(failure.message.contains("not looked up in PATH") && failure.message.contains(&format!("./{program}")), "{}", failure.message);
            let failure = CommandHook::new(program).present(HOST, "v").unwrap_err();
            assert_eq!((failure.code.as_str(), failure.message.contains("not looked up in PATH")), ("dns-hook-start", true), "{program}");
        }
        let hook = CommandHook::from_flags("./hook.sh", &[], &lookup).unwrap();
        assert!(hook.program.is_absolute() && hook.program.ends_with("hook.sh"), "{:?}", hook.program);
        assert!(CommandHook::from_flags("/opt/azproxy/hook", &[], &lookup).is_ok());
    }

    #[test]
    fn the_command_gets_the_variables_that_are_named_and_a_short_path_and_no_others() {
        let dir = TempDir::new("azproxy-acme-hook");
        let program = script(dir.path(), "hook.sh", &format!("env > '{}'", dir.path().join("seen").display()));
        let lookup = |name: &str| match name {
            "ZONE_TOKEN" => Some("t0k3n".to_string()),
            "OTHER_NAME" => Some("two".to_string()),
            _ => None,
        };
        let mut hook = CommandHook::from_flags(program.to_str().unwrap(), &["ZONE_TOKEN", "OTHER_NAME", "ZONE_TOKEN"], &lookup).unwrap();
        run(&mut hook, true, HOST, "v").unwrap();
        let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
        let lines: Vec<&str> = seen.lines().collect();
        assert!(lines.contains(&"ZONE_TOKEN=t0k3n") && lines.contains(&"OTHER_NAME=two"), "{seen}");
        assert!(lines.contains(&format!("PATH={HOOK_PATH}").as_str()), "{seen}");
        assert!(!lines.iter().any(|line| line.starts_with("CARGO_") || line.starts_with("HOME=") || line.starts_with("USER=")), "the variables of this program stay here: {seen}");
        assert_eq!(lines.iter().filter(|line| line.starts_with("ZONE_TOKEN=")).count(), 1);
        let mut plain = CommandHook::new(&program);
        run(&mut plain, false, HOST, "v").unwrap();
        let seen = std::fs::read_to_string(dir.path().join("seen")).unwrap();
        assert!(!seen.contains("ZONE_TOKEN") && seen.contains(&format!("PATH={HOOK_PATH}")), "{seen}");
    }

    #[test]
    fn a_variable_name_that_is_wrong_or_not_set_is_a_usage_failure_that_names_it() {
        let lookup = |name: &str| (name == "SET").then(|| "x".to_string());
        for (name, says) in [("", "no name of a variable"), ("1X", "no name of a variable"), ("A-B", "no name of a variable"), ("A B", "no name of a variable"), ("NOT_SET", "no variable NOT_SET")] {
            let failure = CommandHook::from_flags("/opt/hook", &[name], &lookup).unwrap_err();
            assert_eq!(failure.exit, exit::USAGE, "{name:?}");
            assert!(failure.message.contains(says), "{name:?}: {}", failure.message);
        }
        let many: Vec<String> = (0..=HOOK_VARS_MAX).map(|n| format!("V{n}")).collect();
        let names: Vec<&str> = many.iter().map(String::as_str).collect();
        let failure = CommandHook::from_flags("/opt/hook", &names, &|_: &str| Some("x".to_string())).unwrap_err();
        assert!(failure.message.contains("the most is 32"), "{}", failure.message);
    }

    #[test]
    fn a_command_that_started_a_program_and_does_not_end_is_stopped_with_that_program() {
        let dir = TempDir::new("azproxy-acme-hook");
        let started = dir.path().join("started");
        let program = azul_testroom::stand_in(dir.path(), "hook", &["leave", "300000", "write", started.to_str().unwrap(), "{pid} {child}", "wait", "300000"]);
        let mut hook = CommandHook::new(&program);
        hook.timeout = Duration::from_secs(2);
        let failure = run(&mut hook, true, HOST, "v").unwrap_err();
        assert_eq!(failure.code, "dns-hook-timeout");
        let numbers = std::fs::read_to_string(started).expect("the command had started its program before it was stopped");
        let numbers: Vec<u32> = numbers.split_whitespace().map(|number| number.parse().unwrap()).collect();
        assert_eq!(numbers.len(), 2, "the command and the program that it started");
        let mut left = Vec::new();
        for _ in 0..40 {
            left = numbers.iter().filter(|number| azul_testroom::runs(**number)).collect();
            if left.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(left.is_empty(), "programs of the stopped command are still running: {left:?}");
    }

    #[test]
    fn a_command_that_is_not_there_says_which_one_and_how_it_is_called() {
        let dir = TempDir::new("azproxy-acme-hook");
        let mut hook = CommandHook::new(dir.path().join("nothing-here"));
        let failure = hook.present(HOST, "v").unwrap_err();
        assert_eq!(failure.code, "dns-hook-start");
        assert!(failure.message.contains("nothing-here") && failure.message.contains("--dns-hook") && failure.message.contains("present www.example.test VALUE"), "{}", failure.message);
    }
}

// -------------------------------------------------------------------------------------------------------------------------
// The files, and the whole of a request.
// -------------------------------------------------------------------------------------------------------------------------

fn request<'a>(bench: &Bench, names: &'a [String], limits: &'a Limits, renew: bool) -> Request<'a> {
    Request { host: HOST, names, scope: SCOPE, settings: bench.settings(), renew, new_account: false, limits, now: NOW }
}

fn obtain_with(home: &Home, bench: &Bench, limits: &Limits, renew: bool, hook: Option<&mut Hook>, seed: u8) -> (Result<Obtained, Failure>, String) {
    let mut err = Vec::new();
    let sleep = |_: u64| {};
    let mut rng = SeqRng::counting(seed, 4096);
    let dns = hook.map(|hook| hook as &mut dyn DnsHook);
    let result = obtain(home, &request(bench, &only(HOST), limits, renew), &bench.ca, dns, &mut rng, &sleep, &mut err);
    (result, String::from_utf8(err).unwrap())
}

#[test]
fn the_files_have_their_names_in_the_folder_of_the_home() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    assert_eq!(account_file(&home, SCOPE, DIRECTORY).unwrap(), dir.path().join("acme").join("account-main-ca.test.key"));
    assert_eq!(account_file(&home, SCOPE, "https://localhost:14000/dir").unwrap(), dir.path().join("acme").join("account-main-localhost-14000.key"));
    assert_eq!(account_file(&home, SCOPE, LETS_ENCRYPT).unwrap(), dir.path().join("acme").join("account-main-acme-v02.api.letsencrypt.org.key"));
    assert_eq!(bundle_file(&home, HOST), dir.path().join("acme").join("certificate-www.example.test.pem"));
    for directory in ["https://[::1]:14000/dir", "https:///dir", "https://ex ample.test/"] {
        assert_eq!(account_file(&home, SCOPE, directory).unwrap_err().exit, exit::USAGE, "{directory}");
    }
    let long = "n".repeat(65);
    for scope in ["", "a b", "a/b", "../x", "a\nb", long.as_str()] {
        assert_eq!(account_file(&home, scope, DIRECTORY).unwrap_err().exit, exit::USAGE, "{scope:?}");
    }
    assert_eq!(account_file(&home, "web-1_a.b", DIRECTORY).unwrap(), dir.path().join("acme").join("account-web-1_a.b-ca.test.key"), "the account of a network and the account of a proxy have their own files");
}

#[test]
fn a_certificate_is_asked_for_saved_with_its_key_and_the_account_key_is_made_once() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let mut hook = bench.hook();
    let (result, err) = obtain_with(&home, &bench, &limits, false, Some(&mut hook), 1);
    let obtained = result.unwrap();
    assert!(obtained.fresh);
    let loaded = certs::check(&obtained.bundle, &limits, Policy::Hybrid, NOW, Some(HOST)).unwrap();
    assert!(loaded.names_host(HOST));
    assert!(err.contains("a new account key for ca.test is in "), "{err}");
    let account = account_file(&home, SCOPE, DIRECTORY).unwrap();
    let saved = bundle_file(&home, HOST);
    assert_eq!(std::fs::read(&saved).unwrap(), obtained.bundle, "the pair that is sent is the pair that is kept");
    let first_account = std::fs::read(&account).unwrap();
    assert!(String::from_utf8_lossy(&first_account).starts_with("-----BEGIN PRIVATE KEY-----"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [&account, &saved] {
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600, "{}", path.display());
        }
    }
    for shown in [&err, &format!("{:?}", obtained)] {
        assert!(!shown.contains("PRIVATE KEY"), "no key in what is shown");
    }
    assert!(!crate::lock::held(dir.path()), "the lock of the folder is let go");
    assert!(bench.ca.problems().is_empty(), "{:?}", bench.ca.problems());
}

#[test]
fn a_saved_certificate_with_days_left_is_used_again_without_asking_the_authority_or_the_zone() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let mut hook = bench.hook();
    let first = obtain_with(&home, &bench, &limits, false, Some(&mut hook), 1).0.unwrap();
    let requests = bench.ca.log().len();
    let (second, err) = obtain_with(&home, &bench, &limits, false, None, 50);
    let second = second.unwrap();
    assert!(!second.fresh);
    assert_eq!(second.bundle, first.bundle);
    assert_eq!(bench.ca.log().len(), requests, "no request was sent");
    assert!(err.contains("days left: it is used again") && err.contains("--renew"), "{err}");
}

#[test]
fn a_saved_certificate_with_more_names_than_are_asked_for_is_not_given_out() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let run = |names: &[String], seed: u8| {
        let mut hook = bench.hook();
        obtain(&home, &request(&bench, names, &limits, false), &bench.ca, Some(&mut hook), &mut SeqRng::counting(seed, 4096), &|_| {}, &mut Vec::<u8>::new()).unwrap()
    };
    let wide = vec![HOST.to_string(), "*.other.test".to_string()];
    assert!(run(&wide, 1).fresh);
    assert!(!run(&wide, 50).fresh, "the same names: the saved one");
    let narrow = run(&only(HOST), 100);
    assert!(narrow.fresh);
    assert_eq!(certs::check(&narrow.bundle, &limits, Policy::Hybrid, NOW, Some(HOST)).unwrap().facts.names, [HOST], "the key of the wildcard does not go to a server that asked for one host");
}

#[test]
fn renew_asks_again_with_the_same_account_and_a_new_key_of_the_certificate() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let mut hook = bench.hook();
    let first = obtain_with(&home, &bench, &limits, false, Some(&mut hook), 1).0.unwrap();
    let account = std::fs::read(account_file(&home, SCOPE, DIRECTORY).unwrap()).unwrap();
    let mut hook = bench.hook();
    let (second, err) = obtain_with(&home, &bench, &limits, true, Some(&mut hook), 100);
    let second = second.unwrap();
    assert!(second.fresh);
    assert_ne!(second.bundle, first.bundle, "another certificate with another key");
    assert_eq!(std::fs::read(account_file(&home, SCOPE, DIRECTORY).unwrap()).unwrap(), account, "the account key is the one of the first time");
    assert!(!err.contains("a new account key"), "{err}");
    assert_eq!(std::fs::read(bundle_file(&home, HOST)).unwrap(), second.bundle, "the file holds the new pair");
    let accounts: Vec<String> = bench.ca.log().into_iter().filter(|line| line.contains("new-acct")).collect();
    assert_eq!(accounts.len(), 2, "the authority knows the account by its key and answers 200: {accounts:?}");
}

#[test]
fn a_saved_certificate_with_fewer_than_the_days_to_renew_is_asked_for_again() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    bench.ca.with(|state| state.valid = (NOW - 86_400, NOW + 10 * 86_400));
    let mut hook = bench.hook();
    let first = obtain_with(&home, &bench, &limits, false, Some(&mut hook), 1).0.unwrap();
    assert!(certs::check(&first.bundle, &limits, Policy::Hybrid, NOW, Some(HOST)).unwrap().days_left(NOW) < RENEW_DAYS);
    bench.ca.with(|state| {
        state.valid = pki::LONG;
        state.proofs.clear();
        state.finalized = false;
        state.order_reads = 0;
    });
    let mut hook = bench.hook();
    let (second, err) = obtain_with(&home, &bench, &limits, false, Some(&mut hook), 100);
    let second = second.unwrap();
    assert!(second.fresh, "{err}");
    assert!(certs::check(&second.bundle, &limits, Policy::Hybrid, NOW, Some(HOST)).unwrap().days_left(NOW) >= RENEW_DAYS);
}

#[test]
fn a_certificate_is_asked_for_only_with_a_hook_and_the_usage_failure_says_how_to_give_one() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let (result, _) = obtain_with(&home, &bench, &limits, false, None, 1);
    let failure = result.unwrap_err();
    assert_eq!(failure.exit, exit::USAGE);
    assert!(failure.message.contains("--dns-hook COMMAND") && failure.message.contains("present HOST VALUE") && failure.message.contains("cleanup HOST VALUE"), "{}", failure.message);
    assert!(bench.ca.log().is_empty());
    assert!(!account_file(&home, SCOPE, DIRECTORY).unwrap().exists(), "no key is made for a request that cannot be made");
}

#[test]
fn a_host_that_is_no_name_for_a_certificate_is_refused_first() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let mut hook = bench.hook();
    let names = only(HOST);
    let mut asked = request(&bench, &names, &limits, false);
    asked.host = "localhost";
    let mut rng = SeqRng::counting(1, 4096);
    let sleep = |_: u64| {};
    let failure = obtain(&home, &asked, &bench.ca, Some(&mut hook), &mut rng, &sleep, &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!(failure.exit, exit::USAGE);
    assert!(bench.ca.log().is_empty() && hook.calls.is_empty());
}

#[cfg(unix)]
#[test]
fn an_account_key_that_others_can_read_is_not_used() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let mut hook = bench.hook();
    obtain_with(&home, &bench, &limits, false, Some(&mut hook), 1).0.unwrap();
    let account = account_file(&home, SCOPE, DIRECTORY).unwrap();
    std::fs::set_permissions(&account, std::fs::Permissions::from_mode(0o644)).unwrap();
    let before = bench.ca.log().len();
    let mut hook = bench.hook();
    let failure = obtain_with(&home, &bench, &limits, true, Some(&mut hook), 100).0.unwrap_err();
    assert!(failure.message.contains("account-main-ca.test.key"), "{}", failure.message);
    assert_eq!(bench.ca.log().len(), before, "nothing was sent with a key that others could have taken");
}

#[test]
fn a_file_that_is_not_an_account_key_is_not_replaced_and_not_used() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let account = account_file(&home, SCOPE, DIRECTORY).unwrap();
    perm::write_file(&account, b"words that are not a key\n", 0o600, true).unwrap();
    let mut hook = bench.hook();
    let failure = obtain_with(&home, &bench, &limits, false, Some(&mut hook), 1).0.unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::INTEGRITY, "acme-key"));
    assert_eq!(std::fs::read(&account).unwrap(), b"words that are not a key\n", "the file is left as it was");
    assert!(bench.ca.log().is_empty());
}

#[test]
fn a_certificate_of_another_host_than_the_one_asked_for_is_not_saved() {
    struct Wrong(Ca);
    impl Transport for Wrong {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            let mut reply = self.0.send(call)?;
            if call.url.ends_with("/cert/1") {
                reply.body = pki::make(&["other.example.test"], pki::LONG, 1).chain_pem;
            }
            Ok(reply)
        }
    }
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let zone: Zone = Arc::new(Mutex::new(Vec::new()));
    let wrong = Wrong(ca(&zone));
    let limits = limits();
    let bench = bench();
    let mut hook = Hook { zone, calls: Vec::new(), fail_present: false, publish: true };
    let names = only(HOST);
    let asked = request(&bench, &names, &limits, false);
    let mut rng = SeqRng::counting(1, 4096);
    let sleep = |_: u64| {};
    let failure = obtain(&home, &asked, &wrong, Some(&mut hook), &mut rng, &sleep, &mut Vec::<u8>::new()).unwrap_err();
    assert!(failure.message.contains("certificate") && failure.exit != exit::OK, "{}", failure.message);
    assert!(!bundle_file(&home, HOST).exists(), "a certificate that would not serve is not kept");
}

// -------------------------------------------------------------------------------------------------------------------------
// The proof `http-01`, the limits and the renewal information.
// -------------------------------------------------------------------------------------------------------------------------

impl Bench {
    /// A bench whose servers of the host answer the token as a server of azproxy does: `TOKEN.THUMBPRINT` of this bench's account.
    fn http() -> Bench {
        let bench = bench();
        let thumb = thumbprint(&bench.account);
        let prover: Prover = Arc::new(move |host, token| (host == HOST).then(|| format!("{token}.{thumb}")));
        bench.ca.with(|state| state.http_prover = Some(prover));
        bench
    }

    /// One whole request with the proof `http-01`, and what was written on `err` and the seconds that were waited.
    fn issue_http(&self) -> (Result<Vec<u8>, Failure>, String, Vec<u64>) {
        let sleeps = RefCell::new(Vec::new());
        let record = |seconds: u64| sleeps.borrow_mut().push(seconds);
        let mut err = Vec::new();
        let result = Client::new(&self.ca, &self.account, self.settings(), &record).and_then(|mut client| client.issue(&only(HOST), &self.certificate_key, Proof::Http01, &mut err));
        (result, String::from_utf8(err).unwrap(), sleeps.into_inner())
    }
}

#[test]
fn a_certificate_is_issued_when_the_servers_of_the_host_answer_the_token() {
    let bench = Bench::http();
    let (result, err, sleeps) = bench.issue_http();
    let chain = result.unwrap();
    assert!(bench.ca.problems().is_empty(), "{:?}", bench.ca.problems());
    let bundle = certs::join_bundle(&chain, key_pem(&bench.certificate_key).as_bytes());
    assert!(certs::check(&bundle, &limits(), Policy::Hybrid, NOW, Some(HOST)).unwrap().names_host(HOST));
    let log = bench.ca.log();
    assert!(log.iter().any(|line| line == "POST /chall/0 kid") && !log.iter().any(|line| line.contains("chall/1")), "{log:?}");
    assert_eq!(sleeps, vec![POLL_SECONDS, POLL_SECONDS, POLL_SECONDS], "no wait for a record: the servers answer at once");
    assert!(err.contains("the authority asks www.example.test for its answer at /.well-known/acme-challenge/"), "{err}");
    assert!(!err.contains("PRIVATE KEY"), "{err}");
}

#[test]
fn a_server_that_answers_with_another_accounts_thumbprint_or_with_nothing_does_not_prove_the_host() {
    for (why, answer) in [("another account", Some("tok3n-http_01.ZYXWVUTSRQPONMLKJIHGFEDCBA9876543210-_abcde")), ("no answer", None)] {
        let bench = bench();
        let prover: Prover = Arc::new(move |_, _| answer.map(str::to_string));
        bench.ca.with(|state| state.http_prover = Some(prover));
        let (result, _, _) = bench.issue_http();
        let failure = result.unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (exit::REFUSED, "acme-invalid"), "{why}");
        assert!(failure.message.contains("Fetching http://www.example.test/.well-known/acme-challenge/tok3n-http_01: Invalid response: 404 second line"), "{why}: {}", failure.message);
        assert!(!bench.ca.log().iter().any(|line| line.contains("finalize")), "{why}: no request for a host that was not proven");
    }
}

#[test]
fn an_authority_that_offers_no_http_01_is_a_refusal_that_lists_what_it_offers() {
    let bench = Bench::http();
    bench.ca.with(|state| state.offer_http = false);
    let failure = bench.issue_http().0.unwrap_err();
    assert_eq!(failure.code, "acme-no-challenge");
    assert!(failure.message.contains("no http-01 challenge") && failure.message.contains("it offers: dns-01"), "{}", failure.message);
}

#[test]
fn a_token_of_more_than_128_characters_is_refused_for_http_01() {
    struct Long<'a>(&'a Ca, usize);
    impl Transport for Long<'_> {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            let mut reply = self.0.send(call)?;
            if call.url.ends_with("/authz/1") {
                let mut value: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
                for challenge in value["challenges"].as_array_mut().unwrap() {
                    if challenge["type"] == "http-01" {
                        challenge["token"] = serde_json::Value::String("t".repeat(self.1));
                    }
                }
                reply.body = value.to_string().into_bytes();
            }
            Ok(reply)
        }
    }
    for (length, accepted) in [(128, true), (129, false)] {
        let bench = Bench::http();
        let long = Long(&bench.ca, length);
        let sleep = |_: u64| {};
        let result = Client::new(&long, &bench.account, bench.settings(), &sleep).unwrap().issue(&only(HOST), &bench.certificate_key, Proof::Http01, &mut Vec::<u8>::new());
        if accepted {
            result.unwrap();
        } else {
            let failure = result.unwrap_err();
            assert_eq!((failure.code.as_str(), failure.message.as_str()), ("acme-answer", "the challenge has no token of base64url characters"), "{length} characters");
            assert!(!bench.ca.log().iter().any(|line| line.contains("chall/0")), "the authority is not told to look for a token that is not one");
        }
    }
}

#[test]
fn a_rate_limit_keeps_the_seconds_the_authority_names_and_nothing_else() {
    for (header, wanted) in [(Some("7200"), Some(7200)), (Some(" 30 "), Some(30)), (Some("soon"), None), (Some("-5"), None), (None, None)] {
        let bench = bench();
        bench.ca.with(|state| {
            state.rate_limited = true;
            state.rate_limit_retry_after = header;
        });
        let sleep = |_: u64| {};
        let mut client = Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap();
        let failure = client.issue(&only(HOST), &bench.certificate_key, Proof::Http01, &mut Vec::<u8>::new()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "acme-rate-limited"), "{header:?}");
        assert_eq!(client.retry_after(), wanted, "{header:?}");
    }
}

#[test]
fn the_terms_of_the_authority_are_read_without_an_account_being_made() {
    let bench = bench();
    let sleep = |_: u64| {};
    assert_eq!(Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap().terms().unwrap(), Some("https://ca.test/terms.pdf".to_string()));
    assert_eq!(bench.ca.log(), ["GET /directory"], "no nonce, no account");
    bench.ca.with(|state| state.terms = None);
    assert_eq!(Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap().terms().unwrap(), None);
}

#[test]
fn the_name_of_a_certificate_for_the_renewal_information_is_the_one_of_rfc_9773() {
    let authority_key = unbase64("aYhba4dGQEHhs3uEe6CuLN4ByNQ", true).unwrap();
    assert_eq!(authority_key.len(), 20);
    assert_eq!(certificate_id(&authority_key, &[0x00, 0x87, 0x65, 0x43, 0x21]), "aYhba4dGQEHhs3uEe6CuLN4ByNQ.AIdlQyE", "the example of the RFC, with the zero byte that keeps the serial positive");
}

fn window_bench(retry_after: Option<&'static str>) -> (Bench, String) {
    let bench = bench();
    bench.ca.with(|state| {
        state.ari = true;
        state.ari_window = Some(("2027-01-20T00:00:00Z", "2027-01-22T12:00:00Z"));
        state.ari_retry_after = retry_after;
    });
    let id = certificate_id(&pki::authority_key_of(9), &[3]);
    (bench, id)
}

#[test]
fn the_window_for_the_renewal_is_asked_for_by_the_name_of_the_certificate_and_read_as_times() {
    let (bench, id) = window_bench(Some("43200"));
    let sleep = |_: u64| {};
    let window = Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap().renewal_window(&id).unwrap().unwrap();
    assert_eq!((window.start, window.end, window.recheck), (crate::der::rfc3339("2027-01-20T00:00:00Z").unwrap(), crate::der::rfc3339("2027-01-22T12:00:00Z").unwrap(), 6 * 3600), "the wait to look again is cut to six hours");
    assert_eq!(bench.ca.log(), ["GET /directory".to_string(), format!("GET /renewal/{id}")], "one GET, no signature, no account");
    for (given, wanted) in [(Some("100"), RECHECK_MIN), (Some("999999"), RECHECK_MAX), (Some("junk"), RECHECK_MAX), (None, RECHECK_MAX), (Some("7200"), 7200)] {
        let (bench, id) = window_bench(given);
        let window = Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap().renewal_window(&id).unwrap().unwrap();
        assert_eq!(window.recheck, wanted, "{given:?}");
    }
}

#[test]
fn an_authority_without_renewal_information_or_that_does_not_know_the_certificate_gives_no_window() {
    let sleep = |_: u64| {};
    let (bench, id) = window_bench(None);
    bench.ca.with(|state| state.ari = false);
    assert_eq!(Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap().renewal_window(&id).unwrap(), None);
    assert!(!bench.ca.log().iter().any(|line| line.contains("renewal")), "nothing is asked of an authority that offers none");
    let (bench, id) = window_bench(None);
    bench.ca.with(|state| state.ari_window = None);
    assert_eq!(Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap().renewal_window(&id).unwrap(), None, "a 404 is: not known");
}

#[test]
fn a_window_that_is_none_is_a_failure_with_the_reason() {
    let sleep = |_: u64| {};
    for (start, end, why) in [("2027-01-22T00:00:00Z", "2027-01-20T00:00:00Z", "ends before it begins"), ("yesterday", "tomorrow", "has no window with a start and an end")] {
        let (bench, id) = window_bench(None);
        bench.ca.with(|state| state.ari_window = Some((start, end)));
        let failure = Client::new(&bench.ca, &bench.account, bench.settings(), &sleep).unwrap().renewal_window(&id).unwrap_err();
        assert_eq!(failure.code, "acme-answer");
        assert!(failure.message.contains(why), "{}", failure.message);
    }
}

#[test]
fn the_account_key_of_a_scope_is_made_once_kept_and_replaced_only_on_request() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let mut rng = SeqRng::counting(1, 4096);
    let (first, created) = account_key(&home, "main", DIRECTORY, &mut rng, false).unwrap();
    assert!(created);
    let (again, created) = account_key(&home, "main", DIRECTORY, &mut rng, false).unwrap();
    assert!(!created);
    assert_eq!(again.public_sec1(), first.public_sec1());
    let (other_scope, created) = account_key(&home, "pages", DIRECTORY, &mut rng, false).unwrap();
    assert!(created && other_scope.public_sec1() != first.public_sec1(), "a proxy has an account of its own");
    let (replaced, created) = account_key(&home, "main", DIRECTORY, &mut rng, true).unwrap();
    assert!(created && replaced.public_sec1() != first.public_sec1(), "--new-account makes a new key");
    let on_disk = read_key(&account_file(&home, "main", DIRECTORY).unwrap(), "the account key").unwrap();
    assert_eq!(on_disk.public_sec1(), replaced.public_sec1(), "the file holds the new one");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(account_file(&home, "main", DIRECTORY).unwrap()).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(acme_dir(&home)).unwrap().permissions().mode() & 0o777, 0o700);
    }
}
