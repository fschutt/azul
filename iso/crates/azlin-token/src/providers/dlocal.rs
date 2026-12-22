//! dLocal (https://docs.dlocal.com, read 2026-10-17): cross-border pay-ins in the payer's own
//! currency through dLocal's hosted checkout (`payment_method_flow: REDIRECT`), shown in the
//! system browser only: dLocal does not support its pages in a webview or an iframe
//! (https://docs.dlocal.com/docs/embedding-dlocal-payment-pages).
//!
//! Its payments API wants the payer's name, email and national id (`document`) in our request,
//! the REDIRECT flow included (https://docs.dlocal.com/reference/create-payment: `payer`
//! required, with `name`, `email` and `document`). The app asks the payer for exactly those
//! (the route's `request_data`), and this adapter writes them into that one request and nowhere
//! else: they are not in the session, the event, a log line or an error. dLocal's
//! notifications carry the whole payment object, payer included; it is parsed into a struct
//! without fields for the payer.
//!
//! Every request is signed (https://docs.dlocal.com/reference/payins-security): `X-Login`,
//! `X-Trans-Key`, `X-Date`, `X-Version: 2.1` and `Authorization: V2-HMAC-SHA256, Signature:` the
//! hex HMAC-SHA256 under the secret key of `X-Login + X-Date + body`; its notifications are
//! signed the same way with our login and the notification's own date.
//! dLocal tells the euros a payment became only in its settlement reports (SFTP or email): the
//! operator imports them (`azctl payments import-settlement dlocal <file>`).

use serde::Deserialize;
use serde_json::Value;

use azul_pay_methods::currency::{decimal_text, parse_decimal};

use super::{
    clean_currency, clean_id, clean_ref, ids, AdapterError, BoxFut, Checkout, Http, HttpRequest,
    JsonObject, Outcome, OutcomeKind, ProviderAdapter, ProviderEvent, Reversal, Secrets, Session,
    SessionRequest, Surface, SurfaceKind, Verified, WebhookError, USER_AGENT,
};
use crate::Request;

pub const SANDBOX_API: &str = "https://sandbox.dlocal.com";
pub const LIVE_API: &str = "https://api.dlocal.com";
/// The API version every request names (`X-Version`).
pub const VERSION: &str = "2.1";
/// How long a hosted checkout stays open when the answer does not say.
const CHECKOUT_SECS: i64 = 24 * 3600;
/// The longest description dLocal shows.
const MAX_DESCRIPTION: usize = 100;

/// The hex HMAC-SHA256 under `secret` of `login + date + body`: what dLocal's `Authorization`
/// carries after `V2-HMAC-SHA256, Signature: `, both ways.
pub fn signature(secret: &str, login: &str, date: &str, body: &[u8]) -> String {
    let mut msg = Vec::with_capacity(login.len() + date.len() + body.len());
    msg.extend_from_slice(login.as_bytes());
    msg.extend_from_slice(date.as_bytes());
    msg.extend_from_slice(body);
    azlin_proto::hex(&azlin_proto::hmac_sha256(secret.as_bytes(), &msg))
}

/// `X-Date` of `now`: ISO 8601 in UTC with milliseconds (`2026-10-06T03:00:00.000Z`).
fn x_date(now: i64) -> String {
    azlin_proto::time::rfc3339_millis(now)
}

/// The error code of a dLocal error body (`{"code": 5000, "message": ..}`): the code only.
fn code_of(body: &Value) -> Option<String> {
    match body.get("code")? {
        Value::Number(n) => clean_id(Some(&n.to_string())),
        Value::String(s) => clean_id(Some(s)),
        _ => None,
    }
}

/// A payment or a refund as we read it from an answer or a notification: no field for the payer,
/// the card or the bank account, so they are dropped while parsing.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Object {
    id: Option<String>,
    status: Option<String>,
    status_code: Option<Value>,
    /// dLocal's fixed sentence for the status code ("Insufficient amount.").
    status_detail: Option<String>,
    amount: Option<Value>,
    currency: Option<String>,
    order_id: Option<String>,
    /// A refund names its payment.
    payment_id: Option<String>,
    redirect_url: Option<String>,
}

impl Object {
    fn amount_minor(&self) -> Option<i64> {
        let currency = clean_currency(self.currency.as_deref())?;
        let text = match self.amount.as_ref()? {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            _ => return None,
        };
        parse_decimal(&text, &currency)
    }

    fn reason(&self) -> Option<String> {
        match self.status_code.as_ref()? {
            Value::Number(n) => clean_id(Some(&n.to_string())),
            Value::String(s) => clean_id(Some(s)),
            _ => None,
        }
    }
}

/// `o` as the adapters' neutral event, at `created_at`: a refund (it names its payment) or a
/// payment, by its status (`payment.PAID`, `refund.SUCCESS`).
fn event_of(o: &Object, created_at: i64, prefix: &str) -> Result<ProviderEvent, WebhookError> {
    let id = clean_id(o.id.as_deref())
        .ok_or_else(|| WebhookError::Malformed("an object without an id".into()))?;
    let status = clean_id(o.status.as_deref()).unwrap_or_default();
    let refund = o.payment_id.is_some();
    let kind = if refund { "refund" } else { "payment" };
    let payment = if refund {
        clean_id(o.payment_id.as_deref())
    } else {
        Some(id.clone())
    };
    Ok(ProviderEvent {
        id: format!("{prefix}{id}.{status}"),
        created_at,
        kind: format!("{kind}.{status}"),
        object_id: Some(id.clone()),
        provider_ref: clean_ref(o.order_id.as_deref()),
        objects: ids([Some(id.as_str()), payment.as_deref()]),
        payment,
        mandate: None,
        amount_cents: o.amount_minor(),
        currency: clean_currency(o.currency.as_deref()),
        settled_eur: None,
        reason: o.reason(),
        reason_text: super::decline_text(o.status_detail.as_deref()),
        country: None,
        unpaid: false,
    })
}

/// The dLocal adapter; `id` is `dlocal`, or `fake-dlocal` against the local stand-in.
pub struct DLocal {
    id: &'static str,
    /// The API's base (`https://api.dlocal.com`, the sandbox's, or the fake's), no trailing slash.
    api: String,
}

impl DLocal {
    pub fn new(id: &'static str, api: &str) -> DLocal {
        DLocal {
            id,
            api: api.trim_end_matches('/').to_string(),
        }
    }

    /// One signed call: `body` is the JSON text exactly as it is signed and sent.
    async fn send(
        &self,
        http: &dyn Http,
        s: &Secrets,
        method: &'static str,
        path: &str,
        body: Option<String>,
        now: i64,
    ) -> Result<Value, AdapterError> {
        let trans_key = s.trans_key.as_ref().map(|t| t.expose().as_str());
        let login = s.login.as_ref().map(|l| l.expose().as_str());
        let (Some(login), Some(trans_key)) = (login, trans_key) else {
            return Err(AdapterError::Unsupported(
                "dLocal needs its X-Login and X-Trans-Key",
            ));
        };
        let date = x_date(now);
        let bytes = body.map(String::into_bytes);
        let sig = signature(
            s.secret_key.expose(),
            login,
            &date,
            bytes.as_deref().unwrap_or_default(),
        );
        let headers = vec![
            ("X-Date", date),
            ("X-Login", login.to_string()),
            ("X-Trans-Key", trans_key.to_string()),
            ("X-Version", VERSION.to_string()),
            ("User-Agent", USER_AGENT.to_string()),
            ("Authorization", format!("V2-HMAC-SHA256, Signature: {sig}")),
        ];
        let url = format!("{}{path}", self.api);
        let req = HttpRequest {
            method,
            url: &url,
            content_type: bytes.as_ref().map(|_| "application/json"),
            body: bytes,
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
        match reply.status {
            200..=299 => Ok(v),
            429 | 500..=599 => Err(AdapterError::Unavailable {
                status: reply.status,
            }),
            status => Err(AdapterError::Refused {
                status,
                code: code_of(&v).unwrap_or_else(|| "unknown".into()),
            }),
        }
    }
}

impl ProviderAdapter for DLocal {
    fn id(&self) -> &'static str {
        self.id
    }

    fn routes_of(&self) -> Option<&'static str> {
        Some("dlocal")
    }

    /// Its sandbox's hosted checkout (`https://sandbox.dlocal.com/collect/...`); the live one is
    /// configuration.
    fn sandbox_page_hosts(&self) -> &'static [&'static str] {
        &["sandbox.dlocal.com"]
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

    /// One payment per checkout: dLocal's subscriptions save cards only, and a monthly plan is
    /// not offered through it.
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
                    "dLocal's checkout opens in the browser only",
                ));
            }
            let payer = req.payer.ok_or(AdapterError::Unsupported(
                "dLocal needs the payer's name, email and national id",
            ))?;
            let (Some(name), Some(email), Some(document)) = (
                payer.name.as_deref(),
                payer.email.as_deref(),
                payer.national_id.as_deref(),
            ) else {
                return Err(AdapterError::Unsupported(
                    "dLocal needs the payer's name, email and national id",
                ));
            };
            let method = req.provider_type;
            if method.is_empty()
                || !method
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Err(AdapterError::Unsupported("not a dLocal payment method id"));
            }
            let description: String = req.description.chars().take(MAX_DESCRIPTION).collect();
            let payer_json = JsonObject::new()
                .str("name", name)
                .str("email", email)
                .str("document", document)
                .end();
            // written by hand so the amount is the exact decimal, never a float
            let body = JsonObject::new()
                .raw("amount", &decimal_text(req.amount_cents, req.currency))
                .str("currency", &req.currency.to_ascii_uppercase())
                .str("country", &req.country.to_ascii_uppercase())
                .str("payment_method_id", method)
                .str("payment_method_flow", "REDIRECT")
                .raw("payer", &payer_json)
                .str("order_id", req.provider_ref)
                .str("description", &description)
                .str("callback_url", req.success_url)
                .end();
            let v = self
                .send(http, s, "POST", "/payments", Some(body), req.now)
                .await?;
            let o: Object = serde_json::from_value(v).map_err(AdapterError::answer)?;
            let id = clean_id(o.id.as_deref())
                .ok_or_else(|| AdapterError::Answer("a payment without an id".into()))?;
            let url = o
                .redirect_url
                .ok_or_else(|| AdapterError::Answer("no redirect_url".into()))?;
            Ok(Session {
                session_id: id.clone(),
                surface: Surface::Browser { url },
                expires_at: req.now + CHECKOUT_SECS,
                objects: vec![id],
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
                "dLocal's checkout has one surface, the browser",
            ))
        })
    }

    fn expire_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        session_id: &'a str,
        now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async move {
            let id =
                clean_id(Some(session_id)).ok_or(AdapterError::Unsupported("not a payment id"))?;
            match self
                .send(
                    http,
                    s,
                    "POST",
                    &format!("/payments/{id}/cancel"),
                    None,
                    now,
                )
                .await
            {
                Ok(_) => Ok(()),
                Err(e) if e.retryable() => Err(e),
                // a paid payment cannot be cancelled: the notification approves it
                Err(_) => Err(AdapterError::Refused {
                    status: 409,
                    code: "session_complete".into(),
                }),
            }
        })
    }

    fn verify_webhook(
        &self,
        req: &Request,
        s: &Secrets,
        _now: i64,
    ) -> Result<Verified, WebhookError> {
        let login = s
            .login
            .as_ref()
            .map(|l| l.expose().as_str())
            .ok_or(WebhookError::NotConfigured)?;
        if s.webhook_secrets.is_empty() {
            return Err(WebhookError::NotConfigured);
        }
        let date = req.header("x-date").ok_or(WebhookError::BadSignature)?;
        let given = req
            .header("authorization")
            .and_then(|h| h.split_once("Signature:"))
            .map(|(_, sig)| sig.trim().to_ascii_lowercase())
            .ok_or(WebhookError::BadSignature)?;
        let ok = s.webhook_secrets.iter().any(|secret| {
            azlin_proto::ct_eq(
                signature(secret.expose(), login, date, &req.body).as_bytes(),
                given.as_bytes(),
            )
        });
        if !ok {
            return Err(WebhookError::BadSignature);
        }
        // the delivery's own time: dLocal retries a notification for days, each delivery signed
        let created = azlin_proto::time::parse_iso(date)
            .ok_or_else(|| WebhookError::Malformed("X-Date".into()))?;
        let o: Object = serde_json::from_slice(&req.body).map_err(WebhookError::malformed)?;
        Ok(Verified {
            events: vec![event_of(&o, created, "")?],
            hints: Vec::new(),
        })
    }

    fn fetch<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        object_id: &'a str,
        now: i64,
    ) -> BoxFut<'a, Result<ProviderEvent, AdapterError>> {
        Box::pin(async move {
            let id =
                clean_id(Some(object_id)).ok_or(AdapterError::Unsupported("not an object id"))?;
            let path = if id.starts_with("REF") {
                format!("/refunds/{id}")
            } else {
                format!("/payments/{id}")
            };
            let v = self.send(http, s, "GET", &path, None, now).await?;
            let o: Object = serde_json::from_value(v).map_err(AdapterError::answer)?;
            event_of(&o, now, "fetch:").map_err(AdapterError::answer)
        })
    }

    fn map(&self, ev: &ProviderEvent) -> Option<Outcome> {
        let reason = || ev.reason.clone().unwrap_or_else(|| "rejected".into());
        let (kind, key) = match ev.kind.as_str() {
            "payment.PAID" => (OutcomeKind::Paid { period: None }, None),
            "payment.AUTHORIZED" | "payment.VERIFIED" => (OutcomeKind::Authorized, None),
            "payment.PENDING" => (OutcomeKind::Pending, None),
            "payment.REJECTED" | "payment.CANCELLED" => {
                (OutcomeKind::Declined { reason: reason() }, None)
            }
            "payment.EXPIRED" => (OutcomeKind::Expired, None),
            "payment.CHARGEBACK" => (
                OutcomeKind::Reversal(Reversal::Chargeback),
                ev.object_id.as_ref().map(|id| format!("cb.{id}")),
            ),
            "refund.SUCCESS" => (
                OutcomeKind::Reversal(Reversal::Refund),
                ev.object_id.clone(),
            ),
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
        // nothing recurs at dLocal: there is nothing to end
        Box::pin(async { Ok(()) })
    }

    /// The checkout's one payment (its refunds are `REF...`, its chargebacks' keys `cb.`).
    fn refund_target<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _period: Option<&'a str>,
        objects: &'a [String],
        _now: i64,
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async move {
            super::one_payment(objects, |o| !o.starts_with("REF") && !o.starts_with("cb."))
        })
    }

    fn refund<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        payment: &'a str,
        cents: i64,
        now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async move {
            let id = clean_id(Some(payment))
                .ok_or(AdapterError::Unsupported("a dLocal refund names a payment"))?;
            // our id of the refund: the books find it, and the same request twice is one refund
            let order = format!("{}-r{cents}", c.provider_ref);
            let body = JsonObject::new()
                .str("payment_id", &id)
                .raw("amount", &decimal_text(cents, &c.currency))
                .str("currency", &c.currency.to_ascii_uppercase())
                .str("order_refund_id", &order)
                .end();
            self.send(http, s, "POST", "/refunds", Some(body), now)
                .await
                .map(|_| ())
        })
    }
}
