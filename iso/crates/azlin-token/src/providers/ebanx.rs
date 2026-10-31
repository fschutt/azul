//! EBANX (https://docs.ebanx.com, read 2026-10-17): cross-border pay-ins in the payer's own
//! currency through EBANX's Payment Page (https://docs.ebanx.com/docs/pay-in/processing/payment-page),
//! opened in the system browser, where the payer sees EBANX's own address.
//!
//! The page request wants the payer's name and email; the page itself asks the rest (a CPF, a
//! phone number, an address where the method needs them). The app asks the payer for exactly
//! the two (the route's `request_data`) and this adapter writes them into that one request and
//! nowhere else.
//!
//! A notification (https://docs.ebanx.com/docs/pay-in/management/status-and-retrieval/payment-notifications)
//! names payment hashes only, so nothing in it is believed: each hash is a hint that is read
//! back through `/ws/query` with our key, and EBANX's own answer is what counts. Its answer
//! carries the payer's details; it is parsed into structs without fields for them. A notification
//! must carry EBANX's RSA-SHA1 signature of its exact body (`X-Signature-Type: rsa,sha1`,
//! `X-Signature-Fingerprint`, `X-Signature-Content`, base64) under its published notification
//! key, checked with the host's RSA, and our token in the notification URL; the read back is
//! what makes a notification count.
//!
//! Requests authenticate with JWS when our key is set (RS256 over `BASE64URL(header).body`,
//! detached, `b64: false`, the key id EBANX gave our registered public key: `X-JWS-Signature`),
//! else with the integration key in the body, which EBANX is retiring.
//! EBANX tells the euros a payment became in its settlement reports: the operator imports them
//! (`azctl payments import-settlement ebanx <file>`).

use serde::Deserialize;
use serde_json::Value;

use azul_pay_methods::currency::{decimal_text, parse_decimal};

use super::{
    clean_currency, clean_id, clean_ref, ids, AdapterError, BoxFut, Checkout, Http, HttpRequest,
    JsonObject, Outcome, OutcomeKind, ProviderAdapter, ProviderEvent, Reversal, Rsa, Secrets,
    Session, SessionRequest, Surface, SurfaceKind, Verified, WebhookError, USER_AGENT,
};
use crate::{log_err, Request};

pub const SANDBOX_API: &str = "https://sandbox.ebanxpay.com";
pub const LIVE_API: &str = "https://api.ebanxpay.com";
/// How long a Payment Page stays payable when nobody says: EBANX's own due date is three days on.
const PAGE_SECS: i64 = 3 * 24 * 3600;
/// The most hashes one notification is read back for.
const MAX_HINTS: usize = 20;
/// The hint of a chargeback notification: the payment's hash after it.
const CHARGEBACK: &str = "chargeback:";

/// EBANX's published notification key (http://downloads.ebanx.com/rsa/4ABAD89CF66B99998465470550EB15E3E271A246/ebanx-notifications-public.pem,
/// read 2026-10-17) and the fingerprint its notifications name it by: the default for `ebanx`;
/// a rotated key is configuration (`PROVIDER_EBANX_NOTIFY_KEY`, `_NOTIFY_FINGERPRINT`).
pub const NOTIFY_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAv7OuwHGd3/wSQVQVjPNaCLCQbSQW+bP0JIfWztV2/xQ5YZbUm5T7vGhllaHo/wasQ6mS+FZLtIQC/cgyWh67gO8QqDZwfwt5emOgG8pTO+F/qn2ewIu/2ZAPerCPmB3klmbs9EEBg9hQw9wcd8ns7WZVPGp9SycJ8rsLbeQdrsCZFqUAkQa2SBOskYlTutjwAPBApHtCqPWQaene8gDUmvF+bH/Tb3a6svxdcVgZf55iVTbRSN/tY/eLQ+eeQ2qWugXoidPaHLp8N9pUJCkbbEyed8CZrGy5tPAeGgYUUDZw3otssimxu05nd9ayyqzVYIxJpRBWtgRaDtR/99QwWwIDAQAB";
pub const NOTIFY_FINGERPRINT: &str = "4ABAD89CF66B99998465470550EB15E3E271A246";

/// `X-JWS-Signature` for `body`: `BASE64URL(header)..BASE64URL(signature)`, the header
/// `{"alg":"RS256","kid":..,"b64":false,"crit":["b64"]}` and the signature over
/// `BASE64URL(header).body` (RFC 7797's unencoded, detached payload).
pub fn jws_header(kid: &str) -> String {
    let header = JsonObject::new()
        .str("alg", "RS256")
        .str("kid", kid)
        .raw("b64", "false")
        .raw("crit", "[\"b64\"]")
        .end();
    azlin_proto::b64url(header.as_bytes())
}

/// The error code of an EBANX answer (`{"status": "ERROR", "status_code": "BP-R-4", ..}`): the
/// code only, since the message may repeat what was sent.
fn code_of(body: &Value) -> Option<String> {
    clean_id(body.get("status_code").and_then(Value::as_str))
}

/// An amount EBANX writes as a decimal string or a number, in `currency`'s minor units.
fn minor_of(v: Option<&Value>, currency: Option<&str>) -> Option<i64> {
    let currency = clean_currency(currency)?;
    let text = match v? {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_string(),
        _ => return None,
    };
    parse_decimal(&text, &currency)
}

/// An id EBANX writes as a string or a number.
fn id_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Number(n) => clean_id(Some(&n.to_string())),
        Value::String(s) => clean_id(Some(s)),
        _ => None,
    }
}

/// A payment as we read it from an answer: no field for the customer, the card or the bank, so
/// they are dropped while parsing.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Payment {
    hash: Option<String>,
    merchant_payment_code: Option<String>,
    status: Option<String>,
    amount_ext_requested: Option<Value>,
    amount_ext: Option<Value>,
    currency_ext: Option<String>,
    refunds: Vec<Refund>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Refund {
    id: Option<Value>,
    status: Option<String>,
    amount_ext: Option<Value>,
}

/// What `/ws/request`, `/ws/query`, `/ws/refund` and `/ws/cancel` answer.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Answer {
    payment: Option<Payment>,
    redirect_url: Option<String>,
}

impl Payment {
    fn amount(&self) -> Option<i64> {
        let v = self
            .amount_ext_requested
            .as_ref()
            .or(self.amount_ext.as_ref());
        minor_of(v, self.currency_ext.as_deref())
    }

    /// The payment as an event read at `now`.
    fn event(&self, now: i64) -> Result<ProviderEvent, AdapterError> {
        let hash = clean_id(self.hash.as_deref())
            .ok_or_else(|| AdapterError::Answer("a payment without a hash".into()))?;
        let status = clean_id(self.status.as_deref()).unwrap_or_default();
        Ok(ProviderEvent {
            id: format!("{hash}.{status}"),
            created_at: now,
            kind: format!("payment.{status}"),
            object_id: Some(hash.clone()),
            provider_ref: clean_ref(self.merchant_payment_code.as_deref()),
            objects: ids([Some(hash.as_str())]),
            payment: Some(hash),
            mandate: None,
            amount_cents: self.amount(),
            currency: clean_currency(self.currency_ext.as_deref()),
            settled_eur: None,
            reason: None,
            reason_text: None,
            country: None,
            unpaid: false,
        })
    }

    /// Its confirmed refunds as events: a requested or pending one has moved no money yet.
    fn refund_events(&self, now: i64) -> Vec<ProviderEvent> {
        let Ok(base) = self.event(now) else {
            return Vec::new();
        };
        self.refunds
            .iter()
            .filter(|r| r.status.as_deref() == Some("CO"))
            .filter_map(|r| {
                let id = id_of(r.id.as_ref())?;
                Some(ProviderEvent {
                    id: format!("refund.{id}.CO"),
                    kind: "refund.CO".into(),
                    object_id: Some(format!("refund.{id}")),
                    amount_cents: minor_of(r.amount_ext.as_ref(), self.currency_ext.as_deref()),
                    ..base.clone()
                })
            })
            .collect()
    }
}

/// The EBANX adapter; `id` is `ebanx`, or `fake-ebanx` against the local stand-in.
pub struct Ebanx {
    id: &'static str,
    /// The API's base (`https://api.ebanxpay.com`, the sandbox's, or the fake's), no trailing slash.
    api: String,
    /// The host's RSA: JWS signatures and the notifications' check need it.
    rsa: Option<std::sync::Arc<dyn Rsa>>,
}

impl Ebanx {
    pub fn new(id: &'static str, api: &str) -> Ebanx {
        Ebanx {
            id,
            api: api.trim_end_matches('/').to_string(),
            rsa: None,
        }
    }

    fn rsa(&self) -> Result<&dyn Rsa, AdapterError> {
        self.rsa.as_deref().ok_or(AdapterError::Unsupported(
            "EBANX's signatures need the host's RSA",
        ))
    }

    /// One call to `/ws/{op}` with `fields`, signed with our JWS key where it is set, else after
    /// our integration key: the answer when EBANX says SUCCESS. EBANX answers its errors with
    /// HTTP 200 and `status: ERROR`.
    async fn post(
        &self,
        http: &dyn Http,
        s: &Secrets,
        op: &str,
        fields: JsonObject,
    ) -> Result<Answer, AdapterError> {
        let jws_key = s.jws_key.as_ref().map(|k| k.expose().as_str());
        let jws = match (jws_key, s.jws_kid.as_deref()) {
            (Some(key), Some(kid)) => Some((key, kid)),
            (None, None) => None,
            _ => {
                return Err(AdapterError::Unsupported(
                    "EBANX's JWS needs both our key and its key id",
                ))
            }
        };
        let mut headers = vec![("User-Agent", USER_AGENT.to_string())];
        let body = match jws {
            Some((key, kid)) => {
                let body = fields.end();
                let der = super::key_der(key)
                    .ok_or(AdapterError::Unsupported("the JWS key is no PKCS#8 key"))?;
                let header = jws_header(kid);
                let sig = self
                    .rsa()?
                    .sign_sha256(&der, format!("{header}.{body}").as_bytes())
                    .await
                    .map_err(|e| AdapterError::Answer(format!("signing: {e}")))?;
                headers.push((
                    "X-JWS-Signature",
                    format!("{header}..{}", azlin_proto::b64url(&sig)),
                ));
                body
            }
            None => JsonObject::new()
                .str("integration_key", s.secret_key.expose())
                .merge(fields)
                .end(),
        };
        let url = format!("{}/ws/{op}", self.api);
        let req = HttpRequest {
            method: "POST",
            url: &url,
            content_type: Some("application/json"),
            body: Some(body.into_bytes()),
            accept: Some("application/json"),
            bearer: None,
            headers,
            timeout: Some(s.timeout()),
        };
        let reply = http
            .send(req)
            .await
            .map_err(|e| AdapterError::Transport(e.chars().take(200).collect()))?;
        let v: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        let refused = |status: u16| AdapterError::Refused {
            status,
            code: code_of(&v).unwrap_or_else(|| "unknown".into()),
        };
        match reply.status {
            429 | 500..=599 => Err(AdapterError::Unavailable {
                status: reply.status,
            }),
            200..=299 if v.get("status").and_then(Value::as_str) == Some("SUCCESS") => {
                serde_json::from_value(v.clone()).map_err(AdapterError::answer)
            }
            200..=299 => Err(refused(400)),
            status => Err(refused(status)),
        }
    }

    /// The payment `hash` as EBANX has it now.
    async fn query(
        &self,
        http: &dyn Http,
        s: &Secrets,
        hash: &str,
    ) -> Result<Payment, AdapterError> {
        let hash =
            clean_id(Some(hash)).ok_or(AdapterError::Unsupported("not an EBANX payment hash"))?;
        let a = self
            .post(http, s, "query", JsonObject::new().str("hash", &hash))
            .await?;
        a.payment
            .ok_or_else(|| AdapterError::Answer("no payment in the answer".into()))
    }
}

impl ProviderAdapter for Ebanx {
    fn id(&self) -> &'static str {
        self.id
    }

    fn routes_of(&self) -> Option<&'static str> {
        Some("ebanx")
    }

    /// Its sandbox's Payment Page (`https://sandbox.ebanxpay.com/checkout?hash=`); the live one is
    /// configuration (EBANX's own host or the merchant's custom subdomain).
    fn sandbox_page_hosts(&self) -> &'static [&'static str] {
        &["sandbox.ebanxpay.com"]
    }

    fn local_origin(&self) -> Option<String> {
        self.id.starts_with("fake-").then(|| {
            super::host_of(&self.api)
                .split(':')
                .next()
                .unwrap_or("")
                .to_string()
        })
    }

    fn can_show(&self, surface: SurfaceKind) -> bool {
        surface == SurfaceKind::Browser
    }

    /// One payment per checkout: the Payment Page charges once, and a monthly plan is not
    /// offered through it.
    fn recurs(&self) -> bool {
        false
    }

    fn create_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async move {
            if req.surface != SurfaceKind::Browser {
                return Err(AdapterError::Unsupported(
                    "EBANX's Payment Page opens in the browser only",
                ));
            }
            let missing =
                AdapterError::Unsupported("EBANX's Payment Page needs the payer's name and email");
            let payer = req.payer.ok_or(missing.clone())?;
            let (Some(name), Some(email)) = (payer.name.as_deref(), payer.email.as_deref()) else {
                return Err(missing);
            };
            let code = req.provider_type;
            if code.is_empty()
                || !code
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            {
                return Err(AdapterError::Unsupported("not an EBANX payment type code"));
            }
            // written by hand so the amount is the exact decimal, never a float
            let fields = JsonObject::new()
                .str("name", name)
                .str("email", email)
                .str("country", &req.country.to_ascii_lowercase())
                .str("payment_type_code", code)
                .str("merchant_payment_code", req.provider_ref)
                .str("currency_code", &req.currency.to_ascii_uppercase())
                .raw("amount", &decimal_text(req.amount_cents, req.currency))
                .str("redirect_url", req.success_url);
            let a = self.post(http, s, "request", fields).await?;
            let hash = clean_id(a.payment.as_ref().and_then(|p| p.hash.as_deref()))
                .ok_or_else(|| AdapterError::Answer("a page without a payment hash".into()))?;
            let url = a
                .redirect_url
                .ok_or_else(|| AdapterError::Answer("no redirect_url".into()))?;
            Ok(Session {
                session_id: hash.clone(),
                surface: Surface::Browser { url },
                expires_at: req.now + PAGE_SECS,
                objects: vec![hash],
            })
        })
    }

    fn switch_surface<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a Checkout,
        _req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async {
            Err(AdapterError::Unsupported(
                "EBANX's Payment Page has one surface, the browser",
            ))
        })
    }

    fn expire_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        session_id: &'a str,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async move {
            let hash = clean_id(Some(session_id))
                .ok_or(AdapterError::Unsupported("not an EBANX payment hash"))?;
            match self
                .post(
                    http,
                    s,
                    "cancel",
                    JsonObject::new().str("payment_hash", &hash),
                )
                .await
            {
                Ok(_) => Ok(()),
                Err(e) if e.retryable() => Err(e),
                // a confirmed payment cannot be cancelled: the notification approves it
                Err(_) => Err(AdapterError::Refused {
                    status: 409,
                    code: "session_complete".into(),
                }),
            }
        })
    }

    /// EBANX's RSA-SHA1 signature of the exact body, under its notification key (the fingerprint
    /// the headers name must be that key's).
    fn verify_signature<'a>(
        &'a self,
        req: &'a Request,
        s: &'a Secrets,
    ) -> BoxFut<'a, Result<(), WebhookError>> {
        Box::pin(async move {
            let (key, fingerprint) = match (s.notify_key.as_deref(), self.id) {
                (Some(k), _) => (k, s.notify_fingerprint.as_deref().unwrap_or("")),
                (None, "ebanx") => (
                    NOTIFY_KEY,
                    s.notify_fingerprint
                        .as_deref()
                        .unwrap_or(NOTIFY_FINGERPRINT),
                ),
                (None, _) => return Err(WebhookError::NotConfigured),
            };
            let kind = req
                .header("x-signature-type")
                .unwrap_or("")
                .replace(' ', "")
                .to_ascii_lowercase();
            if kind != "rsa,sha1" {
                return Err(WebhookError::BadSignature);
            }
            let named = req.header("x-signature-fingerprint").unwrap_or("").trim();
            if !fingerprint.is_empty() && !named.eq_ignore_ascii_case(fingerprint) {
                log_err(&format!("{}: a notification signed by key {named}, not {fingerprint}: download EBANX's current key", self.id));
                return Err(WebhookError::BadSignature);
            }
            let sig = req
                .header("x-signature-content")
                .and_then(|c| azlin_proto::b64_decode(c.trim()))
                .ok_or(WebhookError::BadSignature)?;
            let der = super::key_der(key).ok_or(WebhookError::NotConfigured)?;
            let rsa = self.rsa.as_deref().ok_or(WebhookError::NotConfigured)?;
            match rsa.verify_sha1(&der, &req.body, &sig).await {
                Ok(true) => Ok(()),
                Ok(false) => Err(WebhookError::BadSignature),
                Err(e) => {
                    log_err(&format!(
                        "{}: a notification's signature was not checked: {e}",
                        self.id
                    ));
                    Err(WebhookError::NotConfigured)
                }
            }
        })
    }

    fn use_rsa(&mut self, rsa: std::sync::Arc<dyn Rsa>) {
        self.rsa = Some(rsa);
    }

    /// Our token in the notification URL, then the hashes as hints: nothing of the notification
    /// itself is believed.
    fn verify_webhook(
        &self,
        req: &Request,
        s: &Secrets,
        _now: i64,
    ) -> Result<Verified, WebhookError> {
        if s.webhook_secrets.is_empty() {
            return Err(WebhookError::NotConfigured);
        }
        let given = req.query_param("token").ok_or(WebhookError::BadSignature)?;
        let ok = s
            .webhook_secrets
            .iter()
            .any(|t| azlin_proto::ct_eq(t.expose().as_bytes(), given.as_bytes()));
        if !ok {
            return Err(WebhookError::BadSignature);
        }
        let body = std::str::from_utf8(&req.body)
            .map_err(|_| WebhookError::Malformed("not text".into()))?;
        let field = |name: &str| {
            body.split('&').find_map(|kv| {
                let (k, v) = kv.split_once('=')?;
                (k == name).then(|| {
                    azlin_proto::sigv4::uri_decode(&v.replace('+', " ")).unwrap_or_default()
                })
            })
        };
        if field("operation").as_deref() != Some("payment_status_change") {
            return Err(WebhookError::Malformed(
                "not a payment status change".into(),
            ));
        }
        let chargeback = field("notification_type").as_deref() == Some("chargeback");
        let hints: Vec<String> = field("hash_codes")
            .unwrap_or_default()
            .split(',')
            .filter_map(|h| clean_id(Some(h)))
            .take(MAX_HINTS)
            .map(|h| {
                if chargeback {
                    format!("{CHARGEBACK}{h}")
                } else {
                    h
                }
            })
            .collect();
        if hints.is_empty() {
            return Err(WebhookError::Malformed("no payment hash".into()));
        }
        Ok(Verified {
            events: Vec::new(),
            hints,
        })
    }

    /// The payment and its confirmed refunds as EBANX has them now; a chargeback's hint reads
    /// the payment and says it was charged back.
    fn read_hint<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        hint: &'a str,
        now: i64,
    ) -> BoxFut<'a, Result<Vec<ProviderEvent>, AdapterError>> {
        Box::pin(async move {
            if let Some(hash) = hint.strip_prefix(CHARGEBACK) {
                let mut ev = self.query(http, s, hash).await?.event(now)?;
                let id = ev.object_id.clone().unwrap_or_default();
                ev.id = format!("{id}.chargeback");
                ev.kind = "payment.chargeback".into();
                return Ok(vec![ev]);
            }
            let p = self.query(http, s, hint).await?;
            let mut out = vec![p.event(now)?];
            out.extend(p.refund_events(now));
            Ok(out)
        })
    }

    fn fetch<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        object_id: &'a str,
        now: i64,
    ) -> BoxFut<'a, Result<ProviderEvent, AdapterError>> {
        Box::pin(async move { self.query(http, s, object_id).await?.event(now) })
    }

    fn map(&self, ev: &ProviderEvent) -> Option<Outcome> {
        let (kind, key) = match ev.kind.as_str() {
            "payment.CO" => (OutcomeKind::Paid { period: None }, None),
            "payment.PE" => (OutcomeKind::Pending, None),
            "payment.CA" => (
                OutcomeKind::Declined {
                    reason: "cancelled".into(),
                },
                None,
            ),
            "payment.chargeback" => (
                OutcomeKind::Reversal(Reversal::Chargeback),
                ev.object_id.as_ref().map(|h| format!("cb.{h}")),
            ),
            "refund.CO" => (
                OutcomeKind::Reversal(Reversal::Refund),
                ev.object_id.clone(),
            ),
            // an open page is nothing yet
            _ => return None,
        };
        let mut o = Outcome::of(ev, kind);
        o.key = key;
        Some(o)
    }

    fn cancel_recurring<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a Checkout,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        // nothing recurs at EBANX: there is nothing to end
        Box::pin(async { Ok(()) })
    }

    /// The checkout's payment hash (its chargebacks' keys are `cb.`, its refunds' ids short).
    fn refund_target<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _period: Option<&'a str>,
        objects: &'a [String],
        _now: i64,
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async move {
            super::one_payment(objects, |o| {
                o.len() >= 32 && o.bytes().all(|b| b.is_ascii_hexdigit())
            })
        })
    }

    fn refund<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        payment: &'a str,
        cents: i64,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async move {
            let hash = clean_id(Some(payment)).ok_or(AdapterError::Unsupported(
                "an EBANX refund names a payment hash",
            ))?;
            // EBANX's refund takes the amount as a decimal string in the payment's currency;
            // our code for it makes a repeated request the same refund (EBANX refuses a code twice)
            let code: String = format!("{}-r{cents}", c.provider_ref)
                .chars()
                .take(40)
                .collect();
            let fields = JsonObject::new()
                .str("operation", "request")
                .str("hash", &hash)
                .str("amount", &decimal_text(cents, &c.currency))
                .str("merchant_refund_code", &code)
                .str("description", "Azlin Storage refund");
            self.post(http, s, "refund", fields).await.map(|_| ())
        })
    }
}
