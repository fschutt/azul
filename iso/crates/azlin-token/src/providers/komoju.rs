//! KOMOJU (https://docs.komoju.com, read 2026-10-17): Japan's konbini, PayPay, au PAY, Merpay,
//! Pay-easy, Paidy and bank transfer (and wallets elsewhere in Asia) through KOMOJU's hosted page,
//! opened in the system browser. Its hosted page asks the payer everything a method needs (a
//! konbini's name and phone); our request names the amount, the currency, the method and our
//! reference only, so no payer identity passes through us at all.
//!
//! Requests: `https://komoju.com/api/v1` with HTTP Basic authentication (the secret key as the
//! user, no password), the API version pinned (`X-KOMOJU-API-VERSION: 2025-01-28`) and every POST
//! idempotent for a day (`X-KOMOJU-IDEMPOTENCY`). A session (`POST /sessions`) answers its
//! `session_url`; its payment then goes `pending` (a redirect method), `authorized` (a konbini
//! voucher waiting for the cash, or a card held), `captured` (the money), `cancelled`, `expired`
//! or `refunded`. Webhooks carry the payment and are signed with `X-Komoju-Signature`, the hex
//! HMAC-SHA256 of the raw body under the webhook's secret token.
//! KOMOJU sells only one-off payments here (its subscriptions take cards only): a monthly plan is
//! not offered through it.

use serde::Deserialize;
use serde_json::Value;

use super::{
    clean_currency, clean_id, clean_ref, ids, AdapterError, BoxFut, Checkout, Http, HttpRequest,
    JsonObject, Outcome, OutcomeKind, ProviderAdapter, ProviderEvent, Reversal, Secrets, Session,
    SessionRequest, Surface, SurfaceKind, Verified, WebhookError, USER_AGENT,
};
use crate::Request;

/// KOMOJU's API, for test and live keys alike (the key decides).
pub const API: &str = "https://komoju.com/api/v1";
/// The API version every request names.
pub const VERSION: &str = "2025-01-28";
/// How long a session stays payable (KOMOJU's own limit is a day).
const SESSION_SECS: i64 = 24 * 3600;

/// The hex HMAC-SHA256 of a webhook body under `secret`: what `X-Komoju-Signature` carries.
pub fn signature(secret: &str, body: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::hmac_sha256(secret.as_bytes(), body))
}

/// The error code of a KOMOJU error (`{"error": {"code": "invalid_parameter", ..}}`): the code
/// only, since the message may repeat what was sent.
fn code_of(body: &Value) -> Option<String> {
    clean_id(
        body.get("error")
            .and_then(|e| e.get("code"))
            .and_then(Value::as_str),
    )
}

/// A payment as we read it: no field for the customer, the e-mail or the card, so they are
/// dropped while parsing.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Payment {
    id: Option<String>,
    resource: Option<String>,
    status: Option<String>,
    amount: Option<i64>,
    currency: Option<String>,
    external_order_num: Option<String>,
    session: Option<String>,
    metadata: Option<Meta>,
    refunds: Vec<RefundObj>,
    payment_details: Option<Details>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Meta {
    provider_ref: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct RefundObj {
    id: Option<String>,
    amount: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Details {
    /// The method (`konbini`, `paypay`).
    #[serde(rename = "type")]
    kind: Option<String>,
    /// Why a payment failed, where KOMOJU says (`insufficient_funds`).
    failure_reason: Option<String>,
}

/// A session read back: its status, and its payment once the payer made one.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SessionObj {
    id: Option<String>,
    status: Option<String>,
    session_url: Option<String>,
    expires_at: Option<String>,
    external_order_num: Option<String>,
    payment: Option<Payment>,
}

/// A webhook's envelope (`{"id", "type", "resource": "event", "data", "created_at"}`).
#[derive(Debug, Deserialize)]
struct Envelope {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    data: Payment,
    #[serde(default)]
    created_at: Option<String>,
}

/// `p` as the adapters' neutral event: `payment.<status>`, a refund's own when `refund` names one.
fn event_of(id: &str, created_at: i64, kind: &str, p: &Payment) -> ProviderEvent {
    let payment = clean_id(p.id.as_deref());
    let refund = p.refunds.last();
    let refund_id = refund.and_then(|r| clean_id(r.id.as_deref()));
    let refunding = kind.starts_with("payment.refund");
    let amount = if refunding {
        refund.and_then(|r| r.amount)
    } else {
        p.amount
    };
    let object = if refunding {
        refund_id.clone().or_else(|| payment.clone())
    } else {
        payment.clone()
    };
    ProviderEvent {
        id: id.to_string(),
        created_at,
        kind: kind.to_string(),
        object_id: object,
        provider_ref: clean_ref(p.metadata.as_ref().and_then(|m| m.provider_ref.as_deref()))
            .or_else(|| clean_ref(p.external_order_num.as_deref())),
        objects: ids([
            payment.as_deref(),
            clean_id(p.session.as_deref()).as_deref(),
            refund_id.as_deref(),
        ]),
        payment,
        mandate: None,
        amount_cents: amount,
        currency: clean_currency(p.currency.as_deref()),
        settled_eur: None,
        reason: clean_id(
            p.payment_details
                .as_ref()
                .and_then(|d| d.failure_reason.as_deref()),
        ),
        reason_text: None,
        country: None,
        unpaid: false,
    }
}

/// The KOMOJU adapter; `id` is `komoju`, or `fake-komoju` against the local stand-in.
pub struct Komoju {
    id: &'static str,
    /// The API's base (`https://komoju.com/api/v1`, or the fake's), no trailing slash.
    api: String,
}

impl Komoju {
    pub fn new(id: &'static str, api: &str) -> Komoju {
        Komoju {
            id,
            api: api.trim_end_matches('/').to_string(),
        }
    }

    /// One call: Basic authentication, the pinned version, a POST's idempotency key.
    async fn send(
        &self,
        http: &dyn Http,
        s: &Secrets,
        method: &'static str,
        path: &str,
        body: Option<String>,
        key: Option<String>,
    ) -> Result<Value, AdapterError> {
        let mut headers = vec![
            (
                "Authorization",
                format!(
                    "Basic {}",
                    azlin_proto::b64(format!("{}:", s.secret_key.expose()).as_bytes())
                ),
            ),
            ("X-KOMOJU-API-VERSION", VERSION.to_string()),
            ("User-Agent", USER_AGENT.to_string()),
        ];
        if let Some(k) = key {
            headers.push(("X-KOMOJU-IDEMPOTENCY", k));
        }
        let url = format!("{}{path}", self.api);
        let bytes = body.map(String::into_bytes);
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

    /// The payment `id` (a 404 for an id that is no payment).
    async fn payment(
        &self,
        http: &dyn Http,
        s: &Secrets,
        id: &str,
    ) -> Result<Payment, AdapterError> {
        let v = self
            .send(http, s, "GET", &format!("/payments/{id}"), None, None)
            .await?;
        serde_json::from_value(v).map_err(AdapterError::answer)
    }
}

impl ProviderAdapter for Komoju {
    fn id(&self) -> &'static str {
        self.id
    }

    fn routes_of(&self) -> Option<&'static str> {
        Some("komoju")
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

    /// The hosted page of a test merchant (`https://komoju.com/sessions/...`); the live one is
    /// configuration.
    fn sandbox_page_hosts(&self) -> &'static [&'static str] {
        &["komoju.com"]
    }

    fn can_show(&self, surface: SurfaceKind) -> bool {
        surface == SurfaceKind::Browser
    }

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
                    "KOMOJU's hosted page opens in the browser only",
                ));
            }
            let method = req.provider_type;
            if method.is_empty()
                || !method
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return Err(AdapterError::Unsupported("not a KOMOJU payment type"));
            }
            let meta = JsonObject::new()
                .str("provider_ref", req.provider_ref)
                .end();
            let types = serde_json::to_string(&[method]).unwrap_or_default();
            let ttl = (req.expires_at - req.now).clamp(60, SESSION_SECS);
            let body = JsonObject::new()
                .raw("amount", &req.amount_cents.to_string())
                .str("currency", &req.currency.to_ascii_uppercase())
                .str("return_url", req.success_url)
                .raw("payment_types", &types)
                .str("external_order_num", req.provider_ref)
                .raw("metadata", &meta)
                .raw("expires_in_seconds", &ttl.to_string())
                .end();
            let v = self
                .send(
                    http,
                    s,
                    "POST",
                    "/sessions",
                    Some(body),
                    Some(format!("{}/session", req.provider_ref)),
                )
                .await?;
            let o: SessionObj = serde_json::from_value(v).map_err(AdapterError::answer)?;
            let id = clean_id(o.id.as_deref())
                .ok_or_else(|| AdapterError::Answer("a session without an id".into()))?;
            let url = o
                .session_url
                .ok_or_else(|| AdapterError::Answer("no session_url".into()))?;
            let expires_at = o
                .expires_at
                .as_deref()
                .and_then(azlin_proto::time::parse_iso)
                .unwrap_or(req.now + ttl);
            Ok(Session {
                session_id: id.clone(),
                surface: Surface::Browser { url },
                expires_at,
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
                "KOMOJU's hosted page has one surface, the browser",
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
            let id =
                clean_id(Some(session_id)).ok_or(AdapterError::Unsupported("not a session id"))?;
            match self
                .send(
                    http,
                    s,
                    "POST",
                    &format!("/sessions/{id}/cancel"),
                    Some("{}".into()),
                    Some(format!("{id}/cancel")),
                )
                .await
            {
                Ok(_) => Ok(()),
                Err(e) if e.retryable() => Err(e),
                // a completed session cannot be cancelled: its payment's webhook decides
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
        if s.webhook_secrets.is_empty() {
            return Err(WebhookError::NotConfigured);
        }
        let given = req
            .header("x-komoju-signature")
            .map(|h| h.trim().to_ascii_lowercase())
            .ok_or(WebhookError::BadSignature)?;
        let ok = s.webhook_secrets.iter().any(|secret| {
            azlin_proto::ct_eq(
                signature(secret.expose(), &req.body).as_bytes(),
                given.as_bytes(),
            )
        });
        if !ok {
            return Err(WebhookError::BadSignature);
        }
        let e: Envelope = serde_json::from_slice(&req.body).map_err(WebhookError::malformed)?;
        let id =
            clean_id(Some(&e.id)).ok_or_else(|| WebhookError::Malformed("an event id".into()))?;
        // `ping` (the endpoint's test) and what is not about a payment change nothing
        if !e.kind.starts_with("payment.")
            || e.data.resource.as_deref().is_some_and(|r| r != "payment")
        {
            return Ok(Verified::default());
        }
        // K5: an event without a time that reads is malformed: dated `now`, it was always
        // inside the replay window, so an old event replayed counted as fresh
        let created = e
            .created_at
            .as_deref()
            .and_then(azlin_proto::time::parse_iso)
            .ok_or_else(|| WebhookError::Malformed("the event's created_at".into()))?;
        Ok(Verified {
            events: vec![event_of(&id, created, &e.kind, &e.data)],
            hints: Vec::new(),
        })
    }

    /// A session (the reconcile's read: its payment once there is one) or a payment.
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
            match self
                .send(http, s, "GET", &format!("/sessions/{id}"), None, None)
                .await
            {
                Ok(v) => {
                    let o: SessionObj = serde_json::from_value(v).map_err(AdapterError::answer)?;
                    let status = o.status.clone().unwrap_or_default();
                    let mut p = o.payment.unwrap_or_default();
                    p.session = p.session.or(o.id.clone());
                    p.external_order_num = p.external_order_num.or(o.external_order_num.clone());
                    let kind = match (status.as_str(), p.status.as_deref()) {
                        (_, Some(st)) => format!("payment.{st}"),
                        ("cancelled", None) => "payment.cancelled".to_string(),
                        _ => format!("session.{status}"),
                    };
                    Ok(event_of(&format!("fetch:{id}.{kind}"), now, &kind, &p))
                }
                Err(AdapterError::Refused { status: 404, .. }) => {
                    let p = self.payment(http, s, &id).await?;
                    let kind = format!("payment.{}", p.status.clone().unwrap_or_default());
                    Ok(event_of(&format!("fetch:{id}.{kind}"), now, &kind, &p))
                }
                Err(e) => Err(e),
            }
        })
    }

    fn map(&self, ev: &ProviderEvent) -> Option<Outcome> {
        let reason = || ev.reason.clone().unwrap_or_else(|| "failed".into());
        let (kind, key) = match ev.kind.as_str() {
            "payment.captured" => (OutcomeKind::Paid { period: None }, None),
            // a voucher issued or a redirect started: the money is not there yet
            "payment.authorized" | "payment.pending" => (OutcomeKind::Pending, None),
            "payment.failed" => (
                OutcomeKind::Failed { reason: reason() },
                ev.object_id.clone(),
            ),
            "payment.cancelled" => (
                OutcomeKind::Declined {
                    reason: "cancelled".into(),
                },
                None,
            ),
            "payment.expired" => (OutcomeKind::Expired, None),
            "payment.refund.created" | "payment.refunded" => (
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
        // nothing recurs at KOMOJU here: there is nothing to end
        Box::pin(async { Ok(()) })
    }

    /// The checkout's one payment: its objects are its session, its payment and its refunds, all
    /// ids without a prefix, so each is asked whether it is a payment.
    fn refund_target<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        period: Option<&'a str>,
        objects: &'a [String],
        _now: i64,
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async move {
            if let Some(p) = period {
                return Ok(Some(p.to_string()));
            }
            let mut found = Vec::new();
            for o in objects {
                match self.payment(http, s, o).await {
                    Ok(p) if p.status.as_deref() == Some("captured") => found.push(o.clone()),
                    Ok(_) | Err(AdapterError::Refused { status: 404, .. }) => {}
                    Err(e) => return Err(e),
                }
            }
            super::one_payment(&found, |_| true)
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
            let id = clean_id(Some(payment))
                .ok_or(AdapterError::Unsupported("a KOMOJU refund names a payment"))?;
            let body = JsonObject::new()
                .raw("amount", &cents.to_string())
                .str("description", "Azlin Storage refund")
                .end();
            let key = format!("{}/refund/{id}/{cents}", c.provider_ref);
            self.send(
                http,
                s,
                "POST",
                &format!("/payments/{id}/refund"),
                Some(body),
                Some(key),
            )
            .await
            .map(|_| ())
        })
    }
}
