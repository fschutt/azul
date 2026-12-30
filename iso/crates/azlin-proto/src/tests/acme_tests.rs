//! The ACME protocol both `azctl cert` and the token server's cron run: the RFC test vectors, the
//! CSR and certificate reading, and the order as a state machine against the mock CA, which checks
//! every request the way Let's Encrypt does (the signature, an unused nonce, the URL, `jwk` only
//! for the account) and plays the delegation into the challenge zone.

use std::sync::Mutex;

use serde_json::{json, Value};

use crate::acme::csr::Csr;
use crate::acme::mock::MockCa;
use crate::acme::order::{Ctx, OrderState, Phase, Timing};
use crate::acme::{
    caa_value, challenge_name, delegated_name, dns_txt_value, jwk_of_point, jws, key_authorization,
    relative_name, renewal_due, thumbprint, x509, AcmeHttp, BoxFut, ChallengeZone, Dns, Es256,
    HttpRequest, Reply, FETCH_LIMIT,
};
use crate::hrana::ready;
use crate::units::UnixSecs;
use crate::{b64url, b64url_decode, sha256};

const CSR_P256: &str = include_str!("../../../../fixtures/acme/csr-p256.pem");
const CSR_RSA: &str = include_str!("../../../../fixtures/acme/csr-rsa.pem");
const CSR_IP: &str = include_str!("../../../../fixtures/acme/csr-ip.pem");
/// Signed with the key below ([`PKCS8`]). It ends on 30 December 2049: a year from 2050 on is written in the other time format, which cert-2051.pem has.
/// Made by `openssl req -x509 -keyform DER -key KEY -subj /CN=test -addext subjectAltName=DNS:n1.s3-trial.azlin.io -not_before 20261001000000Z
/// -not_after 20491230000000Z -sha256`, where KEY holds the bytes of `PKCS8`.
const CERT_P256: &str = include_str!("../../../../fixtures/acme/cert-p256.pem");
const CERT_2051: &str = include_str!("../../../../fixtures/acme/cert-2051.pem");

/// The fixtures' key (`openssl pkey -pubout -outform DER | sha256`).
const FIXTURE_KEY_SHA256: &str = "0bd423167ad7aa8782f3c63fe16f69cfad47b292f92ac97f6599d625fe76a3df";

fn names() -> Vec<String> {
    vec![
        "n1.s3-trial.azlin.io".to_string(),
        "b1.s3-trial.azlin.io".to_string(),
    ]
}

fn first_der(pem: &str, label: &str) -> Vec<u8> {
    crate::der::pem_blocks(pem, label)
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
}

#[test]
fn the_jwk_thumbprint_is_rfc_7638s_for_the_rfc_7517_p256_key() {
    let x = b64url_decode("MKBCTNIcKUSDii11ySs3526iDZ8AiTo7Tu6KPAqv7D4").unwrap();
    let y = b64url_decode("4Etl6SRW2YiLUrN5vfvVHuhp7x8PxltmWWlbbM4IFyM").unwrap();
    let jwk = jwk_of_point(&[vec![4u8], x, y].concat()).unwrap();
    assert_eq!(jwk["kty"], "EC");
    assert_eq!(jwk["crv"], "P-256");
    assert_eq!(
        thumbprint(&jwk),
        "cn-I_WNMClehiVp51i_0VpOENW1upEerA8sEam5hn-s"
    );
    assert!(
        jwk_of_point(&[4u8; 33]).is_none(),
        "not an uncompressed P-256 point"
    );
}

#[test]
fn the_dns_01_txt_value_is_the_base64url_sha256_of_the_key_authorization() {
    let ka = key_authorization(
        "evaGxfADs6pSRb2LAv9IZf17Dt3juxGJ-PCt92wr-oA",
        "cn-I_WNMClehiVp51i_0VpOENW1upEerA8sEam5hn-s",
    );
    assert_eq!(
        ka,
        "evaGxfADs6pSRb2LAv9IZf17Dt3juxGJ-PCt92wr-oA.cn-I_WNMClehiVp51i_0VpOENW1upEerA8sEam5hn-s"
    );
    assert_eq!(
        dns_txt_value(&ka),
        "1fCS1lh6WLuBWbvkmdEhdymEvTR8MuI63XqlRVleM9Q"
    );
}

#[test]
fn the_wildcard_and_the_apex_are_validated_at_the_same_txt_name() {
    assert_eq!(
        challenge_name("*.s3-trial.azlin.io"),
        "_acme-challenge.s3-trial.azlin.io"
    );
    assert_eq!(
        challenge_name("s3-trial.azlin.io"),
        "_acme-challenge.s3-trial.azlin.io"
    );
}

#[test]
fn a_delegated_challenge_lives_under_the_challenge_zone_one_name_per_name() {
    let zone = "acme.azlin-challenge.net";
    assert_eq!(
        delegated_name("_acme-challenge.n1.s3-trial.azlin.io", zone),
        "n1.s3-trial.azlin.io.acme.azlin-challenge.net"
    );
    assert_eq!(
        delegated_name("*.S3-Trial.azlin.io.", zone),
        delegated_name("_acme-challenge.s3-trial.azlin.io", zone),
        "the wildcard and the apex share the delegation, as they share the challenge name"
    );
    assert_ne!(
        delegated_name("n1.s3-trial.azlin.io", zone),
        delegated_name("n1.azlin-dns-failover.com", zone),
        "the failover domain's names are delegated too, each to its own record"
    );
}

#[test]
fn a_txt_record_name_is_relative_to_its_zone() {
    assert_eq!(
        relative_name(
            "_acme-challenge.azlin-dns-failover.com",
            "azlin-dns-failover.com"
        )
        .as_deref(),
        Some("_acme-challenge")
    );
    assert_eq!(
        relative_name("_acme-challenge.trial.Example.com.", "example.com").as_deref(),
        Some("_acme-challenge.trial")
    );
    assert_eq!(
        relative_name("example.com", "example.com").as_deref(),
        Some("@")
    );
    assert_eq!(
        relative_name("_acme-challenge.notexample.com", "example.com"),
        None,
        "a suffix of the name is no zone"
    );
}

#[test]
fn a_certificate_is_due_for_renewal_after_two_thirds_of_its_life() {
    let (nb, day) = (1_790_000_000, 86_400);
    let na = nb + 90 * day;
    assert!(!renewal_due(nb, na, UnixSecs::new(nb + 59 * day)));
    assert!(renewal_due(nb, na, UnixSecs::new(nb + 60 * day + 1)));
    assert!(renewal_due(nb, na, UnixSecs::new(na + 1)), "expired");
    let short = nb + 45 * day;
    assert!(!renewal_due(nb, short, UnixSecs::new(nb + 29 * day)));
    assert!(renewal_due(nb, short, UnixSecs::new(nb + 31 * day)));
}

#[test]
fn the_caa_value_binds_lets_encrypt_to_our_account() {
    assert_eq!(
        caa_value("https://acme-v02.api.letsencrypt.org/acme/acct/123"),
        "letsencrypt.org; accounturi=https://acme-v02.api.letsencrypt.org/acme/acct/123"
    );
}

#[test]
fn a_csr_names_its_p256_key_and_its_dns_names() {
    let csr = Csr::from_pem(CSR_P256).unwrap();
    assert_eq!(csr.names, names());
    assert_eq!(csr.other_names, 0);
    let point = csr.p256.clone().unwrap();
    assert_eq!(point.len(), 65);
    assert_eq!(point[..4], [0x04, 0xc0, 0xe1, 0xd2]);
    assert_eq!(csr.key_sha256(), FIXTURE_KEY_SHA256);
    assert_eq!(csr.der, first_der(CSR_P256, "CERTIFICATE REQUEST"));
    assert!(csr.check(&names()).is_ok());
    let reversed: Vec<String> = names()
        .into_iter()
        .rev()
        .map(|n| n.to_uppercase())
        .collect();
    assert!(csr.check(&reversed).is_ok(), "order and case do not matter");
    let err = csr
        .check(&["n2.s3-trial.azlin.io".to_string()])
        .unwrap_err();
    assert!(err.contains("n2.s3-trial.azlin.io"), "{err}");
    assert!(
        csr.check(&[]).is_err(),
        "no names expected: nothing to order"
    );
}

/// What a node asks with since 2026-12-22 (the request is openssl's, so the parser is not checked
/// against its own writer).
#[test]
fn a_csr_with_a_p384_key_is_ordered_for_like_one_with_p256() {
    let pem = include_str!("../../../../fixtures/acme/csr-p384.pem");
    let csr = Csr::from_pem(pem).unwrap();
    let names = [
        "n1.s3-trial.azlin.io".to_string(),
        "b1.s3-trial.azlin.io".to_string(),
    ];
    assert_eq!(csr.names, names);
    assert!(csr.p256.is_none());
    let point = csr.p384.clone().unwrap();
    assert_eq!(point.len(), 97);
    assert_eq!(point[..4], [0x04, 0xef, 0xa7, 0x6c]);
    assert_eq!(
        csr.key_sha256(),
        "f0ff96b791d0702ddf7210a562d26e563b614ad0df310a61e9515284937e7293"
    );
    assert!(csr.check(&names).is_ok());
    assert!(
        csr.check(&names[..1]).is_err(),
        "a name more than the node's"
    );
}

#[test]
fn a_csr_with_an_rsa_key_or_an_ip_name_is_refused() {
    let rsa = Csr::from_pem(CSR_RSA).unwrap();
    assert!(rsa.p256.is_none() && rsa.p384.is_none());
    let err = rsa
        .check(&["n1.s3-trial.azlin.io".to_string()])
        .unwrap_err();
    assert!(err.contains("P-256"), "{err}");
    let ip = Csr::from_pem(CSR_IP).unwrap();
    assert_eq!(ip.other_names, 1);
    let err = ip.check(&["n1.s3-trial.azlin.io".to_string()]).unwrap_err();
    assert!(err.contains("not DNS names"), "{err}");
}

#[test]
fn csr_bytes_cut_short_or_flipped_are_an_error_never_a_panic() {
    let der = first_der(CSR_P256, "CERTIFICATE REQUEST");
    for n in 0..der.len() {
        assert!(Csr::from_der(&der[..n]).is_err(), "{n} bytes");
    }
    for i in 0..der.len() {
        for bit in [0x01u8, 0x80] {
            let mut d = der.clone();
            d[i] ^= bit;
            let _ = Csr::from_der(&d);
        }
    }
    assert!(Csr::from_der(&vec![0x30; 10_000]).is_err(), "too long");
    assert!(Csr::from_pem("not pem").is_err());
}

#[test]
fn a_certificates_validity_is_read_in_both_time_formats() {
    let der = first_der(CERT_P256, "CERTIFICATE");
    assert_eq!(
        x509::validity(&der),
        Some((1_790_812_800, 2_524_435_200)),
        "2026-10-01 to 2049-12-30, UTCTime"
    );
    let der = first_der(CERT_2051, "CERTIFICATE");
    assert_eq!(
        x509::validity(&der).map(|v| v.1),
        Some(2_556_144_000),
        "2051-01-01, GeneralizedTime"
    );
    for n in 0..der.len() {
        let _ = x509::validity(&der[..n]);
        let _ = x509::spki(&der[..n]);
    }
}

#[test]
fn the_certificate_carries_the_key_of_the_request() {
    let csr = Csr::from_pem(CSR_P256).unwrap();
    let cert = first_der(CERT_P256, "CERTIFICATE");
    assert_eq!(x509::spki(&cert), Some(csr.spki.clone()));
}

#[test]
fn pem_blocks_come_back_from_their_der() {
    let der = first_der(CERT_P256, "CERTIFICATE");
    let pem = crate::der::pem("CERTIFICATE", &der);
    assert!(pem.lines().all(|l| l.len() <= 64));
    assert_eq!(first_der(&pem, "CERTIFICATE"), der);
    assert_eq!(
        crate::der::pem_blocks(&format!("{pem}{pem}"), "CERTIFICATE")
            .unwrap()
            .len(),
        2
    );
}

/// The fixtures' key as PKCS#8 (`openssl pkcs8 -topk8 -nocrypt -outform DER | base64`): a
/// throwaway test key, with its public key and without.
const PKCS8: &str = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgUGzn3XiZ++nRBajzBJr+PFAuPnWpCQX7jFwoI1Am++2hRANCAATA4dKqeeTUgc4MjJWkoxfpoJ6jC/oh2L6BbVBtf1AY+eb1tNupAxuhyDIQijsXwWbzuEdM8PWPlynBb939J4dz";
const PKCS8_NO_PUBLIC: &str =
    "MEECAQAwEwYHKoZIzj0CAQYIKoZIzj0DAQcEJzAlAgEBBCBQbOfdeJn76dEFqPMEmv48UC4+dakJBfuMXCgjUCb77Q==";

#[test]
fn an_account_keys_public_point_is_read_from_its_pkcs8_without_any_crypto() {
    let pk = crate::b64_decode(PKCS8).unwrap();
    let point = crate::acme::pkcs8_p256_point(&pk).unwrap();
    assert_eq!(Some(point), Csr::from_pem(CSR_P256).unwrap().p256);
    let bare = crate::b64_decode(PKCS8_NO_PUBLIC).unwrap();
    assert!(
        crate::acme::pkcs8_p256_point(&bare).is_none(),
        "a key without its public half: the Worker says so instead of guessing"
    );
    for n in 0..pk.len() {
        let _ = crate::acme::pkcs8_p256_point(&pk[..n]);
    }
}

/// An account key whose "signature" is SHA-256 of the input twice: the mock CA recomputes it, so
/// a JWS over the wrong bytes is caught without a real ECDSA implementation here.
struct FakeKey;

fn fake_sig(input: &[u8]) -> Vec<u8> {
    let h = sha256(input);
    [h, h].concat()
}

impl Es256 for FakeKey {
    fn jwk(&self) -> Value {
        let csr = Csr::from_pem(CSR_P256).unwrap();
        jwk_of_point(&csr.p256.unwrap()).unwrap()
    }
    fn sign<'a>(&'a self, input: &'a [u8]) -> BoxFut<'a, Result<Vec<u8>, String>> {
        Box::pin(async move { Ok(fake_sig(input)) })
    }
}

#[test]
fn a_jws_is_the_signature_over_the_protected_header_and_the_payload() {
    let protected =
        json!({"alg": "ES256", "nonce": "n1", "url": "https://ca/x", "kid": "https://ca/acct/1"});
    let jws = ready(jws(&FakeKey, &protected, b"{}")).unwrap();
    let p = jws["protected"].as_str().unwrap();
    let back: Value = serde_json::from_slice(&b64url_decode(p).unwrap()).unwrap();
    assert_eq!(back, protected);
    assert_eq!(jws["payload"], b64url(b"{}"));
    let input = format!("{p}.{}", jws["payload"].as_str().unwrap());
    assert_eq!(
        b64url_decode(jws["signature"].as_str().unwrap()).unwrap(),
        fake_sig(input.as_bytes())
    );
    let as_get = ready(crate::acme::jws(&FakeKey, &protected, b"")).unwrap();
    assert_eq!(as_get["payload"], "", "POST-as-GET has an empty payload");
}

const BASE: &str = "http://127.0.0.1:8785";
const ZONE: &str = "acme.azlin-challenge.test";

/// The shared mock CA, checking the fake signatures, issuing the fixture chain, playing the
/// delegation into [`ZONE`] and wanting the challenge-zone token.
fn mock() -> MockCa {
    let mut ca = MockCa::new(
        BASE,
        Box::new(|_jwk: &Value, input: &[u8], sig: &[u8]| sig == fake_sig(input).as_slice()),
        Box::new(|_csr: &[u8], _names: &[String]| -> Result<String, String> {
            Ok(CERT_P256.to_string())
        }),
    );
    ca.challenge_zone = Some(ZONE.to_string());
    ca.dns_token = Some("zone-token".into());
    ca
}

/// The challenge zone at the mock's DNS API, as the token server writes it.
fn zone(ca: &MockCa) -> ChallengeZone<'_> {
    ChallengeZone {
        http: ca,
        api: ca.dns_api(),
        zone_id: "z1".into(),
        zone_name: ZONE.into(),
        token: "zone-token".into(),
    }
}

fn timing() -> Timing {
    Timing {
        dns_wait: 60,
        poll: 30,
        max_polls: 4,
    }
}

fn ctx<'a>(ca: &'a MockCa, dns: &'a dyn Dns, csr: &'a [u8]) -> Ctx<'a> {
    Ctx {
        http: ca,
        key: &FakeKey,
        dns,
        csr_der: csr,
        timing: timing(),
    }
}

/// Steps the order as the cron would: each tick 5 minutes later, the state through JSON (it lives
/// in Turso between ticks). Answers the phase after each tick.
fn run(cx: &Ctx<'_>, ticks: usize) -> (OrderState, Vec<Phase>) {
    let mut text = serde_json::to_string(&OrderState::new(
        &format!("{BASE}/acme/directory"),
        &names(),
    ))
    .unwrap();
    let mut phases = Vec::new();
    let mut now = 1_790_000_000;
    for _ in 0..ticks {
        let mut st: OrderState = serde_json::from_str(&text).unwrap();
        let _ = ready(st.step(cx, now));
        phases.push(st.phase);
        text = serde_json::to_string(&st).unwrap();
        now += 300;
        if st.phase.finished() {
            break;
        }
    }
    (serde_json::from_str(&text).unwrap(), phases)
}

/// An `AcmeHttp` that notes the limit of every request and passes it to the CA.
struct Timeouts<'a> {
    ca: &'a MockCa,
    seen: Mutex<Vec<(String, Option<std::time::Duration>)>>,
}

impl AcmeHttp for Timeouts<'_> {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let what = format!("{} {}", req.method, req.url);
        self.seen.lock().unwrap().push((what, req.timeout));
        self.ca.send(req)
    }
}

/// REVIEW28 P1-5: every request of an ACME order and of the DNS API carries a limit. The Worker's
/// platform sets none on a subrequest and a cron invocation lives up to 15 minutes: a CA or a DNS
/// API that took the connection and never answered held the tick, whose lease ends after 10, so
/// the next tick ran beside it. Before, all six request sites sent `timeout: None`.
#[test]
fn p1_5_every_acme_and_dns_request_carries_a_timeout() {
    let ca = mock();
    let spy = Timeouts {
        ca: &ca,
        seen: Mutex::new(Vec::new()),
    };
    let dns = ChallengeZone {
        http: &spy,
        api: ca.dns_api(),
        zone_id: "z1".into(),
        zone_name: ZONE.into(),
        token: "zone-token".into(),
    };
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = Ctx {
        http: &spy,
        key: &FakeKey,
        dns: &dns,
        csr_der: &csr,
        timing: timing(),
    };
    let (st, _) = run(&cx, 12);
    assert_eq!(st.phase, Phase::Done, "the order ran through");
    let seen = spy.seen.lock().unwrap().clone();
    assert!(
        seen.iter().any(|(r, _)| r.starts_with("HEAD ")),
        "a nonce was asked for: {seen:?}"
    );
    assert!(
        seen.iter().any(|(r, _)| r.contains("/dns_records")),
        "the DNS API was reached too: {seen:?}"
    );
    let unlimited: Vec<_> = seen
        .iter()
        .filter(|(_, t)| *t != Some(FETCH_LIMIT))
        .collect();
    assert!(
        unlimited.is_empty(),
        "requests without the fetch limit: {unlimited:?}"
    );
}

#[test]
fn an_order_goes_from_new_to_done_one_step_per_tick() {
    let ca = mock();
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let (st, phases) = run(&ctx(&ca, &dns, &csr), 12);
    assert_eq!(
        phases,
        vec![
            Phase::Authorize,
            Phase::Answer,
            Phase::Validate,
            Phase::Finalize,
            Phase::Issue,
            Phase::Issue,
            Phase::Done
        ]
    );
    assert_eq!(st.chain_pem.as_deref(), Some(CERT_P256));
    assert_eq!(st.error, None);
    assert_eq!(ca.issued(), 1);
    // each name was validated at its delegation in the challenge zone, and every record is gone
    assert_eq!(ca.record_count(), 0);
    let log = ca.log();
    assert_eq!(
        log.iter()
            .filter(|l| l.starts_with("POST /client/v4/zones/z1/dns_records"))
            .count(),
        2,
        "{log:?}"
    );
    assert!(
        !log.iter().any(|l| l.contains("http-01")),
        "DNS-01 only: {log:?}"
    );
}

#[test]
fn the_txt_records_sit_in_the_challenge_zone_under_the_delegated_names() {
    let ca = mock();
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = ctx(&ca, &dns, &csr);
    let mut st = OrderState::new(&format!("{BASE}/acme/directory"), &names());
    ready(st.step(&cx, 1)).unwrap();
    ready(st.step(&cx, 1)).unwrap();
    assert_eq!(st.phase, Phase::Answer);
    for n in names() {
        assert_eq!(ca.txt(&delegated_name(&n, ZONE)).len(), 1, "{n}");
        assert!(
            ca.txt(&challenge_name(&n)).is_empty(),
            "nothing in the main zone"
        );
    }
}

#[test]
fn a_step_before_its_time_asks_nothing() {
    let ca = mock();
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = ctx(&ca, &dns, &csr);
    let mut st = OrderState::new(&format!("{BASE}/acme/directory"), &names());
    let t = 1_790_000_000;
    ready(st.step(&cx, t)).unwrap();
    ready(st.step(&cx, t)).unwrap();
    assert_eq!(st.phase, Phase::Answer);
    assert_eq!(st.next_at, t + 60, "the DNS wait");
    let asked = ca.log().len();
    ready(st.step(&cx, t + 59)).unwrap();
    assert_eq!(
        ca.log().len(),
        asked,
        "no request before the DNS wait is over"
    );
    assert_eq!(st.phase, Phase::Answer);
}

#[test]
fn a_stale_nonce_is_retried_once_with_the_one_the_answer_brought() {
    let ca = mock();
    ca.set_faults(|f| f.bad_nonce_once = true);
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let (st, _) = run(&ctx(&ca, &dns, &csr), 12);
    assert_eq!(st.phase, Phase::Done, "{:?}", st.error);
    let orders = ca
        .log()
        .iter()
        .filter(|l| *l == "POST /acme/new-order")
        .count();
    assert_eq!(orders, 2);
}

#[test]
fn a_failed_challenge_fails_the_order_with_what_the_ca_saw_and_removes_the_records() {
    let ca = mock();
    ca.set_faults(|f| f.corrupt_dns = true);
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let (st, phases) = run(&ctx(&ca, &dns, &csr), 12);
    assert_eq!(phases.last(), Some(&Phase::Failed));
    let err = st.error.unwrap_or_default();
    assert!(err.contains("Incorrect TXT record"), "{err}");
    assert_eq!(ca.record_count(), 0);
    assert!(st.authz.iter().all(|a| a.record.is_none()));
    assert!(
        !ca.log().iter().any(|l| l.contains("finalize")),
        "no CSR for a failed order"
    );
}

#[test]
fn a_ca_that_is_down_is_transient_and_the_order_keeps_its_place() {
    let ca = mock();
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = ctx(&ca, &dns, &csr);
    let mut st = OrderState::new(&format!("{BASE}/acme/directory"), &names());
    let t = 1_790_000_000;
    ready(st.step(&cx, t)).unwrap();
    assert_eq!(st.phase, Phase::Authorize);
    ca.set_faults(|f| f.down = true);
    let err = ready(st.step(&cx, t + 300)).unwrap_err();
    assert!(err.contains("503"), "{err}");
    assert_eq!(
        st.phase,
        Phase::Authorize,
        "a CA that is down fails nothing"
    );
    assert_eq!(st.error, None);
    ca.set_faults(|f| f.down = false);
    ready(st.step(&cx, t + 600)).unwrap();
    assert_eq!(st.phase, Phase::Answer, "and the next tick carries on");
}

#[test]
fn a_dns_api_that_fails_is_transient_and_keeps_the_records_it_made() {
    /// The challenge zone whose second write fails.
    struct HalfDns<'a>(ChallengeZone<'a>, Mutex<u32>);
    impl Dns for HalfDns<'_> {
        fn add_txt<'a>(
            &'a self,
            name: &'a str,
            value: &'a str,
        ) -> BoxFut<'a, Result<String, String>> {
            let second = {
                let mut calls = self.1.lock().unwrap();
                *calls += 1;
                *calls == 2
            };
            if second {
                return Box::pin(async { Err("Cloudflare answered 502".to_string()) });
            }
            self.0.add_txt(name, value)
        }
        fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
            self.0.remove_txt(id)
        }
    }
    let ca = mock();
    let dns = HalfDns(zone(&ca), Mutex::new(0));
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = ctx(&ca, &dns, &csr);
    let mut st = OrderState::new(&format!("{BASE}/acme/directory"), &names());
    let t = 1_790_000_000;
    ready(st.step(&cx, t)).unwrap();
    let err = ready(st.step(&cx, t)).unwrap_err();
    assert!(err.contains("502"), "{err}");
    assert_eq!(st.phase, Phase::Authorize);
    assert_eq!(
        st.authz.iter().filter(|a| a.record.is_some()).count(),
        1,
        "the record made before the failure is remembered, not made twice"
    );
    ready(st.step(&cx, t + 300)).unwrap();
    assert_eq!(st.phase, Phase::Answer);
    assert_eq!(ca.record_count(), 2);
}

#[test]
fn an_order_whose_authorizations_stay_pending_fails_after_its_polls() {
    let ca = mock();
    ca.set_faults(|f| f.pending = true);
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let (st, phases) = run(&ctx(&ca, &dns, &csr), 12);
    assert_eq!(phases.last(), Some(&Phase::Failed));
    assert!(st.error.unwrap_or_default().contains("still pending"));
    assert_eq!(ca.record_count(), 0);
}

#[test]
fn a_csr_for_other_names_than_the_order_is_refused_by_the_ca() {
    let ca = mock();
    let dns = zone(&ca);
    let csr = first_der(CSR_IP, "CERTIFICATE REQUEST");
    let (st, phases) = run(&ctx(&ca, &dns, &csr), 12);
    assert_eq!(phases.last(), Some(&Phase::Failed));
    assert!(st.error.unwrap_or_default().contains("badCSR"));
    assert_eq!(ca.issued(), 0);
}

#[test]
fn the_account_url_is_the_one_the_ca_keeps_for_the_key() {
    let ca = mock();
    let dir = format!("{BASE}/acme/directory");
    let first = ready(crate::acme::order::account_url(&ca, &FakeKey, &dir)).unwrap();
    assert!(
        first.starts_with(&format!("{BASE}/acme/account/")),
        "{first}"
    );
    let again = ready(crate::acme::order::account_url(&ca, &FakeKey, &dir)).unwrap();
    assert_eq!(again, first, "the same key finds the same account");
    ca.set_faults(|f| f.down = true);
    assert!(ready(crate::acme::order::account_url(&ca, &FakeKey, &dir)).is_err());
}

#[test]
fn the_mock_dns_answers_over_https_for_txt_cname_and_caa() {
    let ca = mock();
    let get = |q: &str| -> Value {
        ca.handle("GET", &format!("/dns-query?{q}"), &[], b"")
            .json()
    };
    let cname = get("name=_acme-challenge.n1.s3-trial.azlin.io&type=CNAME");
    assert_eq!(
        cname["Answer"][0]["data"],
        "n1.s3-trial.azlin.io.acme.azlin-challenge.test."
    );
    assert_eq!(cname["Answer"][0]["type"], 5);
    assert!(
        get("name=n1.s3-trial.azlin.io&type=CAA")["Answer"]
            .as_array()
            .unwrap()
            .is_empty(),
        "no account yet"
    );
    // an order makes the account the CAA records name
    let dns = zone(&ca);
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = ctx(&ca, &dns, &csr);
    let mut st = OrderState::new(&format!("{BASE}/acme/directory"), &names());
    ready(st.step(&cx, 1)).unwrap();
    let caa = get("name=s3-trial.azlin.io&type=CAA");
    let data: Vec<String> = caa["Answer"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["data"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(data.len(), 2);
    assert!(
        data[0].starts_with("0 issue \"letsencrypt.org; accounturi="),
        "{data:?}"
    );
    assert!(data[0].contains(&st.kid), "{data:?}");
    // the DNS API wants the zone's token
    let wrong = ca.handle(
        "POST",
        "/client/v4/zones/z1/dns_records",
        &[],
        br#"{"type":"TXT","name":"x.test","content":"\"v\""}"#,
    );
    assert_eq!(wrong.status, 403);
}

mod node_rows {
    //! A node's own certificate: the names it covers and the signed request row the token
    //! server orders for.

    use super::{names, CSR_P256, CSR_RSA, FIXTURE_KEY_SHA256};
    use crate::acme::node::{
        node_cert_upsert, node_names, parse_domains, TlsRequest, MAX_TLS_DOMAINS, TLS_DOMAINS_KEY,
    };
    use crate::keys::Seed;

    fn domains() -> Vec<String> {
        vec!["s3-trial.azlin.io".into(), "azlin-dns-failover.com".into()]
    }

    #[test]
    fn a_nodes_names_are_its_own_and_its_blocks_in_every_tls_domain() {
        assert_eq!(TLS_DOMAINS_KEY, "tls_domains");
        assert_eq!(
            node_names("n1", Some("b1"), &domains()),
            vec![
                "n1.s3-trial.azlin.io",
                "b1.s3-trial.azlin.io",
                "n1.azlin-dns-failover.com",
                "b1.azlin-dns-failover.com"
            ]
        );
        assert_eq!(
            node_names("N1", None, &domains()[..1]),
            vec!["n1.s3-trial.azlin.io"],
            "no block (the cluster map has none): the node's own name"
        );
        assert!(
            node_names("n1", Some("b1"), &[]).is_empty(),
            "no domain: no certificate"
        );
        assert!(
            node_names("n1/../x", Some("b1"), &domains()[..1]) == vec!["b1.s3-trial.azlin.io"],
            "a label that is no DNS label is left out"
        );
    }

    #[test]
    fn the_tls_domains_value_is_a_short_list_of_domains() {
        assert_eq!(
            parse_domains(" S3-Trial.azlin.io., azlin-dns-failover.com,,not a domain, io "),
            domains()
        );
        assert_eq!(
            parse_domains("a.example, a.example, b.example"),
            vec!["a.example", "b.example"]
        );
        let many: Vec<String> = (0..10).map(|i| format!("d{i}.example")).collect();
        assert_eq!(parse_domains(&many.join(",")).len(), MAX_TLS_DOMAINS);
        assert!(parse_domains("").is_empty());
    }

    #[test]
    fn a_tls_request_verifies_under_the_node_key_and_brings_its_csr() {
        let seed = Seed([7; 32]);
        let (sign_pubkey, _) = seed.public_keys();
        let req = TlsRequest::sign(&seed, 1, CSR_P256, &names(), 1_790_000_000).unwrap();
        assert_eq!(req.key_sha256, FIXTURE_KEY_SHA256);
        assert_eq!(req.names, "n1.s3-trial.azlin.io,b1.s3-trial.azlin.io");
        let csr = req.verify(&sign_pubkey).unwrap();
        assert_eq!(csr.names, names());
        // another node's key, a changed CSR, a changed name list, a changed key hash: refused
        let (other, _) = Seed([8; 32]).public_keys();
        assert!(req.verify(&other).is_err());
        let mut changed = req.clone();
        changed.csr_pem = CSR_RSA.to_string();
        assert!(changed.verify(&sign_pubkey).is_err());
        let mut renamed = req.clone();
        renamed.names = "n2.s3-trial.azlin.io".into();
        assert!(renamed.verify(&sign_pubkey).is_err());
        let mut rekeyed = req.clone();
        rekeyed.key_sha256 = "00".repeat(32);
        assert!(rekeyed.verify(&sign_pubkey).is_err());
        let mut older = req.clone();
        older.created_at -= 1;
        assert!(older.verify(&sign_pubkey).is_err());
    }

    #[test]
    fn a_node_cannot_sign_a_request_for_names_its_csr_does_not_carry() {
        let seed = Seed([7; 32]);
        let err = TlsRequest::sign(
            &seed,
            1,
            CSR_P256,
            &["n1.s3-trial.azlin.io".to_string()],
            1_790_000_000,
        )
        .unwrap_err();
        assert!(err.contains("b1.s3-trial.azlin.io"), "{err}");
        let (pk, _) = seed.public_keys();
        let huge = TlsRequest {
            csr_pem: "x".repeat(64 * 1024),
            ..TlsRequest::sign(&seed, 1, CSR_P256, &names(), 1).unwrap()
        };
        assert!(huge.verify(&pk).is_err(), "bounded before it is parsed");
    }

    #[test]
    fn the_request_and_certificate_rows_are_one_per_node() {
        let seed = Seed([7; 32]);
        let req = TlsRequest::sign(&seed, 3, CSR_P256, &names(), 1_790_000_000).unwrap();
        let st = req.upsert();
        assert!(st.sql.starts_with("insert into tls_requests"), "{}", st.sql);
        assert!(
            st.sql.contains("on conflict(node_id) do update"),
            "{}",
            st.sql
        );
        assert_eq!(st.args.len(), 6);
        let st = node_cert_upsert(3, "PEM", FIXTURE_KEY_SHA256, &req.names, 1, 2, 3);
        assert!(
            st.sql.starts_with("insert into tls_node_certs"),
            "{}",
            st.sql
        );
        assert!(
            st.sql.contains("on conflict(node_id) do update"),
            "{}",
            st.sql
        );
        assert_eq!(
            st.args.len(),
            7,
            "the names too: new names are a new certificate"
        );
    }
}
