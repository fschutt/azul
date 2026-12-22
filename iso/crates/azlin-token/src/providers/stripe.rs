//! Stripe, API version [`VERSION`] (https://docs.stripe.com/api/versioning, read 2026-10-15).
//!
//! A checkout is one Checkout Session (https://docs.stripe.com/api/checkout/sessions/create):
//! `ui_mode: elements` for the popover's fields (the Payment Element on the session's client
//! secret), `hosted_page` for the webview page and the system browser. One-off payments are
//! `mode: payment`; a recurring plan is `mode: subscription` with the free month as its trial.
//! Cards, SEPA Direct Debit and PayPal go through the same session (`payment_method_types`), so
//! Link (a login) is never offered.
//!
//! Our reference rides in `client_reference_id` and in the metadata of the session, the
//! PaymentIntent and the subscription, so every event of a checkout names it; disputes and
//! refunds name the PaymentIntent, which the payment side linked to the checkout before.
//!
//! Webhooks (https://docs.stripe.com/webhooks#verify-manually): `Stripe-Signature: t=..,v1=..`,
//! the hex HMAC-SHA256 of `"<t>.<raw body>"` under the endpoint's `whsec_` secret, one `v1` per
//! active secret while one is rolled, a timestamp within [`TOLERANCE_SECS`].

use serde::Deserialize;
use serde_json::Value;

use super::{
    call, clean_country, clean_currency, clean_id, clean_ref, form_encode, ids, AdapterError,
    BoxFut, Call, Checkout, Http, Outcome, OutcomeKind, PlanAction, ProviderAdapter, ProviderEvent,
    RefMeta, Reversal, Secrets, Session, SessionRequest, Surface, SurfaceKind, Verified,
    WebhookError, MAX_PAGE_URL,
};
use crate::Request;

/// Stripe's API.
pub const API: &str = "https://api.stripe.com";
/// The API version every request pins (`Stripe-Version`), so an account's default can change
/// without changing what we parse. The webhook endpoint is created with the same version.
pub const VERSION: &str = "2026-09-30.endive";
/// How far a webhook's signed time may be from ours: the libraries' default.
pub const TOLERANCE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);
/// The most `v1` signatures a header is read for (one per active secret in practice).
const MAX_SIGNATURES: usize = 8;
/// The longest idempotency key Stripe takes: 255 characters
/// (https://docs.stripe.com/api/idempotent_requests, read 2026-11-07). A key that names a Stripe
/// object can pass it now that an object id may be as long as [`super::MAX_ID_LEN`].
const MAX_KEY_LEN: usize = 255;

/// The idempotency key of a request: `parts` joined by `/` while Stripe takes it; one that is too
/// long is its first part (our reference) and the SHA-256 of the whole, so the key stays one per
/// request and Stripe never refuses it for its length.
fn bounded_key(parts: &[&str]) -> String {
    let whole = parts.join("/");
    if whole.len() <= MAX_KEY_LEN {
        return whole;
    }
    let first: String = parts
        .first()
        .map(|p| p.chars().take(super::MAX_REF_LEN).collect())
        .unwrap_or_default();
    format!(
        "{first}/{}",
        azlin_proto::hex(&azlin_proto::sha256(whole.as_bytes()))
    )
}

/// Where the hosted pages and the Payment Element live (the app's registry has its own list).
/// The signature header Stripe would send for `body` at `t` under `secret` (the fakes sign with it).
pub fn sign(secret: &str, t: i64, body: &[u8]) -> String {
    let mac = azlin_proto::hmac_sha256(secret.as_bytes(), &signed_payload(t, body));
    format!("t={t},v1={}", azlin_proto::hex(&mac))
}

fn signed_payload(t: i64, body: &[u8]) -> Vec<u8> {
    let mut payload = format!("{t}.").into_bytes();
    payload.extend_from_slice(body);
    payload
}

/// `t` and the `v1` signatures of a `Stripe-Signature` header; none without either.
fn parse_header(header: &str) -> Option<(i64, Vec<Vec<u8>>)> {
    let mut t = None;
    let mut sigs = Vec::new();
    for part in header.split(',') {
        let Some((k, v)) = part.trim().split_once('=') else {
            continue;
        };
        match k {
            "t" if t.is_none() => t = v.parse::<i64>().ok(),
            "v1" if sigs.len() < MAX_SIGNATURES => {
                if let Some(sig) = azlin_proto::hex_decode(v).filter(|s| s.len() == 32) {
                    sigs.push(sig);
                }
            }
            _ => {}
        }
    }
    let t = t?;
    (!sigs.is_empty()).then_some((t, sigs))
}

/// How many of Stripe's units make one ISO 4217 minor unit of `currency`: Stripe keeps the
/// Icelandic krona and the Ugandan shilling in two decimals that are always 00, although ISO 4217
/// gives them none (https://docs.stripe.com/currencies#special-cases, read 2026-10-17); every
/// other currency is counted alike.
fn stripe_units(currency: &str) -> i64 {
    match currency.to_ascii_uppercase().as_str() {
        "ISK" | "UGX" => 100,
        _ => 1,
    }
}

/// An amount in the currency's minor unit as Stripe counts it; none when it does not fit.
fn to_stripe(currency: &str, minor: i64) -> Option<i64> {
    minor.checked_mul(stripe_units(currency))
}

/// An amount Stripe sent, in the currency's minor unit.
fn from_stripe(currency: Option<&str>, amount: i64) -> i64 {
    amount / currency.map_or(1, stripe_units)
}

/// The error code of a Stripe error body (`error.decline_code`, `error.code`, `error.type`).
fn code_of(body: &Value) -> Option<String> {
    let e = body.get("error")?;
    ["decline_code", "code", "type"]
        .iter()
        .find_map(|k| clean_id(e.get(*k).and_then(Value::as_str)))
}

/// An id, or the object it was expanded into.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum IdRef {
    Id(String),
    Object { id: String },
}

impl IdRef {
    fn id(&self) -> &str {
        match self {
            IdRef::Id(id) => id,
            IdRef::Object { id } => id,
        }
    }
}

/// A balance transaction: what the money became in the account's own currency
/// (https://docs.stripe.com/api/balance_transactions/object).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct BalanceTx {
    /// Negative for money taken back (a refund, a dispute).
    amount: Option<i64>,
    currency: Option<String>,
}

/// A balance transaction as its id, or expanded.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum BalanceRef {
    Tx(BalanceTx),
    /// The unexpanded form: an id says nothing about the euros, so it is only accepted.
    #[allow(dead_code)]
    Id(String),
}

/// A PaymentIntent's latest charge as its id, or expanded with its balance transaction.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum ChargeRef {
    Charge {
        #[serde(default)]
        balance_transaction: Option<BalanceRef>,
    },
    /// The unexpanded form, accepted and not read: the euros need the expanded charge.
    #[allow(dead_code)]
    Id(String),
}

/// The euro cents of a balance transaction in euros (the account's settlement currency); none for
/// one in another currency or one only named by its id.
fn euros_of(b: Option<&BalanceRef>) -> Option<i64> {
    match b? {
        BalanceRef::Tx(t)
            if t.currency
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("eur")) =>
        {
            t.amount.map(i64::abs)
        }
        _ => None,
    }
}

/// The kind an event is mapped by (MONEY2-9): two of Stripe's events mean something only by the
/// status their object came to. A refund that was updated to `failed` or `canceled` is the refund
/// that did not happen (`refund.failed`); a dispute that was closed `won` is the chargeback that did
/// not stand (`charge.dispute.won`). Every other status of those events - and every other event -
/// keeps its own kind.
fn status_kind(kind: &str, status: Option<&str>) -> String {
    match (kind, status) {
        // a bank's question about a payment is reported as a dispute whose status starts with
        // `warning_`: no money moves until it becomes a chargeback, whose withdrawal has an event
        // of its own (https://docs.stripe.com/disputes/how-disputes-work, inquiries)
        ("charge.dispute.created", Some(s)) if s.starts_with("warning_") => {
            "charge.dispute.inquiry"
        }
        // the money of a dispute left, or stays away: the chargeback also of one that began as an
        // inquiry (one dispute is booked once, by its id)
        ("charge.dispute.funds_withdrawn", _) | ("charge.dispute.closed", Some("lost")) => {
            "charge.dispute.withdrawn"
        }
        ("refund.updated", Some("failed" | "canceled")) => "refund.failed",
        ("charge.dispute.closed", Some("won")) => "charge.dispute.won",
        _ => kind,
    }
    .to_string()
}

/// The metadata a credits refund carries beside our reference: its number.
const REFUND_N: &str = "credits_refund";

/// What a refund object says: `failed` and `canceled` sent nothing; `pending`, `requires_action` and
/// `succeeded` are out or on their way.
fn refund_state(v: &Value) -> Option<super::RefundState> {
    let id = clean_id(v.get("id").and_then(Value::as_str))?;
    Some(match v.get("status").and_then(Value::as_str) {
        Some("failed" | "canceled") => super::RefundState::Failed(id),
        _ => super::RefundState::Made(id),
    })
}

/// An event as we read it: the envelope and [`Object`].
#[derive(Debug, Deserialize)]
struct Event {
    id: String,
    created: i64,
    #[serde(rename = "type")]
    kind: String,
    data: Data,
}

#[derive(Debug, Deserialize)]
struct Data {
    object: Object,
}

/// The fields of every object we read (a session, a PaymentIntent, a charge, a dispute, a refund,
/// an invoice, a subscription). There is no field for the customer's details, billing details,
/// emails or card numbers: they are dropped while parsing.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Object {
    id: Option<String>,
    object: Option<String>,
    created: Option<i64>,
    metadata: Option<RefMeta>,
    client_reference_id: Option<String>,
    payment_intent: Option<IdRef>,
    subscription: Option<IdRef>,
    charge: Option<IdRef>,
    amount: Option<i64>,
    amount_total: Option<i64>,
    amount_received: Option<i64>,
    amount_paid: Option<i64>,
    /// The currency of the amounts, lower case (`pln`).
    currency: Option<String>,
    status: Option<String>,
    payment_status: Option<String>,
    url: Option<String>,
    /// A [`Secret`](azlin_proto::Secret): the derived `Debug` never shows it (ARCH27 RF10).
    client_secret: Option<azlin_proto::Secret<String>>,
    expires_at: Option<i64>,
    reason: Option<String>,
    parent: Option<Parent>,
    payments: Option<InvoicePayments>,
    last_payment_error: Option<PaymentError>,
    payment_method_details: Option<MethodDetails>,
    /// A PaymentIntent's charge, read back with its balance transaction for the books.
    latest_charge: Option<ChargeRef>,
    /// A refund's balance transaction, read back expanded.
    balance_transaction: Option<BalanceRef>,
    /// A dispute's balance transactions: the money it took back, and its fee.
    balance_transactions: Vec<BalanceTx>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Parent {
    subscription_details: Option<SubscriptionDetails>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SubscriptionDetails {
    subscription: Option<IdRef>,
    metadata: Option<RefMeta>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct InvoicePayments {
    data: Vec<InvoicePayment>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct InvoicePayment {
    payment: Option<PaymentRef>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PaymentRef {
    payment_intent: Option<IdRef>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PaymentError {
    code: Option<String>,
    decline_code: Option<String>,
    /// Stripe's sentence for the payer ("Your card has insufficient funds.").
    message: Option<String>,
}

/// A subscription as the payer's app's question reads it: its state and its latest invoice's id
/// (https://docs.stripe.com/api/subscriptions/object).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PlanRead {
    status: Option<String>,
    latest_invoice: Option<IdRef>,
}

/// An invoice as that question reads it: its state, its day, its payments and its hosted page
/// (https://docs.stripe.com/api/invoices/object). The page's address is a secret of the payer,
/// so the derived `Debug` never shows it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct InvoiceRead {
    status: Option<String>,
    created: Option<i64>,
    hosted_invoice_url: Option<azlin_proto::Secret<String>>,
    payments: Option<InvoicePayments>,
}

/// The PaymentIntent behind an invoice's payment: its state and why its last try failed.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct IntentRead {
    status: Option<String>,
    last_payment_error: Option<PaymentError>,
}

/// The error codes of a payment whose issuer's step was left or failed
/// (https://docs.stripe.com/error-codes, read 2026-12-09): the payer may confirm again on the
/// invoice's page, so the plan still waits for them.
static CONFIRMATION_CODES: [&str; 2] = [
    "authentication_required",
    "payment_intent_authentication_failure",
];

/// The payment method types whose events carry the instrument's country: the two [`MethodDetails`] has a field for
/// (`payment_method_details.card` and `.sepa_debit`; [`event_of`] reads the country from those and nowhere else).
/// [`Stripe::reports_instrument_country`] answers by this list; azlin-token's `x_delta_money6_8_*` test drives the
/// producer with every type Stripe has and the answer with the same ones.
const COUNTRY_METHODS: [&str; 2] = ["card", "sepa_debit"];

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct MethodDetails {
    card: Option<CountryOnly>,
    sepa_debit: Option<CountryOnly>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CountryOnly {
    country: Option<String>,
}

/// `o` (of an event `id` at `created` of type `kind`) as the adapters' neutral event.
fn event_of(id: &str, created: i64, kind: &str, o: &Object) -> ProviderEvent {
    let object = o.object.as_deref().unwrap_or("");
    let own = clean_id(o.id.as_deref());
    let sub_details = o
        .parent
        .as_ref()
        .and_then(|p| p.subscription_details.as_ref());
    let sub = o
        .subscription
        .as_ref()
        .or_else(|| sub_details.and_then(|d| d.subscription.as_ref()))
        .map(IdRef::id)
        .or_else(|| {
            (object == "subscription")
                .then_some(o.id.as_deref())
                .flatten()
        });
    let pi = o.payment_intent.as_ref().map(IdRef::id).or_else(|| {
        (object == "payment_intent")
            .then_some(o.id.as_deref())
            .flatten()
    });
    let invoice_pis: Vec<Option<&str>> = o
        .payments
        .as_ref()
        .map(|p| {
            p.data
                .iter()
                .filter_map(|i| i.payment.as_ref()?.payment_intent.as_ref())
                .map(|r| Some(r.id()))
                .collect()
        })
        .unwrap_or_default();
    let mut named = vec![o.id.as_deref(), pi, sub, o.charge.as_ref().map(IdRef::id)];
    named.extend(invoice_pis.iter().copied());
    // an invoice's payment is its PaymentIntent: what a renewal's euros are read from
    let pi = pi.or_else(|| invoice_pis.iter().copied().flatten().next());
    let provider_ref = clean_ref(o.metadata.as_ref().and_then(|m| m.provider_ref.as_deref()))
        .or_else(|| clean_ref(o.client_reference_id.as_deref()))
        .or_else(|| {
            clean_ref(sub_details.and_then(|d| d.metadata.as_ref()?.provider_ref.as_deref()))
        });
    let currency = clean_currency(o.currency.as_deref());
    let amount = match object {
        "checkout.session" => o.amount_total,
        "payment_intent" => o.amount_received.filter(|a| *a > 0).or(o.amount),
        "invoice" => o.amount_paid,
        _ => o.amount,
    }
    .map(|a| from_stripe(currency.as_deref(), a));
    let reason = o
        .last_payment_error
        .as_ref()
        .and_then(|e| clean_id(e.decline_code.as_deref()).or_else(|| clean_id(e.code.as_deref())))
        .or_else(|| clean_id(o.reason.as_deref()));
    let country = o.payment_method_details.as_ref().and_then(|d| {
        let c = d.card.as_ref().or(d.sepa_debit.as_ref())?;
        clean_country(c.country.as_deref())
    });
    // the euros the money became: a charge's or a refund's balance transaction, a dispute's
    // withdrawal (its negative transaction, not its fee)
    let charge_bt = match &o.latest_charge {
        Some(ChargeRef::Charge {
            balance_transaction,
        }) => balance_transaction.as_ref(),
        _ => None,
    };
    let dispute_bt = o
        .balance_transactions
        .iter()
        .find(|b| b.amount.is_some_and(|a| a < 0))
        .filter(|b| {
            b.currency
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("eur"))
        })
        .and_then(|b| b.amount.map(i64::abs));
    let settled_eur = euros_of(charge_bt)
        .or_else(|| euros_of(o.balance_transaction.as_ref()))
        .or(dispute_bt);
    ProviderEvent {
        id: id.to_string(),
        created_at: created,
        kind: kind.to_string(),
        object_id: own,
        provider_ref,
        objects: ids(named),
        payment: clean_id(pi),
        mandate: clean_id(sub),
        amount_cents: amount,
        currency,
        settled_eur,
        reason,
        reason_text: super::decline_text(
            o.last_payment_error
                .as_ref()
                .and_then(|e| e.message.as_deref()),
        ),
        country,
        unpaid: object == "checkout.session" && o.payment_status.as_deref() == Some("unpaid"),
    }
}

/// The options a payment method type needs in a Checkout Session, by Stripe's guides: WeChat Pay
/// names the client it is paid from (https://docs.stripe.com/payments/wechat-pay/accept-a-payment),
/// a bank transfer the kind of virtual account the payer sends to, a German IBAN here
/// (https://docs.stripe.com/payments/bank-transfers/accept-a-payment).
fn method_options(method: &str) -> Vec<(&'static str, &'static str)> {
    match method {
        // a card asks the issuer for a second factor (3-D Secure, PSD2 strong customer
        // authentication): the contract's one value, for a one-off payment and for the first
        // payment of a plan alike (https://docs.stripe.com/payments/3d-secure/authentication-flow)
        "card" => vec![(
            azlin_contract::CARD_3DS_FIELD,
            azlin_contract::CARD_3DS_REQUEST,
        )],
        "wechat_pay" => vec![("payment_method_options[wechat_pay][client]", "web")],
        "customer_balance" => vec![
            ("payment_method_options[customer_balance][funding_type]", "bank_transfer"),
            ("payment_method_options[customer_balance][bank_transfer][type]", "eu_bank_transfer"),
            ("payment_method_options[customer_balance][bank_transfer][eu_bank_transfer][country]", "DE"),
        ],
        _ => Vec::new(),
    }
}

/// A Checkout Session with a bank transfer is only made for an existing customer.
fn needs_customer(method: &str) -> bool {
    method == "customer_balance"
}

/// The Stripe adapter; `id` is `stripe`, or `fake-stripe` against the local stand-in.
pub struct Stripe {
    id: &'static str,
    /// The API's base (`https://api.stripe.com`, or the fake's), no trailing slash.
    api: String,
    /// The fields page the popover's webview loads for this provider (the pay site's, or the
    /// sandbox's); none: the fields surface is not offered.
    fields_page: Option<String>,
}

impl Stripe {
    pub fn new(id: &'static str, api: &str, fields_page: Option<&str>) -> Stripe {
        Stripe {
            id,
            api: api.trim_end_matches('/').to_string(),
            fields_page: fields_page.map(String::from),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.api)
    }

    /// Whether `url` may be handed to the payer's app to open: a web address of at most
    /// [`MAX_PAGE_URL`] characters without spaces or control characters, `https` (the local
    /// stand-in's own `http` loopback pages only when the API is that stand-in).
    fn page_url_ok(&self, url: &str) -> bool {
        let scheme = if self.api.starts_with("http://") {
            ["https://", "http://"]
        } else {
            ["https://", "https://"]
        };
        url.len() <= MAX_PAGE_URL
            && scheme.iter().any(|s| url.starts_with(s))
            && url.bytes().all(|b| b.is_ascii_graphic())
    }

    async fn send(
        &self,
        http: &dyn Http,
        s: &Secrets,
        method: &'static str,
        path: &str,
        form: Option<Vec<(String, String)>>,
        key: Option<String>,
    ) -> Result<Value, AdapterError> {
        let mut headers = vec![("Stripe-Version", VERSION.to_string())];
        if let Some(k) = key {
            headers.push(("Idempotency-Key", k));
        }
        let (body, content_type) = match form {
            Some(f) => (
                Some(form_encode(&f).into_bytes()),
                Some("application/x-www-form-urlencoded"),
            ),
            None if method == "POST" => {
                (Some(Vec::new()), Some("application/x-www-form-urlencoded"))
            }
            None => (None, None),
        };
        let c = Call {
            method,
            url: self.url(path),
            body,
            content_type,
            headers,
            timeout: s.timeout(),
        };
        call(http, s.secret_key.expose(), c, code_of)
            .await
            .map(|(_, v)| v)
    }

    /// The PaymentIntent of a paid checkout, with the customer and the way to pay it kept
    /// (https://docs.stripe.com/payments/save-during-payment, `setup_future_usage`).
    async fn kept(
        &self,
        http: &dyn Http,
        s: &Secrets,
        pi: &str,
    ) -> Result<Option<String>, AdapterError> {
        let v = self
            .send(
                http,
                s,
                "GET",
                &format!("/v1/payment_intents/{pi}"),
                None,
                None,
            )
            .await?;
        let id = |k: &str, start: &str| {
            let v = v.get(k)?;
            // an id, or the object it was expanded into
            let text = v.as_str().or_else(|| v.get("id")?.as_str());
            clean_id(text).filter(|t| t.starts_with(start))
        };
        let ids = (id("customer", "cus_"), id("payment_method", "pm_"));
        Ok(match ids {
            (Some(customer), Some(method)) => Some(format!("{customer} {method}")),
            _ => None,
        })
    }

    /// The session's form (one line item at the checkout's price).
    fn session_form(
        &self,
        req: &SessionRequest<'_>,
        customer: Option<&str>,
    ) -> Result<Vec<(String, String)>, AdapterError> {
        // the registry gives the type; it goes into a form, so it must look like one of Stripe's
        // (lower-case words, digits and underscores: `p24`, `customer_balance`)
        let method = req.provider_type;
        let shape = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_';
        if method.is_empty() || !method.bytes().all(shape) {
            return Err(AdapterError::Unsupported(
                "not a Stripe payment method type",
            ));
        }
        let ui_mode = match req.surface {
            SurfaceKind::Fields => "elements",
            SurfaceKind::Page | SurfaceKind::Browser => "hosted_page",
            SurfaceKind::Iban | SurfaceKind::Sheet => {
                return Err(AdapterError::Unsupported(
                    "Stripe sessions show fields or a page",
                ))
            }
        };
        let r = req.provider_ref.to_string();
        let mut f: Vec<(String, String)> = Vec::new();
        let mut push = |k: &str, v: String| f.push((k.to_string(), v));
        push(
            "mode",
            if req.recurring {
                "subscription"
            } else {
                "payment"
            }
            .into(),
        );
        push("ui_mode", ui_mode.into());
        push("client_reference_id", r.clone());
        push("metadata[provider_ref]", r.clone());
        push("line_items[0][quantity]", "1".into());
        let unit_amount = to_stripe(req.currency, req.amount_cents)
            .ok_or(AdapterError::Unsupported("an amount too large for Stripe"))?;
        push(
            "line_items[0][price_data][currency]",
            req.currency.to_ascii_lowercase(),
        );
        push(
            "line_items[0][price_data][unit_amount]",
            unit_amount.to_string(),
        );
        let name: String = req.description.chars().take(200).collect();
        push("line_items[0][price_data][product_data][name]", name);
        push("payment_method_types[0]", method.into());
        for (k, v) in method_options(method) {
            push(k, v.into());
        }
        if req.convert {
            push("adaptive_pricing[enabled]", "true".into());
        }
        if req.recurring {
            push(
                "line_items[0][price_data][recurring][interval]",
                "month".into(),
            );
            push("subscription_data[metadata][provider_ref]", r);
            if req.free_days > 0 {
                push(
                    "subscription_data[trial_period_days]",
                    req.free_days.to_string(),
                );
            }
        } else {
            push("payment_intent_data[metadata][provider_ref]", r);
        }
        push("expires_at", req.expires_at.to_string());
        if ui_mode == "elements" {
            // redirect-based methods come back here; a cancel URL is not allowed with elements
            push("return_url", req.success_url.to_string());
        } else {
            push("success_url", req.success_url.to_string());
            push("cancel_url", req.cancel_url.to_string());
        }
        if let Some(l) = req.locale.and_then(|l| clean_id(Some(l))) {
            push("locale", l);
        }
        if let Some(c) = customer {
            push("customer", c.to_string());
        }
        Ok(f)
    }

    /// Test mode with test clocks: a clock frozen at `now` and a customer on it (no name, no
    /// email), so the operator can run a year of renewals ahead (https://docs.stripe.com/billing/testing/test-clocks).
    async fn clock_customer(
        &self,
        http: &dyn Http,
        s: &Secrets,
        req: &SessionRequest<'_>,
    ) -> Result<String, AdapterError> {
        let r = req.provider_ref;
        let clock = self
            .send(
                http,
                s,
                "POST",
                "/v1/test_helpers/test_clocks",
                Some(vec![
                    ("frozen_time".into(), req.now.to_string()),
                    ("name".into(), r.to_string()),
                ]),
                Some(format!("{r}/clock")),
            )
            .await?;
        let clock = clean_id(clock.get("id").and_then(Value::as_str))
            .ok_or_else(|| AdapterError::Answer("a test clock without an id".into()))?;
        self.customer(http, s, req, Some(clock)).await
    }

    /// A customer that holds nothing of the payer (no name, no email): only our reference, and
    /// the test clock when there is one. Stripe needs one for a bank transfer, whose virtual
    /// account belongs to a customer, and for a plan on a test clock.
    async fn customer(
        &self,
        http: &dyn Http,
        s: &Secrets,
        req: &SessionRequest<'_>,
        clock: Option<String>,
    ) -> Result<String, AdapterError> {
        let r = req.provider_ref;
        let mut form: Vec<(String, String)> = clock
            .into_iter()
            .map(|c| ("test_clock".to_string(), c))
            .collect();
        form.push(("metadata[provider_ref]".into(), r.to_string()));
        let customer = self
            .send(
                http,
                s,
                "POST",
                "/v1/customers",
                Some(form),
                Some(format!("{r}/customer")),
            )
            .await?;
        clean_id(customer.get("id").and_then(Value::as_str))
            .ok_or_else(|| AdapterError::Answer("a customer without an id".into()))
    }

    async fn create(
        &self,
        http: &dyn Http,
        s: &Secrets,
        req: &SessionRequest<'_>,
        key: String,
    ) -> Result<Session, AdapterError> {
        self.create_with(http, s, req, key, &[]).await
    }

    /// [`Stripe::create`] with `more` in the form.
    async fn create_with(
        &self,
        http: &dyn Http,
        s: &Secrets,
        req: &SessionRequest<'_>,
        key: String,
        more: &[(&str, &str)],
    ) -> Result<Session, AdapterError> {
        if req.surface == SurfaceKind::Fields && self.fields_page.is_none() {
            return Err(AdapterError::Unsupported(
                "no fields page for this provider",
            ));
        }
        let customer = if s.test_clocks && s.mode == super::Mode::Test && req.recurring {
            Some(self.clock_customer(http, s, req).await?)
        } else if needs_customer(req.provider_type) {
            Some(self.customer(http, s, req, None).await?)
        } else {
            None
        };
        let mut form = self.session_form(req, customer.as_deref())?;
        form.extend(more.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let v = self
            .send(
                http,
                s,
                "POST",
                "/v1/checkout/sessions",
                Some(form),
                Some(key),
            )
            .await?;
        let o: Object = serde_json::from_value(v).map_err(AdapterError::answer)?;
        let id = clean_id(o.id.as_deref())
            .ok_or_else(|| AdapterError::Answer("a session without an id".into()))?;
        let surface = match req.surface {
            SurfaceKind::Fields => Surface::Fields {
                page: self.fields_page.clone().ok_or(AdapterError::Unsupported(
                    "no fields page for this provider",
                ))?,
                publishable_key: s
                    .public
                    .clone()
                    .ok_or(AdapterError::Unsupported("no publishable key"))?,
                client_secret: o
                    .client_secret
                    .ok_or_else(|| AdapterError::Answer("no client secret".into()))?,
            },
            SurfaceKind::Page => Surface::Page {
                url: o
                    .url
                    .ok_or_else(|| AdapterError::Answer("no session URL".into()))?,
            },
            _ => Surface::Browser {
                url: o
                    .url
                    .ok_or_else(|| AdapterError::Answer("no session URL".into()))?,
            },
        };
        Ok(Session {
            session_id: id.clone(),
            surface,
            expires_at: o.expires_at.unwrap_or(req.expires_at),
            objects: vec![id],
        })
    }

    async fn expire(
        &self,
        http: &dyn Http,
        s: &Secrets,
        session: &str,
    ) -> Result<(), AdapterError> {
        let id = clean_id(Some(session)).ok_or(AdapterError::Unsupported("not a session id"))?;
        let path = format!("/v1/checkout/sessions/{id}/expire");
        match self.send(http, s, "POST", &path, None, None).await {
            Ok(_) => Ok(()),
            Err(e) if e.retryable() => Err(e),
            // not expirable: already expired is what was wanted, a completed one was paid
            Err(e) => {
                let v = self
                    .send(
                        http,
                        s,
                        "GET",
                        &format!("/v1/checkout/sessions/{id}"),
                        None,
                        None,
                    )
                    .await?;
                match v.get("status").and_then(Value::as_str) {
                    Some("expired") => Ok(()),
                    Some("complete") => Err(AdapterError::Refused {
                        status: 409,
                        code: "session_complete".into(),
                    }),
                    _ => Err(e),
                }
            }
        }
    }
}

impl ProviderAdapter for Stripe {
    fn id(&self) -> &'static str {
        self.id
    }

    fn routes_of(&self) -> Option<&'static str> {
        Some("stripe")
    }

    fn local_origin(&self) -> Option<String> {
        // a local stand-in's pages are on its own loopback host (the port is the app's to match)
        self.id.starts_with("fake-").then(|| {
            super::host_of(&self.api)
                .split(':')
                .next()
                .unwrap_or("")
                .to_string()
        })
    }

    fn fields_page(&self) -> Option<&str> {
        self.fields_page.as_deref()
    }

    fn can_show(&self, surface: SurfaceKind) -> bool {
        match surface {
            // the Payment Element on a Checkout Session needs a page to live in
            SurfaceKind::Fields => self.fields_page.is_some(),
            SurfaceKind::Page | SurfaceKind::Browser => true,
            SurfaceKind::Iban | SurfaceKind::Sheet => false,
        }
    }

    fn create_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        Box::pin(async move {
            self.create(
                http,
                s,
                req,
                req.key.unwrap_or(req.provider_ref).to_string(),
            )
            .await
        })
    }

    fn refunds_by_name(&self) -> bool {
        true
    }

    fn refund_named<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        r: &'a super::NamedRefund<'a>,
    ) -> BoxFut<'a, Result<super::RefundState, AdapterError>> {
        Box::pin(async move {
            let amount = to_stripe(r.currency, r.cents)
                .ok_or(AdapterError::Unsupported("an amount too large for Stripe"))?;
            let n = r.n.to_string();
            let form = vec![
                ("payment_intent".to_string(), r.payment.to_string()),
                ("amount".to_string(), amount.to_string()),
                (
                    "metadata[provider_ref]".to_string(),
                    r.provider_ref.to_string(),
                ),
                (format!("metadata[{REFUND_N}]"), n.clone()),
            ];
            let key = bounded_key(&[r.provider_ref, REFUND_N, &n]);
            let v = self
                .send(http, s, "POST", "/v1/refunds", Some(form), Some(key))
                .await?;
            refund_state(&v).ok_or_else(|| AdapterError::Answer("a refund without an id".into()))
        })
    }

    /// The refunds of the payment, and among them the one with our name
    /// (https://docs.stripe.com/api/refunds/list). A payment has a handful of them; a list that goes on
    /// behind its hundredth is not read as "never made".
    fn find_refund<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        r: &'a super::NamedRefund<'a>,
    ) -> BoxFut<'a, Result<Option<super::RefundState>, AdapterError>> {
        Box::pin(async move {
            let pi = clean_id(Some(r.payment))
                .ok_or(AdapterError::Unsupported("not a PaymentIntent"))?;
            let path = format!("/v1/refunds?payment_intent={pi}&limit=100");
            let v = self.send(http, s, "GET", &path, None, None).await?;
            let list = v
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| AdapterError::Answer("no list of refunds".into()))?;
            let n = r.n.to_string();
            let ours = |o: &&Value| {
                let named = |k: &str| o.pointer(&format!("/metadata/{k}")).and_then(Value::as_str);
                named("provider_ref") == Some(r.provider_ref) && named(REFUND_N) == Some(n.as_str())
            };
            match list.iter().find(ours) {
                Some(o) => refund_state(o)
                    .map(Some)
                    .ok_or_else(|| AdapterError::Answer("a refund without an id".into())),
                None if v.get("has_more").and_then(Value::as_bool) == Some(true) => {
                    Err(AdapterError::Answer("more refunds than one page".into()))
                }
                None => Ok(None),
            }
        })
    }

    /// A session completes as paid once the card was charged; one whose money is still on its way
    /// says `unpaid` and is an [`OutcomeKind::Pending`].
    fn authorized_is_paid(&self) -> bool {
        true
    }

    fn keeps_method(&self, method: &str) -> bool {
        method == "card"
    }

    fn create_session_kept<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        req: &'a SessionRequest<'a>,
    ) -> BoxFut<'a, Result<Session, AdapterError>> {
        // a customer that holds nothing of the payer but the card, for charges without the payer
        const KEEP: [(&str, &str); 2] = [
            ("customer_creation", "always"),
            ("payment_intent_data[setup_future_usage]", "off_session"),
        ];
        Box::pin(async move {
            if req.recurring || !self.keeps_method(req.provider_type) {
                return Err(AdapterError::Unsupported(
                    "only a card's single payment keeps it",
                ));
            }
            self.create_with(
                http,
                s,
                req,
                req.key.unwrap_or(req.provider_ref).to_string(),
                &KEEP,
            )
            .await
        })
    }

    fn kept_method<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        objects: &'a [String],
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async move {
            match super::one_payment(objects, |o| o.starts_with("pi_"))? {
                Some(pi) => self.kept(http, s, &pi).await,
                None => Ok(None),
            }
        })
    }

    fn charge_kept<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a super::KeptCharge<'a>,
    ) -> BoxFut<'a, Result<Vec<String>, AdapterError>> {
        Box::pin(async move {
            let ids = c
                .kept
                .split_once(' ')
                .filter(|(a, b)| a.starts_with("cus_") && b.starts_with("pm_"));
            let (customer, method) =
                ids.ok_or(AdapterError::Unsupported("not a kept card of Stripe"))?;
            let amount = to_stripe(c.currency, c.amount_cents)
                .ok_or(AdapterError::Unsupported("an amount too large for Stripe"))?;
            let form = [
                ("amount", amount.to_string()),
                ("currency", c.currency.to_ascii_lowercase()),
                ("customer", customer.to_string()),
                ("payment_method", method.to_string()),
                ("off_session", "true".to_string()),
                ("confirm", "true".to_string()),
                ("description", c.description.to_string()),
                ("metadata[provider_ref]", c.provider_ref.to_string()),
            ];
            let form = form.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
            let key = bounded_key(&[c.provider_ref, "charge"]);
            let v = self
                .send(
                    http,
                    s,
                    "POST",
                    "/v1/payment_intents",
                    Some(form),
                    Some(key),
                )
                .await?;
            let id = clean_id(v.get("id").and_then(Value::as_str));
            let status = v.get("status").and_then(Value::as_str).unwrap_or("");
            match (id, status) {
                (Some(id), "succeeded" | "processing") => Ok(vec![id]),
                // it waits for a payer who is not there; Stripe charges nothing for it
                (
                    Some(_),
                    "requires_action"
                    | "requires_payment_method"
                    | "requires_confirmation"
                    | "canceled",
                ) => Err(AdapterError::Refused {
                    status: 402,
                    code: status.to_string(),
                }),
                _ => Err(AdapterError::Answer(
                    "a charge without an id or a state".into(),
                )),
            }
        })
    }

    /// The customer's payments since `from`, and among them the one with our reference
    /// (https://docs.stripe.com/api/payment_intents/list).
    fn find_charge<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a super::KeptCharge<'a>,
        from: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    ) -> BoxFut<'a, Result<Option<super::ChargeState>, AdapterError>> {
        Box::pin(async move {
            let customer = c.kept.split_once(' ').and_then(|(c, _)| clean_id(Some(c)));
            let customer =
                customer.ok_or(AdapterError::Unsupported("not a kept card of Stripe"))?;
            let path = format!(
                "/v1/payment_intents?customer={customer}&created%5Bgte%5D={}&limit=100",
                from.get()
            );
            let v = self.send(http, s, "GET", &path, None, None).await?;
            let list = v
                .get("data")
                .and_then(Value::as_array)
                .ok_or_else(|| AdapterError::Answer("no list of payments".into()))?;
            let ours = |o: &&Value| {
                o.pointer("/metadata/provider_ref").and_then(Value::as_str) == Some(c.provider_ref)
            };
            let Some(o) = list.iter().find(ours) else {
                return if v.get("has_more").and_then(Value::as_bool) == Some(true) {
                    Err(AdapterError::Answer("more payments than one page".into()))
                } else {
                    Ok(None)
                };
            };
            let id = clean_id(o.get("id").and_then(Value::as_str))
                .ok_or_else(|| AdapterError::Answer("a payment without an id".into()))?;
            Ok(Some(match o.get("status").and_then(Value::as_str) {
                Some("succeeded" | "processing") => super::ChargeState::Made(id),
                _ => super::ChargeState::Failed,
            }))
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
            // a new session for each step, its key named after the one it replaces AND the expiry
            // the session is asked for: Stripe refuses a key reused with other parameters
            // (`idempotency_error`), and a retry minutes later asks for a later `expires_at`; a
            // retry within the same second still finds the same session, one later makes another
            // (the unused one lapses on its own) instead of being refused for ever (REVIEW28
            // T1-N1). Two switches never share a key. The old
            // session is NOT expired here: the route expires it once the checkout names the new
            // one, so its expiry event finds the checkout on the new session (REVIEW28 T1-1)
            let key = match &c.session_id {
                Some(old) => {
                    bounded_key(&[req.provider_ref, "after", old, &req.expires_at.to_string()])
                }
                None => req.provider_ref.to_string(),
            };
            self.create(http, s, req, key).await
        })
    }

    fn expire_session<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        session_id: &'a str,
        _now: i64,
    ) -> BoxFut<'a, Result<(), AdapterError>> {
        Box::pin(async move { self.expire(http, s, session_id).await })
    }

    /// Checkout Sessions: `cs_`.
    fn sessions_among<'a>(&self, objects: &'a [String]) -> Vec<&'a String> {
        objects.iter().filter(|o| o.starts_with("cs_")).collect()
    }

    /// PaymentIntents: `pi_`. A Checkout Session of mode `payment` has one, so two of a checkout
    /// are two sessions that were paid.
    fn payments_among<'a>(&self, objects: &'a [String]) -> Vec<&'a String> {
        objects.iter().filter(|o| o.starts_with("pi_")).collect()
    }

    /// A card's and a SEPA debit's events ([`COUNTRY_METHODS`]); no other type's event carries a country here.
    fn reports_instrument_country(&self, method: &str) -> bool {
        COUNTRY_METHODS.contains(&method)
    }

    fn verify_webhook(
        &self,
        req: &Request,
        s: &Secrets,
        now: i64,
    ) -> Result<Verified, WebhookError> {
        if s.webhook_secrets.is_empty() {
            return Err(WebhookError::NotConfigured);
        }
        let header = req
            .header("stripe-signature")
            .ok_or(WebhookError::BadSignature)?;
        let (t, sigs) = parse_header(header).ok_or(WebhookError::BadSignature)?;
        let payload = signed_payload(t, &req.body);
        let ok = s.webhook_secrets.iter().any(|secret| {
            let want = azlin_proto::hmac_sha256(secret.expose().as_bytes(), &payload);
            sigs.iter().any(|given| azlin_proto::ct_eq(&want, given))
        });
        if !ok {
            return Err(WebhookError::BadSignature);
        }
        if now.abs_diff(t) > TOLERANCE_SECS.to_i64().unsigned_abs() {
            return Err(WebhookError::Stale);
        }
        let ev: Event = serde_json::from_slice(&req.body).map_err(WebhookError::malformed)?;
        let id =
            clean_id(Some(&ev.id)).ok_or_else(|| WebhookError::Malformed("an event id".into()))?;
        let kind = status_kind(&ev.kind, ev.data.object.status.as_deref());
        Ok(Verified {
            events: vec![event_of(&id, ev.created, &kind, &ev.data.object)],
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
            // a PaymentIntent and a refund come with their balance transactions: the euros they became
            let (path, object) = if id.starts_with("cs_") {
                (format!("/v1/checkout/sessions/{id}"), "checkout.session")
            } else if id.starts_with("pi_") {
                (
                    format!(
                        "/v1/payment_intents/{id}?expand%5B%5D=latest_charge.balance_transaction"
                    ),
                    "payment_intent",
                )
            } else if id.starts_with("re_") {
                (
                    format!("/v1/refunds/{id}?expand%5B%5D=balance_transaction"),
                    "refund",
                )
            } else if id.starts_with("du_") {
                (format!("/v1/disputes/{id}"), "dispute")
            } else if id.starts_with("in_") {
                // a renewal's invoice: its PaymentIntent (what a refund of the month names)
                (format!("/v1/invoices/{id}"), "invoice")
            } else {
                return Err(AdapterError::Unsupported(
                    "Stripe reads sessions, payment intents, invoices, refunds and disputes",
                ));
            };
            let v = self.send(http, s, "GET", &path, None, None).await?;
            let o: Object = serde_json::from_value(v).map_err(AdapterError::answer)?;
            let status = o.status.clone().unwrap_or_default();
            // what the object's state means as the event that would have said so
            let kind = match (object, status.as_str()) {
                ("checkout.session", "complete") => "checkout.session.completed".to_string(),
                ("checkout.session", "expired") => "checkout.session.expired".to_string(),
                ("refund", _) => "refund.created".to_string(),
                // one that is over is not opened again by a read
                ("dispute", st @ ("won" | "lost")) => {
                    status_kind("charge.dispute.closed", Some(st))
                }
                ("dispute", st) => status_kind("charge.dispute.created", Some(st)),
                (obj, st) => format!("{obj}.{st}"),
            };
            // the payment's state is part of the read's id (TESTREVIEW27): a session read once as
            // complete but unpaid (a voucher, a transfer) and then as paid is two events, so the
            // paid read is applied, not taken for the first one's repeat
            let paid = o
                .payment_status
                .as_deref()
                .and_then(|p| clean_id(Some(p)))
                .unwrap_or_default();
            let state = clean_id(Some(&status)).unwrap_or_default();
            let event_id = format!("fetch:{id}:{state}:{paid}");
            let created = o.created.unwrap_or(0);
            Ok(event_of(
                &event_id,
                created,
                &kind,
                &Object {
                    object: Some(object.to_string()),
                    ..o
                },
            ))
        })
    }

    fn map(&self, ev: &ProviderEvent) -> Option<Outcome> {
        let failed = || ev.reason.clone().unwrap_or_else(|| "payment_failed".into());
        let (kind, key) = match ev.kind.as_str() {
            // a session completes before the money is there for a debit, a voucher, a transfer
            "checkout.session.completed" if ev.unpaid => (OutcomeKind::Pending, None),
            "checkout.session.completed" => (OutcomeKind::Authorized, None),
            "checkout.session.async_payment_succeeded" => {
                (OutcomeKind::Paid { period: None }, None)
            }
            "checkout.session.async_payment_failed" => {
                (OutcomeKind::Failed { reason: failed() }, ev.payment.clone())
            }
            "checkout.session.expired" => (OutcomeKind::Expired, None),
            "payment_intent.processing" => (OutcomeKind::Pending, None),
            "payment_intent.succeeded" => (OutcomeKind::Paid { period: None }, None),
            "payment_intent.payment_failed" => {
                (OutcomeKind::Failed { reason: failed() }, ev.payment.clone())
            }
            "charge.succeeded" => (OutcomeKind::Linked, None),
            "charge.dispute.created" | "charge.dispute.withdrawn" => (
                OutcomeKind::Reversal(Reversal::Chargeback),
                ev.object_id.clone(),
            ),
            "refund.created" => (
                OutcomeKind::Reversal(Reversal::Refund),
                ev.object_id.clone(),
            ),
            // a reversal that did not stand (MONEY2-9): the refund that failed, the dispute the
            // merchant won - keyed by the object the reversal was booked under
            "refund.failed" | "charge.dispute.won" => (OutcomeKind::Restore, ev.object_id.clone()),
            // the free month's invoice pays nothing; a renewal's pays one month
            "invoice.paid" if ev.amount_cents.unwrap_or(0) > 0 => (
                OutcomeKind::Paid {
                    period: ev.object_id.clone(),
                },
                None,
            ),
            // a failed renewal is retried by Stripe; when it gives up the subscription ends
            "invoice.paid" | "invoice.payment_failed" => (OutcomeKind::Linked, None),
            "customer.subscription.deleted" => (OutcomeKind::RecurringCancelled, None),
            // the issuer wants the payer (3-D Secure): the renewal's invoice says so, and the
            // PaymentIntent behind it; nothing is written, the payer's app asks the provider
            "invoice.payment_action_required" | "payment_intent.requires_action" => {
                (OutcomeKind::ActionRequired, None)
            }
            _ => return None,
        };
        let mut o = Outcome::of(ev, kind);
        // the session a session event is about: an expiry closes a checkout only on its current one
        o.session = ev
            .kind
            .starts_with("checkout.session.")
            .then(|| ev.object_id.clone())
            .flatten();
        // where the euros of the money are read: the payment's PaymentIntent, the refund, the dispute
        o.settle = match &o.kind {
            OutcomeKind::Paid { .. } => ev.payment.clone(),
            OutcomeKind::Reversal(Reversal::Refund)
            | OutcomeKind::Reversal(Reversal::Chargeback) => ev.object_id.clone(),
            _ => None,
        };
        o.key = key;
        o.once = ev.kind == "charge.dispute.withdrawn";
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
                .mandate_ref
                .iter()
                .chain(c.objects.iter())
                .find(|o| o.starts_with("sub_"))
                .and_then(|o| clean_id(Some(o.as_str())))
                .ok_or(AdapterError::Unsupported("no subscription to cancel"))?;
            match self
                .send(
                    http,
                    s,
                    "DELETE",
                    &format!("/v1/subscriptions/{sub}"),
                    None,
                    None,
                )
                .await
            {
                Ok(_) => Ok(()),
                // already gone is what was wanted
                Err(AdapterError::Refused { code, .. }) if code == "resource_missing" => Ok(()),
                Err(e) => Err(e),
            }
        })
    }

    /// A plan whose latest invoice is open with a PaymentIntent that waits for the issuer's step
    /// waits for its payer: the invoice's hosted page is where the payer confirms
    /// (https://docs.stripe.com/billing/subscriptions/overview, "past_due"; the PaymentIntent's
    /// `requires_action` is the issuer's step, https://docs.stripe.com/payments/paymentintents/lifecycle).
    /// Three reads, the last two only for a plan that is `past_due` or `unpaid`.
    fn plan_action<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        c: &'a Checkout,
        _now: i64,
    ) -> BoxFut<'a, Result<PlanAction, AdapterError>> {
        Box::pin(async move {
            let Some(sub) = c
                .mandate_ref
                .iter()
                .chain(c.objects.iter())
                .find(|o| o.starts_with("sub_"))
                .and_then(|o| clean_id(Some(o.as_str())))
            else {
                // the session has not started its plan yet: nothing is due
                return Ok(PlanAction::Settled);
            };
            let plan: PlanRead = match self
                .send(
                    http,
                    s,
                    "GET",
                    &format!("/v1/subscriptions/{sub}"),
                    None,
                    None,
                )
                .await
            {
                Ok(v) => serde_json::from_value(v).map_err(AdapterError::answer)?,
                // gone at the provider: the plan is over
                Err(AdapterError::Refused { code, .. }) if code == "resource_missing" => {
                    return Ok(PlanAction::Ended)
                }
                Err(e) => return Err(e),
            };
            match plan.status.as_deref() {
                Some("canceled" | "incomplete_expired") => return Ok(PlanAction::Ended),
                Some("past_due" | "unpaid") => {}
                _ => return Ok(PlanAction::Settled),
            }
            let Some(invoice) = plan
                .latest_invoice
                .as_ref()
                .and_then(|i| clean_id(Some(i.id())))
            else {
                return Ok(PlanAction::Settled);
            };
            let path = format!("/v1/invoices/{invoice}?expand%5B%5D=payments");
            let read: InvoiceRead =
                serde_json::from_value(self.send(http, s, "GET", &path, None, None).await?)
                    .map_err(AdapterError::answer)?;
            if read.status.as_deref() != Some("open") {
                return Ok(PlanAction::Settled);
            }
            let intent = read
                .payments
                .as_ref()
                .into_iter()
                .flat_map(|p| p.data.iter())
                .filter_map(|p| p.payment.as_ref())
                .filter_map(|p| p.payment_intent.as_ref())
                .find_map(|i| clean_id(Some(i.id())).filter(|i| i.starts_with("pi_")));
            let Some(intent) = intent else {
                return Ok(PlanAction::Settled);
            };
            let path = format!("/v1/payment_intents/{intent}");
            let pi: IntentRead =
                serde_json::from_value(self.send(http, s, "GET", &path, None, None).await?)
                    .map_err(AdapterError::answer)?;
            // the issuer's step is the payer's to confirm here: the PaymentIntent holds for it
            // (`requires_action`), or the payer left or failed it and the invoice stays open
            // (`requires_payment_method` with the issuer's code). A declined card is the
            // provider's own retry and the payer's renewal: no page is opened for it.
            let code = pi
                .last_payment_error
                .as_ref()
                .and_then(|e| e.code.as_deref());
            let asks_the_payer = match pi.status.as_deref() {
                Some("requires_action") => true,
                Some("requires_payment_method") => {
                    code.is_some_and(|c| CONFIRMATION_CODES.contains(&c))
                }
                _ => false,
            };
            if !asks_the_payer {
                return Ok(PlanAction::Settled);
            }
            let url = read
                .hosted_invoice_url
                .as_ref()
                .map(|u| u.expose_owned())
                .filter(|u| self.page_url_ok(u))
                .ok_or(AdapterError::Unsupported(
                    "the invoice has no usable page for the payer",
                ))?;
            Ok(PlanAction::Waiting {
                since: read.created.unwrap_or(0),
                url,
            })
        })
    }

    /// A PaymentIntent: a renewal's invoice is read for its own, a prepaid checkout has one.
    fn refund_target<'a>(
        &'a self,
        http: &'a dyn Http,
        s: &'a Secrets,
        period: Option<&'a str>,
        objects: &'a [String],
        now: i64,
    ) -> BoxFut<'a, Result<Option<String>, AdapterError>> {
        Box::pin(async move {
            match period {
                Some(p) if p.starts_with("pi_") => Ok(Some(p.to_string())),
                Some(p) if p.starts_with("in_") => {
                    self.fetch(http, s, p, now).await.map(|ev| ev.payment)
                }
                _ => super::one_payment(objects, |o| o.starts_with("pi_")),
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
            let pi = clean_id(Some(payment))
                .filter(|p| p.starts_with("pi_"))
                .ok_or(AdapterError::Unsupported(
                    "a Stripe refund names a PaymentIntent",
                ))?;
            let amount = to_stripe(&c.currency, cents)
                .ok_or(AdapterError::Unsupported("an amount too large for Stripe"))?;
            let form = vec![
                ("payment_intent".to_string(), pi.clone()),
                ("amount".to_string(), amount.to_string()),
                ("metadata[provider_ref]".to_string(), c.provider_ref.clone()),
            ];
            let key = bounded_key(&[&c.provider_ref, "refund", &pi, &cents.to_string()]);
            self.send(http, s, "POST", "/v1/refunds", Some(form), Some(key))
                .await
                .map(|_| ())
        })
    }
}
