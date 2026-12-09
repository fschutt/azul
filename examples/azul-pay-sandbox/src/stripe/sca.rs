//! Strong customer authentication (3-D Secure, PSD2 SCA) in the Stripe-shaped test provider: the
//! documented 3-D Secure test cards and what each does, the card checkout's
//! `payment_method_options[card][request_three_d_secure]`, a plan's saved card, and a renewal the
//! issuer asks the payer to confirm (`invoice.payment_action_required`, the hosted invoice page).
//!
//! Every behaviour here is one Stripe documents; README.md names the page and the day it was read,
//! and lists where this stand-in differs from the real service. Nothing of a card is kept: only
//! how it behaves (a [`Kind`]).
//!
//! - The test cards: https://docs.stripe.com/testing (3D Secure section, read 2026-12-09).
//! - The option and its values: https://docs.stripe.com/payments/3d-secure/authentication-flow
//!   (read 2026-12-09 in a search summary of the page).
//! - Renewals that need the payer: https://docs.stripe.com/billing/subscriptions/webhooks (read
//!   2026-12-09): `invoice.payment_action_required` "is sent when the invoice requires customer
//!   authentication"; a failed renewal leaves the subscription `past_due`; the PaymentIntent is
//!   `requires_action` when the customer has to complete the authentication.
//! - The hosted invoice page: https://docs.stripe.com/invoicing/hosted-invoice-page (read
//!   2026-12-09): a private URL, `hosted_invoice_url` in the Invoice, and for SCA "the hosted
//!   invoice page shows your customers the payment confirmation modal".

use serde_json::{json, Value};

use super::{error, event, FakeStripe, Intent, Pay, Session, Subscription, DAY, DECLINED, SHAPE};
use crate::engine::{bound, take, Cx, Request, Response};
use crate::{kit, util};

/// The values Stripe documents for `payment_method_options[card][request_three_d_secure]`.
static REQUESTS: [&str; 3] = ["automatic", "any", "challenge"];

/// The form field of the option.
const FIELD: &str = "payment_method_options[card][request_three_d_secure]";

/// The words of an authentication that was not made (Stripe's own, as the base 3-D Secure step
/// uses them).
const NOT_AUTHENTICATED: &str = "We are unable to authenticate your payment method. Choose another payment method and try again.";

/// How a documented 3-D Secure test card behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// `4000002500003155`: needs authentication for off-session payments unless the card was set
    /// up for future payments; once it is set up, off-session payments need none. A payment with
    /// the payer present is always authenticated.
    UnlessSetUp,
    /// `4000002760003184`: authentication for all transactions, however the card was set up.
    /// Every renewal needs the payer again.
    Always,
    /// `4000003800000446`: already set up for off-session use. One-off and other on-session
    /// payments are authenticated; every off-session payment succeeds.
    AlreadySetUp,
    /// `4000008260003178`: one-off payments are authenticated, and every payment is declined with
    /// `insufficient_funds`, also after a successful authentication or when set up before.
    InsufficientFunds,
    /// `4000000000003220` and `4000008400000027`: authentication must be completed or the payment
    /// fails.
    Required,
    /// `4000008400001629`: authentication is required; the payment is declined after it with
    /// `card_declined`.
    DeclinedAfter,
    /// `4000008400001280`: the 3-D Secure lookup fails with a processing error; the payment is
    /// declined with `card_declined`.
    LookupFails,
    /// `4000000000003055`: 3-D Secure is supported but not required: the payer is asked only when
    /// the checkout requests it (`any` or `challenge`).
    Supported,
    /// `4000000032200000`: authentication is always required and flows frictionlessly: it
    /// succeeds without a prompt.
    Frictionless,
    /// `4000000000000341`: attaching the card to a Customer works; every attempt to charge it
    /// fails. No authentication.
    ChargeFails,
}

/// The documented cards, by number. Numbers only select a behaviour; they are never kept.
static KINDS: [(&str, Kind); 11] = [
    ("4000002500003155", Kind::UnlessSetUp),
    ("4000002760003184", Kind::Always),
    ("4000003800000446", Kind::AlreadySetUp),
    ("4000008260003178", Kind::InsufficientFunds),
    ("4000000000003220", Kind::Required),
    ("4000008400000027", Kind::Required),
    ("4000008400001629", Kind::DeclinedAfter),
    ("4000008400001280", Kind::LookupFails),
    ("4000000000003055", Kind::Supported),
    ("4000000032200000", Kind::Frictionless),
    ("4000000000000341", Kind::ChargeFails),
];

/// The behaviour of the card `number` (digits only), if it is one of the documented 3-D Secure
/// cards.
pub(super) fn kind_of(number: &str) -> Option<Kind> {
    KINDS.iter().find(|(n, _)| *n == number).map(|(_, k)| *k)
}

/// What a renewal of a plan does on a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Renewal {
    Pays,
    /// The issuer asks the payer to authenticate: `requires_action`.
    NeedsAction,
    /// The card is declined with this decline code.
    Declines(&'static str),
}

impl Kind {
    /// Whether a payment with the payer present is asked to authenticate, given what the checkout
    /// requested (`automatic` when it did not say).
    pub(super) fn prompts(self, request: Option<&str>) -> bool {
        match self {
            Kind::UnlessSetUp
            | Kind::Always
            | Kind::AlreadySetUp
            | Kind::InsufficientFunds
            | Kind::Required
            | Kind::DeclinedAfter => true,
            Kind::Supported => matches!(request, Some("any" | "challenge")),
            Kind::LookupFails | Kind::Frictionless | Kind::ChargeFails => false,
        }
    }

    /// Whether the card, once authenticated at the checkout, counts as set up for off-session
    /// payments. "Always" never does: the issuer asks every time.
    pub(super) fn sets_up(self) -> bool {
        !matches!(self, Kind::Always)
    }

    /// What a renewal without the payer does on this card.
    pub(super) fn renewal(self, set_up: bool) -> Renewal {
        match self {
            Kind::Always => Renewal::NeedsAction,
            Kind::UnlessSetUp if !set_up => Renewal::NeedsAction,
            Kind::InsufficientFunds => Renewal::Declines("insufficient_funds"),
            // the pages name no decline code for these: the sandbox picks the generic one
            Kind::DeclinedAfter | Kind::ChargeFails => Renewal::Declines("generic_decline"),
            _ => Renewal::Pays,
        }
    }

    /// What the card says after a challenge that ends in a decline: code, decline code, message.
    fn after(self) -> Option<(String, String, String)> {
        match self {
            Kind::InsufficientFunds => Some(("card_declined".into(), "insufficient_funds".into(), "Your card has insufficient funds.".into())),
            _ => None,
        }
    }

    /// Whether the card is declined once the payer has authenticated.
    fn declines_after(self) -> bool {
        matches!(self, Kind::InsufficientFunds | Kind::DeclinedAfter)
    }
}

/// The request a session was made with: none, or one of [`REQUESTS`]. It is a card option, so a
/// session for another method that carries it is refused (what Stripe does with it is not in the
/// pages this stand-in was written from; refusing makes a backend that sends it for a debit
/// show in its tests).
pub(super) fn requested(get: &dyn Fn(&str) -> Option<String>, method: &str) -> Result<Option<String>, (u16, Value)> {
    let Some(value) = get(FIELD) else {
        return Ok(None);
    };
    if method != "card" {
        return Err(error(400, "invalid_request_error", Some("parameter_invalid"), &format!("{FIELD} needs card in payment_method_types.")));
    }
    if !REQUESTS.contains(&value.as_str()) {
        return Err(error(400, "invalid_request_error", Some("parameter_invalid"), &format!("Invalid {FIELD}: it is one of automatic, any, challenge.")));
    }
    Ok(Some(value))
}

/// An open invoice that waits for its payer.
#[derive(Debug, Clone)]
pub(super) struct Pending {
    sub: String,
    pi: String,
    amount: i64,
}

impl FakeStripe {
    /// The challenge a documented card asks for where the base paths do not: the card of a plan
    /// (saved with a SetupIntent), and in a one-off payment the cards the base table does not
    /// know ([`Kind::Supported`], [`Kind::InsufficientFunds`]). None: the base path goes on.
    pub(super) fn sca_challenge(&mut self, cx: &mut Cx<'_>, s: &Session, kind: Option<Kind>) -> Option<Pay> {
        let kind = kind?;
        if !kind.prompts(s.three_ds.as_deref()) {
            return None;
        }
        // a plan with a free first month moves no money now: the card is only saved, so nothing
        // is declined at the checkout (the renewals decline, see [`Kind::renewal`])
        let then_decline = kind.declines_after() && !(s.mode == "subscription" && s.trial_days > 0);
        if s.mode == "subscription" {
            let id = util::id("seti_");
            self.intents.insert(
                id.clone(),
                Intent {
                    id: id.clone(),
                    session: s.id.clone(),
                    amount: s.amount,
                    currency: s.currency.clone(),
                    status: "requires_action".into(),
                    method: "card".into(),
                    metadata_ref: s.sub_ref.clone(),
                    received: 0,
                    refunded: 0,
                    charge: String::new(),
                    country: Some("US".into()),
                    brand: Some("visa".into()),
                    error: None,
                    challenge: Some(then_decline),
                    created: cx.now,
                    setup: true,
                    after: kind.after(),
                },
            );
            bound(&mut self.intents);
            return Some(Pay::Challenge(id));
        }
        if !matches!(kind, Kind::Supported | Kind::InsufficientFunds) {
            return None;
        }
        let pi = self.intent_for(cx, s);
        if let Some(i) = self.intents.get_mut(&pi) {
            i.brand = Some("visa".into());
            i.country = Some("US".into());
            i.status = "requires_action".into();
            i.error = None;
            i.challenge = Some(then_decline);
            i.after = kind.after();
        }
        Some(Pay::Challenge(pi))
    }

    /// The challenge of a plan's card answered: the plan starts, or the card is not saved and the
    /// session stays open for another card.
    pub(super) fn setup_answered(&mut self, cx: &mut Cx<'_>, i: &Intent, completed: bool, then_decline: bool) -> Pay {
        let Some(session) = self.sessions.get(&i.session).cloned() else {
            return Pay::Closed;
        };
        let outcome = if !completed {
            Some(("authentication_required".to_string(), NOT_AUTHENTICATED.to_string()))
        } else if then_decline {
            let (code, _, message) = i.after.clone().unwrap_or_else(|| ("card_declined".into(), "generic_decline".into(), DECLINED.into()));
            Some((code, message))
        } else {
            None
        };
        if let Some(x) = self.intents.get_mut(&i.id) {
            x.challenge = None;
            x.status = if outcome.is_none() { "succeeded" } else { "requires_payment_method" }.into();
        }
        match outcome {
            Some((code, message)) => Pay::Declined { code, message },
            None => {
                self.subscribed(cx, &session);
                Pay::Paid { last4: String::new() }
            }
        }
    }

    /// A renewal that does not simply pay: the issuer asks the payer to authenticate, or declines.
    /// None: the base renewal goes on. Some(true): charged (or tried) at this period.
    pub(super) fn renew_sca(&mut self, cx: &mut Cx<'_>, sub: &Subscription) -> Option<bool> {
        let by_card = sub.card.map_or(Renewal::Pays, |k| k.renewal(sub.set_up));
        let renewal = if take(&mut cx.switches.auth_required_next_renewal) { Renewal::NeedsAction } else { by_card };
        match renewal {
            Renewal::Pays => None,
            Renewal::NeedsAction => {
                self.renewal_needs_action(cx, sub);
                Some(true)
            }
            Renewal::Declines(decline) => {
                self.renewal_declined(cx, sub, decline);
                Some(true)
            }
        }
    }

    /// A PaymentIntent of a renewal, waiting or failed.
    fn renewal_intent(&mut self, cx: &Cx<'_>, sub: &Subscription, status: &str, error: Option<(String, String, String)>) -> String {
        let pi = util::id("pi_");
        self.intents.insert(
            pi.clone(),
            Intent {
                id: pi.clone(),
                session: String::new(),
                amount: sub.amount,
                currency: sub.currency.clone(),
                status: status.into(),
                method: "card".into(),
                metadata_ref: None,
                received: 0,
                refunded: 0,
                charge: util::id("ch_"),
                country: Some("US".into()),
                brand: Some("visa".into()),
                error,
                challenge: None,
                created: cx.now,
                setup: false,
                after: None,
            },
        );
        bound(&mut self.intents);
        pi
    }

    /// Off-session, the issuer wants the payer: the PaymentIntent is `requires_action`, the
    /// invoice stays open with its hosted page, the subscription is `past_due`, and the webhooks
    /// say so (`payment_intent.requires_action`, `invoice.payment_action_required`, and the
    /// `invoice.payment_failed` the Billing page lists for a payment that did not go through).
    fn renewal_needs_action(&mut self, cx: &mut Cx<'_>, sub: &Subscription) {
        // the payer confirms on the invoice's hosted page, not on a checkout's 3-D Secure page:
        // the PaymentIntent keeps no challenge
        let pi = self.renewal_intent(cx, sub, "requires_action", None);
        let mut invoice = Self::invoice_json(sub, 0, "subscription_cycle", Some(&pi), cx.now);
        let invoice_id = invoice["id"].as_str().unwrap_or_default().to_string();
        invoice["status"] = json!("open");
        invoice["amount_remaining"] = json!(sub.amount);
        invoice["attempt_count"] = json!(1);
        invoice["hosted_invoice_url"] = json!(format!("{}/stripe/i/{invoice_id}", cx.base));
        let invoice = self.keep_invoice(invoice);
        self.pending.insert(invoice_id, Pending { sub: sub.id.clone(), pi: pi.clone(), amount: sub.amount });
        bound(&mut self.pending);
        if let Some(s) = self.subscriptions.get_mut(&sub.id) {
            s.status = "past_due".into();
        }
        if let Some(i) = self.intents.get(&pi) {
            cx.emit(event("payment_intent.requires_action", Self::intent_json(i), cx.now));
        }
        cx.emit(event("invoice.payment_action_required", invoice.clone(), cx.now));
        cx.emit(event("invoice.payment_failed", invoice, cx.now));
    }

    /// Off-session, the card is declined (not an authentication): a plain failed renewal.
    fn renewal_declined(&mut self, cx: &mut Cx<'_>, sub: &Subscription, decline: &str) {
        let message = if decline == "insufficient_funds" { "Your card has insufficient funds." } else { DECLINED };
        let error = ("card_declined".to_string(), decline.to_string(), message.to_string());
        let pi = self.renewal_intent(cx, sub, "requires_payment_method", Some(error));
        let invoice = Self::invoice_json(sub, 0, "subscription_cycle", Some(&pi), cx.now);
        let invoice = self.keep_invoice(invoice);
        if let Some(s) = self.subscriptions.get_mut(&sub.id) {
            s.status = "past_due".into();
        }
        if let Some(i) = self.intents.get(&pi) {
            cx.emit(event("payment_intent.payment_failed", Self::intent_json(i), cx.now));
        }
        cx.emit(event("invoice.payment_failed", invoice, cx.now));
    }

    // ---- the hosted invoice page ----

    /// The hosted invoice page: what is due, and the bank's confirmation for it.
    pub(super) fn invoice_page(&self, id: &str) -> Response {
        let Some(invoice) = self.invoices.get(id) else {
            return Self::closed_page(404);
        };
        let amount = kit::money(invoice["amount_due"].as_i64().unwrap_or(0), invoice["currency"].as_str().unwrap_or("eur"));
        let body = if self.pending.contains_key(id) {
            format!(
                "<h2>Test bank: confirm this payment</h2><p>Your bank asks you to confirm {} for your plan (3-D Secure).</p>\
                 <form method=\"post\"><button name=\"action\" value=\"complete\">Complete</button>\
                 <button class=\"plain\" name=\"action\" value=\"fail\">Fail</button></form>",
                kit::esc(&amount)
            )
        } else {
            format!("<h2>Invoice</h2><p>{} - status: {}.</p>", kit::esc(&amount), kit::esc(invoice["status"].as_str().unwrap_or("open")))
        };
        Response::html(200, kit::single("Invoice", SHAPE, &body, ""))
    }

    /// The payer answers the bank on the hosted page. A completed confirmation pays the invoice
    /// once: a second answer for a paid invoice changes nothing.
    pub(super) fn invoice_submit(&mut self, cx: &mut Cx<'_>, id: &str, req: &Request<'_>) -> Response {
        let json_wanted = req.header("content-type").is_some_and(|t| t.contains("json"));
        let action = if json_wanted {
            req.json().get("action").and_then(Value::as_str).unwrap_or("").to_string()
        } else {
            req.form().get("action").cloned().unwrap_or_default()
        };
        if !self.invoices.contains_key(id) {
            return Self::closed_page(404);
        }
        let Some(pending) = self.pending.get(id).cloned() else {
            // paid already: no second payment, no event
            return self.invoice_page(id);
        };
        let ok = action == "complete";
        if ok {
            self.invoice_paid(cx, id, &pending);
        } else {
            self.invoice_not_confirmed(cx, id, &pending);
        }
        if json_wanted {
            return Response::json(200, json!({"invoice": id, "paid": ok}));
        }
        self.invoice_page(id)
    }

    /// The confirmation was given: the PaymentIntent succeeds, the invoice is paid, the plan
    /// goes on and counts the card as set up.
    fn invoice_paid(&mut self, cx: &mut Cx<'_>, id: &str, p: &Pending) {
        let Some(i) = self.intents.get_mut(&p.pi) else {
            return;
        };
        i.status = "succeeded".into();
        i.received = p.amount;
        i.error = None;
        i.challenge = None;
        let (charge, intent) = (Self::charge_json(i), Self::intent_json(i));
        self.pending.remove(id);
        let Some(sub) = self.subscriptions.get_mut(&p.sub) else {
            return;
        };
        sub.periods += 1;
        sub.status = "active".into();
        sub.next_at += 30 * DAY;
        sub.set_up = true;
        let sub = sub.clone();
        let invoice = Self::invoice_json(&sub, p.amount, "subscription_cycle", Some(&p.pi), cx.now);
        // the invoice keeps its id and its page: it is the same invoice, now paid
        let page = self.invoices.get(id).and_then(|old| old.get("hosted_invoice_url")).cloned();
        let mut paid = invoice;
        paid["id"] = json!(id);
        paid["status"] = json!("paid");
        paid["amount_remaining"] = json!(0);
        if let Some(page) = page {
            paid["hosted_invoice_url"] = page;
        }
        let paid = self.keep_invoice(paid);
        cx.emit(event("charge.succeeded", charge, cx.now));
        cx.emit(event("payment_intent.succeeded", intent, cx.now));
        cx.emit(event("invoice.paid", paid, cx.now));
    }

    /// The payer left the bank's step without confirming: the payment failed with
    /// `authentication_required`, the invoice stays open and the payer may try again.
    fn invoice_not_confirmed(&mut self, cx: &mut Cx<'_>, id: &str, p: &Pending) {
        let Some(i) = self.intents.get_mut(&p.pi) else {
            return;
        };
        i.status = "requires_payment_method".into();
        i.error = Some(("authentication_required".into(), String::new(), NOT_AUTHENTICATED.into()));
        let intent = Self::intent_json(i);
        let invoice = self.invoices.get(id).cloned().unwrap_or(Value::Null);
        cx.emit(event("payment_intent.payment_failed", intent, cx.now));
        cx.emit(event("invoice.payment_failed", invoice, cx.now));
    }
}
