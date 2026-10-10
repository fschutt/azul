//! `azctl payments cash` (CONTRACT cash v1): the operator's side of cash by post. A letter holds
//! the cash and the customer's activation code (`azlin_token::cash`); `show` reads and checks the
//! code (its MAC, its checkout, the amount, the status), `activate` marks the checkout paid through
//! the provider's path (a `paid` event signed with the webhook secret, posted to the token server:
//! `payment_events`, the tax journal and the sealed drive as for any payment), `reject` records why
//! not. The customer is never told: the app polls its checkout every day.

use azlin_token::cash as tcash;
use serde::Serialize;
use serde_json::{json, Value};

/// A checkout as `cash show` needs it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CheckoutFacts {
    pub id: String,
    pub status: String,
    pub method: String,
    pub tier: String,
    pub months: i64,
    pub amount_cents: i64,
    /// The day it was made (unix seconds).
    pub created_at: i64,
    pub vat_country: Option<String>,
}

/// `payments cash show <code>`: what the code says and whether it can be activated.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CashDoc {
    /// The code as given.
    pub code: String,
    /// It decoded.
    pub reads: bool,
    /// Why it did not.
    pub error: Option<String>,
    pub checkout_id: Option<String>,
    pub amount_cents: Option<u32>,
    pub currency: Option<String>,
    /// `ok`, `wrong` (a typo, or another server's code) or `unchecked` (no cash key here).
    pub mac: String,
    pub checkout: Option<CheckoutFacts>,
    /// The code's amount is the checkout's price.
    pub amount_matches: Option<bool>,
    /// The checkout's status now (`expired` once its 60 days are over, stored or not).
    pub status: Option<String>,
    pub expires_at: Option<String>,
    /// Everything checks out: `activate` and `reject` may run.
    pub can_activate: bool,
    /// What stands in the way, one sentence each.
    pub problems: Vec<String>,
}

/// The document of `code`, checked with `key` (none: the MAC is not checked) against `checkout`
/// (the row the code names; none: no such checkout) at `now`.
pub fn cash_doc(code: &str, key: Option<&[u8]>, checkout: Option<CheckoutFacts>, now: i64) -> CashDoc {
    let _ = (key, checkout, now);
    CashDoc {
        code: code.to_string(),
        reads: false,
        error: None,
        checkout_id: None,
        amount_cents: None,
        currency: None,
        mac: "unchecked".into(),
        checkout: None,
        amount_matches: None,
        status: None,
        expires_at: None,
        can_activate: false,
        problems: Vec::new(),
    }
}

/// Why `activate --received <received>` must not run on `doc` (none: it may).
pub fn activation_refusal(doc: &CashDoc, received: i64, accept_short: bool) -> Option<String> {
    let _ = (doc, received, accept_short);
    Some("not built yet".into())
}

/// The `paid` event `activate` signs and posts to the token server's webhook: the provider's
/// shape, `amount_cents` what arrived, `provider_ref` and `method` `cash`; `nonce` makes its
/// `event_id` new for every activation run.
pub fn paid_event(checkout_id: &str, received: i64, now: i64, nonce: &str) -> Value {
    let _ = (checkout_id, received, now, nonce);
    json!({})
}

/// A rejection reason as the customer's app shows it: trimmed, 1 to 300 characters, no control
/// characters.
pub fn reason_ok(reason: &str) -> Result<String, String> {
    let _ = reason;
    Err("not built yet".into())
}

/// The status a cash checkout has at `now`: `expired` past its 60 days while still waiting.
pub fn status_now(facts: &CheckoutFacts, now: i64) -> String {
    let _ = now;
    facts.status.clone()
}

#[allow(dead_code)]
const _USES: &str = tcash::METHOD;

#[cfg(test)]
#[path = "cash_tests.rs"]
mod tests;
