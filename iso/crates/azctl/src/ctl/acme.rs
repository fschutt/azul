//! ACME for `azctl cert` on the operator's machine: imports, emergencies and the shared
//! certificate of the migration (the token server's cron renews the nodes' own certificates). The
//! protocol is [`azlin_proto::acme`], the one the token server runs too; this module gives it its
//! native seams: reqwest ([`LiveHttp`]), the account key on aws-lc-rs ([`AccountKey`]), and the
//! TXT records at Cloudflare ([`CloudflareDns`]) or Hetzner DNS ([`HetznerDns`], the failover
//! domain's zone). [`issue`] runs the order's steps in a loop and sleeps in between.

use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair as _, ECDSA_P256_SHA256_FIXED_SIGNING};
use azlin_proto::acme::order::{Ctx, OrderState, Phase, Timing};
use azlin_proto::acme::{BoxFut, HttpRequest, MAX_REPLY_BYTES};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use serde_json::{json, Value};

pub use azlin_proto::acme::{
    challenge_name, jwk_of_point, relative_name, renewal_due, AcmeHttp, Dns, Es256, Reply,
    LETS_ENCRYPT, LETS_ENCRYPT_STAGING,
};

use super::providers::{Api, Provider};

/// The CA (or a DNS API) over reqwest. Bodies longer than [`MAX_REPLY_BYTES`] are refused.
pub struct LiveHttp(pub reqwest::Client);

impl AcmeHttp for LiveHttp {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        Box::pin(async move {
            let m =
                reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|e| e.to_string())?;
            let mut r = self
                .0
                .request(m, req.url)
                .header("user-agent", "azctl-acme");
            if let Some(t) = req.content_type {
                r = r.header("content-type", t);
            }
            if let Some(a) = req.accept {
                r = r.header("accept", a);
            }
            if let Some(b) = req.bearer {
                r = r.bearer_auth(b);
            }
            if let Some(b) = req.body {
                r = r.body(b);
            }
            let mut resp = r.send().await.map_err(|e| format!("{e:#}"))?;
            let status = resp.status().as_u16();
            let headers = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.to_string(), v.to_string())))
                .collect();
            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|e| format!("{e:#}"))? {
                if body.len() + chunk.len() > MAX_REPLY_BYTES {
                    return Err(format!(
                        "{}: an answer longer than {MAX_REPLY_BYTES} bytes",
                        req.url
                    ));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(Reply {
                status,
                headers,
                body,
            })
        })
    }
}

/// TXT records at Cloudflare (`/zones/{zone}/dns_records`, the token needs DNS write on the zone).
pub struct CloudflareDns<'a> {
    pub api: &'a Api,
    pub zone: String,
}

impl Dns for CloudflareDns<'_> {
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let body = azlin_proto::acme::cloudflare_txt_body(name, value);
            let path = format!("/zones/{}/dns_records", self.zone);
            let r = self
                .api
                .call(Provider::Cloudflare, "POST", &path, Some(body))
                .await
                .map_err(|e| format!("{e:#}"))?;
            r["result"]["id"]
                .as_str()
                .map(String::from)
                .ok_or_else(|| format!("Cloudflare: no record id in {r}"))
        })
    }

    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
        Box::pin(async move {
            let path = format!("/zones/{}/dns_records/{id}", self.zone);
            self.api
                .call(Provider::Cloudflare, "DELETE", &path, None)
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:#}"))
        })
    }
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

impl Dns for HetznerDns<'_> {
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let relative = relative_name(name, &self.zone_name)
                .ok_or_else(|| format!("{name} is not in the zone {}", self.zone_name))?;
            super::hetzner_dns::zone(self.api, &self.zone_id)
                .add_txt(&relative, value, 60)
                .await
                .map_err(|e| format!("{e:#}"))
        })
    }

    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
        Box::pin(async move {
            super::hetzner_dns::zone(self.api, &self.zone_id)
                .remove_txt(id)
                .await
                .map_err(|e| format!("{e:#}"))
        })
    }
}

/// The ACME account key: ECDSA P-256, kept in the keychain as `<env>/acme-account` (PKCS#8,
/// base64). The token server holds the same key as its `ACME_ACCOUNT_KEY` secret, so one account
/// (and one CAA `accounturi`) covers both.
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
}

impl Es256 for AccountKey {
    fn jwk(&self) -> Value {
        self.jwk.clone()
    }

    fn sign<'a>(&'a self, input: &'a [u8]) -> BoxFut<'a, Result<Vec<u8>, String>> {
        let sig = self
            .pair
            .sign(&SystemRandom::new(), input)
            .map(|s| s.as_ref().to_vec())
            .map_err(|_| "ACME: the ECDSA P-256 signature failed".to_string());
        Box::pin(async move { sig })
    }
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

impl IssueOpts {
    fn timing(&self) -> Timing {
        let secs = |d: Duration| i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
        Timing {
            dns_wait: secs(self.dns_wait),
            poll: secs(self.poll),
            max_polls: self.max_polls,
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

/// A transient failure (the CA or the DNS API did not answer) is tried again this often before
/// `issue` gives up; a refusal ends it at once.
const TRANSIENT_TRIES: u32 = 3;

/// Orders a certificate for `names` from the CA at `directory` with DNS-01: a fresh P-256 key and
/// its CSR, then the order's steps ([`azlin_proto::acme::order`]) with the waits in between. The
/// TXT records are removed whatever happens.
pub async fn issue(
    http: &dyn AcmeHttp,
    dns: &dyn Dns,
    account: &AccountKey,
    directory: &str,
    names: &[String],
    opts: &IssueOpts,
) -> anyhow::Result<Issued> {
    // the certificate's own key, never the account's; no CN (Let's Encrypt wants only SANs)
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let mut params = rcgen::CertificateParams::new(names.to_vec())?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    let csr = params.serialize_request(&key)?;
    let cx = Ctx {
        http,
        key: account,
        dns,
        csr_der: csr.der(),
        timing: opts.timing(),
    };
    let mut order = OrderState::new(directory, names);
    let mut transient = 0u32;
    loop {
        let wait = order.next_at.saturating_sub(azinit::util::now());
        if wait > 0 {
            tokio::time::sleep(Duration::from_secs(wait.unsigned_abs())).await;
        }
        let stepped = order.step(&cx, azinit::util::now()).await;
        for note in order.notes.drain(..) {
            say!("{note}");
        }
        if let Err(e) = stepped {
            transient += 1;
            if transient >= TRANSIENT_TRIES {
                order.cleanup(dns).await;
                for note in order.notes.drain(..) {
                    say!("{note}");
                }
                anyhow::bail!("{e}");
            }
            tokio::time::sleep(opts.poll.max(Duration::from_secs(1))).await;
            continue;
        }
        transient = 0;
        match order.phase {
            Phase::Done => break,
            Phase::Failed => {
                anyhow::bail!("{}", order.error.as_deref().unwrap_or("the order failed"))
            }
            _ => {}
        }
    }
    let chain_pem = order
        .chain_pem
        .take()
        .ok_or_else(|| anyhow::anyhow!("the order is done without a chain"))?;
    let first = CertificateDer::pem_slice_iter(chain_pem.as_bytes())
        .next()
        .and_then(|c| c.ok())
        .ok_or_else(|| anyhow::anyhow!("the CA's answer holds no certificate"))?;
    let (not_before, not_after) = azlin_proto::acme::x509::validity(&first)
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
    use azlin_proto::acme::{dns_txt_value, key_authorization, thumbprint};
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

    impl Dns for FakeDns {
        fn add_txt<'a>(
            &'a self,
            name: &'a str,
            value: &'a str,
        ) -> BoxFut<'a, Result<String, String>> {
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
            let id = format!("rec-{}", r.len());
            Box::pin(async move { Ok(id) })
        }

        fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
            let i: usize = id.trim_start_matches("rec-").parse().unwrap();
            self.records.lock().unwrap()[i - 1].removed = true;
            Box::pin(async move { Ok(()) })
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

    impl AcmeHttp for FakeCa {
        fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
            let r = self.answer(req.method, req.url, req.body, req.accept);
            Box::pin(async move { r })
        }
    }

    impl FakeCa {
        fn answer(
            &self,
            method: &str,
            url: &str,
            body: Option<Vec<u8>>,
            accept: Option<&str>,
        ) -> Result<Reply, String> {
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
                serde_json::from_slice(&payload).map_err(|e| e.to_string())?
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
                    let n: usize = p.trim_start_matches("/acme/authz/").parse().unwrap();
                    let doc = self.authz_doc(n, &st);
                    Ok(Self::reply(&mut st, 200, vec![], doc))
                }
                p if p.starts_with("/acme/chall/") => {
                    assert_eq!(payload, json!({}), "a challenge is answered with {{}}");
                    let rest = p.trim_start_matches("/acme/chall/");
                    let (n, kind) = rest.split_once('/').unwrap();
                    assert_eq!(kind, "dns-01");
                    let n: usize = n.parse().unwrap();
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

    #[tokio::test]
    async fn a_jws_is_es256_over_the_protected_header_and_the_payload_with_the_accounts_key() {
        let key = AccountKey::generate().unwrap();
        let again = AccountKey::from_pkcs8(key.pkcs8()).unwrap();
        assert_eq!(
            again.jwk(),
            key.jwk(),
            "the keychain's copy is the same key"
        );
        let protected = json!({"alg": "ES256", "nonce": "n1", "url": "https://ca/x", "kid": "https://ca/acct/1"});
        let jws = azlin_proto::acme::jws(&key, &protected, b"{}")
            .await
            .unwrap();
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
        let as_get = azlin_proto::acme::jws(&key, &protected, b"").await.unwrap();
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
    fn a_txt_record_at_hetzner_dns_is_the_name_relative_to_its_zone_and_the_value() {
        let body = hetzner_txt_record("fz1", "_acme-challenge", "abc");
        assert_eq!(body["zone_id"], "fz1");
        assert_eq!(body["type"], "TXT");
        assert_eq!(body["name"], "_acme-challenge");
        assert_eq!(body["value"], "abc");
        assert_eq!(body["ttl"], 60);
    }
}
