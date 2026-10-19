//! GoCardless, API version [`VERSION`] (https://docs.gocardless.com/docs/api-reference/making-requests,
//! read 2026-10-15): SEPA Direct Debit for the monthly plans and the prepaid periods.
//!
//! A checkout is one Billing Request (https://docs.gocardless.com/docs/api-reference/billing-request)
//! with a mandate request of the route's scheme (`sepa_core`, or Bacs, Autogiro, Betalingsservice,
//! BECS, PAD, ACH in their currencies) and a subscription request, shown through a Billing Request
//! Flow (its hosted `authorisation_url`, valid 7 days). GoCardless collects every debit itself and
//! sends the SEPA pre-notifications, so we never need the payer's email. A recurring plan is a
//! monthly subscription starting after the free month; a prepaid period is one debit of the whole
//! amount, a subscription of `count: 1` (the Billing Request's instalment schedules take USD and
//! CAD only).
//!
//! Webhooks (https://docs.gocardless.com/docs/api-reference/webhooks): a batch `{"events": [..]}`,
//! `Webhook-Signature` the hex HMAC-SHA256 of the raw body under the endpoint secret, answered
//! with 498 when it does not verify. The signature has no time, so replays are refused by the
//! payment side (each event id once, the event's `created_at` inside the window).

use serde::Deserialize;
use serde_json::{json, Value};

use super::{
    call, clean_currency, clean_id, clean_ref, ids, AdapterError, BoxFut, Call, Checkout, Http,
    Outcome, OutcomeKind, ProviderAdapter, ProviderEvent, RefMeta, Reversal, Secrets, Session,
    SessionRequest, Surface, SurfaceKind, Verified, WebhookError,
};
use crate::Request;

pub const LIVE_API: &str = "https://api.gocardless.com";
pub const SANDBOX_API: &str = "https://api-sandbox.gocardless.com";
/// The one API version (`GoCardless-Version`).
pub const VERSION: &str = "2015-07-06";
/// The most events one webhook may carry; more is not GoCardless.
pub const MAX_EVENTS: usize = 250;
/// How long a Billing Request Flow lasts when the answer does not say.
const FLOW_SECS: i64 = 7 * 86_400;
/// The longest subscription name GoCardless takes.
const MAX_NAME: usize = 100;

/// The `Webhook-Signature` GoCardless would send for `body` under `secret`.
pub fn sign(secret: &str, body: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::hmac_sha256(secret.as_bytes(), body))
}

/// The error code of a GoCardless error body: the first error's `reason`, else the `type`.
fn code_of(body: &Value) -> Option<String> {
    let e = body.get("error")?;
    let reason = e
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(|x| x.get("reason"))
        .and_then(Value::as_str);
    clean_id(reason).or_else(|| clean_id(e.get("type").and_then(Value::as_str)))
}

/// The resource an idempotent create made before (`idempotent_creation_conflict`).
fn conflicting(e: &Value) -> Option<String> {
    let errors = e.get("error")?.get("errors")?.as_array()?;
    errors
        .iter()
        .filter(|x| x.get("reason").and_then(Value::as_str) == Some("idempotent_creation_conflict"))
        .find_map(|x| clean_id(x.get("links")?.get("conflicting_resource_id")?.as_str()))
}

#[derive(Debug, Deserialize)]
struct Batch {
    events: Vec<Event>,
}

/// An event as we read it: the links and codes, never `details.description` (free text that may
/// name the payer) and never a customer.
#[derive(Debug, Deserialize)]
struct Event {
    id: String,
    created_at: String,
    resource_type: String,
    action: String,
    #[serde(default)]
    links: Links,
    #[serde(default)]
    details: Details,
    #[serde(default)]
    metadata: Option<RefMeta>,
    #[serde(default)]
    resource_metadata: Option<RefMeta>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Links {
    billing_request: Option<String>,
    mandate_request_mandate: Option<String>,
    subscription_request_subscription: Option<String>,
    instalment_schedule_request_instalment_schedule: Option<String>,
    payment_request_payment: Option<String>,
    payment: Option<String>,
    mandate: Option<String>,
    subscription: Option<String>,
    instalment_schedule: Option<String>,
    refund: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Details {
    cause: Option<String>,
    reason_code: Option<String>,
}

/// A resource read back (`GET /payments/{id}`, ...): what we need of it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Resource {
    id: Option<String>,
    status: Option<String>,
    amount: Option<i64>,
    /// The currency of `amount` (`GBP`).
    currency: Option<String>,
    /// The exchange of a payment or refund in another currency than the payout's
    /// (https://developer.gocardless.com/api-reference/#core-endpoints-payments, `fx`).
    fx: Option<Fx>,
    created_at: Option<String>,
    metadata: Option<RefMeta>,
    links: Links,
    authorisation_url: Option<String>,
    expires_at: Option<String>,
}

/// The `fx` of a resource: its amount in the payout currency once it was paid out. Before that
/// GoCardless only estimates a rate, which never counts as the euros of the books.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Fx {
    fx_currency: Option<String>,
    fx_amount: Option<i64>,
}

/// An amount a resource read back says, in its currency's minor unit (GoCardless counts in it).
#[derive(Debug, Clone, Default)]
struct Money {
    amount: Option<i64>,
    currency: Option<String>,
    /// The euros it was paid out as.
    settled_eur: Option<i64>,
}

/// The neutral event of `resource_type`.`action` with these links.
fn event_of(
    id: &str,
    created_at: i64,
    resource: &str,
    action: &str,
    l: &Links,
    provider_ref: Option<String>,
    reason: Option<String>,
    money: Money,
) -> ProviderEvent {
    let object = match resource {
        "billing_requests" => l.billing_request.as_deref(),
        "payments" => l.payment.as_deref(),
        "mandates" => l.mandate.as_deref(),
        "subscriptions" => l.subscription.as_deref(),
        "refunds" => l.refund.as_deref(),
        "instalment_schedules" => l.instalment_schedule.as_deref(),
        _ => None,
    };
    let mandate = l
        .mandate_request_mandate
        .as_deref()
        .or(l.mandate.as_deref());
    ProviderEvent {
        id: id.to_string(),
        created_at,
        kind: format!("{resource}.{action}"),
        object_id: clean_id(object),
        provider_ref,
        objects: ids([
            l.billing_request.as_deref(),
            l.mandate_request_mandate.as_deref(),
            l.subscription_request_subscription.as_deref(),
            l.instalment_schedule_request_instalment_schedule.as_deref(),
            l.payment_request_payment.as_deref(),
            l.payment.as_deref(),
            l.mandate.as_deref(),
            l.subscription.as_deref(),
            l.instalment_schedule.as_deref(),
            l.refund.as_deref(),
        ]),
        payment: clean_id(
            l.payment
                .as_deref()
                .or(l.payment_request_payment.as_deref()),
        ),
        mandate: clean_id(mandate),
        amount_cents: money.amount,
        currency: money.currency,
        settled_eur: money.settled_eur,
        reason,
        // GoCardless's descriptions may name the payer: none is read
        reason_text: None,
        country: None,
        unpaid: false,
    }
}

/// The GoCardless adapter; `id` is `gocardless`, or `fake-gocardless` against the local stand-in.
pub struct GoCardless {
    id: &'static str,
    /// The API's base (live, sandbox or the fake's), no trailing slash.
    api: String,
}

impl GoCardless {
    pub fn new(id: &'static str, api: &str) -> GoCardless {
        GoCardless {
            id,
            api: api.trim_end_matches('/').to_string(),
        }
    }

    async fn send(
        &self,
        http: &dyn Http,
        s: &Secrets,
        method: &'static str,
        path: &str,
        body: Option<Value>,
        key: Option<String>,
    ) -> Result<Value, AdapterError> {
        let mut headers = vec![("GoCardless-Version", VERSION.to_string())];
        if let Some(k) = key {
            headers.push(("Idempotency-Key", k));
        }
        let body = body.map(|b| serde_json::to_vec(&b).unwrap_or_default());
        let content_type = body.as_ref().map(|_| "application/json");
        let c = Call {
            method,
            url: format!("{}{path}", self.api),
            body,
            content_type,
            headers,
            timeout: s.timeout(),
        };
        call(http, &s.secret_key, c, code_of).await.map(|(_, v)| v)
    }

    /// A create through `path`; the resource under `wrapper` in its answer.
    async fn create(
        &self,
        http: &dyn Http,
        s: &Secrets,
        path: &str,
        wrapper: &str,
        body: Value,
        key: String,
    ) -> Result<Resource, AdapterError> {
        let made = self
            .send(http, s, "POST", path, Some(body), Some(key))
            .await?;
        resource(&made, wrapper)
    }

    /// The Billing Request for `req`, or the one an earlier attempt with the same key made.
    async fn billing_request(
        &self,
        http: &dyn Http,
        s: &Secrets,
        req: &SessionRequest<'_>,
    ) -> Result<Resource, AdapterError> {
        let r = req.provider_ref;
        let name: String = req.description.chars().take(MAX_NAME).collect();
        let mut sub = json!({
            "amount": req.amount_cents,
            "currency": req.currency.to_ascii_uppercase(),
            "interval_unit": "monthly",
            "interval": 1,
            "name": name,
            "metadata": {"provider_ref": r},
        });
        if req.recurring {
            if req.free_days > 0 {
                sub["start_date"] = json!(azlin_proto::time::ymd(req.now + req.free_days * 86_400));
            }
        } else {
            sub["count"] = json!(1);
        }
        // the route's scheme (`sepa_core`, `bacs`, `autogiro`, ...); it goes into the body, so it
        // must look like one of GoCardless's
        let scheme = req.provider_type;
        if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            return Err(AdapterError::Unsupported("not a GoCardless scheme"));
        }
        let body = json!({"billing_requests": {
            "mandate_request": {"scheme": scheme, "currency": req.currency.to_ascii_uppercase(),
                                "metadata": {"provider_ref": r}},
            "subscription_request": sub,
            "metadata": {"provider_ref": r},
        }});
        let raw = serde_json::to_vec(&body).unwrap_or_default();
        let c = Call {
            method: "POST",
            url: format!("{}/billing_requests", self.api),
            body: Some(raw),
            content_type: Some("application/json"),
            headers: vec![
                ("GoCardless-Version", VERSION.to_string()),
                ("Idempotency-Key", r.to_string()),
            ],
            timeout: s.timeout(),
        };
        // a 409 conflict names the Billing Request the first attempt made: read that one
        match call(http, &s.secret_key, c, keep_body).await {
            Ok((_, v)) => resource(&v, "billing_requests"),
            Err(AdapterError::Refused { status: 409, code }) => {
                let id = code
                    .strip_prefix(CONFLICT)
                    .and_then(|id| clean_id(Some(id)));
                let Some(id) = id else {
                    return Err(AdapterError::Refused { status: 409, code });
                };
                let v = self
                    .send(
                        http,
                        s,
                        "GET",
                        &format!("/billing_requests/{id}"),
                        None,
                        None,
                    )
                    .await?;
                resource(&v, "billing_requests")
            }
            Err(e) => Err(e),
        }
    }

    /// A flow for the Billing Request `brq`; its key names the step, a repeated step gets a
    /// fresh flow (flows are cheap and each one works).
    async fn flow(
        &self,
        http: &dyn Http,
        s: &Secrets,
        req: &SessionRequest<'_>,
        brq: &str,
        key: String,
    ) -> Result<Session, AdapterError> {
        let body = json!({"billing_request_flows": {
            "redirect_uri": req.success_url,
            "exit_uri": req.cancel_url,
            "links": {"billing_request": brq},
        }});
        let flow = match self
            .create(
                http,
                s,
                "/billing_request_flows",
                "billing_request_flows",
                body.clone(),
                key.clone(),
            )
            .await
        {
            Err(AdapterError::Refused { status: 409, .. }) => {
                let again = format!("{key}/{}", req.now);
                self.create(
                    http,
                    s,
                    "/billing_request_flows",
                    "billing_request_flows",
                    body,
                    again,
                )
                .await?
            }
            other => other?,
        };
        let url = flow
            .authorisation_url
            .clone()
            .ok_or_else(|| AdapterError::Answer("a flow without its URL".into()))?;
        let surface = match req.surface {
            SurfaceKind::Browser => Surface::Browser { url },
            _ => Surface::Page { url },
        };
        let expires_at = flow
            .expires_at
            .as_deref()
            .and_then(azlin_proto::time::parse_iso)
            .unwrap_or(req.now + FLOW_SECS);
        Ok(Session {
            session_id: brq.to_string(),
            surface,
            expires_at,
            objects: ids([Some(brq), flow.id.as_deref()]),
        })
    }

    async fn cancel_billing_request(
        &self,
        http: &dyn Http,
        s: &Secrets,
        brq: &str,
    ) -> Result<(), AdapterError> {
        let id =
            clean_id(Some(brq)).ok_or(AdapterError::Unsupported("not a billing request id"))?;
        let path = format!("/billing_requests/{id}/actions/cancel");
        self.send(http, s, "POST", &path, Some(json!({"data": {}})), None)
            .await
            .map(|_| ())
    }
}

/// The prefix [`keep_body`] gives a conflict's code: the id of what was made first follows.
const CONFLICT: &str = "conflict:";

/// [`code_of`], except that an idempotency conflict keeps the id of what the first attempt made.
fn keep_body(body: &Value) -> Option<String> {
    match conflicting(body) {
        Some(id) => Some(format!("{CONFLICT}{id}")),
        None => code_of(body),
    }
}

/// The resource inside `{"<wrapper>": {...}}`.
fn resource(v: &Value, wrapper: &str) -> Result<Resource, AdapterError> {
    let inner = v
        .get(wrapper)
        .cloned()
        .ok_or_else(|| AdapterError::Answer(format!("no {wrapper} in the answer")))?;
    let r: Resource =
        serde_json::from_value(inner).map_err(|e| AdapterError::Answer(e.to_string()))?;
    if clean_id(r.id.as_deref()).is_none() {
        return Err(AdapterError::Answer(format!("{wrapper} without an id")));
    }
    Ok(r)
}

impl ProviderAdapter for GoCardless {
    fn id(&self) -> &'static str {
        self.id
    }

    fn refusal_status(&self) -> u16 {
        498
    }

    fn routes_of(&self) -> Option<&'static str> {
        Some("gocardless")
    }

    fn local_origin(&self) -> Option<String> {
        // a local stand-in's flow pages are on its own loopback host
        self.id.starts_with("fake-").then(|| {
            super::host_of(&self.api)
                .split(':')
                .next()
                .unwrap_or("")
                .to_string()
        })
    }

    fn create_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async move {
            // the method is one of GoCardless's debit routes (the offer checked it); its scheme
            // is the route's provider type, checked where the Billing Request is written
            if !matches!(req.surface, SurfaceKind::Page | SurfaceKind::Browser) {
                return Err(AdapterError::Unsupported(
                    "GoCardless shows its hosted flow",
                ));
            }
            let br = self.billing_request(http, s, req).await?;
            let brq = clean_id(br.id.as_deref())
                .ok_or_else(|| AdapterError::Answer("no billing request id".into()))?;
            self.flow(http, s, req, &brq, format!("{}/flow", req.provider_ref))
                .await
        })
    }

    fn switch_surface<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async move {
            // the same Billing Request: a new flow shows it on the other surface
            let brq = c
                .session_id
                .clone()
                .ok_or(AdapterError::Unsupported("no billing request yet"))?;
            let key = format!("{}/flow/{}", req.provider_ref, req.surface.name());
            self.flow(http, s, req, &brq, key).await
        })
    }

    fn expire_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        session_id: &'a str,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async move { self.cancel_billing_request(http, s, session_id).await })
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
            .header("webhook-signature")
            .and_then(|h| azlin_proto::hex_decode(h.trim()))
            .ok_or(WebhookError::BadSignature)?;
        let ok = s.webhook_secrets.iter().any(|secret| {
            azlin_proto::ct_eq(
                &azlin_proto::hmac_sha256(secret.as_bytes(), &req.body),
                &given,
            )
        });
        if !ok {
            return Err(WebhookError::BadSignature);
        }
        let batch: Batch = serde_json::from_slice(&req.body)
            .map_err(|e| WebhookError::Malformed(e.to_string()))?;
        if batch.events.len() > MAX_EVENTS {
            return Err(WebhookError::Malformed(format!(
                "more than {MAX_EVENTS} events"
            )));
        }
        let mut events = Vec::with_capacity(batch.events.len());
        for e in &batch.events {
            let id = clean_id(Some(&e.id))
                .ok_or_else(|| WebhookError::Malformed("an event id".into()))?;
            let created = azlin_proto::time::parse_iso(&e.created_at)
                .ok_or_else(|| WebhookError::Malformed(format!("{id}: created_at")))?;
            let reference = |m: &Option<RefMeta>| clean_ref(m.as_ref()?.provider_ref.as_deref());
            let provider_ref = reference(&e.resource_metadata).or_else(|| reference(&e.metadata));
            let reason = clean_id(e.details.reason_code.as_deref())
                .or_else(|| clean_id(e.details.cause.as_deref()));
            let resource = clean_id(Some(&e.resource_type)).unwrap_or_default();
            let action = clean_id(Some(&e.action)).unwrap_or_default();
            events.push(event_of(
                &id,
                created,
                &resource,
                &action,
                &e.links,
                provider_ref,
                reason,
                Money::default(),
            ));
        }
        Ok(Verified {
            events,
            hints: Vec::new(),
        })
    }

    fn fetch<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        object_id: &'a str,
        _now: i64,
    ) -> BoxFut<'a, Result<ProviderEvent, AdapterError>> {
        Box::pin(async move {
            let id =
                clean_id(Some(object_id)).ok_or(AdapterError::Unsupported("not an object id"))?;
            let (path, wrapper) = if id.starts_with("BRQ") {
                ("billing_requests", "billing_requests")
            } else if id.starts_with("PM") {
                ("payments", "payments")
            } else if id.starts_with("RF") {
                ("refunds", "refunds")
            } else {
                return Err(AdapterError::Unsupported(
                    "GoCardless reads billing requests, payments and refunds",
                ));
            };
            let v = self
                .send(http, s, "GET", &format!("/{path}/{id}"), None, None)
                .await?;
            let r = resource(&v, wrapper)?;
            let status = clean_id(r.status.as_deref()).unwrap_or_default();
            // the state as the event that would have said so (paid out comes after confirmed)
            let action = match (wrapper, status.as_str()) {
                ("refunds", _) => "created".to_string(),
                ("payments", "paid_out") => "confirmed".to_string(),
                (_, st) => st.to_string(),
            };
            let mut links = r.links;
            match wrapper {
                "billing_requests" => links.billing_request = Some(id.clone()),
                "payments" => links.payment = Some(id.clone()),
                _ => links.refund = Some(id.clone()),
            }
            let created = r
                .created_at
                .as_deref()
                .and_then(azlin_proto::time::parse_iso)
                .unwrap_or(0);
            let provider_ref =
                clean_ref(r.metadata.as_ref().and_then(|m| m.provider_ref.as_deref()));
            let event_id = format!("fetch:{id}:{action}");
            let paid_out =
                r.fx.as_ref()
                    .filter(|f| f.fx_currency.as_deref() == Some("EUR"));
            let money = Money {
                amount: r.amount,
                currency: clean_currency(r.currency.as_deref()),
                settled_eur: paid_out.and_then(|f| f.fx_amount).map(i64::abs),
            };
            Ok(event_of(
                &event_id,
                created,
                wrapper,
                &action,
                &links,
                provider_ref,
                None,
                money,
            ))
        })
    }

    fn map(&self, ev: &ProviderEvent) -> Option<Outcome> {
        let reason = || ev.reason.clone().unwrap_or_else(|| "failed".into());
        let (kind, key, fetch) = match ev.kind.as_str() {
            "billing_requests.fulfilled" => (OutcomeKind::Authorized, None, None),
            "billing_requests.cancelled" | "billing_requests.failed" => {
                (OutcomeKind::Declined { reason: reason() }, None, None)
            }
            "payments.created" => (OutcomeKind::Linked, None, None),
            "payments.confirmed" => (
                OutcomeKind::Paid {
                    period: ev.payment.clone(),
                },
                None,
                None,
            ),
            // the payout: the euros of a payment in another currency are known now
            "payments.paid_out" => (OutcomeKind::Settled, None, None),
            "payments.failed" | "payments.cancelled" => (
                OutcomeKind::Failed { reason: reason() },
                ev.payment.clone(),
                None,
            ),
            // the event has no amount: the payment's is read before the reversal is recorded
            "payments.charged_back" => {
                let amount = ev
                    .amount_cents
                    .is_none()
                    .then(|| ev.payment.clone())
                    .flatten();
                (
                    OutcomeKind::Reversal(Reversal::Chargeback),
                    ev.payment.clone(),
                    amount,
                )
            }
            "refunds.created" => {
                let amount = ev
                    .amount_cents
                    .is_none()
                    .then(|| ev.object_id.clone())
                    .flatten();
                (
                    OutcomeKind::Reversal(Reversal::Refund),
                    ev.object_id.clone(),
                    amount,
                )
            }
            "subscriptions.cancelled" | "mandates.cancelled" | "mandates.expired" => {
                (OutcomeKind::RecurringCancelled, None, None)
            }
            _ => return None,
        };
        let mut o = Outcome::of(ev, kind);
        // the euros of a payment or a refund are read from it (its fx, once paid out)
        o.settle = match &o.kind {
            OutcomeKind::Paid { .. } | OutcomeKind::Settled => ev.payment.clone(),
            OutcomeKind::Reversal(Reversal::Refund) => ev.object_id.clone(),
            _ => None,
        };
        o.key = key;
        o.fetch = fetch;
        Some(o)
    }

    fn cancel_recurring<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async move {
            let sub = c
                .objects
                .iter()
                .find(|o| o.starts_with("SB"))
                .and_then(|o| clean_id(Some(o.as_str())))
                .ok_or(AdapterError::Unsupported("no subscription to cancel"))?;
            let path = format!("/subscriptions/{sub}/actions/cancel");
            match self
                .send(http, s, "POST", &path, Some(json!({"data": {}})), None)
                .await
            {
                Ok(_) => Ok(()),
                // a subscription already cancelled or finished is what was wanted
                Err(AdapterError::Refused { status: 422, .. }) => Ok(()),
                Err(e) => Err(e),
            }
        })
    }

    /// A payment (`PM...`): a month of a plan names its own, a prepaid checkout has one.
    fn refund_target<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        period: Option<&'a str>,
        objects: &'a [String],
        _now: i64,
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async move {
            match period {
                Some(p) if p.starts_with("PM") => Ok(Some(p.to_string())),
                _ => super::one_payment(objects, |o| o.starts_with("PM")),
            }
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
            let pm = clean_id(Some(payment))
                .filter(|p| p.starts_with("PM"))
                .ok_or(AdapterError::Unsupported(
                    "a GoCardless refund names a payment",
                ))?;
            // the total refunded on the payment, this one included: we refund once per payment
            let body = json!({"refunds": {
                "amount": cents,
                "total_amount_confirmation": cents,
                "links": {"payment": pm},
                "metadata": {"provider_ref": c.provider_ref},
            }});
            let key = format!("{}/refund/{pm}/{cents}", c.provider_ref);
            self.send(http, s, "POST", "/refunds", Some(body), Some(key))
                .await
                .map(|_| ())
        })
    }
}
