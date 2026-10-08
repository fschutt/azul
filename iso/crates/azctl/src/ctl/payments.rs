//! `azctl payments` (PLAN.md §18.2, §18.10, D50): chargebacks, SEPA returns and refunds, as the
//! provider's webhook recorded them in `payment_events`, with their checkout. Payer and drive are
//! unlinkable (D37): nothing here names a drive, and nothing can lock one. The actions are the plan's:
//! accept the loss of one period, or stop issuing period tokens to the mandate after a repeat.

use serde::Serialize;

use super::control::Ctl;
use super::out::Action;

/// One `payment_events` row with its checkout's facts.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EventRow {
    pub id: i64,
    pub at: i64,
    pub checkout_id: String,
    /// `paid` | `declined` | `sepa_return` | `chargeback` | `refund`.
    pub kind: String,
    pub amount_cents: i64,
    pub vat_country: Option<String>,
    pub provider_ref: Option<String>,
    pub reason: Option<String>,
    pub action: Option<String>,
    /// A reversal nobody acted on yet.
    pub open: bool,
    pub tier: Option<String>,
    pub method: Option<String>,
    pub mandate_ref: Option<String>,
    pub checkout_status: Option<String>,
}

/// The listed window's counts.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct Summary {
    pub open: i64,
    pub reversals: i64,
    pub reversed_cents: i64,
}

/// `payments list`.
#[derive(Debug, Clone, Serialize)]
pub struct ListDoc {
    pub all: bool,
    pub kind: Option<String>,
    pub days: i64,
    pub events: Vec<EventRow>,
    pub summary: Summary,
}

/// The checkout of an event (the payment side's own record, kept 10 years for tax).
#[derive(Debug, Clone, Serialize)]
pub struct CheckoutRow {
    pub id: String,
    pub tier: String,
    pub method: String,
    pub months: i64,
    pub amount_cents: i64,
    pub vat_country: Option<String>,
    pub status: String,
    pub created_at: i64,
    pub approved_at: Option<i64>,
    pub tokens_issued: i64,
    pub mandate_ref: Option<String>,
    pub provider_ref: Option<String>,
}

/// Another event of the same checkout.
#[derive(Debug, Clone, Serialize)]
pub struct EventBrief {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub amount_cents: i64,
    pub action: Option<String>,
}

/// The payment mandate behind a checkout (SEPA), across its checkouts.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MandateRow {
    #[serde(rename = "ref")]
    pub reference: String,
    pub checkouts: i64,
    pub reversals: i64,
    /// Period tokens are refused for it (`payments stop-mandate`, or a repeat by the webhook).
    pub stopped: bool,
}

/// `payments show <id>`.
#[derive(Debug, Clone, Serialize)]
pub struct ShowDoc {
    pub event: EventRow,
    pub checkout: Option<CheckoutRow>,
    pub checkout_events: Vec<EventBrief>,
    pub mandate: Option<MandateRow>,
    pub actions: Vec<String>,
    pub notes: Vec<String>,
}

/// A reversal (SEPA return, chargeback, refund) whose `action` is still empty.
pub fn is_open(kind: &str, action: Option<&str>) -> bool {
    todo!("is_open({kind}, {action:?})")
}

/// Open reversals first, then newest first.
pub fn sort_events(events: &mut [EventRow]) {
    todo!("sort_events({})", events.len())
}

/// The counts over `events`.
pub fn summary(events: &[EventRow]) -> Summary {
    todo!("summary({})", events.len())
}

/// What the plan lets the operator do now: `accept` an open reversal, `stop-mandate` a mandate
/// that still gets tokens. Never a refund (the provider's) and never a drive (unlinkable).
pub fn actions_for(event: &EventRow, mandate: Option<&MandateRow>) -> Vec<String> {
    todo!("actions_for({}, {})", event.id, mandate.is_some())
}

/// The plan's rules for the operator, as sentences.
pub fn notes() -> Vec<String> {
    todo!("notes")
}

/// `payments list [--all] [--kind K] [--days N]`.
pub async fn list_doc(
    ctl: &Ctl,
    all: bool,
    kind: Option<&str>,
    days: i64,
) -> anyhow::Result<ListDoc> {
    todo!("list_doc({}, {all}, {kind:?}, {days})", ctl.env)
}

/// `payments show <id>`.
pub async fn show_doc(ctl: &Ctl, id: i64) -> anyhow::Result<ShowDoc> {
    todo!("show_doc({}, {id})", ctl.env)
}

/// `payments accept <id> [--note ..]`: the loss of one period is accepted (§18.2).
pub async fn accept(
    ctl: &Ctl,
    id: i64,
    note: Option<&str>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    todo!("accept({}, {id}, {note:?}, {yes}, {dry_run})", ctl.env)
}

/// `payments stop-mandate <id>`: no more period tokens for the event's mandate (§18.2).
pub async fn stop_mandate(ctl: &Ctl, id: i64, yes: bool, dry_run: bool) -> anyhow::Result<Action> {
    todo!("stop_mandate({}, {id}, {yes}, {dry_run})", ctl.env)
}

pub fn list_text(doc: &ListDoc) -> String {
    todo!("list_text({})", doc.events.len())
}

pub fn show_text(doc: &ShowDoc) -> String {
    todo!("show_text({})", doc.event.id)
}
