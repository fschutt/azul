//! The dev provider as one adapter among the others: webhooks signed in
//! `x-provider-signature` (the hex HMAC-SHA256 of the raw body under the webhook secret), one
//! event per body naming the checkout itself. It has no sessions: its page is the dev server's
//! own `/v1/pay/{checkout}` (the v1 `pay_url`), and `POST /v1/webhook/provider` stays its route.

use serde::Deserialize;

use super::{
    clean_id, AdapterError, BoxFut, Checkout, Http, Outcome, OutcomeKind, ProviderAdapter,
    ProviderEvent, Reversal, Secrets, Session, SessionRequest, Verified, WebhookError,
};
use azlin_proto::hrana::HttpPost;
use azlin_proto::units::{UnixSecs, WorkerClock};

use crate::payments::{webhook_event_time, webhook_signature_ok, SIGNATURE_HEADER};
use crate::{Request, Response, Service};

/// The dev provider's delayed approval of the checkout `id` (its mock page's bank transfer, an
/// IBAN that is not a test one), once it is due: asked by the checkout's own poll, which reads
/// its own state and nothing else. The scheduler approves the ones nobody polls.
pub async fn due_approval<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: UnixSecs<WorkerClock>,
) -> Result<(), Response> {
    let now = now.get();
    let due = {
        let mut st = svc.state.lock().unwrap_or_else(|p| p.into_inner());
        let due = st.pending_approvals.get(id).is_some_and(|at| *at <= now);
        if due {
            st.pending_approvals.remove(id);
        }
        due
    };
    if due {
        crate::payments::approve(svc, id, now).await?;
    }
    Ok(())
}

/// Whether `header` is the HMAC of `body` under one of `secrets` (constant time).
pub fn signature_ok(
    secrets: &[azlin_proto::Secret<String>],
    body: &[u8],
    header: Option<&str>,
) -> bool {
    secrets
        .iter()
        .any(|s| webhook_signature_ok(Some(s.expose()), body, header))
}

/// The dev provider's event body.
#[derive(Debug, Deserialize)]
struct Body {
    event: String,
    event_id: String,
    #[serde(default)]
    checkout_id: Option<String>,
    #[serde(default)]
    amount_cents: Option<i64>,
    #[serde(default)]
    provider_ref: Option<String>,
    #[serde(default)]
    mandate_ref: Option<String>,
}

pub struct Fake;

impl ProviderAdapter for Fake {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn create_session<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async {
            Err(AdapterError::Unsupported(
                "the dev provider's page is the checkout's pay_url",
            ))
        })
    }

    fn switch_surface<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a Checkout,
        _req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async { Err(AdapterError::Unsupported("the dev provider has one page")) })
    }

    fn expire_session<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _session_id: &'a str,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async { Ok(()) })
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
        if !signature_ok(&s.webhook_secrets, &req.body, req.header(SIGNATURE_HEADER)) {
            return Err(WebhookError::BadSignature);
        }
        let json: serde_json::Value =
            serde_json::from_slice(&req.body).map_err(WebhookError::malformed)?;
        let created_at = webhook_event_time(&json)
            .ok_or_else(|| WebhookError::Malformed("created_at".into()))?;
        let b: Body = serde_json::from_value(json).map_err(WebhookError::malformed)?;
        let id = clean_id(Some(&b.event_id))
            .ok_or_else(|| WebhookError::Malformed("event_id".into()))?;
        let checkout = clean_id(b.checkout_id.as_deref());
        Ok(Verified {
            events: vec![ProviderEvent {
                id,
                created_at,
                kind: b.event,
                object_id: checkout.clone(),
                provider_ref: None,
                objects: checkout.into_iter().collect(),
                payment: clean_id(b.provider_ref.as_deref()),
                mandate: clean_id(b.mandate_ref.as_deref()),
                amount_cents: b.amount_cents,
                currency: None,
                settled_eur: None,
                reason: None,
                reason_text: None,
                country: None,
                unpaid: false,
            }],
            hints: Vec::new(),
        })
    }

    fn fetch<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _object_id: &'a str,
        _now: i64,
    ) -> BoxFut<'a, Result<ProviderEvent, AdapterError>> {
        Box::pin(async {
            Err(AdapterError::Unsupported(
                "the dev provider has nothing to read",
            ))
        })
    }

    fn map(&self, ev: &ProviderEvent) -> Option<Outcome> {
        let kind = match ev.kind.as_str() {
            "paid" => OutcomeKind::Authorized,
            "sepa_return" => OutcomeKind::Reversal(Reversal::SepaReturn),
            "chargeback" => OutcomeKind::Reversal(Reversal::Chargeback),
            "refund" => OutcomeKind::Reversal(Reversal::Refund),
            _ => return None,
        };
        let mut o = Outcome::of(ev, kind);
        o.key = ev.payment.clone();
        Some(o)
    }

    fn cancel_recurring<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a Checkout,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async { Ok(()) })
    }

    fn refund<'a>(
        &'a self,
        _http: &'a dyn Http,
        _s: &'a Secrets,
        _c: &'a Checkout,
        _payment: &'a str,
        _cents: i64,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async {
            Err(AdapterError::Unsupported(
                "refund the dev provider's payment with a signed refund event",
            ))
        })
    }
}
