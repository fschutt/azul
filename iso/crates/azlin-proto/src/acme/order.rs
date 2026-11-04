//! One ACME order as a state machine that never waits inside a step. The token server keeps the
//! state in Turso (`acme_orders.state`) and runs one step per cron tick; `azctl` runs the same
//! steps in a loop and sleeps in between. A step makes a handful of requests at most:
//!
//! - `new`: the directory, a nonce, the account (found or created), the order;
//! - `authorize`: each authorization read, a TXT record per pending one;
//! - `answer` (after the DNS wait): each dns-01 challenge answered;
//! - `validate`: the authorizations polled until valid; the TXT records removed;
//! - `finalize`: the node's CSR sent;
//! - `issue`: the order polled until valid, the chain downloaded;
//! - then `done` (with the chain) or `failed` (with the CA's reason).
//!
//! A CA that does not answer (or answers 5xx) is a transient error: the step returns `Err` and the
//! state stays where it was, so the next tick tries again. A CA that refuses (4xx) fails the order:
//! a new order is a new state. Every TXT record made is removed when the order leaves validation,
//! whichever way it leaves.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    challenge_name, dns_txt_value, jws, key_authorization, problem_text, thumbprint, AcmeHttp, Dns,
    Es256, HttpRequest, Reply, BAD_NONCE, MAX_REPLY_BYTES,
};

/// The most authorizations one order may bring (a node asks for a handful of names).
pub const MAX_AUTHZ: usize = 32;
/// The most notes a state keeps for its caller's log between two reads.
pub const MAX_NOTES: usize = 8;

/// Where an order stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    New,
    Authorize,
    Answer,
    Validate,
    Finalize,
    Issue,
    Done,
    Failed,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::New => "new",
            Phase::Authorize => "authorize",
            Phase::Answer => "answer",
            Phase::Validate => "validate",
            Phase::Finalize => "finalize",
            Phase::Issue => "issue",
            Phase::Done => "done",
            Phase::Failed => "failed",
        }
    }

    /// Done or failed: no step changes it any more.
    pub fn finished(self) -> bool {
        matches!(self, Phase::Done | Phase::Failed)
    }
}

/// One authorization of the order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authz {
    /// Its URL at the CA.
    pub url: String,
    /// The name it is for, as the CA writes it (a wildcard's without `*.`); empty until read.
    #[serde(default)]
    pub identifier: String,
    /// Its dns-01 challenge's URL; empty until read.
    #[serde(default)]
    pub challenge: String,
    /// The TXT record made for it, until it is removed: what a failed order still cleans up.
    #[serde(default)]
    pub record: Option<String>,
    /// The challenge was answered (the CA looks once).
    #[serde(default)]
    pub answered: bool,
    #[serde(default)]
    pub valid: bool,
}

/// An order between two steps: everything the next step needs, as JSON in `acme_orders.state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderState {
    /// The CA's directory URL.
    pub directory: String,
    /// The names ordered, lower case, as the CSR names them.
    pub names: Vec<String>,
    pub phase: Phase,
    /// The directory's `newNonce` and `newOrder`, read in the first step.
    #[serde(default)]
    pub new_nonce: String,
    #[serde(default)]
    pub new_order: String,
    /// The account URL (the JWS `kid` after the first request).
    #[serde(default)]
    pub kid: String,
    #[serde(default)]
    pub order_url: String,
    #[serde(default)]
    pub finalize_url: String,
    #[serde(default)]
    pub authz: Vec<Authz>,
    /// The certificate URL once the order is valid.
    #[serde(default)]
    pub cert_url: String,
    /// Polls in the current phase (validation, issuing): the order fails past `max_polls`.
    #[serde(default)]
    pub polls: u32,
    /// The next step does nothing before this time (the DNS wait, the poll interval).
    #[serde(default)]
    pub next_at: i64,
    /// The chain (PEM, end entity first) once done.
    #[serde(default)]
    pub chain_pem: Option<String>,
    /// Why it failed.
    #[serde(default)]
    pub error: Option<String>,
    /// What the caller should log (a TXT record that could not be removed); it drains them.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// How patient the steps are, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// After the TXT records are in, before the CA is asked to look.
    pub dns_wait: i64,
    /// Between two polls of the authorizations or the order.
    pub poll: i64,
    /// Polls in one phase before the order fails.
    pub max_polls: u32,
}

impl Timing {
    /// The token server's cron: its 5-minute tick is the real wait, and an hour of polls is
    /// plenty for a CA that answers in seconds.
    pub const CRON: Timing = Timing {
        dns_wait: 60,
        poll: 60,
        max_polls: 12,
    };
}

/// What a step runs with.
pub struct Ctx<'a> {
    pub http: &'a dyn AcmeHttp,
    /// The ACME account key.
    pub key: &'a dyn Es256,
    pub dns: &'a dyn Dns,
    /// The CSR the certificate is for (DER): the node's, or the one `azctl` made.
    pub csr_der: &'a [u8],
    pub timing: Timing,
}

/// Why a step stopped: a CA that did not answer (try again later) or one that said no (the
/// order fails).
enum Fault {
    Transient(String),
    Refused(String),
}

impl OrderState {
    pub fn new(directory: &str, names: &[String]) -> OrderState {
        OrderState {
            directory: directory.to_string(),
            names: names.iter().map(|n| n.to_ascii_lowercase()).collect(),
            phase: Phase::New,
            new_nonce: String::new(),
            new_order: String::new(),
            kid: String::new(),
            order_url: String::new(),
            finalize_url: String::new(),
            authz: Vec::new(),
            cert_url: String::new(),
            polls: 0,
            next_at: 0,
            chain_pem: None,
            error: None,
            notes: Vec::new(),
        }
    }

    /// One step (module docs). `Err` is a transient failure: the state is where it was (or a
    /// little further) and the next call tries again. A refusal ends in [`Phase::Failed`] with
    /// `Ok`. Before `next_at`, or once finished, it does nothing.
    pub async fn step(&mut self, cx: &Ctx<'_>, now: i64) -> Result<(), String> {
        if self.phase.finished() || now < self.next_at {
            return Ok(());
        }
        let r = match self.phase {
            Phase::New => self.open(cx).await,
            Phase::Authorize => self.authorize(cx, now).await,
            Phase::Answer => self.answer(cx, now).await,
            Phase::Validate => self.validate(cx, now).await,
            Phase::Finalize => self.finalize(cx, now).await,
            Phase::Issue => self.issue(cx, now).await,
            Phase::Done | Phase::Failed => Ok(()),
        };
        match r {
            Ok(()) => Ok(()),
            Err(Fault::Transient(e)) => Err(e),
            Err(Fault::Refused(e)) => {
                self.fail(cx.dns, e).await;
                Ok(())
            }
        }
    }

    /// Ends the order as failed with `why`, its TXT records removed.
    pub async fn fail(&mut self, dns: &dyn Dns, why: String) {
        self.cleanup(dns).await;
        self.error = Some(why);
        self.phase = Phase::Failed;
    }

    /// Removes every TXT record the order still lists. One that cannot be removed is a note (a
    /// stale TXT record in the challenge zone harms nothing) and is not tried again.
    pub async fn cleanup(&mut self, dns: &dyn Dns) {
        let ids: Vec<String> = self
            .authz
            .iter_mut()
            .filter_map(|a| a.record.take())
            .collect();
        for id in ids {
            if let Err(e) = dns.remove_txt(&id).await {
                self.note(format!("TXT record {id} was not removed: {e}"));
            }
        }
    }

    fn note(&mut self, what: String) {
        if self.notes.len() < MAX_NOTES {
            self.notes.push(what);
        }
    }

    fn session<'a>(&self, cx: &Ctx<'a>) -> Session<'a> {
        Session {
            http: cx.http,
            key: cx.key,
            new_nonce: self.new_nonce.clone(),
            kid: self.kid.clone(),
            nonce: None,
        }
    }

    /// `new`: the directory, the account, the order.
    async fn open(&mut self, cx: &Ctx<'_>) -> Result<(), Fault> {
        let r = send(
            cx.http,
            HttpRequest {
                method: "GET",
                url: &self.directory,
                body: None,
                content_type: None,
                accept: None,
                bearer: None,
                headers: Vec::new(),
                timeout: Some(super::FETCH_LIMIT),
            },
        )
        .await?;
        if r.status != 200 {
            return Err(Fault::Refused(format!(
                "{}: the directory answered {}",
                self.directory, r.status
            )));
        }
        let dir = r.json();
        let url = |name: &str| -> Result<String, Fault> {
            dir[name]
                .as_str()
                .map(String::from)
                .ok_or_else(|| Fault::Refused(format!("the ACME directory has no {name}")))
        };
        self.new_nonce = url("newNonce")?;
        self.new_order = url("newOrder")?;
        let new_account = url("newAccount")?;
        let mut s = self.session(cx);
        let terms = json!({ "termsOfServiceAgreed": true });
        let r = s.post(&new_account, Some(&terms), true, None).await?;
        let kid = r
            .header("location")
            .ok_or_else(|| Fault::Refused(format!("{new_account}: no account URL (Location)")))?
            .to_string();
        s.kid = kid.clone();
        self.kid = kid;
        let ids: Vec<Value> = self
            .names
            .iter()
            .map(|n| json!({ "type": "dns", "value": n }))
            .collect();
        let new_order = self.new_order.clone();
        let r = s
            .post(
                &new_order,
                Some(&json!({ "identifiers": ids })),
                false,
                None,
            )
            .await?;
        self.order_url = r
            .header("location")
            .ok_or_else(|| Fault::Refused(format!("{new_order}: no order URL (Location)")))?
            .to_string();
        let doc = r.json();
        self.finalize_url = doc["finalize"]
            .as_str()
            .ok_or_else(|| Fault::Refused(format!("{}: no finalize URL", self.order_url)))?
            .to_string();
        let authz: Vec<String> = doc["authorizations"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|u| u.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if authz.is_empty() || authz.len() > MAX_AUTHZ {
            return Err(Fault::Refused(format!(
                "{}: {} authorizations",
                self.order_url,
                authz.len()
            )));
        }
        self.authz = authz
            .into_iter()
            .map(|url| Authz {
                url,
                ..Authz::default()
            })
            .collect();
        self.polls = 0;
        // an order whose names were validated within the last weeks needs no challenge
        self.phase = match doc["status"].as_str() {
            Some("ready") => {
                for a in &mut self.authz {
                    a.valid = true;
                }
                Phase::Finalize
            }
            Some("valid") => Phase::Issue,
            _ => Phase::Authorize,
        };
        Ok(())
    }

    /// `authorize`: a TXT record for each pending authorization.
    async fn authorize(&mut self, cx: &Ctx<'_>, now: i64) -> Result<(), Fault> {
        let mut s = self.session(cx);
        let thumb = thumbprint(&cx.key.jwk());
        for i in 0..self.authz.len() {
            let Some(a) = self.authz.get(i).cloned() else {
                continue;
            };
            if a.valid || a.record.is_some() {
                continue;
            }
            let doc = s.post(&a.url, None, false, None).await?.json();
            let identifier = doc["identifier"]["value"]
                .as_str()
                .unwrap_or("")
                .to_ascii_lowercase();
            match doc["status"].as_str() {
                Some("valid") => {
                    if let Some(x) = self.authz.get_mut(i) {
                        x.valid = true;
                        x.identifier = identifier;
                    }
                    continue;
                }
                Some("pending") => {}
                other => {
                    return Err(Fault::Refused(format!(
                        "{identifier}: authorization {}",
                        other.unwrap_or("without a status")
                    )))
                }
            }
            let challenge = dns01(&doc).ok_or_else(|| {
                Fault::Refused(format!("{identifier}: the CA offers no dns-01 challenge"))
            })?;
            let token = challenge["token"].as_str().unwrap_or("");
            let answer = challenge["url"].as_str().unwrap_or("").to_string();
            if identifier.is_empty() || token.is_empty() || answer.is_empty() {
                return Err(Fault::Refused(format!(
                    "{}: an authorization without its name, token or challenge URL",
                    a.url
                )));
            }
            let value = dns_txt_value(&key_authorization(token, &thumb));
            let record = cx
                .dns
                .add_txt(&challenge_name(&identifier), &value)
                .await
                .map_err(|e| Fault::Transient(format!("the TXT record for {identifier}: {e}")))?;
            if let Some(x) = self.authz.get_mut(i) {
                x.identifier = identifier;
                x.challenge = answer;
                x.record = Some(record);
            }
        }
        self.polls = 0;
        if self.authz.iter().all(|a| a.valid) {
            self.phase = Phase::Finalize;
        } else {
            self.phase = Phase::Answer;
            self.next_at = now.saturating_add(cx.timing.dns_wait);
        }
        Ok(())
    }

    /// `answer`: the CA is asked to look at the TXT records.
    async fn answer(&mut self, cx: &Ctx<'_>, now: i64) -> Result<(), Fault> {
        let mut s = self.session(cx);
        for i in 0..self.authz.len() {
            let Some(a) = self.authz.get(i).cloned() else {
                continue;
            };
            if a.valid || a.answered || a.challenge.is_empty() {
                continue;
            }
            s.post(&a.challenge, Some(&json!({})), false, None).await?;
            if let Some(x) = self.authz.get_mut(i) {
                x.answered = true;
            }
        }
        self.phase = Phase::Validate;
        self.polls = 0;
        self.next_at = now.saturating_add(cx.timing.poll);
        Ok(())
    }

    /// `validate`: each authorization until it is valid; then the records go.
    async fn validate(&mut self, cx: &Ctx<'_>, now: i64) -> Result<(), Fault> {
        let mut s = self.session(cx);
        let mut pending = 0u32;
        for i in 0..self.authz.len() {
            let Some(a) = self.authz.get(i).cloned() else {
                continue;
            };
            if a.valid {
                continue;
            }
            let doc = s.post(&a.url, None, false, None).await?.json();
            match doc["status"].as_str() {
                Some("valid") => {
                    if let Some(x) = self.authz.get_mut(i) {
                        x.valid = true;
                    }
                }
                Some("pending") | Some("processing") => pending = pending.saturating_add(1),
                other => {
                    let why = dns01(&doc)
                        .map(|c| problem_text(&c["error"]))
                        .unwrap_or_default();
                    return Err(Fault::Refused(format!(
                        "{}: authorization {}: {why}",
                        a.identifier,
                        other.unwrap_or("without a status")
                    )));
                }
            }
        }
        if pending == 0 {
            self.cleanup(cx.dns).await;
            self.phase = Phase::Finalize;
            self.polls = 0;
            return Ok(());
        }
        self.polls = self.polls.saturating_add(1);
        if self.polls >= cx.timing.max_polls {
            return Err(Fault::Refused(format!(
                "{pending} authorization(s) still pending after {} polls",
                self.polls
            )));
        }
        self.next_at = now.saturating_add(cx.timing.poll);
        Ok(())
    }

    /// `finalize`: the CSR.
    async fn finalize(&mut self, cx: &Ctx<'_>, now: i64) -> Result<(), Fault> {
        let mut s = self.session(cx);
        let csr = json!({ "csr": crate::b64url(cx.csr_der) });
        let url = self.finalize_url.clone();
        let doc = s.post(&url, Some(&csr), false, None).await?.json();
        self.polls = 0;
        self.phase = Phase::Issue;
        match doc["status"].as_str() {
            Some("valid") => {
                if let Some(c) = doc["certificate"].as_str() {
                    self.cert_url = c.to_string();
                }
            }
            Some("invalid") => {
                return Err(Fault::Refused(format!(
                    "{}: the order is invalid: {}",
                    self.order_url,
                    problem_text(&doc["error"])
                )))
            }
            _ => self.next_at = now.saturating_add(cx.timing.poll),
        }
        Ok(())
    }

    /// `issue`: the order until it is valid, then the chain.
    async fn issue(&mut self, cx: &Ctx<'_>, now: i64) -> Result<(), Fault> {
        let mut s = self.session(cx);
        if self.cert_url.is_empty() {
            let order = self.order_url.clone();
            let doc = s.post(&order, None, false, None).await?.json();
            match doc["status"].as_str() {
                Some("valid") => {
                    self.cert_url = doc["certificate"]
                        .as_str()
                        .ok_or_else(|| {
                            Fault::Refused(format!("{order}: valid without a certificate URL"))
                        })?
                        .to_string();
                }
                Some("processing") | Some("ready") | Some("pending") => {
                    self.polls = self.polls.saturating_add(1);
                    if self.polls >= cx.timing.max_polls {
                        return Err(Fault::Refused(format!(
                            "{order}: not issued after {} polls",
                            self.polls
                        )));
                    }
                    self.next_at = now.saturating_add(cx.timing.poll);
                    return Ok(());
                }
                other => {
                    return Err(Fault::Refused(format!(
                        "{order}: order {}: {}",
                        other.unwrap_or("without a status"),
                        problem_text(&doc["error"])
                    )))
                }
            }
        }
        let cert = self.cert_url.clone();
        let pem = Some("application/pem-certificate-chain");
        let r = s.post(&cert, None, false, pem).await?;
        let chain = String::from_utf8(r.body)
            .map_err(|_| Fault::Refused(format!("{cert}: the chain is not text")))?;
        if !chain.contains("-----BEGIN CERTIFICATE-----") {
            return Err(Fault::Refused(format!(
                "{cert}: the CA's answer holds no certificate"
            )));
        }
        self.chain_pem = Some(chain);
        self.phase = Phase::Done;
        Ok(())
    }
}

/// The dns-01 challenge of an authorization.
fn dns01(authz: &Value) -> Option<&Value> {
    authz["challenges"]
        .as_array()?
        .iter()
        .find(|c| c["type"] == "dns-01")
}

/// A request whose answer must come: no answer, a body over [`MAX_REPLY_BYTES`] or a 5xx is
/// transient.
async fn send(http: &dyn AcmeHttp, req: HttpRequest<'_>) -> Result<Reply, Fault> {
    let url = req.url.to_string();
    let r = http
        .send(req)
        .await
        .map_err(|e| Fault::Transient(format!("{url}: {e}")))?;
    if r.body.len() > MAX_REPLY_BYTES.to_usize() {
        return Err(Fault::Transient(format!(
            "{url}: an answer longer than {MAX_REPLY_BYTES} bytes",
            MAX_REPLY_BYTES = MAX_REPLY_BYTES.get()
        )));
    }
    if r.status >= 500 || r.status == 429 {
        return Err(Fault::Transient(format!("{url}: {}", r.status)));
    }
    Ok(r)
}

/// The account's requests within one step: the next nonce and the account URL.
struct Session<'a> {
    http: &'a dyn AcmeHttp,
    key: &'a dyn Es256,
    new_nonce: String,
    kid: String,
    nonce: Option<String>,
}

/// The URL of the account `key` holds at the CA of `directory`, made when there is none: what a
/// CAA record's `accounturi` names (RFC 8657).
pub async fn account_url(
    http: &dyn AcmeHttp,
    key: &dyn Es256,
    directory: &str,
) -> Result<String, String> {
    let fault = |f: Fault| match f {
        Fault::Transient(e) | Fault::Refused(e) => e,
    };
    let r = send(
        http,
        HttpRequest {
            method: "GET",
            url: directory,
            body: None,
            content_type: None,
            accept: None,
            bearer: None,
            headers: Vec::new(),
            timeout: Some(super::FETCH_LIMIT),
        },
    )
    .await
    .map_err(fault)?;
    if r.status != 200 {
        return Err(format!("{directory}: the directory answered {}", r.status));
    }
    let dir = r.json();
    let url = |name: &str| {
        dir[name]
            .as_str()
            .map(String::from)
            .ok_or_else(|| format!("the ACME directory has no {name}"))
    };
    let mut s = Session {
        http,
        key,
        new_nonce: url("newNonce")?,
        kid: String::new(),
        nonce: None,
    };
    let new_account = url("newAccount")?;
    let terms = json!({ "termsOfServiceAgreed": true });
    let r = s
        .post(&new_account, Some(&terms), true, None)
        .await
        .map_err(fault)?;
    r.header("location")
        .map(String::from)
        .ok_or_else(|| format!("{new_account}: no account URL (Location)"))
}

impl Session<'_> {
    /// The nonce of the last answer, else a fresh one from `newNonce`.
    async fn nonce(&mut self) -> Result<String, Fault> {
        if let Some(n) = self.nonce.take() {
            return Ok(n);
        }
        let url = self.new_nonce.clone();
        let r = send(
            self.http,
            HttpRequest {
                method: "HEAD",
                url: &url,
                body: None,
                content_type: None,
                accept: None,
                bearer: None,
                headers: Vec::new(),
                timeout: Some(super::FETCH_LIMIT),
            },
        )
        .await?;
        r.header("replay-nonce")
            .map(String::from)
            .ok_or_else(|| Fault::Transient(format!("{url}: no Replay-Nonce")))
    }

    /// A signed POST (`payload` none: POST-as-GET), with `jwk` (the account request) or `kid`. A
    /// stale nonce is retried once with the one its answer brought.
    async fn post(
        &mut self,
        url: &str,
        payload: Option<&Value>,
        with_jwk: bool,
        accept: Option<&str>,
    ) -> Result<Reply, Fault> {
        let body = match payload {
            Some(v) => serde_json::to_vec(v).map_err(|e| Fault::Refused(e.to_string()))?,
            None => Vec::new(),
        };
        for attempt in 0..2 {
            let nonce = self.nonce().await?;
            let mut protected = json!({ "alg": "ES256", "nonce": nonce, "url": url });
            if with_jwk {
                protected["jwk"] = self.key.jwk();
            } else if self.kid.is_empty() {
                return Err(Fault::Refused("no ACME account yet".into()));
            } else {
                protected["kid"] = json!(self.kid);
            }
            let signed = jws(self.key, &protected, &body)
                .await
                .map_err(|e| Fault::Transient(format!("the account key: {e}")))?;
            let signed = serde_json::to_vec(&signed).map_err(|e| Fault::Refused(e.to_string()))?;
            let r = self
                .http
                .send(HttpRequest {
                    method: "POST",
                    url,
                    body: Some(signed),
                    content_type: Some("application/jose+json"),
                    accept,
                    bearer: None,
                    headers: Vec::new(),
                    timeout: Some(super::FETCH_LIMIT),
                })
                .await
                .map_err(|e| Fault::Transient(format!("{url}: {e}")))?;
            self.nonce = r.header("replay-nonce").map(String::from);
            if r.body.len() > MAX_REPLY_BYTES.to_usize() {
                return Err(Fault::Transient(format!(
                    "{url}: an answer longer than {MAX_REPLY_BYTES} bytes",
                    MAX_REPLY_BYTES = MAX_REPLY_BYTES.get()
                )));
            }
            if r.status < 300 {
                return Ok(r);
            }
            let problem = r.json();
            if attempt == 0 && problem["type"] == BAD_NONCE {
                continue;
            }
            let text = format!("{url}: {} {}", r.status, problem_text(&problem));
            return Err(if r.status >= 500 || r.status == 429 {
                Fault::Transient(text)
            } else {
                Fault::Refused(text)
            });
        }
        Err(Fault::Transient(format!(
            "{url}: the CA refused two nonces in a row"
        )))
    }
}
