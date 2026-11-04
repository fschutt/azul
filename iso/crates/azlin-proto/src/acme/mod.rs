//! ACME (RFC 8555) with DNS-01, the one implementation `azctl cert` and the token server's cron
//! both run. `azctl` orders on the operator's machine (imports, emergencies); the token Worker
//! renews every node's certificate, one step per cron tick ([`order`]).
//!
//! Nothing here owns a key, a socket or a clock. The three seams are traits the host implements:
//! [`AcmeHttp`] (reqwest natively, `fetch` in the Worker), [`Es256`] (aws-lc-rs natively, the
//! Worker's WebCrypto) and [`Dns`] (where the TXT records go). That keeps the protocol identical on
//! both sides and lets the tests drive it with a fake CA.
//!
//! The challenge records: a name's `_acme-challenge.<name>` is a CNAME into a challenge zone that
//! holds nothing else ([`delegated_name`]), so the token that writes TXT records there cannot
//! touch the main zone. Let's Encrypt follows the CNAME.

pub mod csr;
pub mod mock;
pub mod node;
pub mod order;
pub mod x509;

use std::future::Future;
use std::pin::Pin;

use serde_json::{json, Value};

use crate::{b64url, sha256};

/// Let's Encrypt's production directory.
pub const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// Let's Encrypt's staging directory (its root is not public: nodes need `[tls] extra_roots`).
pub const LETS_ENCRYPT_STAGING: &str = "https://acme-staging-v02.api.letsencrypt.org/directory";
/// Cloudflare's API, where the challenge zone's TXT records are written.
pub const CLOUDFLARE_API: &str = "https://api.cloudflare.com/client/v4";
/// What a CAA record names to allow Let's Encrypt.
pub const LETS_ENCRYPT_CAA: &str = "letsencrypt.org";

/// The problem type of a stale nonce (RFC 8555 §6.5): retried once with the answer's nonce.
pub const BAD_NONCE: &str = "urn:ietf:params:acme:error:badNonce";

/// The longest answer read from a CA or a DNS API. A chain is a few KiB; a host's transport cuts
/// the body here, so a broken or hostile server cannot fill the Worker's memory.
pub const MAX_REPLY_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(256 * 1024);

/// A future the seams return: `Send` natively (tokio), not in the Worker (wasm has one thread).
#[cfg(not(target_family = "wasm"))]
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
#[cfg(target_family = "wasm")]
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// One HTTP request to the CA, a DNS API or a payment provider's API. No `Debug`: it may carry a
/// token.
#[derive(Clone)]
pub struct HttpRequest<'a> {
    /// `GET` (the directory), `HEAD` (a nonce), `POST` (a JWS or a DNS API call), `DELETE`.
    pub method: &'a str,
    pub url: &'a str,
    pub body: Option<Vec<u8>>,
    /// `application/jose+json` for a JWS, `application/json` for a DNS API.
    pub content_type: Option<&'a str>,
    /// `application/pem-certificate-chain` when the chain is downloaded.
    pub accept: Option<&'a str>,
    /// The DNS API's token; never sent to the CA.
    pub bearer: Option<&'a str>,
    /// Further headers: a payment provider's `Idempotency-Key` and API version
    /// (`azlin_token::providers`); ACME and the DNS APIs send none.
    pub headers: Vec<(&'static str, String)>,
    /// How long the whole exchange may take, the answer's body included: a payment provider's
    /// (its own setting), [`FETCH_LIMIT`] for ACME and the DNS APIs; none: the transport's own
    /// limit, which the Worker's platform does not have (REVIEW28 P1-5).
    pub timeout: Option<std::time::Duration>,
}

/// How long one ACME or DNS API request may take: a CA or a DNS API that takes the connection and
/// never answers must not hold the cron's tick, which would outlive its lease (REVIEW28 P1-5).
pub const FETCH_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

/// One HTTP answer.
#[derive(Debug, Clone, Default)]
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

    /// The body as JSON; `Null` when it is none (a CA's problem then says nothing more).
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// How the protocol reaches the network. `Err` is a transport failure (no answer at all); an
/// answer with any status is `Ok`.
#[cfg(not(target_family = "wasm"))]
pub trait AcmeHttp: Send + Sync {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>>;
}
#[cfg(target_family = "wasm")]
pub trait AcmeHttp {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>>;
}

/// The ACME account key: ECDSA P-256 with SHA-256 (ES256). `sign` answers the raw `r || s`
/// (64 bytes, RFC 7518 §3.4), which is also what WebCrypto answers.
#[cfg(not(target_family = "wasm"))]
pub trait Es256: Send + Sync {
    /// The public key as a JWK (`crv`, `kty`, `x`, `y`).
    fn jwk(&self) -> Value;
    fn sign<'a>(&'a self, input: &'a [u8]) -> BoxFut<'a, Result<Vec<u8>, String>>;
}
#[cfg(target_family = "wasm")]
pub trait Es256 {
    fn jwk(&self) -> Value;
    fn sign<'a>(&'a self, input: &'a [u8]) -> BoxFut<'a, Result<Vec<u8>, String>>;
}

/// Where the DNS-01 TXT records go. `name` is the challenge name (`_acme-challenge.<domain>`);
/// an implementation that writes into a delegated zone maps it with [`delegated_name`].
#[cfg(not(target_family = "wasm"))]
pub trait Dns: Send + Sync {
    /// Adds a TXT record next to any other at the same name; answers its id.
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>>;
    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>>;
}
#[cfg(target_family = "wasm")]
pub trait Dns {
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>>;
    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>>;
}

/// The JWK of an uncompressed P-256 point (`0x04 || x || y`).
pub fn jwk_of_point(point: &[u8]) -> Option<Value> {
    if point.len() != 65 || point.first() != Some(&4) {
        return None;
    }
    Some(json!({
        "crv": "P-256",
        "kty": "EC",
        "x": b64url(point.get(1..33)?),
        "y": b64url(point.get(33..65)?),
    }))
}

/// The public point of a P-256 private key in PKCS#8 (RFC 5208 around RFC 5915's ECPrivateKey),
/// from its optional `publicKey` field: how the Worker knows its account's JWK while WebCrypto
/// keeps the key itself. None for another curve, or a key written without its public half.
pub fn pkcs8_p256_point(pkcs8: &[u8]) -> Option<Vec<u8>> {
    use crate::der::{expect, tlv};
    const OID_EC: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
    const OID_P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
    let (_, info) = expect(pkcs8, 0x30)?;
    let (v, _) = expect(info, 0x02)?;
    let rest = info.get(v..)?;
    let (a, alg) = expect(rest, 0x30)?;
    let (o, oid) = expect(alg, 0x06)?;
    let (_, curve) = expect(alg.get(o..)?, 0x06)?;
    if oid != OID_EC || curve != OID_P256 {
        return None;
    }
    let (_, octets) = expect(rest.get(a..)?, 0x04)?;
    let (_, ec) = expect(octets, 0x30)?;
    let (v, _) = expect(ec, 0x02)?;
    let mut fields = ec.get(v..)?;
    let (k, _) = expect(fields, 0x04)?; // the private key
    fields = fields.get(k..)?;
    while !fields.is_empty() {
        let (len, inner) = tlv(fields)?;
        if fields.first() == Some(&0xa1) {
            let (_, bits) = expect(inner, 0x03)?;
            let point = bits.strip_prefix(&[0u8])?;
            return (point.len() == 65 && point.first() == Some(&4)).then(|| point.to_vec());
        }
        fields = fields.get(len..)?;
    }
    None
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
    format!("_acme-challenge.{}", bare(identifier))
}

/// Where a name's challenge lives in the challenge zone: `_acme-challenge.<name>` is a CNAME to
/// `<name>.<zone>` (the wildcard and the apex share one, as their challenge names do). Takes an
/// identifier or its challenge name.
pub fn delegated_name(name: &str, zone: &str) -> String {
    let name = bare(name);
    let name = name.strip_prefix("_acme-challenge.").unwrap_or(&name);
    format!("{name}.{}", bare(zone))
}

/// A name lower case, without a trailing dot or a wildcard label.
fn bare(name: &str) -> String {
    name.trim()
        .trim_end_matches('.')
        .trim_start_matches("*.")
        .to_ascii_lowercase()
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

/// Whether a certificate valid from `not_before` to `not_after` is due for renewal at `now`: after
/// two thirds of its life, which leaves a month of a 90-day certificate for retries.
pub fn renewal_due(not_before: i64, not_after: i64, now: crate::units::UnixSecs) -> bool {
    let now = now.get();
    let life = not_after.saturating_sub(not_before);
    now >= not_before.saturating_add(life.saturating_mul(2) / 3)
}

/// A CAA value that lets only our ACME account issue (RFC 8657): `letsencrypt.org;
/// accounturi=<account URL>`, for both `issue` and `issuewild`.
pub fn caa_value(account_url: &str) -> String {
    format!("{LETS_ENCRYPT_CAA}; accounturi={account_url}")
}

/// A problem document (RFC 7807) as one line.
pub fn problem_text(p: &Value) -> String {
    let detail = p["detail"].as_str().unwrap_or("");
    match p["type"].as_str() {
        Some(t) => format!("{detail} ({t})"),
        None if detail.is_empty() => p.to_string(),
        None => detail.to_string(),
    }
}

/// A flattened JWS (RFC 8555 §6.2): `protected` (alg ES256, nonce, url, and `jwk` or `kid`) and the
/// payload (empty: POST-as-GET), signed by `key`.
pub async fn jws(key: &dyn Es256, protected: &Value, payload: &[u8]) -> Result<Value, String> {
    let header = b64url(&serde_json::to_vec(protected).map_err(|e| e.to_string())?);
    let body = b64url(payload);
    let input = format!("{header}.{body}");
    let sig = key.sign(input.as_bytes()).await?;
    if sig.len() != 64 {
        return Err(format!(
            "ES256: a signature is 64 bytes (r || s), not {}",
            sig.len()
        ));
    }
    Ok(json!({ "protected": header, "payload": body, "signature": b64url(&sig) }))
}

/// A TXT record as Cloudflare's API takes it: the value quoted (RFC 1035 character strings), a
/// minute's TTL, a comment that says what it is.
pub fn cloudflare_txt_body(name: &str, value: &str) -> Value {
    json!({
        "type": "TXT",
        "name": name,
        "content": format!("\"{value}\""),
        "ttl": 60,
        "comment": "ACME DNS-01, removed after the validation",
    })
}

/// TXT records in the challenge zone at Cloudflare, written with a token that may edit only that
/// zone: what the token server renews with. Every challenge name is mapped into the zone
/// ([`delegated_name`]).
pub struct ChallengeZone<'a> {
    pub http: &'a dyn AcmeHttp,
    /// The API base ([`CLOUDFLARE_API`]; the local stack's mock elsewhere).
    pub api: String,
    pub zone_id: String,
    /// The zone's name (`acme-challenge.example`): the records' suffix.
    pub zone_name: String,
    /// The API token: DNS edit on this zone only. A [`Secret`](crate::secret::Secret).
    pub token: crate::secret::Secret<String>,
}

impl ChallengeZone<'_> {
    fn records_url(&self) -> String {
        format!(
            "{}/zones/{}/dns_records",
            self.api.trim_end_matches('/'),
            self.zone_id
        )
    }
}

/// Whether a Cloudflare API answer says it worked (`success: true` and a 2xx status).
fn cloudflare_ok(r: &Reply) -> Result<Value, String> {
    let v = r.json();
    if (200..300).contains(&r.status) && v["success"] != Value::Bool(false) {
        return Ok(v);
    }
    let errors = v["errors"].to_string();
    Err(format!("Cloudflare answered {}: {errors}", r.status))
}

impl Dns for ChallengeZone<'_> {
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let record = delegated_name(name, &self.zone_name);
            let body = serde_json::to_vec(&cloudflare_txt_body(&record, value))
                .map_err(|e| e.to_string())?;
            let url = self.records_url();
            let r = self
                .http
                .send(HttpRequest {
                    method: "POST",
                    url: &url,
                    body: Some(body),
                    content_type: Some("application/json"),
                    accept: None,
                    bearer: Some(self.token.expose().as_str()),
                    headers: Vec::new(),
                    timeout: Some(FETCH_LIMIT),
                })
                .await?;
            let v = cloudflare_ok(&r)?;
            v["result"]["id"]
                .as_str()
                .map(String::from)
                .ok_or_else(|| "Cloudflare: no record id in the answer".to_string())
        })
    }

    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
        Box::pin(async move {
            let url = format!("{}/{id}", self.records_url());
            let r = self
                .http
                .send(HttpRequest {
                    method: "DELETE",
                    url: &url,
                    body: None,
                    content_type: None,
                    accept: None,
                    bearer: Some(self.token.expose().as_str()),
                    headers: Vec::new(),
                    timeout: Some(FETCH_LIMIT),
                })
                .await?;
            // already gone is what was wanted
            if r.status == 404 {
                return Ok(());
            }
            cloudflare_ok(&r).map(|_| ())
        })
    }
}
