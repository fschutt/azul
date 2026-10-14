//! ACME (RFC 8555) for the block certificate (D13, §7.1): one wildcard certificate per environment
//! (`*.s3-trial.azlin.io` and `s3-trial.azlin.io`), validated with DNS-01 at Cloudflare and issued by
//! Let's Encrypt; the failover domain's (D36) the same way with DNS-01 at Hetzner DNS
//! ([`HetznerDns`], either of Hetzner's DNS APIs, `hetzner.dns_api`). `azctl cert issue` seals it into `tls_certs` for every block (the
//! failover domain's into `tls_domain_certs`); the nodes swap it in at their next poll.
//!
//! Hand-rolled on what the workspace already has, no ACME crate: the account key is ECDSA P-256
//! (aws-lc-rs, ES256 JWS with the raw `r || s` signature, RFC 7518 §3.4), the certificate key and
//! the CSR come from rcgen, the transport is [`Http`] (reqwest live, a fake CA in the tests).
//!
//! The order (RFC 8555 §7): the directory, a nonce, the account (`jwk`, then `kid`), the order with
//! both identifiers, per authorization a TXT record `_acme-challenge.<domain>` with
//! `base64url(SHA-256(token "." thumbprint))` - the wildcard's and the apex's at the same name, so both
//! records exist at once - then the challenges, polling, the CSR, polling, the chain. The TXT records
//! are removed whatever happens.

use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair as _, ECDSA_P256_SHA256_FIXED_SIGNING};
use azlin_proto::{b64url, sha256};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use serde_json::{json, Value};

use super::providers::{Api, Provider};

/// Let's Encrypt's production directory.
pub const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// Let's Encrypt's staging directory (its root is not public: nodes need `[tls] extra_roots`).
pub const LETS_ENCRYPT_STAGING: &str = "https://acme-staging-v02.api.letsencrypt.org/directory";

/// The problem type of a stale nonce (RFC 8555 §6.5): retried once with the answer's nonce.
const BAD_NONCE: &str = "urn:ietf:params:acme:error:badNonce";

/// One HTTP answer of the CA.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// How `azctl` talks to the CA: `GET` (the directory), `HEAD` (a nonce), `POST` (a JWS, content
/// type `application/jose+json`; `accept` for the certificate chain).
#[async_trait::async_trait]
pub trait Http: Send + Sync {
    async fn send(
        &self,
        method: &str,
        url: &str,
        body: Option<Vec<u8>>,
        accept: Option<&str>,
    ) -> anyhow::Result<Reply>;
}

/// The CA over reqwest.
pub struct LiveHttp(pub reqwest::Client);

#[async_trait::async_trait]
impl Http for LiveHttp {
    async fn send(
        &self,
        method: &str,
        url: &str,
        body: Option<Vec<u8>>,
        accept: Option<&str>,
    ) -> anyhow::Result<Reply> {
        let m = reqwest::Method::from_bytes(method.as_bytes())?;
        let mut req = self.0.request(m, url).header("user-agent", "azctl-acme");
        if let Some(b) = body {
            req = req.header("content-type", "application/jose+json").body(b);
        }
        if let Some(a) = accept {
            req = req.header("accept", a);
        }
        let r = req.send().await?;
        let status = r.status().as_u16();
        let headers = r
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.to_string(), v.to_string())))
            .collect();
        let body = r.bytes().await?.to_vec();
        Ok(Reply {
            status,
            headers,
            body,
        })
    }
}

/// Where the DNS-01 TXT records go.
#[async_trait::async_trait]
pub trait Dns: Send + Sync {
    /// Adds a TXT record `name` = `value` (next to any other at the same name): its id.
    async fn add_txt(&self, name: &str, value: &str) -> anyhow::Result<String>;
    async fn remove_txt(&self, id: &str) -> anyhow::Result<()>;
}

/// TXT records at Cloudflare (`/zones/{zone}/dns_records`, the token needs DNS write on the zone).
pub struct CloudflareDns<'a> {
    pub api: &'a Api,
    pub zone: String,
}

#[async_trait::async_trait]
impl Dns for CloudflareDns<'_> {
    async fn add_txt(&self, name: &str, value: &str) -> anyhow::Result<String> {
        // quoted: Cloudflare wants TXT content as RFC 1035 character strings
        let body = json!({
            "type": "TXT",
            "name": name,
            "content": format!("\"{value}\""),
            "ttl": 60,
            "comment": "azctl cert issue: ACME DNS-01, removed after the validation",
        });
        let path = format!("/zones/{}/dns_records", self.zone);
        let r = self
            .api
            .call(Provider::Cloudflare, "POST", &path, Some(body))
            .await?;
        r["result"]["id"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("Cloudflare: no record id in {r}"))
    }

    async fn remove_txt(&self, id: &str) -> anyhow::Result<()> {
        let path = format!("/zones/{}/dns_records/{id}", self.zone);
        self.api
            .call(Provider::Cloudflare, "DELETE", &path, None)
            .await?;
        Ok(())
    }
}

/// The record name of `fqdn` relative to `zone` (`_acme-challenge.example.com` in `example.com` is
/// `_acme-challenge`, the apex `@`); none when `fqdn` is not in `zone`.
pub fn relative_name(fqdn: &str, zone: &str) -> Option<String> {
    let fqdn = fqdn.trim_end_matches('.').to_ascii_lowercase();
    let zone = zone.trim_end_matches('.').to_ascii_lowercase();
    if zone.is_empty() {
        return None;
    }
    if fqdn == zone {
        return Some("@".into());
    }
    let label = fqdn.strip_suffix(&format!(".{zone}"))?;
    (!label.is_empty()).then(|| label.to_string())
}

/// A TXT record at Hetzner DNS (`POST /records`): the name relative to the zone, the value as it
/// is (Hetzner quotes TXT values itself), a minute's TTL.
pub fn hetzner_txt_record(zone_id: &str, name: &str, value: &str) -> Value {
    json!({"zone_id": zone_id, "type": "TXT", "name": name, "value": value, "ttl": 60})
}

/// TXT records at Hetzner DNS: DNS-01 for the failover domain's certificate, whose zone
/// lives there, through the API `hetzner.dns_api` names (the DNS Console's `/records` or the Cloud
/// API's RRSets, [`super::hetzner_dns`]; the `hetzner.dns_token` needs the zone).
pub struct HetznerDns<'a> {
    pub api: &'a Api,
    pub zone_id: String,
    /// The zone's domain: record names are relative to it.
    pub zone_name: String,
}

#[async_trait::async_trait]
impl Dns for HetznerDns<'_> {
    async fn add_txt(&self, name: &str, value: &str) -> anyhow::Result<String> {
        let relative = relative_name(name, &self.zone_name)
            .ok_or_else(|| anyhow::anyhow!("{name} is not in the zone {}", self.zone_name))?;
        super::hetzner_dns::zone(self.api, &self.zone_id)
            .add_txt(&relative, value, 60)
            .await
    }

    async fn remove_txt(&self, id: &str) -> anyhow::Result<()> {
        super::hetzner_dns::zone(self.api, &self.zone_id)
            .remove_txt(id)
            .await
    }
}

/// The ACME account key: ECDSA P-256, kept in the keychain as `<env>/acme-account` (PKCS#8,
/// base64).
pub struct AccountKey {
    pkcs8: Vec<u8>,
    /// Parsed once, when the key is made or read: signing never parses again.
    pair: EcdsaKeyPair,
    jwk: Value,
}

impl AccountKey {
    pub fn generate() -> anyhow::Result<AccountKey> {
        let doc =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .map_err(|_| anyhow::anyhow!("ACME account key: generation failed"))?;
        AccountKey::from_pkcs8(doc.as_ref())
    }

    pub fn from_pkcs8(pkcs8: &[u8]) -> anyhow::Result<AccountKey> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8)
            .map_err(|e| anyhow::anyhow!("ACME account key: {e}"))?;
        let jwk = jwk_of_point(pair.public_key().as_ref())
            .ok_or_else(|| anyhow::anyhow!("ACME account key: not a P-256 point"))?;
        Ok(AccountKey {
            pkcs8: pkcs8.to_vec(),
            pair,
            jwk,
        })
    }

    pub fn pkcs8(&self) -> &[u8] {
        &self.pkcs8
    }

    /// The public key as a JWK (`crv`, `kty`, `x`, `y`).
    pub fn jwk(&self) -> Value {
        self.jwk.clone()
    }

    /// The RFC 7638 thumbprint of [`AccountKey::jwk`].
    pub fn thumbprint(&self) -> String {
        thumbprint(&self.jwk())
    }

    /// A flattened JWS (RFC 8555 §6.2): `protected` (alg ES256, nonce, url, and `jwk` or `kid`) and
    /// `payload` (empty: POST-as-GET), signed with the account key.
    pub fn sign(&self, protected: &Value, payload: &[u8]) -> anyhow::Result<Value> {
        let header = b64url(&serde_json::to_vec(protected)?);
        let body = b64url(payload);
        let input = format!("{header}.{body}");
        let sig = self
            .pair
            .sign(&SystemRandom::new(), input.as_bytes())
            .map_err(|_| anyhow::anyhow!("ACME: the ECDSA P-256 signature failed"))?;
        Ok(json!({ "protected": header, "payload": body, "signature": b64url(sig.as_ref()) }))
    }
}

/// The JWK of an uncompressed P-256 point (`0x04 || x || y`).
pub fn jwk_of_point(point: &[u8]) -> Option<Value> {
    if point.len() != 65 || point[0] != 4 {
        return None;
    }
    Some(json!({
        "crv": "P-256",
        "kty": "EC",
        "x": b64url(&point[1..33]),
        "y": b64url(&point[33..65]),
    }))
}

/// RFC 7638: base64url(SHA-256) of the JWK's required members in lexical order, no whitespace.
pub fn thumbprint(jwk: &Value) -> String {
    let member = |k: &str| jwk[k].as_str().unwrap_or("").to_string();
    let canonical = format!(
        r#"{{"crv":"{}","kty":"{}","x":"{}","y":"{}"}}"#,
        member("crv"),
        member("kty"),
        member("x"),
        member("y")
    );
    b64url(&sha256(canonical.as_bytes()))
}

/// `token "." thumbprint` (RFC 8555 §8.1).
pub fn key_authorization(token: &str, thumbprint: &str) -> String {
    format!("{token}.{thumbprint}")
}

/// The DNS-01 TXT value: base64url(SHA-256(key authorization)) (RFC 8555 §8.4).
pub fn dns_txt_value(key_authorization: &str) -> String {
    b64url(&sha256(key_authorization.as_bytes()))
}

/// The TXT record's name for an identifier: `_acme-challenge.<domain>`, the wildcard's without `*.`.
pub fn challenge_name(identifier: &str) -> String {
    format!("_acme-challenge.{}", identifier.trim_start_matches("*."))
}

/// Whether a certificate valid from `not_before` to `not_after` is due for renewal at `now`: after
/// two thirds of its life (§4.9 "renewed centrally at 2/3 of its life").
pub fn renewal_due(not_before: i64, not_after: i64, now: i64) -> bool {
    now >= not_before + (not_after - not_before) * 2 / 3
}

/// How patient [`issue`] is.
#[derive(Debug, Clone)]
pub struct IssueOpts {
    /// How long to wait after the TXT records are in, before the CA looks.
    pub dns_wait: Duration,
    /// Between two polls of an authorization or the order.
    pub poll: Duration,
    /// Polls before giving up.
    pub max_polls: u32,
}

impl Default for IssueOpts {
    fn default() -> Self {
        IssueOpts {
            dns_wait: Duration::from_secs(20),
            poll: Duration::from_secs(3),
            max_polls: 40,
        }
    }
}

/// An issued certificate: the chain (PEM, end entity first), its fresh key (PEM, PKCS#8), the end
/// entity's validity.
#[derive(Debug, Clone)]
pub struct Issued {
    pub chain_pem: String,
    pub key_pem: String,
    pub not_before: i64,
    pub not_after: i64,
}

/// A problem document (RFC 7807) as one line.
fn problem_text(p: &Value) -> String {
    let detail = p["detail"].as_str().unwrap_or("");
    match p["type"].as_str() {
        Some(t) => format!("{detail} ({t})"),
        None if detail.is_empty() => p.to_string(),
        None => detail.to_string(),
    }
}

/// The account's session with the CA: the directory, the next nonce, the account URL (`kid`).
struct Session<'a> {
    http: &'a dyn Http,
    key: &'a AccountKey,
    dir: Value,
    nonce: Option<String>,
    kid: Option<String>,
}

/// An order: its URL and its last document.
struct Order {
    url: String,
    doc: Value,
}

impl<'a> Session<'a> {
    /// The directory, then the account (created, or found for this key).
    async fn open(
        http: &'a dyn Http,
        key: &'a AccountKey,
        directory: &str,
    ) -> anyhow::Result<Session<'a>> {
        let r = http.send("GET", directory, None, None).await?;
        anyhow::ensure!(r.status == 200, "{directory}: {}", r.status);
        let mut s = Session {
            http,
            key,
            dir: r.json(),
            nonce: None,
            kid: None,
        };
        let url = s.url("newAccount")?;
        let terms = json!({ "termsOfServiceAgreed": true });
        let r = s.post(&url, Some(terms), true, None).await?;
        let kid = r
            .header("location")
            .ok_or_else(|| anyhow::anyhow!("{url}: no account URL (Location)"))?;
        s.kid = Some(kid.to_string());
        Ok(s)
    }

    fn url(&self, name: &str) -> anyhow::Result<String> {
        self.dir[name]
            .as_str()
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("the ACME directory has no {name}"))
    }

    /// The nonce of the last answer, else a fresh one from `newNonce`.
    async fn nonce(&mut self) -> anyhow::Result<String> {
        if let Some(n) = self.nonce.take() {
            return Ok(n);
        }
        let url = self.url("newNonce")?;
        let r = self.http.send("HEAD", &url, None, None).await?;
        r.header("replay-nonce")
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("{url}: no Replay-Nonce"))
    }

    /// A signed POST (`payload` none: POST-as-GET), with `jwk` (the account request) or `kid`; a
    /// stale nonce is retried once.
    async fn post(
        &mut self,
        url: &str,
        payload: Option<Value>,
        with_jwk: bool,
        accept: Option<&str>,
    ) -> anyhow::Result<Reply> {
        let body = match &payload {
            Some(v) => serde_json::to_vec(v)?,
            None => Vec::new(),
        };
        for attempt in 0..2 {
            let nonce = self.nonce().await?;
            let mut protected = json!({ "alg": "ES256", "nonce": nonce, "url": url });
            if with_jwk {
                protected["jwk"] = self.key.jwk();
            } else {
                let kid = self
                    .kid
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("no account"))?;
                protected["kid"] = json!(kid);
            }
            let jws = serde_json::to_vec(&self.key.sign(&protected, &body)?)?;
            let r = self.http.send("POST", url, Some(jws), accept).await?;
            self.nonce = r.header("replay-nonce").map(String::from);
            if r.status < 300 {
                return Ok(r);
            }
            let problem = r.json();
            if attempt == 0 && problem["type"] == BAD_NONCE {
                continue;
            }
            anyhow::bail!("{url}: {} {}", r.status, problem_text(&problem));
        }
        anyhow::bail!("{url}: the CA refused two nonces in a row")
    }

    async fn new_order(&mut self, names: &[String]) -> anyhow::Result<Order> {
        let ids: Vec<Value> = names
            .iter()
            .map(|n| json!({ "type": "dns", "value": n }))
            .collect();
        let url = self.url("newOrder")?;
        let r = self
            .post(&url, Some(json!({ "identifiers": ids })), false, None)
            .await?;
        let order = r
            .header("location")
            .ok_or_else(|| anyhow::anyhow!("{url}: no order URL (Location)"))?;
        Ok(Order {
            url: order.to_string(),
            doc: r.json(),
        })
    }

    /// Every pending authorization: its TXT record (ids into `records`), the challenge answered,
    /// polled until valid.
    async fn validate(
        &mut self,
        order: &Order,
        dns: &dyn Dns,
        opts: &IssueOpts,
        records: &mut Vec<String>,
    ) -> anyhow::Result<()> {
        let thumb = self.key.thumbprint();
        let authzs: Vec<String> = order.doc["authorizations"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|u| u.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        anyhow::ensure!(!authzs.is_empty(), "{}: no authorizations", order.url);
        let mut pending: Vec<(String, String, String)> = Vec::new();
        for url in authzs {
            let authz = self.post(&url, None, false, None).await?.json();
            let identifier = authz["identifier"]["value"]
                .as_str()
                .unwrap_or("")
                .to_string();
            if authz["status"] == "valid" {
                continue;
            }
            let challenge = dns01(&authz).ok_or_else(|| {
                anyhow::anyhow!("{identifier}: the CA offers no dns-01 challenge")
            })?;
            let token = challenge["token"].as_str().unwrap_or("");
            let value = dns_txt_value(&key_authorization(token, &thumb));
            records.push(dns.add_txt(&challenge_name(&identifier), &value).await?);
            let answer = challenge["url"].as_str().unwrap_or("").to_string();
            pending.push((url, answer, identifier));
        }
        if pending.is_empty() {
            return Ok(());
        }
        tokio::time::sleep(opts.dns_wait).await;
        for (_, answer, _) in &pending {
            self.post(answer, Some(json!({})), false, None).await?;
        }
        for (url, _, identifier) in &pending {
            let mut polls = 0;
            loop {
                let authz = self.post(url, None, false, None).await?.json();
                match authz["status"].as_str() {
                    Some("valid") => break,
                    Some("pending") | Some("processing") if polls < opts.max_polls => {
                        polls += 1;
                        tokio::time::sleep(opts.poll).await;
                    }
                    status => {
                        let why = dns01(&authz)
                            .map(|c| problem_text(&c["error"]))
                            .unwrap_or_default();
                        anyhow::bail!("{identifier}: authorization {status:?}: {why}");
                    }
                }
            }
        }
        Ok(())
    }

    /// The CSR, the order polled until valid, the chain.
    async fn finalize(
        &mut self,
        order: &Order,
        csr_der: &[u8],
        opts: &IssueOpts,
    ) -> anyhow::Result<String> {
        let url = order.doc["finalize"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("{}: no finalize URL", order.url))?
            .to_string();
        let csr = json!({ "csr": b64url(csr_der) });
        let mut doc = self.post(&url, Some(csr), false, None).await?.json();
        let mut polls = 0;
        while doc["status"] != "valid" {
            match doc["status"].as_str() {
                Some("processing") | Some("ready") | Some("pending") if polls < opts.max_polls => {
                    polls += 1;
                    tokio::time::sleep(opts.poll).await;
                    doc = self.post(&order.url, None, false, None).await?.json();
                }
                status => anyhow::bail!(
                    "{}: order {status:?}: {}",
                    order.url,
                    problem_text(&doc["error"])
                ),
            }
        }
        let cert = doc["certificate"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("{}: valid without a certificate URL", order.url))?
            .to_string();
        let pem = Some("application/pem-certificate-chain");
        let r = self.post(&cert, None, false, pem).await?;
        Ok(String::from_utf8(r.body)?)
    }
}

/// The dns-01 challenge of an authorization.
fn dns01(authz: &Value) -> Option<&Value> {
    authz["challenges"]
        .as_array()?
        .iter()
        .find(|c| c["type"] == "dns-01")
}

/// Orders a certificate for `names` from the CA at `directory` with DNS-01 (module docs).
pub async fn issue(
    http: &dyn Http,
    dns: &dyn Dns,
    account: &AccountKey,
    directory: &str,
    names: &[String],
    opts: &IssueOpts,
) -> anyhow::Result<Issued> {
    let mut ca = Session::open(http, account, directory).await?;
    let order = ca.new_order(names).await?;
    let mut records = Vec::new();
    let validated = ca.validate(&order, dns, opts, &mut records).await;
    for id in &records {
        if let Err(e) = dns.remove_txt(id).await {
            say!("TXT record {id} was not removed: {e:#}");
        }
    }
    validated?;
    // the certificate's own key, never the account's; no CN (Let's Encrypt wants only SANs)
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let mut params = rcgen::CertificateParams::new(names.to_vec())?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    let csr = params.serialize_request(&key)?;
    let chain_pem = ca.finalize(&order, csr.der(), opts).await?;
    let first = CertificateDer::pem_slice_iter(chain_pem.as_bytes())
        .next()
        .and_then(|c| c.ok())
        .ok_or_else(|| anyhow::anyhow!("the CA's answer holds no certificate"))?;
    let (not_before, not_after) = azinit::s3d::tls::validity(&first)
        .ok_or_else(|| anyhow::anyhow!("the certificate has no validity"))?;
    Ok(Issued {
        chain_pem,
        key_pem: key.serialize_pem(),
        not_before,
        not_after,
    })
}

#[cfg(test)]
mod tests {
    //! A fake CA that speaks RFC 8555 like Let's Encrypt does (its documents from
    //! `iso/fixtures/acme/`) and checks every JWS: the signature under the account's key, the
    //! nonce it handed out last, the URL the request went to, `jwk` only for the account.

    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
    use serde_json::json;

    use super::*;

    const DIR: &str = LETS_ENCRYPT_STAGING;
    const BASE: &str = "https://acme-staging-v02.api.letsencrypt.org";

    fn fixture(name: &str) -> Value {
        let p = super::super::build::iso_dir()
            .unwrap()
            .join("fixtures")
            .join("acme")
            .join(name);
        serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap()
    }

    /// A TXT record of the fake DNS.
    #[derive(Debug, Clone)]
    struct Txt {
        name: String,
        value: String,
        removed: bool,
    }

    #[derive(Default)]
    struct FakeDns {
        records: Mutex<Vec<Txt>>,
        /// The most records alive at the same time.
        most_alive: Mutex<usize>,
        /// Store this value instead of the one asked for (a broken DNS).
        corrupt: bool,
    }

    #[async_trait::async_trait]
    impl Dns for FakeDns {
        async fn add_txt(&self, name: &str, value: &str) -> anyhow::Result<String> {
            let mut r = self.records.lock().unwrap();
            let value = if self.corrupt { "wrong" } else { value };
            r.push(Txt {
                name: name.to_string(),
                value: value.to_string(),
                removed: false,
            });
            let alive = r.iter().filter(|t| !t.removed).count();
            let mut most = self.most_alive.lock().unwrap();
            *most = (*most).max(alive);
            Ok(format!("rec-{}", r.len()))
        }

        async fn remove_txt(&self, id: &str) -> anyhow::Result<()> {
            let i: usize = id.trim_start_matches("rec-").parse()?;
            self.records.lock().unwrap()[i - 1].removed = true;
            Ok(())
        }
    }

    impl FakeDns {
        fn alive(&self, name: &str) -> Vec<String> {
            let r = self.records.lock().unwrap();
            r.iter()
                .filter(|t| !t.removed && t.name == name)
                .map(|t| t.value.clone())
                .collect()
        }
    }

    /// The fake CA's state.
    #[derive(Default)]
    struct State {
        nonce: u64,
        account_jwk: Option<Value>,
        identifiers: Vec<String>,
        /// authorization number -> (identifier without `*.`, wildcard, token, answered)
        authz: BTreeMap<usize, (String, bool, String, bool)>,
        /// authorization number -> whether its TXT record was there when the challenge was
        /// answered. A CA looks once and the verdict stays (RFC 8555 7.1.6), so the client may
        /// remove the records before it finalizes.
        verdicts: BTreeMap<usize, bool>,
        finalized: bool,
        order_polls: u32,
        cert_pem: String,
        /// Answer the next new-order with `badNonce` once.
        bad_nonce_once: bool,
        log: Vec<String>,
    }

    struct FakeCa {
        st: Mutex<State>,
        dns: std::sync::Arc<FakeDns>,
        issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
        issuer_pem: String,
    }

    /// The EC point of a CSR's SubjectPublicKeyInfo (`CertificationRequest` → `info` → `spki` →
    /// BIT STRING).
    fn csr_point(der: &[u8]) -> Vec<u8> {
        fn tlv(b: &[u8]) -> (usize, &[u8]) {
            let (len, hdr) = match b[1] {
                n if n < 0x80 => (n as usize, 2),
                0x81 => (b[2] as usize, 3),
                0x82 => (u16::from_be_bytes([b[2], b[3]]) as usize, 4),
                _ => panic!("length"),
            };
            (hdr + len, &b[hdr..hdr + len])
        }
        let (_, req) = tlv(der);
        let (_, info) = tlv(req);
        let (v, _) = tlv(info); // version
        let (s, _) = tlv(&info[v..]); // subject
        let (_, spki) = tlv(&info[v + s..]);
        let (a, _) = tlv(spki); // algorithm
        let (_, bits) = tlv(&spki[a..]);
        bits[1..].to_vec()
    }

    struct Point(Vec<u8>);

    impl rcgen::PublicKeyData for Point {
        fn der_bytes(&self) -> &[u8] {
            &self.0
        }
        fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
            &rcgen::PKCS_ECDSA_P256_SHA256
        }
    }

    impl FakeCa {
        fn new(dns: std::sync::Arc<FakeDns>) -> FakeCa {
            let key = rcgen::KeyPair::generate().unwrap();
            let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
            p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
            p.distinguished_name
                .push(rcgen::DnType::CommonName, "(STAGING) Fake Intermediate");
            let pem = p.self_signed(&key).unwrap().pem();
            FakeCa {
                st: Mutex::new(State {
                    bad_nonce_once: true,
                    ..Default::default()
                }),
                dns,
                issuer: rcgen::Issuer::new(p, key),
                issuer_pem: pem,
            }
        }

        fn reply(st: &mut State, status: u16, headers: Vec<(&str, String)>, body: Value) -> Reply {
            st.nonce += 1;
            let mut h: Vec<(String, String)> = headers
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
            h.push(("Replay-Nonce".into(), format!("nonce-{}", st.nonce)));
            h.push(("Content-Type".into(), "application/json".into()));
            Reply {
                status,
                headers: h,
                body: serde_json::to_vec(&body).unwrap(),
            }
        }

        /// Checks a JWS and returns (protected, payload); `Err` is the problem document.
        fn open(st: &State, url: &str, body: &[u8]) -> Result<(Value, Vec<u8>), Value> {
            let jws: Value =
                serde_json::from_slice(body).map_err(|e| json!({"detail": e.to_string()}))?;
            let b = |k: &str| {
                azlin_proto::b64url_decode(jws[k].as_str().unwrap_or("!")).unwrap_or_default()
            };
            let protected: Value = serde_json::from_slice(&b("protected")).unwrap_or(Value::Null);
            if protected["alg"] != "ES256" {
                return Err(
                    json!({"type": "urn:ietf:params:acme:error:badSignatureAlgorithm", "detail": "alg"}),
                );
            }
            if protected["url"] != url {
                return Err(
                    json!({"type": "urn:ietf:params:acme:error:unauthorized", "detail": format!("url {} != {url}", protected["url"])}),
                );
            }
            if protected["nonce"] != format!("nonce-{}", st.nonce) {
                return Err(
                    json!({"type": "urn:ietf:params:acme:error:badNonce", "detail": "stale nonce"}),
                );
            }
            let jwk = match (&protected["jwk"], &protected["kid"]) {
                (Value::Object(_), Value::Null) if url.ends_with("/acme/new-acct") => {
                    protected["jwk"].clone()
                }
                (Value::Null, Value::String(kid)) if kid == &format!("{BASE}/acme/acct/123") => st
                    .account_jwk
                    .clone()
                    .ok_or_else(|| json!({"detail": "no account"}))?,
                _ => {
                    return Err(
                        json!({"type": "urn:ietf:params:acme:error:malformed", "detail": "jwk for new-acct only, kid after"}),
                    )
                }
            };
            let x = azlin_proto::b64url_decode(jwk["x"].as_str().unwrap()).unwrap();
            let y = azlin_proto::b64url_decode(jwk["y"].as_str().unwrap()).unwrap();
            let point = [vec![4u8], x, y].concat();
            let msg = format!(
                "{}.{}",
                jws["protected"].as_str().unwrap(),
                jws["payload"].as_str().unwrap()
            );
            UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &point)
                .verify(msg.as_bytes(), &b("signature"))
                .map_err(|_| json!({"type": "urn:ietf:params:acme:error:malformed", "detail": "bad signature"}))?;
            Ok((protected, b("payload")))
        }

        /// Whether authorization `n`'s TXT record is in the zone right now.
        fn txt_present(&self, n: usize, st: &State) -> bool {
            let (value, _, token, _) = &st.authz[&n];
            let ka = key_authorization(token, &thumbprint(st.account_jwk.as_ref().unwrap()));
            self.dns
                .alive(&challenge_name(value))
                .contains(&dns_txt_value(&ka))
        }

        fn authz_doc(&self, n: usize, st: &State) -> Value {
            let (value, wildcard, token, answered) = st.authz[&n].clone();
            let valid = answered
                && st
                    .verdicts
                    .get(&n)
                    .copied()
                    .unwrap_or_else(|| self.txt_present(n, st));
            let status = match (answered, valid) {
                (false, _) => "pending",
                (true, true) => "valid",
                (true, false) => "invalid",
            };
            let mut doc = fixture(if wildcard {
                "authz-wildcard.json"
            } else {
                "authz.json"
            });
            doc["identifier"]["value"] = json!(value);
            doc["status"] = json!(status);
            for c in doc["challenges"].as_array_mut().unwrap() {
                c["url"] = json!(format!(
                    "{BASE}/acme/chall/{n}/{}",
                    c["type"].as_str().unwrap()
                ));
                c["token"] = json!(token);
                if c["type"] == "dns-01" {
                    c["status"] = json!(status);
                    if status == "invalid" {
                        c["error"] = json!({"type": "urn:ietf:params:acme:error:unauthorized", "detail": format!("Incorrect TXT record found at {}", challenge_name(&value))});
                    }
                }
            }
            doc
        }
    }

    #[async_trait::async_trait]
    impl Http for FakeCa {
        async fn send(
            &self,
            method: &str,
            url: &str,
            body: Option<Vec<u8>>,
            accept: Option<&str>,
        ) -> anyhow::Result<Reply> {
            let mut st = self.st.lock().unwrap();
            st.log
                .push(format!("{method} {}", url.trim_start_matches(BASE)));
            if method == "GET" && url == DIR {
                return Ok(Self::reply(&mut st, 200, vec![], fixture("directory.json")));
            }
            if method == "HEAD" && url == format!("{BASE}/acme/new-nonce") {
                return Ok(Self::reply(&mut st, 200, vec![], Value::Null));
            }
            assert_eq!(method, "POST", "{url}");
            let (protected, payload) = match Self::open(&st, url, body.as_deref().unwrap_or(b"")) {
                Ok(x) => x,
                Err(problem) => return Ok(Self::reply(&mut st, 400, vec![], problem)),
            };
            let path = url.trim_start_matches(BASE).to_string();
            let payload: Value = if payload.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&payload)?
            };
            let order_url = format!("{BASE}/acme/order/123/1");
            match path.as_str() {
                "/acme/new-acct" => {
                    assert_eq!(payload["termsOfServiceAgreed"], true);
                    st.account_jwk = Some(protected["jwk"].clone());
                    let acct = format!("{BASE}/acme/acct/123");
                    Ok(Self::reply(
                        &mut st,
                        201,
                        vec![("Location", acct)],
                        fixture("account.json"),
                    ))
                }
                "/acme/new-order" => {
                    if std::mem::take(&mut st.bad_nonce_once) {
                        let problem = json!({"type": "urn:ietf:params:acme:error:badNonce", "detail": "JWS has an invalid anti-replay nonce", "status": 400});
                        return Ok(Self::reply(&mut st, 400, vec![], problem));
                    }
                    let ids: Vec<String> = payload["identifiers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|i| i["value"].as_str().unwrap().to_string())
                        .collect();
                    st.identifiers = ids.clone();
                    for (i, id) in ids.iter().enumerate() {
                        let wildcard = id.starts_with("*.");
                        let value = id.trim_start_matches("*.").to_string();
                        let token = azlin_proto::b64url(&[i as u8 + 7; 32]);
                        st.authz.insert(i + 1, (value, wildcard, token, false));
                    }
                    let mut doc = fixture("order.json");
                    doc["identifiers"] = payload["identifiers"].clone();
                    doc["authorizations"] = json!((1..=ids.len())
                        .map(|n| format!("{BASE}/acme/authz/{n}"))
                        .collect::<Vec<_>>());
                    doc["finalize"] = json!(format!("{BASE}/acme/finalize/123/1"));
                    Ok(Self::reply(
                        &mut st,
                        201,
                        vec![("Location", order_url)],
                        doc,
                    ))
                }
                p if p.starts_with("/acme/authz/") => {
                    assert!(payload.is_null(), "POST-as-GET");
                    let n: usize = p.trim_start_matches("/acme/authz/").parse()?;
                    let doc = self.authz_doc(n, &st);
                    Ok(Self::reply(&mut st, 200, vec![], doc))
                }
                p if p.starts_with("/acme/chall/") => {
                    assert_eq!(payload, json!({}), "a challenge is answered with {{}}");
                    let rest = p.trim_start_matches("/acme/chall/");
                    let (n, kind) = rest.split_once('/').unwrap();
                    assert_eq!(kind, "dns-01");
                    let n: usize = n.parse()?;
                    st.authz.get_mut(&n).unwrap().3 = true;
                    let present = self.txt_present(n, &st);
                    st.verdicts.insert(n, present);
                    let doc = self.authz_doc(n, &st);
                    let chall = doc["challenges"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|c| c["type"] == "dns-01")
                        .cloned()
                        .unwrap();
                    Ok(Self::reply(&mut st, 200, vec![], chall))
                }
                "/acme/finalize/123/1" => {
                    let all_valid =
                        (1..=st.authz.len()).all(|n| self.authz_doc(n, &st)["status"] == "valid");
                    if !all_valid {
                        let problem = json!({"type": "urn:ietf:params:acme:error:orderNotReady", "detail": "Order's status (\"pending\") is not acceptable for finalization"});
                        return Ok(Self::reply(&mut st, 403, vec![], problem));
                    }
                    let csr = azlin_proto::b64url_decode(payload["csr"].as_str().unwrap()).unwrap();
                    let mut p = rcgen::CertificateParams::new(st.identifiers.clone()).unwrap();
                    p.not_before = rcgen::date_time_ymd(2026, 10, 1);
                    p.not_after = rcgen::date_time_ymd(2026, 12, 30);
                    let cert = p.signed_by(&Point(csr_point(&csr)), &self.issuer).unwrap();
                    st.cert_pem = format!("{}{}", cert.pem(), self.issuer_pem);
                    st.finalized = true;
                    let mut doc = fixture("order.json");
                    doc["status"] = json!("processing");
                    Ok(Self::reply(
                        &mut st,
                        200,
                        vec![("Location", order_url), ("Retry-After", "0".into())],
                        doc,
                    ))
                }
                "/acme/order/123/1" => {
                    st.order_polls += 1;
                    let mut doc = fixture("order.json");
                    if st.finalized && st.order_polls >= 2 {
                        doc["status"] = json!("valid");
                        doc["certificate"] = json!(format!("{BASE}/acme/cert/fa1"));
                    } else if st.finalized {
                        doc["status"] = json!("processing");
                    }
                    Ok(Self::reply(&mut st, 200, vec![], doc))
                }
                "/acme/cert/fa1" => {
                    assert_eq!(accept, Some("application/pem-certificate-chain"));
                    let mut r = Self::reply(&mut st, 200, vec![], Value::Null);
                    r.body = st.cert_pem.clone().into_bytes();
                    Ok(r)
                }
                other => panic!("unexpected {method} {other}"),
            }
        }
    }

    fn quick() -> IssueOpts {
        IssueOpts {
            dns_wait: Duration::ZERO,
            poll: Duration::ZERO,
            max_polls: 5,
        }
    }

    fn names() -> Vec<String> {
        vec![
            "*.s3-trial.azlin.io".to_string(),
            "s3-trial.azlin.io".to_string(),
        ]
    }

    #[test]
    fn the_jwk_thumbprint_is_rfc_7638s_for_the_rfc_7517_p256_key() {
        let x = azlin_proto::b64url_decode("MKBCTNIcKUSDii11ySs3526iDZ8AiTo7Tu6KPAqv7D4").unwrap();
        let y = azlin_proto::b64url_decode("4Etl6SRW2YiLUrN5vfvVHuhp7x8PxltmWWlbbM4IFyM").unwrap();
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
    fn a_jws_is_es256_over_the_protected_header_and_the_payload_with_the_accounts_key() {
        let key = AccountKey::generate().unwrap();
        let again = AccountKey::from_pkcs8(key.pkcs8()).unwrap();
        assert_eq!(
            again.jwk(),
            key.jwk(),
            "the keychain's copy is the same key"
        );
        let protected = json!({"alg": "ES256", "nonce": "n1", "url": "https://ca/x", "kid": "https://ca/acct/1"});
        let jws = key.sign(&protected, b"{}").unwrap();
        let p = jws["protected"].as_str().unwrap();
        let back: Value = serde_json::from_slice(&azlin_proto::b64url_decode(p).unwrap()).unwrap();
        assert_eq!(back, protected);
        assert_eq!(jws["payload"], azlin_proto::b64url(b"{}"));
        let sig = azlin_proto::b64url_decode(jws["signature"].as_str().unwrap()).unwrap();
        assert_eq!(sig.len(), 64, "raw r || s, not DER");
        let jwk = key.jwk();
        let x = azlin_proto::b64url_decode(jwk["x"].as_str().unwrap()).unwrap();
        let y = azlin_proto::b64url_decode(jwk["y"].as_str().unwrap()).unwrap();
        let point = [vec![4u8], x, y].concat();
        let msg = format!("{p}.{}", jws["payload"].as_str().unwrap());
        let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &point);
        assert!(verifier.verify(msg.as_bytes(), &sig).is_ok());
        let as_get = key.sign(&protected, b"").unwrap();
        assert_eq!(as_get["payload"], "", "POST-as-GET has an empty payload");
    }

    #[tokio::test]
    async fn issuing_answers_both_dns_challenges_and_returns_the_chain_for_its_own_key() {
        let dns = std::sync::Arc::new(FakeDns::default());
        let ca = FakeCa::new(dns.clone());
        let account = AccountKey::generate().unwrap();
        let issued = issue(&ca, dns.as_ref(), &account, DIR, &names(), &quick())
            .await
            .unwrap();
        // both TXT records at the one name at the same time, both gone afterwards
        assert_eq!(*dns.most_alive.lock().unwrap(), 2);
        assert!(dns.alive("_acme-challenge.s3-trial.azlin.io").is_empty());
        // the chain is for the key it made, and carries the CA's intermediate
        let chain: Vec<_> = issued.chain_pem.matches("BEGIN CERTIFICATE").collect();
        assert_eq!(chain.len(), 2);
        let check = azinit::s3d::tls::check(
            &issued.chain_pem,
            issued.key_pem.as_bytes(),
            &["n1.s3-trial.azlin.io".to_string()],
            &rustls::RootCertStore::empty(),
            1_791_000_000,
        );
        let err = check.err().unwrap_or_default();
        assert!(!err.contains("key"), "the key is the certificate's: {err}");
        assert_eq!(issued.not_before, 1_790_812_800, "2026-10-01");
        assert_eq!(issued.not_after, 1_798_588_800, "2026-12-30");
        let log = ca.st.lock().unwrap().log.clone();
        let new_orders = log
            .iter()
            .filter(|l| l.ends_with("/acme/new-order"))
            .count();
        assert_eq!(
            new_orders, 2,
            "a badNonce is retried once with the fresh nonce: {log:?}"
        );
        assert!(log.iter().any(|l| l == "POST /acme/chall/1/dns-01"));
        assert!(log.iter().any(|l| l == "POST /acme/chall/2/dns-01"));
        assert!(
            !log.iter().any(|l| l.contains("http-01")),
            "DNS-01 only: {log:?}"
        );
    }

    #[tokio::test]
    async fn a_failed_challenge_removes_the_txt_records_and_says_what_the_ca_saw() {
        let dns = std::sync::Arc::new(FakeDns {
            corrupt: true,
            ..Default::default()
        });
        let ca = FakeCa::new(dns.clone());
        let account = AccountKey::generate().unwrap();
        let err = issue(&ca, dns.as_ref(), &account, DIR, &names(), &quick())
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Incorrect TXT record"), "{err}");
        assert!(dns.alive("_acme-challenge.s3-trial.azlin.io").is_empty());
        let log = ca.st.lock().unwrap().log.clone();
        assert!(
            !log.iter().any(|l| l.contains("finalize")),
            "no CSR for a failed order: {log:?}"
        );
    }

    #[test]
    fn a_txt_record_at_hetzner_dns_is_named_relative_to_its_zone() {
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
            relative_name("_acme-challenge.other.com", "example.com"),
            None
        );
        assert_eq!(
            relative_name("_acme-challenge.notexample.com", "example.com"),
            None,
            "a suffix of the name is no zone"
        );
        let body = hetzner_txt_record("fz1", "_acme-challenge", "abc");
        assert_eq!(body["zone_id"], "fz1");
        assert_eq!(body["type"], "TXT");
        assert_eq!(body["name"], "_acme-challenge");
        assert_eq!(body["value"], "abc");
        assert_eq!(body["ttl"], 60);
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
}
