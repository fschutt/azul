//! A small ACME CA with its own DNS, in the spirit of Let's Encrypt's pebble: what the tests and
//! the local stack renew against. It speaks the RFC 8555 subset the order code uses and checks
//! every request the way Let's Encrypt does (the JWS signature, an unused nonce, the URL, `jwk`
//! only for the account), and it answers the three DNS interfaces the code talks to:
//!
//! - the CA under `/acme/...`;
//! - a Cloudflare-style DNS API under `/client/v4/zones/<zone>/dns_records` (TXT records only);
//! - DNS over HTTPS (JSON) under `/dns-query`, for `azctl cert setup`'s checks;
//! - its own switches under `/mock/...` (the chaos scenarios: the CA down, a broken DNS, ...).
//!
//! A challenge passes when the TXT value is at `_acme-challenge.<name>`, or at the delegated name
//! in the challenge zone when one is set (the mock plays the CNAME). Cryptography stays outside:
//! the host passes how a signature is checked and how a certificate is made, so the same mock
//! runs in the proto tests (no ECDSA there) and in `azctl acme-mock` (aws-lc-rs and rcgen).

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::csr::Csr;
use super::{
    challenge_name, delegated_name, dns_txt_value, key_authorization, thumbprint, AcmeHttp, BoxFut,
    HttpRequest, Reply,
};
use crate::{b64url, b64url_decode};

/// Checks a JWS signature: `(the account's JWK, the signing input, the raw r || s)`.
pub type VerifyFn = Box<dyn Fn(&Value, &[u8], &[u8]) -> bool + Send + Sync>;
/// Issues a chain (PEM, end entity first) for a CSR (DER) and its names.
pub type IssueFn = Box<dyn Fn(&[u8], &[String]) -> Result<String, String> + Send + Sync>;

/// The most orders, nonces and log lines the mock keeps (oldest dropped first).
const MAX_ORDERS: usize = 1000;
const MAX_NONCES: usize = 1000;
const MAX_LOG: usize = 500;
/// The most TXT records it holds.
const MAX_RECORDS: usize = 2000;

/// What the chaos scenarios switch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Faults {
    /// Every CA request answers 503 (the CA is down); the DNS API keeps working.
    #[serde(default)]
    pub down: bool,
    /// The DNS API stores another value than the one asked for: every challenge fails.
    #[serde(default)]
    pub corrupt_dns: bool,
    /// The next new order answers `badNonce` once.
    #[serde(default)]
    pub bad_nonce_once: bool,
    /// Challenges stay pending: the order times out.
    #[serde(default)]
    pub pending: bool,
}

#[derive(Debug, Clone)]
struct Authz {
    identifier: String,
    wildcard: bool,
    token: String,
    /// None until the challenge was answered; then whether the TXT record was there.
    verdict: Option<bool>,
}

#[derive(Debug, Clone)]
struct Order {
    identifiers: Vec<String>,
    authz: Vec<u64>,
    chain: Option<String>,
    /// Order reads since the CSR came: until the second, it answers `processing`.
    polls: u32,
    error: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
struct Txt {
    id: String,
    name: String,
    value: String,
}

#[derive(Default)]
struct State {
    next_id: u64,
    nonces: VecDeque<String>,
    /// account URL -> JWK
    accounts: BTreeMap<String, Value>,
    orders: BTreeMap<u64, Order>,
    authz: BTreeMap<u64, Authz>,
    records: Vec<Txt>,
    issued: u64,
    faults: Faults,
    log: VecDeque<String>,
}

impl State {
    fn id(&mut self) -> u64 {
        self.next_id = self.next_id.saturating_add(1);
        self.next_id
    }

    fn note(&mut self, line: String) {
        if self.log.len() >= MAX_LOG {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    fn nonce(&mut self) -> String {
        let n = format!("nonce-{}", self.id());
        if self.nonces.len() >= MAX_NONCES {
            self.nonces.pop_front();
        }
        self.nonces.push_back(n.clone());
        n
    }

    /// Takes a nonce it handed out (each counts once).
    fn spend(&mut self, nonce: &str) -> bool {
        match self.nonces.iter().position(|n| n == nonce) {
            Some(i) => {
                self.nonces.remove(i);
                true
            }
            None => false,
        }
    }
}

/// The mock CA and its DNS (module docs).
pub struct MockCa {
    /// The URL it is reached at (`http://127.0.0.1:8785`); every URL it hands out starts with it.
    pub base: String,
    /// The challenge zone it plays the CNAMEs into; none: the TXT records sit at the names.
    pub challenge_zone: Option<String>,
    /// The token the DNS API wants (`Authorization: Bearer`); none: any.
    pub dns_token: Option<crate::secret::Secret<String>>,
    verify: VerifyFn,
    issue: IssueFn,
    st: Mutex<State>,
}

/// A JSON answer.
fn answer(status: u16, body: &Value) -> Reply {
    Reply {
        status,
        headers: vec![("Content-Type".into(), "application/json".into())],
        body: serde_json::to_vec(body).unwrap_or_default(),
    }
}

fn problem(status: u16, kind: &str, detail: &str) -> Reply {
    let mut r = answer(
        status,
        &json!({"type": format!("urn:ietf:params:acme:error:{kind}"), "detail": detail, "status": status}),
    );
    r.headers = vec![("Content-Type".into(), "application/problem+json".into())];
    r
}

/// A query parameter of `path` (`?name=x&type=TXT`), percent escapes left as they are (the
/// names here never need them).
fn query_param(path: &str, name: &str) -> Option<String> {
    let (_, q) = path.split_once('?')?;
    q.split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

impl MockCa {
    pub fn new(base: &str, verify: VerifyFn, issue: IssueFn) -> MockCa {
        MockCa {
            base: base.trim_end_matches('/').to_string(),
            challenge_zone: None,
            dns_token: None,
            verify,
            issue,
            st: Mutex::new(State::default()),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The directory URL.
    pub fn directory(&self) -> String {
        format!("{}/acme/directory", self.base)
    }

    /// The DNS API base (what `ChallengeZone::api` takes).
    pub fn dns_api(&self) -> String {
        format!("{}/client/v4", self.base)
    }

    /// Changes the faults.
    pub fn set_faults(&self, f: impl FnOnce(&mut Faults)) {
        f(&mut self.state().faults);
    }

    /// The TXT values at `name` now.
    pub fn txt(&self, name: &str) -> Vec<String> {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        self.state()
            .records
            .iter()
            .filter(|t| t.name == name)
            .map(|t| t.value.clone())
            .collect()
    }

    /// Every TXT record it holds.
    pub fn record_count(&self) -> usize {
        self.state().records.len()
    }

    /// Certificates issued so far.
    pub fn issued(&self) -> u64 {
        self.state().issued
    }

    /// The requests it saw, `METHOD /path`, oldest first (the last [`MAX_LOG`]).
    pub fn log(&self) -> Vec<String> {
        self.state().log.iter().cloned().collect()
    }

    /// One request: `path` is everything after the host (`/acme/new-order`, `/dns-query?...`).
    pub fn handle(
        &self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Reply {
        let mut st = self.state();
        let route = path.split('?').next().unwrap_or("").to_string();
        st.note(format!("{method} {route}"));
        let header = |name: &str| {
            headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        if let Some(rest) = route.strip_prefix("/mock/") {
            return self.control(&mut st, method, rest, body);
        }
        if route == "/dns-query" {
            return self.doh(&st, path);
        }
        if let Some(rest) = route.strip_prefix("/client/v4/zones/") {
            if let Some(want) = &self.dns_token {
                let bearer = header("authorization").and_then(|v| v.strip_prefix("Bearer "));
                if bearer != Some(want.expose().as_str()) {
                    return answer(
                        403,
                        &json!({"success": false, "errors": [{"code": 10000, "message": "Authentication error"}]}),
                    );
                }
            }
            return self.dns_api_call(&mut st, method, rest, body);
        }
        let Some(acme) = route.strip_prefix("/acme/") else {
            return answer(404, &json!({"detail": "not found"}));
        };
        if st.faults.down {
            return problem(503, "serverInternal", "the CA is down (mock fault)");
        }
        let mut reply = self.acme(&mut st, method, acme, body);
        let nonce = st.nonce();
        reply.headers.push(("Replay-Nonce".into(), nonce));
        reply
    }

    fn control(&self, st: &mut State, method: &str, rest: &str, body: &[u8]) -> Reply {
        match (method, rest) {
            ("POST", "faults") => match serde_json::from_slice::<Faults>(body) {
                Ok(f) => {
                    st.faults = f;
                    answer(200, &json!({"faults": st.faults}))
                }
                Err(e) => answer(400, &json!({"detail": e.to_string()})),
            },
            ("GET", "state") => answer(
                200,
                &json!({
                    "faults": st.faults,
                    "issued": st.issued,
                    "orders": st.orders.len(),
                    "records": st.records,
                    "log": st.log.iter().rev().take(50).collect::<Vec<_>>(),
                }),
            ),
            _ => answer(404, &json!({"detail": "not a mock route"})),
        }
    }

    /// DNS over HTTPS (JSON, as Cloudflare's resolver answers): TXT from the records, the
    /// `_acme-challenge` CNAME into the challenge zone, CAA naming the mock's account.
    fn doh(&self, st: &State, path: &str) -> Reply {
        let name = query_param(path, "name")
            .unwrap_or_default()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let kind = query_param(path, "type")
            .unwrap_or_else(|| "A".into())
            .to_ascii_uppercase();
        let mut answers: Vec<Value> = Vec::new();
        match kind.as_str() {
            "TXT" => {
                for t in st.records.iter().filter(|t| t.name == name) {
                    answers.push(json!({"name": name, "type": 16, "TTL": 60, "data": format!("\"{}\"", t.value)}));
                }
            }
            "CNAME" => {
                if let (Some(zone), true) =
                    (&self.challenge_zone, name.starts_with("_acme-challenge."))
                {
                    let target = delegated_name(&name, zone);
                    answers.push(
                        json!({"name": name, "type": 5, "TTL": 300, "data": format!("{target}.")}),
                    );
                }
            }
            "CAA" => {
                if let Some(url) = st.accounts.keys().next() {
                    for tag in ["issue", "issuewild"] {
                        let value = super::caa_value(url);
                        answers.push(json!({"name": name, "type": 257, "TTL": 300, "data": format!("0 {tag} \"{value}\"")}));
                    }
                }
            }
            _ => {}
        }
        answer(200, &json!({"Status": 0, "Answer": answers}))
    }

    /// The DNS API: `POST <zone>/dns_records` (a TXT record), `DELETE <zone>/dns_records/<id>`,
    /// `GET <zone>/dns_records?name=` (the records at a name).
    fn dns_api_call(&self, st: &mut State, method: &str, rest: &str, body: &[u8]) -> Reply {
        let mut parts = rest.split('/');
        let _zone = parts.next().unwrap_or("");
        if parts.next() != Some("dns_records") {
            return answer(
                404,
                &json!({"success": false, "errors": [{"message": "no such route"}]}),
            );
        }
        let id = parts.next();
        match (method, id) {
            ("POST", None) => {
                let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                if v["type"] != "TXT" {
                    return answer(
                        400,
                        &json!({"success": false, "errors": [{"message": "TXT records only"}]}),
                    );
                }
                if st.records.len() >= MAX_RECORDS {
                    return answer(
                        400,
                        &json!({"success": false, "errors": [{"message": "too many records"}]}),
                    );
                }
                let name = v["name"]
                    .as_str()
                    .unwrap_or("")
                    .trim_end_matches('.')
                    .to_ascii_lowercase();
                let content = v["content"].as_str().unwrap_or("").trim_matches('"');
                let value = if st.faults.corrupt_dns {
                    "wrong".to_string()
                } else {
                    content.to_string()
                };
                let id = format!("rec{}", st.id());
                st.records.push(Txt {
                    id: id.clone(),
                    name,
                    value,
                });
                answer(200, &json!({"success": true, "result": {"id": id}}))
            }
            ("DELETE", Some(id)) => {
                let before = st.records.len();
                st.records.retain(|t| t.id != id);
                if st.records.len() == before {
                    return answer(
                        404,
                        &json!({"success": false, "errors": [{"message": "no such record"}]}),
                    );
                }
                answer(200, &json!({"success": true, "result": {"id": id}}))
            }
            ("GET", None) => answer(200, &json!({"success": true, "result": st.records})),
            _ => answer(
                405,
                &json!({"success": false, "errors": [{"message": "method"}]}),
            ),
        }
    }

    /// Whether the TXT value for `identifier` and `token` is in place, at the challenge name or
    /// at its delegation.
    fn challenge_passes(&self, st: &State, identifier: &str, token: &str, jwk: &Value) -> bool {
        let want = dns_txt_value(&key_authorization(token, &thumbprint(jwk)));
        let mut names = vec![challenge_name(identifier)];
        if let Some(zone) = &self.challenge_zone {
            names.push(delegated_name(identifier, zone));
        }
        st.records
            .iter()
            .any(|t| names.contains(&t.name) && t.value == want)
    }

    /// Checks a JWS for `url`: the answer is `(protected, payload, account JWK)`.
    fn open(
        &self,
        st: &mut State,
        url: &str,
        body: &[u8],
    ) -> Result<(Value, Vec<u8>, Value), Reply> {
        let malformed = |d: &str| problem(400, "malformed", d);
        let jws: Value = serde_json::from_slice(body).map_err(|_| malformed("not a JWS"))?;
        let part = |k: &str| jws[k].as_str().unwrap_or("").to_string();
        let protected: Value = b64url_decode(&part("protected"))
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or_else(|| malformed("protected header"))?;
        if protected["alg"] != "ES256" {
            return Err(problem(400, "badSignatureAlgorithm", "ES256 only"));
        }
        if protected["url"] != url {
            return Err(problem(
                401,
                "unauthorized",
                "the url in the header is not this one",
            ));
        }
        let nonce = protected["nonce"].as_str().unwrap_or("");
        if !st.spend(nonce) {
            return Err(problem(
                400,
                "badNonce",
                "JWS has an invalid anti-replay nonce",
            ));
        }
        let new_account = url.ends_with("/acme/new-account");
        let jwk = match (&protected["jwk"], &protected["kid"]) {
            (Value::Object(_), Value::Null) if new_account => protected["jwk"].clone(),
            (Value::Null, Value::String(kid)) if !new_account => st
                .accounts
                .get(kid)
                .cloned()
                .ok_or_else(|| problem(400, "accountDoesNotExist", "no such account"))?,
            _ => return Err(malformed("jwk for new-account only, kid after")),
        };
        let input = format!("{}.{}", part("protected"), part("payload"));
        let sig = b64url_decode(&part("signature")).unwrap_or_default();
        if !(self.verify)(&jwk, input.as_bytes(), &sig) {
            return Err(malformed("the JWS signature does not verify"));
        }
        let payload = b64url_decode(&part("payload")).unwrap_or_default();
        Ok((protected, payload, jwk))
    }

    fn authz_doc(&self, st: &State, id: u64) -> Option<Value> {
        let a = st.authz.get(&id)?;
        let status = match a.verdict {
            Some(true) => "valid",
            Some(false) => "invalid",
            None => "pending",
        };
        let mut chall = json!({
            "type": "dns-01",
            "url": format!("{}/acme/chall/{id}", self.base),
            "token": a.token,
            "status": status,
        });
        if a.verdict == Some(false) {
            chall["error"] = json!({
                "type": "urn:ietf:params:acme:error:unauthorized",
                "detail": format!("Incorrect TXT record found at {}", challenge_name(&a.identifier)),
            });
        }
        Some(json!({
            "identifier": {"type": "dns", "value": a.identifier},
            "status": status,
            "wildcard": a.wildcard,
            "challenges": [
                {"type": "http-01", "url": format!("{}/acme/chall/{id}/http-01", self.base), "token": a.token, "status": "pending"},
                chall,
            ],
        }))
    }

    fn order_doc(&self, st: &State, id: u64) -> Option<Value> {
        let o = st.orders.get(&id)?;
        let all_valid = o
            .authz
            .iter()
            .all(|a| st.authz.get(a).and_then(|a| a.verdict) == Some(true));
        let any_invalid = o
            .authz
            .iter()
            .any(|a| st.authz.get(a).and_then(|a| a.verdict) == Some(false));
        let status = match (&o.chain, o.polls, all_valid, any_invalid, &o.error) {
            (_, _, _, _, Some(_)) | (_, _, _, true, _) => "invalid",
            // the first read after the CSR still says processing, as a busy CA does
            (Some(_), p, _, _, _) if p < 2 => "processing",
            (Some(_), _, _, _, _) => "valid",
            (None, _, true, _, _) => "ready",
            _ => "pending",
        };
        let mut doc = json!({
            "status": status,
            "identifiers": o.identifiers.iter().map(|i| json!({"type": "dns", "value": i})).collect::<Vec<_>>(),
            "authorizations": o.authz.iter().map(|a| format!("{}/acme/authz/{a}", self.base)).collect::<Vec<_>>(),
            "finalize": format!("{}/acme/finalize/{id}", self.base),
        });
        if status == "valid" {
            doc["certificate"] = json!(format!("{}/acme/cert/{id}", self.base));
        }
        if let Some(e) = &o.error {
            doc["error"] = e.clone();
        }
        Some(doc)
    }

    fn acme(&self, st: &mut State, method: &str, route: &str, body: &[u8]) -> Reply {
        let base = &self.base;
        if route == "directory" {
            return answer(
                200,
                &json!({
                    "newNonce": format!("{base}/acme/new-nonce"),
                    "newAccount": format!("{base}/acme/new-account"),
                    "newOrder": format!("{base}/acme/new-order"),
                    "meta": {"caaIdentities": ["letsencrypt.org"]},
                }),
            );
        }
        if route == "new-nonce" {
            return Reply {
                status: if method == "HEAD" { 200 } else { 204 },
                headers: vec![("Cache-Control".into(), "no-store".into())],
                body: Vec::new(),
            };
        }
        if method != "POST" {
            return problem(405, "malformed", "POST only");
        }
        let url = format!("{base}/acme/{route}");
        let (_, payload, jwk) = match self.open(st, &url, body) {
            Ok(x) => x,
            Err(r) => return r,
        };
        let payload: Value = serde_json::from_slice(&payload).unwrap_or(Value::Null);
        let (kind, id) = match route.split_once('/') {
            Some((k, rest)) => (k, rest.parse::<u64>().ok()),
            None => (route, None),
        };
        match (kind, id) {
            ("new-account", _) => {
                if let Some((url, _)) = st.accounts.iter().find(|(_, j)| **j == jwk) {
                    let url = url.clone();
                    let mut r = answer(200, &json!({"status": "valid"}));
                    r.headers.push(("Location".into(), url));
                    return r;
                }
                if payload["onlyReturnExisting"] == true {
                    return problem(400, "accountDoesNotExist", "no account for this key");
                }
                let url = format!("{base}/acme/account/{}", st.id());
                st.accounts.insert(url.clone(), jwk);
                let mut r = answer(201, &json!({"status": "valid"}));
                r.headers.push(("Location".into(), url));
                r
            }
            ("new-order", _) => {
                if std::mem::take(&mut st.faults.bad_nonce_once) {
                    return problem(400, "badNonce", "JWS has an invalid anti-replay nonce");
                }
                let ids: Vec<String> = payload["identifiers"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|i| i["value"].as_str())
                            .map(|v| v.to_ascii_lowercase())
                            .collect()
                    })
                    .unwrap_or_default();
                if ids.is_empty() || ids.len() > 100 {
                    return problem(400, "rejectedIdentifier", "between 1 and 100 identifiers");
                }
                let mut authz = Vec::new();
                for i in &ids {
                    let n = st.id();
                    let token = b64url(&crate::sha256(format!("token-{n}").as_bytes()));
                    st.authz.insert(
                        n,
                        Authz {
                            identifier: i.trim_start_matches("*.").to_string(),
                            wildcard: i.starts_with("*."),
                            token,
                            verdict: None,
                        },
                    );
                    authz.push(n);
                }
                let id = st.id();
                if st.orders.len() >= MAX_ORDERS {
                    if let Some(oldest) = st.orders.keys().next().copied() {
                        if let Some(o) = st.orders.remove(&oldest) {
                            for a in o.authz {
                                st.authz.remove(&a);
                            }
                        }
                    }
                }
                st.orders.insert(
                    id,
                    Order {
                        identifiers: ids,
                        authz,
                        chain: None,
                        polls: 0,
                        error: None,
                    },
                );
                let doc = self.order_doc(st, id).unwrap_or(Value::Null);
                let mut r = answer(201, &doc);
                r.headers
                    .push(("Location".into(), format!("{base}/acme/order/{id}")));
                r
            }
            ("authz", Some(id)) => match self.authz_doc(st, id) {
                Some(doc) => answer(200, &doc),
                None => problem(404, "malformed", "no such authorization"),
            },
            ("chall", Some(id)) => {
                let Some(a) = st.authz.get(&id).cloned() else {
                    return problem(404, "malformed", "no such challenge");
                };
                if a.verdict.is_none() && !st.faults.pending {
                    let passes = self.challenge_passes(st, &a.identifier, &a.token, &jwk);
                    if let Some(x) = st.authz.get_mut(&id) {
                        x.verdict = Some(passes);
                    }
                }
                let doc = self.authz_doc(st, id).unwrap_or(Value::Null);
                let chall = doc["challenges"]
                    .as_array()
                    .and_then(|c| c.iter().find(|c| c["type"] == "dns-01").cloned())
                    .unwrap_or(Value::Null);
                answer(200, &chall)
            }
            ("finalize", Some(id)) => {
                let Some(o) = st.orders.get(&id).cloned() else {
                    return problem(404, "malformed", "no such order");
                };
                let ready = o
                    .authz
                    .iter()
                    .all(|a| st.authz.get(a).and_then(|a| a.verdict) == Some(true));
                if !ready || o.chain.is_some() {
                    return problem(403, "orderNotReady", "the order is not ready");
                }
                let csr = payload["csr"]
                    .as_str()
                    .and_then(b64url_decode)
                    .ok_or_else(|| problem(400, "badCSR", "no csr"))
                    .and_then(|der| {
                        Csr::from_der(&der)
                            .map(|c| (der, c))
                            .map_err(|e| problem(400, "badCSR", &e))
                    });
                let (der, csr) = match csr {
                    Ok(x) => x,
                    Err(r) => return r,
                };
                let wanted: Vec<String> = o.identifiers.clone();
                if let Err(e) = csr.check(&wanted) {
                    return problem(400, "badCSR", &e);
                }
                match (self.issue)(&der, &wanted) {
                    Ok(chain) => {
                        st.issued = st.issued.saturating_add(1);
                        if let Some(x) = st.orders.get_mut(&id) {
                            x.chain = Some(chain);
                        }
                    }
                    Err(e) => {
                        if let Some(x) = st.orders.get_mut(&id) {
                            x.error = Some(
                                json!({"type": "urn:ietf:params:acme:error:serverInternal", "detail": e}),
                            );
                        }
                    }
                }
                let doc = self.order_doc(st, id).unwrap_or(Value::Null);
                answer(200, &doc)
            }
            ("order", Some(id)) => {
                if let Some(o) = st.orders.get_mut(&id) {
                    if o.chain.is_some() {
                        o.polls = o.polls.saturating_add(1);
                    }
                }
                match self.order_doc(st, id) {
                    Some(doc) => answer(200, &doc),
                    None => problem(404, "malformed", "no such order"),
                }
            }
            ("cert", Some(id)) => match st.orders.get(&id).and_then(|o| o.chain.clone()) {
                Some(chain) => Reply {
                    status: 200,
                    headers: vec![(
                        "Content-Type".into(),
                        "application/pem-certificate-chain".into(),
                    )],
                    body: chain.into_bytes(),
                },
                None => problem(404, "malformed", "no certificate"),
            },
            _ => problem(404, "malformed", "no such resource"),
        }
    }
}

/// In-process requests (tests, the token server's tests): the URL's `base` stripped, the rest
/// handled as the server would.
impl AcmeHttp for MockCa {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let mut headers: Vec<(String, String)> = Vec::new();
        if let Some(t) = req.content_type {
            headers.push(("Content-Type".into(), t.to_string()));
        }
        if let Some(b) = req.bearer {
            headers.push(("Authorization".into(), format!("Bearer {b}")));
        }
        let reply = match req.url.strip_prefix(self.base.as_str()) {
            Some(path) => Ok(self.handle(
                req.method,
                path,
                &headers,
                req.body.as_deref().unwrap_or(b""),
            )),
            None => Err(format!("{}: connection refused (not the mock CA)", req.url)),
        };
        Box::pin(async move { reply })
    }
}
