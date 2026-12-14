//! The tests of `acme.rs`: against a certificate authority that is made here (below), never against a real one.
//!
//! **The authority of the tests.** `Ca` answers the nine requests an ACME client sends (directory, nonce, newAccount, newOrder, the
//! authorization, the challenge, finalize, the order, the certificate) as RFC 8555 describes them, and it checks what a real one checks:
//! the JWS of every request (ES256 over `PROTECTED.PAYLOAD`, with the public key of the `jwk` of the first request and of the account
//! after), `alg`, `url`, a nonce that was given and is not used twice, the account's `kid`, the terms of service, that the record
//! `_acme-challenge.HOST` in the zone holds the text SHA-256 of `TOKEN.THUMBPRINT`, and that the certificate request is a PKCS#10 whose
//! signature the key in it checks and which names the host in `subjectAltName`. The certificate it issues is made by `pki_test.rs`.
//!
//! Known deviations from a real authority: no rate limits except the one a test asks for, no validity checks on the order's
//! identifiers beyond the host, one authorization and one challenge of each kind, the zone is a list in memory (no DNS), all tokens are
//! the same word, the answers are quick (the waits are counted, not slept), and the nonces are counted words.

use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};

use azdrive_cli::tools::exit;
use azul_crypto::{
    compat::{es256_verify, es256_verify_der, sha256},
    rng::testing::SeqRng,
};
use azul_storage::{testing::TempDir, HttpCall, HttpReply, Method, Transport};
use serde_json::Value;

use super::*;
use crate::pki;

const NOW: u64 = 1_800_000_000;
const HOST: &str = "www.example.test";
const TOKEN: &str = "tok3n-dns_01";
const CA: &str = "https://ca.test";
const ACCOUNT_URL: &str = "https://ca.test/acct/1";
const DIRECTORY: &str = "https://ca.test/directory";

type Zone = Arc<Mutex<Vec<(String, String)>>>;

struct State {
    nonce_counter: u32,
    live_nonces: Vec<String>,
    account_public: Option<Vec<u8>>,
    log: Vec<String>,
    problems: Vec<String>,
    bad_nonces: u32,
    rate_limited: bool,
    terms: Option<&'static str>,
    offer_dns: bool,
    pending_looks: u32,
    retry_after: Option<&'static str>,
    challenge_answered: bool,
    challenge_ok: bool,
    looks: u32,
    finalized: bool,
    order_reads: u32,
    valid: (u64, u64),
    chain: Option<Vec<u8>>,
    zone: Zone,
    csr_names: Vec<String>,
}

struct Ca {
    state: Mutex<State>,
}

fn ca(zone: &Zone) -> Ca {
    Ca {
        state: Mutex::new(State {
            nonce_counter: 0,
            live_nonces: Vec::new(),
            account_public: None,
            log: Vec::new(),
            problems: Vec::new(),
            bad_nonces: 0,
            rate_limited: false,
            terms: Some("https://ca.test/terms.pdf"),
            offer_dns: true,
            pending_looks: 2,
            retry_after: None,
            challenge_answered: false,
            challenge_ok: false,
            looks: 0,
            finalized: false,
            order_reads: 0,
            valid: pki::LONG,
            chain: None,
            zone: zone.clone(),
            csr_names: Vec::new(),
        }),
    }
}

impl Ca {
    fn with(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
    }

    fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }

    fn problems(&self) -> Vec<String> {
        self.state.lock().unwrap().problems.clone()
    }
}

impl Transport for Ca {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        Ok(self.state.lock().unwrap().handle(call))
    }
}

/// `(tag, the whole element, its content, what follows)` of the first DER element of `bytes`.
fn tlv(bytes: &[u8]) -> (u8, &[u8], &[u8], &[u8]) {
    let (length, head) = if bytes[1] < 0x80 { (usize::from(bytes[1]), 2) } else { let count = usize::from(bytes[1] & 0x7f); (bytes[2..2 + count].iter().fold(0usize, |all, byte| (all << 8) | usize::from(*byte)), 2 + count) };
    (bytes[0], &bytes[..head + length], &bytes[head..head + length], &bytes[head + length..])
}

/// What a certificate request says: the public key, the signed part, the signature algorithm, the signature (DER), the subject and the
/// attributes.
struct Csr {
    public: Vec<u8>,
    info: Vec<u8>,
    algorithm: Vec<u8>,
    signature: Vec<u8>,
    subject: Vec<u8>,
    attributes: Vec<u8>,
}

fn read_csr(csr: &[u8]) -> Csr {
    let (tag, _, body, rest) = tlv(csr);
    assert_eq!((tag, rest.len()), (0x30, 0), "a request is one sequence");
    let (_, info_whole, info, after) = tlv(body);
    let (_, algorithm, _, after) = tlv(after);
    let (bits_tag, _, bits, rest) = tlv(after);
    assert_eq!((bits_tag, rest.len()), (0x03, 0));
    let (_, _, _, after) = tlv(info);
    let (_, _, subject, after) = tlv(after);
    let (_, _, key_info, after) = tlv(after);
    let (attributes_tag, _, attributes, _) = tlv(after);
    assert_eq!(attributes_tag, 0xA0);
    let (_, _, _, after) = tlv(key_info);
    let (_, _, key_bits, _) = tlv(after);
    Csr { public: key_bits[1..].to_vec(), info: info_whole.to_vec(), algorithm: algorithm.to_vec(), signature: bits[1..].to_vec(), subject: subject.to_vec(), attributes: attributes.to_vec() }
}

fn problem(status: u16, kind: &str, detail: &str) -> (u16, String, Option<String>) {
    (status, serde_json::json!({ "type": format!("urn:ietf:params:acme:error:{kind}"), "detail": detail, "status": status }).to_string(), None)
}

impl State {
    fn new_nonce(&mut self) -> String {
        self.nonce_counter += 1;
        let nonce = format!("nonce-{}", self.nonce_counter);
        self.live_nonces.push(nonce.clone());
        nonce
    }

    fn reply(&mut self, status: u16, body: &str, location: Option<&str>, extra: Option<(&str, &str)>) -> HttpReply {
        let mut headers = vec![("Replay-Nonce".to_string(), self.new_nonce()), ("Content-Type".to_string(), "application/json".to_string())];
        if let Some(location) = location {
            headers.push(("Location".to_string(), location.to_string()));
        }
        if let Some((name, value)) = extra {
            headers.push((name.to_string(), value.to_string()));
        }
        HttpReply { status, headers, body: body.as_bytes().to_vec() }
    }

    fn handle(&mut self, call: &HttpCall) -> HttpReply {
        let path = call.url.strip_prefix(CA).unwrap_or("?").to_string();
        match (call.method, path.as_str()) {
            (Method::Get, "/directory") => {
                self.log.push("GET /directory".to_string());
                let mut meta = serde_json::Map::new();
                if let Some(terms) = self.terms {
                    meta.insert("termsOfService".to_string(), Value::String(terms.to_string()));
                }
                let body = serde_json::json!({ "newNonce": format!("{CA}/nonce"), "newAccount": format!("{CA}/new-acct"), "newOrder": format!("{CA}/new-order"), "meta": Value::Object(meta) });
                HttpReply { status: 200, headers: vec![], body: body.to_string().into_bytes() }
            }
            (Method::Head, "/nonce") => {
                self.log.push("HEAD /nonce".to_string());
                self.reply(200, "", None, None)
            }
            (Method::Post, _) => self.signed(call, &path),
            _ => {
                self.problems.push(format!("unexpected request {} {}", call.method.as_str(), call.url));
                self.reply(404, "", None, None)
            }
        }
    }

    fn answer(&mut self, answer: (u16, String, Option<String>)) -> HttpReply {
        let (status, body, location) = answer;
        self.reply(status, &body, location.as_deref(), None)
    }

    fn signed(&mut self, call: &HttpCall, path: &str) -> HttpReply {
        if call.content_type != "application/jose+json" {
            self.problems.push(format!("the content type of {path} is {:?}", call.content_type));
        }
        let body: Value = serde_json::from_slice(&call.body).unwrap();
        let protected_text = body["protected"].as_str().unwrap().to_string();
        let payload_text = body["payload"].as_str().unwrap().to_string();
        let signature = unbase64(body["signature"].as_str().unwrap(), true).unwrap();
        let protected: Value = serde_json::from_slice(&unbase64(&protected_text, true).unwrap()).unwrap();
        if protected["alg"] != "ES256" || protected["url"] != call.url.as_str() {
            self.problems.push(format!("the header of {path} says alg {} and url {}", protected["alg"], protected["url"]));
            return self.answer(problem(400, "malformed", "the header does not say ES256 and the url"));
        }
        let nonce = protected["nonce"].as_str().unwrap_or("").to_string();
        let Some(at) = self.live_nonces.iter().position(|live| *live == nonce) else {
            return self.answer(problem(400, "badNonce", "the nonce is not one that was given, or was used"));
        };
        self.live_nonces.remove(at);
        if self.bad_nonces > 0 {
            self.bad_nonces -= 1;
            return self.answer(problem(400, "badNonce", "JWS has an invalid anti-replay nonce"));
        }
        let by_jwk = protected.get("jwk").is_some();
        let public = if by_jwk {
            let jwk = &protected["jwk"];
            let mut public = vec![0x04];
            public.extend(unbase64(jwk["x"].as_str().unwrap(), true).unwrap());
            public.extend(unbase64(jwk["y"].as_str().unwrap(), true).unwrap());
            public
        } else {
            if protected["kid"] != ACCOUNT_URL {
                self.problems.push(format!("the kid of {path} is {}", protected["kid"]));
                return self.answer(problem(401, "accountDoesNotExist", "no such account"));
            }
            self.account_public.clone().unwrap()
        };
        if !es256_verify(&public, format!("{protected_text}.{payload_text}").as_bytes(), &signature) {
            self.problems.push(format!("the signature of {path} does not verify"));
            return self.answer(problem(403, "unauthorized", "JWS verification error"));
        }
        self.log.push(format!("POST {path} {}", if by_jwk { "jwk" } else { "kid" }));
        let payload: Option<Value> = (!payload_text.is_empty()).then(|| serde_json::from_slice(&unbase64(&payload_text, true).unwrap()).unwrap());
        match path {
            "/new-acct" => {
                let payload = payload.unwrap();
                if self.terms.is_some() && payload["termsOfServiceAgreed"] != true {
                    return self.answer(problem(403, "userActionRequired", "you must agree to the terms of service"));
                }
                let known = self.account_public.as_deref() == Some(&public[..]);
                self.account_public = Some(public);
                self.reply(if known { 200 } else { 201 }, "{\"status\":\"valid\"}", Some(ACCOUNT_URL), None)
            }
            "/new-order" => {
                if self.rate_limited {
                    return self.answer(problem(429, "rateLimited", "too many certificates (5) already issued for this exact set of identifiers"));
                }
                let host = payload.unwrap()["identifiers"][0]["value"].as_str().unwrap().to_string();
                self.csr_names = vec![host];
                let order = self.order_json();
                self.reply(201, &order, Some(&format!("{CA}/order/1")), None)
            }
            "/authz/1" => {
                let status = self.authorization_status();
                let json = self.authorization_json(status);
                let retry = if status == "pending" && self.challenge_answered { self.retry_after.map(|value| ("Retry-After", value)) } else { None };
                self.reply(200, &json, None, retry)
            }
            "/chall/1" => {
                let host = self.csr_names[0].clone();
                let expected = base64url(&sha256(format!("{TOKEN}.{}", thumbprint_of(self.account_public.as_ref().unwrap())).as_bytes()));
                self.challenge_answered = true;
                self.challenge_ok = self.zone.lock().unwrap().iter().any(|(name, value)| *name == format!("_acme-challenge.{host}") && *value == expected);
                self.reply(200, &serde_json::json!({ "type": "dns-01", "url": format!("{CA}/chall/1"), "token": TOKEN, "status": "processing" }).to_string(), None, None)
            }
            "/order/1" => {
                let json = self.order_json();
                self.reply(200, &json, None, None)
            }
            "/finalize/1" => {
                let csr = unbase64(payload.unwrap()["csr"].as_str().unwrap(), true).unwrap();
                let request = read_csr(&csr);
                let host = self.csr_names[0].clone();
                let signed_by_its_key = es256_verify_der(&request.public, &request.info, &request.signature);
                let names_host = request.attributes.windows(host.len() + 2).any(|window| window[0] == 0x82 && usize::from(window[1]) == host.len() && &window[2..] == host.as_bytes());
                let subject_is_host = request.subject.windows(host.len()).any(|window| window == host.as_bytes());
                if request.algorithm != [0x30, 0x0A, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02] || !signed_by_its_key || !names_host || !subject_is_host || request.public.len() != 65 {
                    self.problems.push(format!("the request is wrong: signed {signed_by_its_key}, names the host {names_host}, subject {subject_is_host}"));
                    return self.answer(problem(400, "badCSR", "the request is not a good PKCS#10 for the host"));
                }
                self.chain = Some(pki::chain_for_es256(&[host.as_str()], self.valid, 9, &request.public));
                self.finalized = true;
                let json = self.order_body("processing");
                self.reply(200, &json, None, None)
            }
            "/cert/1" => {
                let chain = self.chain.clone().unwrap();
                let mut reply = self.reply(200, "", None, None);
                reply.headers.retain(|(name, _)| name != "Content-Type");
                reply.headers.push(("Content-Type".to_string(), "application/pem-certificate-chain".to_string()));
                reply.body = chain;
                reply
            }
            other => {
                self.problems.push(format!("unexpected path {other}"));
                self.reply(404, "", None, None)
            }
        }
    }

    fn authorization_status(&mut self) -> &'static str {
        if !self.challenge_answered {
            "pending"
        } else if !self.challenge_ok {
            "invalid"
        } else if self.looks < self.pending_looks {
            self.looks += 1;
            "pending"
        } else {
            "valid"
        }
    }

    fn authorization_json(&self, status: &str) -> String {
        let host = &self.csr_names[0];
        let mut challenges = vec![serde_json::json!({ "type": "http-01", "url": format!("{CA}/chall/0"), "token": "not-this-one", "status": "pending" })];
        if self.offer_dns {
            let mut dns = serde_json::json!({ "type": "dns-01", "url": format!("{CA}/chall/1"), "token": TOKEN, "status": "pending" });
            if status == "invalid" {
                dns["error"] = serde_json::json!({ "type": "urn:ietf:params:acme:error:unauthorized", "detail": format!("No TXT record found at _acme-challenge.{host}\nsecond line\u{7}") });
            }
            challenges.push(dns);
        }
        serde_json::json!({ "status": status, "identifier": { "type": "dns", "value": host }, "challenges": challenges }).to_string()
    }

    fn order_json(&mut self) -> String {
        let status = if self.finalized {
            if self.order_reads == 0 {
                self.order_reads = 1;
                "processing"
            } else {
                "valid"
            }
        } else if self.challenge_answered && self.challenge_ok && self.looks >= self.pending_looks {
            "ready"
        } else {
            "pending"
        };
        self.order_body(status)
    }

    fn order_body(&self, status: &str) -> String {
        let host = self.csr_names[0].clone();
        let mut order = serde_json::json!({ "status": status, "identifiers": [{ "type": "dns", "value": host }], "authorizations": [format!("{CA}/authz/1")], "finalize": format!("{CA}/finalize/1") });
        if status == "valid" {
            order["certificate"] = Value::String(format!("{CA}/cert/1"));
        }
        order.to_string()
    }
}

/// The thumbprint of an account key that is given as its public key.
fn thumbprint_of(public: &[u8]) -> String {
    base64url(&sha256(format!("{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{}\",\"y\":\"{}\"}}", base64url(&public[1..33]), base64url(&public[33..65])).as_bytes()))
}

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
        let result = Client::new(&self.ca, &self.account, settings, &record).and_then(|mut client| client.issue(HOST, &self.certificate_key, hook, &mut err));
        (result, String::from_utf8(err).unwrap(), sleeps.into_inner())
    }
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
    assert!(failure.message.contains("--agree-terms") && failure.message.contains("https://ca.test/terms.pdf"), "{}", failure.message);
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
    assert_eq!(failure.code, "acme-no-dns-challenge");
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
        let failure = Client::new(&odd, &account, settings, &sleep).unwrap().issue(HOST, &key, &mut hook, &mut Vec::<u8>::new()).unwrap_err();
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
    let failure = Client::new(&Down, &account, settings, &sleep).unwrap().issue(HOST, &key, &mut hook, &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (exit::TRY_LATER, "acme-unreachable"));
    assert!(failure.message.starts_with("ca.test cannot be reached: connection refused second line"), "{}", failure.message);
}

#[test]
fn a_host_that_cannot_be_in_a_certificate_is_refused_before_anything_is_sent() {
    let bench = bench();
    for host in ["", "localhost", "127.0.0.1", "UPPER.example.test", "a b.example.test", "-a.example.test", "a..example.test", "*.example.test", "a.example.test.", "a;b.example.test", "ex\u{e4}mple.test"] {
        let mut hook = bench.hook();
        let sleeps = RefCell::new(Vec::<u64>::new());
        let record = |seconds: u64| sleeps.borrow_mut().push(seconds);
        let failure = Client::new(&bench.ca, &bench.account, bench.settings(), &record).unwrap().issue(host, &bench.certificate_key, &mut hook, &mut Vec::<u8>::new()).unwrap_err();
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
    let csr = certificate_request(&key, HOST).unwrap();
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
    let read = read_csr(&certificate_request(&key, &host).unwrap());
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

fn request<'a>(bench: &Bench, limits: &'a Limits, renew: bool) -> Request<'a> {
    Request { host: HOST, settings: bench.settings(), renew, limits, now: NOW }
}

fn obtain_with(home: &Home, bench: &Bench, limits: &Limits, renew: bool, hook: Option<&mut Hook>, seed: u8) -> (Result<Obtained, Failure>, String) {
    let mut err = Vec::new();
    let sleep = |_: u64| {};
    let mut rng = SeqRng::counting(seed, 4096);
    let dns = hook.map(|hook| hook as &mut dyn DnsHook);
    let result = obtain(home, &request(bench, limits, renew), &bench.ca, dns, &mut rng, &sleep, &mut err);
    (result, String::from_utf8(err).unwrap())
}

#[test]
fn the_files_have_their_names_in_the_folder_of_the_home() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    assert_eq!(account_file(&home, DIRECTORY).unwrap(), dir.path().join("acme").join("account-ca.test.key"));
    assert_eq!(account_file(&home, "https://localhost:14000/dir").unwrap(), dir.path().join("acme").join("account-localhost-14000.key"));
    assert_eq!(account_file(&home, LETS_ENCRYPT).unwrap(), dir.path().join("acme").join("account-acme-v02.api.letsencrypt.org.key"));
    assert_eq!(bundle_file(&home, HOST), dir.path().join("acme").join("certificate-www.example.test.pem"));
    for directory in ["https://[::1]:14000/dir", "https:///dir", "https://ex ample.test/"] {
        assert_eq!(account_file(&home, directory).unwrap_err().exit, exit::USAGE, "{directory}");
    }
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
    let account = account_file(&home, DIRECTORY).unwrap();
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
    assert!(!dir.path().join("lock").exists(), "the lock of the folder is let go");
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
fn renew_asks_again_with_the_same_account_and_a_new_key_of_the_certificate() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let mut hook = bench.hook();
    let first = obtain_with(&home, &bench, &limits, false, Some(&mut hook), 1).0.unwrap();
    let account = std::fs::read(account_file(&home, DIRECTORY).unwrap()).unwrap();
    let mut hook = bench.hook();
    let (second, err) = obtain_with(&home, &bench, &limits, true, Some(&mut hook), 100);
    let second = second.unwrap();
    assert!(second.fresh);
    assert_ne!(second.bundle, first.bundle, "another certificate with another key");
    assert_eq!(std::fs::read(account_file(&home, DIRECTORY).unwrap()).unwrap(), account, "the account key is the one of the first time");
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
        state.challenge_answered = false;
        state.challenge_ok = false;
        state.looks = 0;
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
    assert!(!account_file(&home, DIRECTORY).unwrap().exists(), "no key is made for a request that cannot be made");
}

#[test]
fn a_host_that_is_no_name_for_a_certificate_is_refused_first() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let mut hook = bench.hook();
    let mut asked = request(&bench, &limits, false);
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
    let account = account_file(&home, DIRECTORY).unwrap();
    std::fs::set_permissions(&account, std::fs::Permissions::from_mode(0o644)).unwrap();
    let before = bench.ca.log().len();
    let mut hook = bench.hook();
    let failure = obtain_with(&home, &bench, &limits, true, Some(&mut hook), 100).0.unwrap_err();
    assert!(failure.message.contains("account-ca.test.key"), "{}", failure.message);
    assert_eq!(bench.ca.log().len(), before, "nothing was sent with a key that others could have taken");
}

#[test]
fn a_file_that_is_not_an_account_key_is_not_replaced_and_not_used() {
    let dir = TempDir::new("azproxy-acme");
    let home = Home::new(dir.path());
    let bench = bench();
    let limits = limits();
    let account = account_file(&home, DIRECTORY).unwrap();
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
    let asked = request(&bench, &limits, false);
    let mut rng = SeqRng::counting(1, 4096);
    let sleep = |_: u64| {};
    let failure = obtain(&home, &asked, &wrong, Some(&mut hook), &mut rng, &sleep, &mut Vec::<u8>::new()).unwrap_err();
    assert!(failure.message.contains("certificate") && failure.exit != exit::OK, "{}", failure.message);
    assert!(!bundle_file(&home, HOST).exists(), "a certificate that would not serve is not kept");
}
