//! The ACME protocol both `azctl cert` and the token server's cron run: the RFC test vectors, the
//! CSR and certificate reading, and the order as a state machine against a fake CA that checks
//! every request the way Let's Encrypt does (the signature, the nonce, the URL, `jwk` only for the
//! account).

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::acme::csr::Csr;
use crate::acme::order::{Ctx, OrderState, Phase, Timing};
use crate::acme::{
    caa_value, challenge_name, delegated_name, dns_txt_value, jwk_of_point, jws, key_authorization,
    relative_name, renewal_due, thumbprint, x509, AcmeHttp, BoxFut, Dns, Es256, HttpRequest, Reply,
};
use crate::hrana::ready;
use crate::{b64url, b64url_decode, sha256};

const CSR_P256: &str = include_str!("../../../../fixtures/acme/csr-p256.pem");
const CSR_RSA: &str = include_str!("../../../../fixtures/acme/csr-rsa.pem");
const CSR_IP: &str = include_str!("../../../../fixtures/acme/csr-ip.pem");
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
    assert!(!renewal_due(nb, na, nb + 59 * day));
    assert!(renewal_due(nb, na, nb + 60 * day + 1));
    assert!(renewal_due(nb, na, na + 1), "expired");
    let short = nb + 45 * day;
    assert!(!renewal_due(nb, short, nb + 29 * day));
    assert!(renewal_due(nb, short, nb + 31 * day));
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

#[test]
fn a_csr_with_an_rsa_key_or_an_ip_name_is_refused() {
    let rsa = Csr::from_pem(CSR_RSA).unwrap();
    assert!(rsa.p256.is_none());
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
        Some((1_790_812_800, 1_798_588_800)),
        "2026-10-01 to 2026-12-30, UTCTime"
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

/// An account key whose "signature" is SHA-256 of the input twice: the fake CA recomputes it, so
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

/// The TXT records of the fake DNS: (name, value, removed).
#[derive(Default)]
struct FakeDns {
    records: Mutex<Vec<(String, String, bool)>>,
    /// Stores another value than the one asked for (a broken DNS).
    corrupt: bool,
}

impl FakeDns {
    fn alive(&self, name: &str) -> Vec<String> {
        let r = self.records.lock().unwrap();
        r.iter()
            .filter(|(n, _, removed)| !removed && n == name)
            .map(|(_, v, _)| v.clone())
            .collect()
    }
}

impl Dns for FakeDns {
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let mut r = self.records.lock().unwrap();
            let value = if self.corrupt { "wrong" } else { value };
            r.push((name.to_string(), value.to_string(), false));
            Ok(format!("rec-{}", r.len()))
        })
    }
    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
        Box::pin(async move {
            let i: usize = id.trim_start_matches("rec-").parse().map_err(|_| "id")?;
            self.records.lock().unwrap()[i - 1].2 = true;
            Ok(())
        })
    }
}

const BASE: &str = "https://ca.test";

/// The fake CA's state.
#[derive(Default)]
struct CaState {
    nonce: u64,
    account_jwk: Option<Value>,
    /// authorization number -> (identifier, token, answered, verdict)
    authz: BTreeMap<usize, (String, String, bool, Option<bool>)>,
    identifiers: Vec<String>,
    finalized_csr: Option<Vec<u8>>,
    order_polls: u32,
    /// Answers every request with 503 (the CA is down).
    down: bool,
    log: Vec<String>,
}

struct FakeCa<'d> {
    st: Mutex<CaState>,
    dns: &'d FakeDns,
}

impl FakeCa<'_> {
    fn reply(st: &mut CaState, status: u16, headers: Vec<(&str, String)>, body: Value) -> Reply {
        st.nonce += 1;
        let mut h: Vec<(String, String)> = headers
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        h.push(("Replay-Nonce".into(), format!("nonce-{}", st.nonce)));
        Reply {
            status,
            headers: h,
            body: serde_json::to_vec(&body).unwrap(),
        }
    }

    /// Checks a JWS: the fake signature, the newest nonce, the URL, `jwk` for the account only.
    fn open(st: &CaState, url: &str, body: &[u8]) -> Result<(Value, Vec<u8>), Value> {
        let jws: Value = serde_json::from_slice(body).map_err(|_| json!({"detail": "json"}))?;
        let part = |k: &str| jws[k].as_str().unwrap_or("").to_string();
        let protected: Value =
            serde_json::from_slice(&b64url_decode(&part("protected")).unwrap_or_default())
                .unwrap_or(Value::Null);
        let input = format!("{}.{}", part("protected"), part("payload"));
        if b64url_decode(&part("signature")) != Some(fake_sig(input.as_bytes())) {
            return Err(
                json!({"type": "urn:ietf:params:acme:error:malformed", "detail": "bad signature"}),
            );
        }
        if protected["url"] != url {
            return Err(
                json!({"type": "urn:ietf:params:acme:error:unauthorized", "detail": "url"}),
            );
        }
        if protected["nonce"] != format!("nonce-{}", st.nonce) {
            return Err(
                json!({"type": "urn:ietf:params:acme:error:badNonce", "detail": "stale nonce"}),
            );
        }
        let account = url.ends_with("/new-acct");
        let ok = match (&protected["jwk"], &protected["kid"]) {
            (Value::Object(_), Value::Null) => account,
            (Value::Null, Value::String(k)) => !account && k == &format!("{BASE}/acct/7"),
            _ => false,
        };
        if !ok {
            return Err(
                json!({"type": "urn:ietf:params:acme:error:malformed", "detail": "jwk for new-acct only, kid after"}),
            );
        }
        Ok((
            protected,
            b64url_decode(&part("payload")).unwrap_or_default(),
        ))
    }

    fn txt_present(&self, st: &CaState, n: usize) -> bool {
        let (id, token, _, _) = &st.authz[&n];
        let ka = key_authorization(token, &thumbprint(st.account_jwk.as_ref().unwrap()));
        self.dns
            .alive(&challenge_name(id))
            .contains(&dns_txt_value(&ka))
    }

    fn authz_doc(&self, st: &CaState, n: usize) -> Value {
        let (id, token, answered, verdict) = st.authz[&n].clone();
        let status = match (answered, verdict) {
            (true, Some(true)) => "valid",
            (true, Some(false)) => "invalid",
            _ => "pending",
        };
        let mut chall = json!({"type": "dns-01", "url": format!("{BASE}/chall/{n}"), "token": token, "status": status});
        if status == "invalid" {
            chall["error"] = json!({"type": "urn:ietf:params:acme:error:unauthorized", "detail": format!("Incorrect TXT record found at {}", challenge_name(&id))});
        }
        json!({
            "identifier": {"type": "dns", "value": id},
            "status": status,
            "challenges": [{"type": "http-01", "url": format!("{BASE}/chall/{n}/http"), "token": token}, chall],
        })
    }

    fn log(&self) -> Vec<String> {
        self.st.lock().unwrap().log.clone()
    }
}

impl AcmeHttp for FakeCa<'_> {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        Box::pin(async move {
            let mut st = self.st.lock().unwrap();
            st.log.push(format!(
                "{} {}",
                req.method,
                req.url.trim_start_matches(BASE)
            ));
            assert!(req.bearer.is_none(), "no token goes to the CA");
            if st.down {
                return Ok(Self::reply(&mut st, 503, vec![], json!({"detail": "down"})));
            }
            if req.method == "GET" && req.url == format!("{BASE}/dir") {
                let dir = json!({"newNonce": format!("{BASE}/new-nonce"), "newAccount": format!("{BASE}/new-acct"), "newOrder": format!("{BASE}/new-order")});
                return Ok(Self::reply(&mut st, 200, vec![], dir));
            }
            if req.method == "HEAD" && req.url == format!("{BASE}/new-nonce") {
                return Ok(Self::reply(&mut st, 200, vec![], Value::Null));
            }
            assert_eq!(req.method, "POST", "{}", req.url);
            assert_eq!(req.content_type, Some("application/jose+json"));
            let (protected, payload) =
                match Self::open(&st, req.url, req.body.as_deref().unwrap_or(b"")) {
                    Ok(x) => x,
                    Err(problem) => return Ok(Self::reply(&mut st, 400, vec![], problem)),
                };
            let payload: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
            let path = req.url.trim_start_matches(BASE).to_string();
            let order = format!("{BASE}/order/1");
            match path.as_str() {
                "/new-acct" => {
                    assert_eq!(payload["termsOfServiceAgreed"], true);
                    st.account_jwk = Some(protected["jwk"].clone());
                    Ok(Self::reply(
                        &mut st,
                        201,
                        vec![("Location", format!("{BASE}/acct/7"))],
                        json!({"status": "valid"}),
                    ))
                }
                "/new-order" => {
                    let ids: Vec<String> = payload["identifiers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|i| i["value"].as_str().unwrap().to_string())
                        .collect();
                    for (i, id) in ids.iter().enumerate() {
                        let token = b64url(&[i as u8 + 1; 32]);
                        st.authz.insert(i + 1, (id.clone(), token, false, None));
                    }
                    st.identifiers = ids.clone();
                    let doc = json!({
                        "status": "pending",
                        "authorizations": (1..=ids.len()).map(|n| format!("{BASE}/authz/{n}")).collect::<Vec<_>>(),
                        "finalize": format!("{BASE}/finalize/1"),
                    });
                    Ok(Self::reply(&mut st, 201, vec![("Location", order)], doc))
                }
                p if p.starts_with("/authz/") => {
                    assert!(payload.is_null(), "POST-as-GET");
                    let n: usize = p.trim_start_matches("/authz/").parse().unwrap();
                    let doc = self.authz_doc(&st, n);
                    Ok(Self::reply(&mut st, 200, vec![], doc))
                }
                p if p.starts_with("/chall/") => {
                    assert_eq!(payload, json!({}));
                    let n: usize = p.trim_start_matches("/chall/").parse().unwrap();
                    // a CA looks once and its verdict stays (RFC 8555 7.1.6)
                    let present = self.txt_present(&st, n);
                    let a = st.authz.get_mut(&n).unwrap();
                    a.2 = true;
                    a.3 = Some(present);
                    Ok(Self::reply(
                        &mut st,
                        200,
                        vec![],
                        json!({"status": "processing"}),
                    ))
                }
                "/finalize/1" => {
                    let all_valid =
                        (1..=st.authz.len()).all(|n| self.authz_doc(&st, n)["status"] == "valid");
                    if !all_valid {
                        let problem = json!({"type": "urn:ietf:params:acme:error:orderNotReady", "detail": "not ready"});
                        return Ok(Self::reply(&mut st, 403, vec![], problem));
                    }
                    st.finalized_csr = b64url_decode(payload["csr"].as_str().unwrap());
                    Ok(Self::reply(
                        &mut st,
                        200,
                        vec![],
                        json!({"status": "processing"}),
                    ))
                }
                "/order/1" => {
                    st.order_polls += 1;
                    let doc = if st.order_polls >= 2 {
                        json!({"status": "valid", "certificate": format!("{BASE}/cert/1")})
                    } else {
                        json!({"status": "processing"})
                    };
                    Ok(Self::reply(&mut st, 200, vec![], doc))
                }
                "/cert/1" => {
                    assert_eq!(req.accept, Some("application/pem-certificate-chain"));
                    let mut r = Self::reply(&mut st, 200, vec![], Value::Null);
                    r.body = CERT_P256.as_bytes().to_vec();
                    Ok(r)
                }
                other => panic!("unexpected {} {other}", req.method),
            }
        })
    }
}

fn timing() -> Timing {
    Timing {
        dns_wait: 60,
        poll: 30,
        max_polls: 4,
    }
}

/// Steps the order as the cron would: each tick 5 minutes later, the state through JSON (it lives
/// in Turso between ticks). Answers the phase after each tick.
fn run(ca: &FakeCa<'_>, dns: &FakeDns, csr: &[u8], ticks: usize) -> (OrderState, Vec<Phase>) {
    let cx = Ctx {
        http: ca,
        key: &FakeKey,
        dns,
        csr_der: csr,
        timing: timing(),
    };
    let mut text =
        serde_json::to_string(&OrderState::new(&format!("{BASE}/dir"), &names())).unwrap();
    let mut phases = Vec::new();
    let mut now = 1_790_000_000;
    for _ in 0..ticks {
        let mut st: OrderState = serde_json::from_str(&text).unwrap();
        let _ = ready(st.step(&cx, now));
        phases.push(st.phase);
        text = serde_json::to_string(&st).unwrap();
        now += 300;
        if st.phase.finished() {
            break;
        }
    }
    (serde_json::from_str(&text).unwrap(), phases)
}

#[test]
fn an_order_goes_from_new_to_done_one_step_per_tick() {
    let dns = FakeDns::default();
    let ca = FakeCa {
        st: Mutex::new(CaState::default()),
        dns: &dns,
    };
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let (st, phases) = run(&ca, &dns, &csr, 12);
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
    // both names were validated at their own TXT names, and both records are gone
    for n in names() {
        assert!(dns.alive(&challenge_name(&n)).is_empty(), "{n}");
    }
    assert_eq!(dns.records.lock().unwrap().len(), 2);
    assert_eq!(
        ca.st.lock().unwrap().finalized_csr.as_deref(),
        Some(&csr[..]),
        "the CA got the node's request as it is"
    );
    let log = ca.log();
    assert!(
        !log.iter().any(|l| l.contains("http")),
        "DNS-01 only: {log:?}"
    );
}

#[test]
fn a_step_before_its_time_asks_nothing() {
    let dns = FakeDns::default();
    let ca = FakeCa {
        st: Mutex::new(CaState::default()),
        dns: &dns,
    };
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = Ctx {
        http: &ca,
        key: &FakeKey,
        dns: &dns,
        csr_der: &csr,
        timing: timing(),
    };
    let mut st = OrderState::new(&format!("{BASE}/dir"), &names());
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
fn a_failed_challenge_fails_the_order_with_what_the_ca_saw_and_removes_the_records() {
    let dns = FakeDns {
        corrupt: true,
        ..Default::default()
    };
    let ca = FakeCa {
        st: Mutex::new(CaState::default()),
        dns: &dns,
    };
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let (st, phases) = run(&ca, &dns, &csr, 12);
    assert_eq!(phases.last(), Some(&Phase::Failed));
    let err = st.error.unwrap_or_default();
    assert!(err.contains("Incorrect TXT record"), "{err}");
    for n in names() {
        assert!(dns.alive(&challenge_name(&n)).is_empty(), "{n}");
    }
    assert!(st.authz.iter().all(|a| a.record.is_none()));
    assert!(
        !ca.log().iter().any(|l| l.contains("finalize")),
        "no CSR for a failed order"
    );
}

#[test]
fn a_ca_that_is_down_is_transient_and_the_order_keeps_its_place() {
    let dns = FakeDns::default();
    let ca = FakeCa {
        st: Mutex::new(CaState::default()),
        dns: &dns,
    };
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = Ctx {
        http: &ca,
        key: &FakeKey,
        dns: &dns,
        csr_der: &csr,
        timing: timing(),
    };
    let mut st = OrderState::new(&format!("{BASE}/dir"), &names());
    let t = 1_790_000_000;
    ready(st.step(&cx, t)).unwrap();
    assert_eq!(st.phase, Phase::Authorize);
    ca.st.lock().unwrap().down = true;
    let err = ready(st.step(&cx, t + 300)).unwrap_err();
    assert!(err.contains("503"), "{err}");
    assert_eq!(
        st.phase,
        Phase::Authorize,
        "a CA that is down fails nothing"
    );
    assert_eq!(st.error, None);
    ca.st.lock().unwrap().down = false;
    ready(st.step(&cx, t + 600)).unwrap();
    assert_eq!(st.phase, Phase::Answer, "and the next tick carries on");
}

#[test]
fn a_dns_api_that_fails_is_transient_and_keeps_the_records_it_made() {
    struct HalfDns(FakeDns, Mutex<u32>);
    impl Dns for HalfDns {
        fn add_txt<'a>(
            &'a self,
            name: &'a str,
            value: &'a str,
        ) -> BoxFut<'a, Result<String, String>> {
            Box::pin(async move {
                let second = {
                    let mut calls = self.1.lock().unwrap();
                    *calls += 1;
                    *calls == 2
                };
                if second {
                    return Err("Cloudflare answered 502".to_string());
                }
                self.0.add_txt(name, value).await
            })
        }
        fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
            self.0.remove_txt(id)
        }
    }
    let dns = HalfDns(FakeDns::default(), Mutex::new(0));
    let ca = FakeCa {
        st: Mutex::new(CaState::default()),
        dns: &dns.0,
    };
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = Ctx {
        http: &ca,
        key: &FakeKey,
        dns: &dns,
        csr_der: &csr,
        timing: timing(),
    };
    let mut st = OrderState::new(&format!("{BASE}/dir"), &names());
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
    assert_eq!(dns.0.records.lock().unwrap().len(), 2);
}

#[test]
fn an_order_whose_authorizations_stay_pending_fails_after_its_polls() {
    let dns = FakeDns::default();
    let ca = FakeCa {
        st: Mutex::new(CaState::default()),
        dns: &dns,
    };
    let csr = first_der(CSR_P256, "CERTIFICATE REQUEST");
    let cx = Ctx {
        http: &ca,
        key: &FakeKey,
        dns: &dns,
        csr_der: &csr,
        timing: timing(),
    };
    let mut st = OrderState::new(&format!("{BASE}/dir"), &names());
    let mut t = 1_790_000_000;
    for _ in 0..3 {
        ready(st.step(&cx, t)).unwrap();
        t += 300;
    }
    assert_eq!(st.phase, Phase::Validate);
    // the CA forgets it was asked: the authorizations stay pending
    for a in ca.st.lock().unwrap().authz.values_mut() {
        a.2 = false;
    }
    for _ in 0..6 {
        ready(st.step(&cx, t)).unwrap();
        t += 300;
    }
    assert_eq!(st.phase, Phase::Failed);
    assert!(st.error.unwrap_or_default().contains("still pending"));
    for n in names() {
        assert!(dns.alive(&challenge_name(&n)).is_empty(), "{n}");
    }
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
        let st = node_cert_upsert(3, "PEM", FIXTURE_KEY_SHA256, 1, 2, 3);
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
        assert_eq!(st.args.len(), 6);
    }
}
