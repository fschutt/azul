//! A certificate authority that is made here, for the tests of `acme.rs`, `acme_serve.rs` and `acme_owner.rs`: never a real one.
//!
//! **The authority of the tests.** `Ca` answers the requests an ACME client sends (directory, nonce, newAccount, newOrder, the
//! authorization, the challenge, finalize, the order, the certificate, and the renewal information of RFC 9773) as RFC 8555 describes
//! them, and it checks what a real one checks: the JWS of every request (ES256 over `PROTECTED.PAYLOAD`, with the public key of the `jwk`
//! of the first request and of the account after), `alg`, `url`, a nonce that was given and is not used twice, the account's `kid`, the
//! terms of service, that the record `_acme-challenge.HOST` in the zone holds the text SHA-256 of `TOKEN.THUMBPRINT` (`dns-01`) or that
//! the servers of the host answer `TOKEN.THUMBPRINT` for the token (`http-01`: the authority asks `http_prover`, which stands for the
//! listeners of the servers on port 80), and that the certificate request is a PKCS#10 whose signature the key in it checks and which
//! names the host in `subjectAltName`. The certificate it issues is made by `pki_test.rs` (the serial 3, the authority key identifier of
//! the seed 9).
//!
//! Known deviations from a real authority: no rate limits except the one a test asks for, no validity checks on the order's
//! identifiers beyond the names, one authorization for each name with one challenge of each kind (the numbers of their addresses count
//! up; a wildcard has the name without its `*.` and offers `dns-01` only), the zone is a list in memory (no DNS), the servers of a host
//! are functions (no network), the tokens are one word and a number, the answers are quick (the waits are counted, not slept), and the
//! nonces are counted words. Every new order starts afresh: the answered challenge, the looks and the finalization are forgotten.

use std::sync::{Arc, Mutex};

use azlin_sdt::text::base64url;
use azul_crypto::compat::{es256_verify, es256_verify_der, sha256};
use azul_storage::{HttpCall, HttpReply, Method, Transport};
use serde_json::Value;

use crate::{acme::unbase64, pki};

pub const NOW: u64 = 1_800_000_000;
pub const HOST: &str = "www.example.test";
pub const TOKEN: &str = "tok3n-dns_01";
pub const HTTP_TOKEN: &str = "tok3n-http_01";
pub const CA: &str = "https://ca.test";
pub const ACCOUNT_URL: &str = "https://ca.test/acct/1";
pub const DIRECTORY: &str = "https://ca.test/directory";

pub type Zone = Arc<Mutex<Vec<(String, String)>>>;

/// What the servers of the host answer for a token: `(host, token) -> the body they give`.
pub type Prover = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

pub struct State {
    pub nonce_counter: u32,
    pub live_nonces: Vec<String>,
    pub account_public: Option<Vec<u8>>,
    pub log: Vec<String>,
    pub problems: Vec<String>,
    pub bad_nonces: u32,
    pub rate_limited: bool,
    pub terms: Option<&'static str>,
    pub offer_dns: bool,
    pub pending_looks: u32,
    pub retry_after: Option<&'static str>,
    /// For each name of the order how its proof stands.
    pub proofs: Vec<Proven>,
    pub finalized: bool,
    pub order_reads: u32,
    pub valid: (u64, u64),
    pub chain: Option<Vec<u8>>,
    pub zone: Zone,
    pub csr_names: Vec<String>,
    pub offer_http: bool,
    pub http_prover: Option<Prover>,
    pub rate_limit_retry_after: Option<&'static str>,
    pub ari: bool,
    pub ari_window: Option<(&'static str, &'static str)>,
    pub ari_retry_after: Option<&'static str>,
    pub orders: u32,
    /// The public keys of the accounts that were ended.
    pub ended: Vec<Vec<u8>>,
    /// The certificates that were taken back, each with the public key that asked for it.
    pub revoked: Vec<(Vec<u8>, Vec<u8>)>,
}

/// The proof of one name.
#[derive(Default)]
pub struct Proven {
    /// The challenge that was answered, when one was.
    pub answered: Option<&'static str>,
    pub ok: bool,
    pub looks: u32,
}

/// The token of the challenge of a kind for the name number `index` of the order: the word alone for the first.
pub fn token_of(word: &str, index: usize) -> String {
    if index == 0 {
        word.to_string()
    } else {
        format!("{word}-{index}")
    }
}

pub struct Ca {
    pub state: Mutex<State>,
}

pub fn ca(zone: &Zone) -> Ca {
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
            proofs: Vec::new(),
            finalized: false,
            order_reads: 0,
            valid: pki::LONG,
            chain: None,
            zone: zone.clone(),
            csr_names: Vec::new(),
            offer_http: true,
            http_prover: None,
            rate_limit_retry_after: None,
            ari: false,
            ari_window: None,
            ari_retry_after: None,
            orders: 0,
            ended: Vec::new(),
            revoked: Vec::new(),
        }),
    }
}

impl Ca {
    pub fn with(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.lock().unwrap());
    }

    pub fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }

    pub fn problems(&self) -> Vec<String> {
        self.state.lock().unwrap().problems.clone()
    }
}

impl Transport for Ca {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        Ok(self.state.lock().unwrap().handle(call))
    }
}

/// The same authority for several servers: each takes its own handle.
pub struct SharedCa(pub Arc<Ca>);

impl Transport for SharedCa {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.0.send(call)
    }
}

/// `(tag, the whole element, its content, what follows)` of the first DER element of `bytes`.
fn tlv(bytes: &[u8]) -> (u8, &[u8], &[u8], &[u8]) {
    let (length, head) = if bytes[1] < 0x80 { (usize::from(bytes[1]), 2) } else { let count = usize::from(bytes[1] & 0x7f); (bytes[2..2 + count].iter().fold(0usize, |all, byte| (all << 8) | usize::from(*byte)), 2 + count) };
    (bytes[0], &bytes[..head + length], &bytes[head..head + length], &bytes[head + length..])
}

/// What a certificate request says: the public key, the signed part, the signature algorithm, the signature (DER), the subject and the
/// attributes.
pub struct Csr {
    pub public: Vec<u8>,
    pub info: Vec<u8>,
    pub algorithm: Vec<u8>,
    pub signature: Vec<u8>,
    pub subject: Vec<u8>,
    pub attributes: Vec<u8>,
}

pub fn read_csr(csr: &[u8]) -> Csr {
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
                let mut body = serde_json::json!({ "newNonce": format!("{CA}/nonce"), "newAccount": format!("{CA}/new-acct"), "newOrder": format!("{CA}/new-order"), "revokeCert": format!("{CA}/revoke"), "meta": Value::Object(meta) });
                if self.ari {
                    body["renewalInfo"] = Value::String(format!("{CA}/renewal"));
                }
                HttpReply { status: 200, headers: vec![], body: body.to_string().into_bytes() }
            }
            (Method::Head, "/nonce") => {
                self.log.push("HEAD /nonce".to_string());
                self.reply(200, "", None, None)
            }
            (Method::Get, renewal) if renewal.starts_with("/renewal/") => {
                self.log.push(format!("GET {renewal}"));
                match self.ari_window {
                    None => HttpReply { status: 404, headers: vec![], body: b"{}".to_vec() },
                    Some((start, end)) => {
                        let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
                        if let Some(after) = self.ari_retry_after {
                            headers.push(("Retry-After".to_string(), after.to_string()));
                        }
                        HttpReply { status: 200, headers, body: serde_json::json!({ "suggestedWindow": { "start": start, "end": end } }).to_string().into_bytes() }
                    }
                }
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
                if self.ended.contains(&public) {
                    return self.answer(problem(403, "unauthorized", "An account with the provided public key exists but is deactivated"));
                }
                if payload["onlyReturnExisting"] == true && self.account_public.as_deref() != Some(&public[..]) {
                    return self.answer(problem(400, "accountDoesNotExist", "unable to find existing account for only-return-existing request"));
                }
                if payload["onlyReturnExisting"] == true {
                    return self.reply(200, "{\"status\":\"valid\"}", Some(ACCOUNT_URL), None);
                }
                if self.terms.is_some() && payload["termsOfServiceAgreed"] != true {
                    return self.answer(problem(403, "userActionRequired", "you must agree to the terms of service"));
                }
                let known = self.account_public.as_deref() == Some(&public[..]);
                self.account_public = Some(public);
                self.reply(if known { 200 } else { 201 }, "{\"status\":\"valid\"}", Some(ACCOUNT_URL), None)
            }
            "/acct/1" => {
                assert_eq!(payload.unwrap()["status"], "deactivated");
                self.ended.push(public);
                self.reply(200, "{\"status\":\"deactivated\"}", None, None)
            }
            "/revoke" => {
                let payload = payload.unwrap();
                let certificate = unbase64(payload["certificate"].as_str().unwrap(), true).unwrap();
                if self.revoked.iter().any(|(known, _)| *known == certificate) {
                    return self.answer(problem(400, "alreadyRevoked", "certificate already revoked"));
                }
                // The key of the certificate is in it, and only who has the other half may speak.
                if !by_jwk || payload["reason"] != 1 || !certificate.windows(public.len()).any(|window| window == &public[..]) {
                    return self.answer(problem(403, "unauthorized", "the key is not the one of the certificate"));
                }
                self.revoked.push((certificate, public));
                self.reply(200, "", None, None)
            }
            "/new-order" => {
                if self.rate_limited {
                    let (status, body, _) = problem(429, "rateLimited", "too many certificates (5) already issued for this exact set of identifiers");
                    return self.reply(status, &body, None, self.rate_limit_retry_after.map(|value| ("Retry-After", value)));
                }
                self.csr_names = payload.unwrap()["identifiers"].as_array().unwrap().iter().map(|one| one["value"].as_str().unwrap().to_string()).collect();
                self.proofs = self.csr_names.iter().map(|_| Proven::default()).collect();
                self.orders += 1;
                (self.finalized, self.order_reads, self.chain) = (false, 0, None);
                let order = self.order_json();
                self.reply(201, &order, Some(&format!("{CA}/order/1")), None)
            }
            _ if path.starts_with("/authz/") => {
                let index = path["/authz/".len()..].parse::<usize>().unwrap() - 1;
                let status = self.authorization_status(index);
                let json = self.authorization_json(index, status);
                let retry = if status == "pending" && self.proofs[index].answered.is_some() { self.retry_after.map(|value| ("Retry-After", value)) } else { None };
                self.reply(200, &json, None, retry)
            }
            _ if path.starts_with("/chall/") => {
                let number = path["/chall/".len()..].parse::<usize>().unwrap();
                let index = number / 2;
                let host = self.csr_names[index].trim_start_matches("*.").to_string();
                let thumbprint = thumbprint_of(self.account_public.as_ref().unwrap());
                let (kind, token, ok) = if number % 2 == 0 {
                    let token = token_of(HTTP_TOKEN, index);
                    let wanted = format!("{token}.{thumbprint}");
                    let ok = self.http_prover.as_ref().is_some_and(|prover| prover(&host, &token).as_deref() == Some(wanted.as_str()));
                    ("http-01", token, ok)
                } else {
                    let token = token_of(TOKEN, index);
                    let expected = base64url(&sha256(format!("{token}.{thumbprint}").as_bytes()));
                    let ok = self.zone.lock().unwrap().iter().any(|(name, value)| *name == format!("_acme-challenge.{host}") && *value == expected);
                    ("dns-01", token, ok)
                };
                self.proofs[index] = Proven { answered: Some(kind), ok, looks: 0 };
                self.reply(200, &serde_json::json!({ "type": kind, "url": format!("{CA}{path}"), "token": token, "status": "processing" }).to_string(), None, None)
            }
            "/order/1" => {
                let json = self.order_json();
                self.reply(200, &json, None, None)
            }
            "/finalize/1" => {
                let csr = unbase64(payload.unwrap()["csr"].as_str().unwrap(), true).unwrap();
                let request = read_csr(&csr);
                let first = self.csr_names[0].clone();
                let signed_by_its_key = es256_verify_der(&request.public, &request.info, &request.signature);
                let names_host = self.csr_names.iter().all(|host| request.attributes.windows(host.len() + 2).any(|window| window[0] == 0x82 && usize::from(window[1]) == host.len() && &window[2..] == host.as_bytes()));
                let subject_is_host = request.subject.windows(first.len()).any(|window| window == first.as_bytes());
                if request.algorithm != [0x30, 0x0A, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02] || !signed_by_its_key || !names_host || !subject_is_host || request.public.len() != 65 {
                    self.problems.push(format!("the request is wrong: signed {signed_by_its_key}, names the host {names_host}, subject {subject_is_host}"));
                    return self.answer(problem(400, "badCSR", "the request is not a good PKCS#10 for the host"));
                }
                self.chain = Some(pki::chain_for_es256(&self.csr_names.iter().map(String::as_str).collect::<Vec<_>>(), self.valid, 9, &request.public));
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

    fn authorization_status(&mut self, index: usize) -> &'static str {
        let most = self.pending_looks;
        let proof = &mut self.proofs[index];
        if proof.answered.is_none() {
            "pending"
        } else if !proof.ok {
            "invalid"
        } else if proof.looks < most {
            proof.looks += 1;
            "pending"
        } else {
            "valid"
        }
    }

    fn authorization_json(&self, index: usize, status: &str) -> String {
        let name = &self.csr_names[index];
        let host = name.trim_start_matches("*.");
        let answered = self.proofs[index].answered;
        let mut challenges = Vec::new();
        if self.offer_http && !name.starts_with("*.") {
            let token = token_of(HTTP_TOKEN, index);
            let mut http = serde_json::json!({ "type": "http-01", "url": format!("{CA}/chall/{}", 2 * index), "token": token, "status": "pending" });
            if status == "invalid" && answered == Some("http-01") {
                http["error"] = serde_json::json!({ "type": "urn:ietf:params:acme:error:unauthorized", "detail": format!("Fetching http://{host}/.well-known/acme-challenge/{token}: Invalid response: 404\nsecond line\u{7}") });
            }
            challenges.push(http);
        }
        if self.offer_dns {
            let mut dns = serde_json::json!({ "type": "dns-01", "url": format!("{CA}/chall/{}", 2 * index + 1), "token": token_of(TOKEN, index), "status": "pending" });
            if status == "invalid" && answered == Some("dns-01") {
                dns["error"] = serde_json::json!({ "type": "urn:ietf:params:acme:error:unauthorized", "detail": format!("No TXT record found at _acme-challenge.{host}\nsecond line\u{7}") });
            }
            challenges.push(dns);
        }
        serde_json::json!({ "status": status, "identifier": { "type": "dns", "value": host }, "wildcard": name.starts_with("*."), "challenges": challenges }).to_string()
    }

    fn order_json(&mut self) -> String {
        let status = if self.finalized {
            if self.order_reads == 0 {
                self.order_reads = 1;
                "processing"
            } else {
                "valid"
            }
        } else if !self.proofs.is_empty() && self.proofs.iter().all(|proof| proof.ok && proof.looks >= self.pending_looks) {
            "ready"
        } else {
            "pending"
        };
        self.order_body(status)
    }

    fn order_body(&self, status: &str) -> String {
        let identifiers: Vec<Value> = self.csr_names.iter().map(|name| serde_json::json!({ "type": "dns", "value": name })).collect();
        let authorizations: Vec<String> = (1..=self.csr_names.len()).map(|number| format!("{CA}/authz/{number}")).collect();
        let mut order = serde_json::json!({ "status": status, "identifiers": identifiers, "authorizations": authorizations, "finalize": format!("{CA}/finalize/1") });
        if status == "valid" {
            order["certificate"] = Value::String(format!("{CA}/cert/1"));
        }
        order.to_string()
    }
}

/// The thumbprint of an account key that is given as its public key.
pub fn thumbprint_of(public: &[u8]) -> String {
    base64url(&sha256(format!("{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{}\",\"y\":\"{}\"}}", base64url(&public[1..33]), base64url(&public[33..65])).as_bytes()))
}
