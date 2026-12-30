//! `azctl payments` (D37, D50): chargebacks, SEPA returns and refunds, as the
//! provider's webhook recorded them in `payment_events`, with their checkout. Payer and drive are
//! unlinkable (D37): nothing here names a drive, and nothing can lock one. The actions are the plan's:
//! accept the loss of one period, or stop issuing period tokens to the mandate after a repeat.

use azlin_proto::args;
use azlin_proto::hrana::{HranaError, Row, Stmt};
use azlin_proto::outcome::{Outcome, Undoable};
use azlin_proto::payment_events::{kept_in, Late};
use azlin_tax::money::{totals, Money};
use azlin_token::payments::{
    answered_sql, restore_approval, restore_ref, stopping_sql, Approval, Restored, ACCEPTED,
    CASH_HANDOFF_KEPT_DAYS, HANDOFF_KEPT_DAYS, REVERSALS, STOP_MANDATE,
};
use azlin_token::providers::{Checkout, Http, Provider, Providers};
use azul_pay_methods::currency::{decimal_text, parse_decimal, CurrencyConverter};
use azul_pay_methods::Amount;
use serde::Serialize;
use serde_json::json;

use super::case::Said;
use super::config;
use super::control::Ctl;
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};
use azinit::util::now;

/// One `payment_events` row with its checkout's facts.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EventRow {
    pub id: i64,
    pub at: i64,
    pub checkout_id: String,
    /// `paid` | `declined` | `sepa_return` | `chargeback` | `refund`.
    pub kind: String,
    /// In the minor unit of [`EventRow::currency`].
    pub amount_cents: i64,
    /// The checkout's currency (ISO 4217; `EUR` for a checkout from before the column): what
    /// `amount_cents` counts in (ARCH27 K8-13: every amount was shown as euros).
    pub currency: String,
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
    /// The euros reversed (reversals in euros alone; ARCH27 K8-13: other currencies were added in
    /// as if they were euros).
    pub reversed_cents: i64,
    /// What was reversed, per currency.
    pub reversed: Vec<Money>,
}

/// The most rows `payments list` and `payments unsettled` show. More are counted and said, never
/// cut without a word (REVIEW28 C6-12).
pub const LIST_MAX: usize = 500;

/// `rows` cut to `max`, and whether anything was left out.
pub fn cut<T>(mut rows: Vec<T>, max: usize) -> (Vec<T>, bool) {
    let cut = rows.len() > max;
    rows.truncate(max);
    (rows, cut)
}

/// `payments list`.
#[derive(Debug, Clone, Serialize)]
pub struct ListDoc {
    pub all: bool,
    pub kind: Option<String>,
    pub days: azlin_proto::units::Days,
    pub events: Vec<EventRow>,
    /// The counts over the `events` shown.
    pub summary: Summary,
    /// How many events the window holds: more than `events` when the list was cut.
    pub total: i64,
    /// The window held more than [`LIST_MAX`] events: the newest are shown.
    pub truncated: bool,
}

/// The checkout of an event (the payment side's own record, kept 10 years for tax).
#[derive(Debug, Clone, Serialize)]
pub struct CheckoutRow {
    pub id: String,
    pub tier: String,
    pub method: String,
    pub months: i64,
    /// In the minor unit of [`CheckoutRow::currency`].
    pub amount_cents: i64,
    pub currency: String,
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
    /// The checkout's payment in its provider's own dashboard (test or live by the environment),
    /// where the provider has a link to one payment; the stand-ins' state page locally.
    pub dashboard: Option<String>,
    pub checkout_events: Vec<EventBrief>,
    pub mandate: Option<MandateRow>,
    pub actions: Vec<String>,
    pub notes: Vec<String>,
}

/// A reversal (SEPA return, chargeback, refund) whose `action` is still empty.
pub fn is_open(kind: &str, action: Option<&str>) -> bool {
    REVERSALS.contains(&kind) && action.is_none_or(|a| a.trim().is_empty())
}

/// Open reversals first, then newest first.
pub fn sort_events(events: &mut [EventRow]) {
    events.sort_by(|a, b| b.open.cmp(&a.open).then(b.at.cmp(&a.at)));
}

/// The counts over `events`.
pub fn summary(events: &[EventRow]) -> Summary {
    let reversals = events
        .iter()
        .filter(|e| REVERSALS.contains(&e.kind.as_str()));
    let reversed = totals(reversals.map(|e| Money::new(e.amount_cents, &e.currency)));
    Summary {
        open: events.iter().filter(|e| e.open).count() as i64,
        reversals: events
            .iter()
            .filter(|e| REVERSALS.contains(&e.kind.as_str()))
            .count() as i64,
        reversed_cents: reversed
            .iter()
            .find(|m| m.currency == "EUR")
            .map_or(0, |m| m.minor),
        reversed,
    }
}

/// What the plan lets the operator do now: `accept` an open reversal, `stop-mandate` a mandate
/// that still gets tokens. Never a refund (the provider's) and never a drive (unlinkable).
pub fn actions_for(event: &EventRow, mandate: Option<&MandateRow>) -> Vec<String> {
    let mut out = Vec::new();
    if event.open {
        out.push("accept".to_string());
    }
    let reversal = REVERSALS.contains(&event.kind.as_str());
    if reversal && mandate.is_some_and(|m| !m.stopped) {
        out.push("stop-mandate".to_string());
    }
    // a late payment nobody decided on: the customer served by hand, or the money kept on purpose (X-DELTA-NODE6-9);
    // `show_doc` takes the offer back from one a refund booked after it already answers (X-DELTA-NODE9-1)
    if is_late(event) {
        out.push("keep".to_string());
    }
    out
}

/// The late word `event` carries: a `paid` event whose action is one of the late words (booked for the operator to
/// refund, [`Late`]); none for any other event, and for one the operator decided on.
fn late_of(event: &EventRow) -> Option<Late> {
    if event.kind != "paid" {
        return None;
    }
    event.action.as_deref().and_then(Late::parse)
}

/// Whether `event` is a late payment nobody decided on. A decision is in the word's place on [`EventRow::action`]
/// ([`action_shown`]), so an event decided - by its action or, for a second payment, by its reason - is none.
pub fn is_late(event: &EventRow) -> bool {
    late_of(event).is_some()
}

/// The plan's rules for the operator, as sentences.
pub fn notes() -> Vec<String> {
    vec![
        "Payer and drive are unlinkable (D37): a payment event names a checkout, never a drive, and nothing here can lock one. A drive without a redeemed period token turns read-only by itself after its grace period (§18.2).".to_string(),
        "A reversal costs at most one period (§18.2): accept it. A repeat on the same mandate stops period tokens for that mandate (`payments stop-mandate`; the webhook does it on the second reversal by itself).".to_string(),
        "Refunds happen at the payment provider, never here.".to_string(),
    ]
}

/// The columns of an [`EventRow`]: the event and its checkout.
const EVENT_SQL: &str = "select pe.id, pe.at, pe.checkout_id, pe.kind, pe.amount_cents, pe.vat_country, pe.provider_ref, pe.reason, pe.action, c.tier, c.method, c.mandate_ref, c.status as checkout_status, c.currency as currency from payment_events pe left join checkouts c on c.id = pe.checkout_id";

/// A row's `currency`, upper case; `EUR` where it is empty (a checkout from before the column).
fn currency_of(r: &Row<'_>) -> String {
    Money::new(0, &r.opt_str("currency").unwrap_or_default()).currency
}

/// `PLN 21.50`: an amount in its own currency's name and decimals.
pub fn money(minor: i64, currency: &str) -> String {
    Money::new(minor, currency).text()
}

/// The action of an event as the operator reads it. The decision on a SECOND payment is written in its `reason` and its
/// word, which the books read, stays in the `action` column (`azlin_proto::payment_events::keep_stmt`,
/// X-DELTA-NODE9-2): the decision is said in the word's place, so a payment kept is no longer "refund it" to the list,
/// to `show`, to `keep` itself and to AzCtl.
fn action_shown(action: Option<String>, reason: Option<&str>) -> Option<String> {
    if kept_in(reason) {
        reason.map(String::from)
    } else {
        action
    }
}

fn event_of(r: Row<'_>) -> EventRow {
    let kind = r.str("kind");
    let reason = r.opt_str("reason");
    let action = action_shown(
        r.opt_str("action").filter(|a| !a.is_empty()),
        reason.as_deref(),
    );
    EventRow {
        id: r.i64("id"),
        at: r.i64("at"),
        checkout_id: r.str("checkout_id"),
        open: is_open(&kind, action.as_deref()),
        kind,
        amount_cents: r.i64("amount_cents"),
        currency: currency_of(&r),
        vat_country: r.opt_str("vat_country"),
        provider_ref: r.opt_str("provider_ref"),
        reason,
        action,
        tier: r.opt_str("tier"),
        method: r.opt_str("method"),
        mandate_ref: r.opt_str("mandate_ref"),
        checkout_status: r.opt_str("checkout_status"),
    }
}

/// `payments list [--all] [--kind K] [--days N]`.
pub async fn list_doc(
    ctl: &Ctl,
    all: bool,
    kind: Option<&str>,
    days: azlin_proto::units::Days,
) -> anyhow::Result<ListDoc> {
    // from the start of the window's first day: `at` is a day's start (D37)
    let since = azlin_proto::time::day_start(
        now().saturating_sub(days.max(azlin_proto::units::Days::new(1)).secs().to_i64()),
    );
    let filter = match (kind, all) {
        (Some(_), _) => " and pe.kind = ?",
        (None, true) => "",
        (None, false) => " and pe.kind in ('sepa_return', 'chargeback', 'refund')",
    };
    // the id orders the events of one day; one more than is shown tells that there are more
    let sql = format!(
        "{EVENT_SQL} where pe.at >= ?{filter} order by pe.at desc, pe.id desc limit {}",
        LIST_MAX + 1
    );
    let rows = match kind {
        Some(k) => ctl.client.query(&sql, args![since, k]).await?,
        None => ctl.client.query(&sql, args![since]).await?,
    };
    let (mut events, truncated) = cut(rows.iter().map(event_of).collect(), LIST_MAX);
    let total = if truncated {
        let sql = format!("select count(*) as n from payment_events pe where pe.at >= ?{filter}");
        match kind {
            Some(k) => count(ctl, &sql, args![since, k]).await?,
            None => count(ctl, &sql, args![since]).await?,
        }
    } else {
        events.len() as i64
    };
    sort_events(&mut events);
    let summary = summary(&events);
    Ok(ListDoc {
        all,
        kind: kind.map(String::from),
        days,
        events,
        summary,
        total,
        truncated,
    })
}

async fn count(ctl: &Ctl, sql: &str, args: Vec<azlin_proto::hrana::Value>) -> anyhow::Result<i64> {
    let rows = ctl.client.query(sql, args).await?;
    Ok(rows.first().map(|r| r.i64("n")).unwrap_or(0))
}

/// `payments show <id>`.
pub async fn show_doc(ctl: &Ctl, id: i64) -> anyhow::Result<ShowDoc> {
    let sql = format!("{EVENT_SQL} where pe.id = ?");
    let rows = ctl.client.query(&sql, args![id]).await?;
    let event = rows
        .first()
        .map(event_of)
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no payment event {id}")))?;
    let c = ctl
        .client
        .query(
            "select * from checkouts where id = ?",
            args![event.checkout_id.clone()],
        )
        .await?;
    let checkout = c.first().map(|r| CheckoutRow {
        id: r.str("id"),
        tier: r.str("tier"),
        method: r.str("method"),
        months: r.i64("months"),
        amount_cents: r.i64("amount_cents"),
        currency: currency_of(&r),
        vat_country: r.opt_str("vat_country"),
        status: r.str("status"),
        created_at: r.i64("created_at"),
        approved_at: r.opt_i64("approved_at"),
        tokens_issued: r.i64("tokens_issued"),
        mandate_ref: r.opt_str("mandate_ref"),
        provider_ref: r.opt_str("provider_ref"),
    });
    let others = ctl
        .client
        .query(
            "select id, at, kind, amount_cents, action, reason from payment_events where checkout_id = ? order by at, id",
            args![event.checkout_id.clone()],
        )
        .await?;
    let checkout_events = others
        .iter()
        .map(|r| EventBrief {
            id: r.i64("id"),
            at: r.i64("at"),
            kind: r.str("kind"),
            amount_cents: r.i64("amount_cents"),
            action: action_shown(
                r.opt_str("action").filter(|a| !a.is_empty()),
                r.opt_str("reason").as_deref(),
            ),
        })
        .collect();
    let mandate_ref = checkout.as_ref().and_then(|c| c.mandate_ref.clone());
    let mandate = match mandate_ref {
        Some(m) => Some(mandate_of(ctl, &m).await?),
        None => None,
    };
    let mut actions = actions_for(&event, mandate.as_ref());
    let mut lines = notes();
    // a late payment a refund booked after it answers is no decision to take: the page counts the ones that still wait
    // (X-DELTA-NODE9-1)
    if is_late(&event) {
        let waiting = waiting_late(ctl, &event.checkout_id).await?;
        if !waiting.contains(&event.id) {
            actions.retain(|a| a != "keep");
            lines.push(answered_why(event.id, &event.checkout_id, &waiting));
        }
    }
    let provider = c.first().and_then(|r| r.opt_str("provider"));
    let objects: Vec<String> = match &provider {
        Some(p) => ctl
            .client
            .query(
                "select object_id from provider_objects where provider = ? and checkout_id = ?",
                args![p.clone(), event.checkout_id.clone()],
            )
            .await
            .map(|rows| rows.iter().map(|o| o.str("object_id")).collect())
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let dashboard = provider
        .as_deref()
        .and_then(|p| dashboard_url(&ctl.env, p, event.provider_ref.as_deref(), &objects));
    // a payment through a provider is refunded there (`payments refund`)
    if event.kind == "paid"
        && provider
            .as_deref()
            .is_some_and(|p| p != "fake" && p != "cash")
    {
        actions.push("refund".into());
    }
    Ok(ShowDoc {
        event,
        checkout,
        dashboard,
        checkout_events,
        mandate,
        actions,
        notes: lines,
    })
}

/// The page of a checkout's payment in its provider's dashboard: Stripe's and GoCardless's link
/// to one payment (their test dashboards outside live); dLocal's and EBANX's dashboards have no
/// documented link to one, so none is made up. The local environment's stand-ins show their
/// state page.
pub fn dashboard_url(
    env: &str,
    provider: &str,
    period: Option<&str>,
    objects: &[String],
) -> Option<String> {
    let live = super::env::Env::of(env).is_live();
    let pick = |prefix: &str| {
        period
            .filter(|p| p.starts_with(prefix))
            .map(String::from)
            .or_else(|| objects.iter().find(|o| o.starts_with(prefix)).cloned())
    };
    match provider {
        "stripe" => pick("pi_").map(|p| {
            format!(
                "https://dashboard.stripe.com/{}payments/{p}",
                if live { "" } else { "test/" }
            )
        }),
        "gocardless" => pick("PM").map(|p| {
            format!(
                "https://manage{}.gocardless.com/payments/{p}",
                if live { "" } else { "-sandbox" }
            )
        }),
        p if p.starts_with("fake-") => super::dev::load_dev()
            .ok()
            .and_then(|d| d.pay_sandbox)
            .map(|s| format!("{}/_dev/state", s.trim_end_matches('/'))),
        _ => None,
    }
}

/// A mandate across its checkouts: how many, how many reversals, stopped or not.
async fn mandate_of(ctl: &Ctl, reference: &str) -> anyhow::Result<MandateRow> {
    let checkouts = count(
        ctl,
        "select count(*) as n from checkouts where mandate_ref = ?",
        args![reference],
    )
    .await?;
    // the reversals that STAND: one a correction answers did not happen, and the token server's own
    // count of earlier reversals (the repeat that stops a mandate) leaves it out too (MONEY3-4)
    let reversals = count(
        ctl,
        &format!(
            "select count(*) as n from payment_events pe join checkouts c on c.id = pe.checkout_id where c.mandate_ref = ? and {}",
            azlin_token::payments::standing_sql("pe")
        ),
        args![reference],
    )
    .await?;
    // the stops that STAND: one on a reversal a correction answered went with it, as the token
    // server's refusals read it (`stopping_sql`, MONEY5-7)
    let stops = count(
        ctl,
        &format!(
            "select count(*) as n from payment_events pe join checkouts c on c.id = pe.checkout_id where c.mandate_ref = ? and {}",
            stopping_sql("pe")
        ),
        args![reference],
    )
    .await?;
    Ok(MandateRow {
        reference: reference.to_string(),
        checkouts,
        reversals,
        stopped: stops > 0,
    })
}

/// `EUR 4.99`, `EUR -0.50`: euro cents (the books, a settlement's euros, cash).
pub(crate) fn euros(cents: i64) -> String {
    Money::eur(cents).text()
}

/// `payments accept <id> [--note ..]`: the loss of one period is accepted (§18.2).
pub async fn accept(
    ctl: &Ctl,
    id: i64,
    note: Option<&str>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let doc = show_doc(ctl, id).await?;
    let e = &doc.event;
    if !e.open {
        let why = match &e.action {
            Some(a) => format!("payment event {id} ({}) is handled already: {a}", e.kind),
            None => format!("payment event {id} is a {}, not a reversal", e.kind),
        };
        return Err(out::err(out::REFUSED, why));
    }
    let action = match note.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("{ACCEPTED}; {n}"),
        None => ACCEPTED.to_string(),
    };
    let amount = money(e.amount_cents, &e.currency);
    let summary = format!(
        "Accept the loss of {} #{id} ({amount}, checkout {})",
        e.kind, e.checkout_id
    );
    let mut a = Action::new("payments accept", dry_run, summary);
    a.steps
        .push(format!("record on payment event #{id}: \"{action}\""));
    a.steps.push(
        "nothing else changes: no refund (that is the provider's), no drive (payer and drive are unlinkable, D37); the reversed checkout gets no more period tokens already".into(),
    );
    a.details = json!({
        "id": id,
        "checkout_id": e.checkout_id,
        "kind": e.kind,
        "amount_cents": e.amount_cents,
        "currency": e.currency,
        "action": action,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("accept the loss of payment event #{id} ({amount})?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let n = ctl
        .client
        .execute(
            "update payment_events set action = ? where id = ? and (action is null or action = '')",
            args![action.clone(), id],
        )
        .await?;
    if n == 0 {
        return Err(out::err(
            out::REFUSED,
            format!("payment event {id} was handled meanwhile"),
        ));
    }
    let detail = format!("#{id} {}", e.kind);
    ctl.log_done("ctl", "payments-accept", Some(&detail)).await;
    a.finish(json!({ "action": action }));
    Ok(a)
}

/// The late payments of `checkout` that still wait, by id, oldest first: the watcher's own reading of them
/// (`azlin_proto::payment_events::waiting_late_stmt`, X-DELTA-NODE9-1).
async fn waiting_late(ctl: &Ctl, checkout: &str) -> anyhow::Result<Vec<i64>> {
    let stmt = azlin_proto::payment_events::waiting_late_stmt(checkout);
    let rows = ctl.client.query(&stmt.sql, stmt.args).await?;
    Ok(rows.iter().map(|r| r.i64("id")).collect())
}

/// Why a late payment that no longer waits takes no decision, and which one does: a refund booked after it covers its
/// money (one refund answers one payment's worth, in the order the payments were booked), so a decision on it would
/// only move that refund onto another payment and close the page over one nobody decided on (X-DELTA-NODE9-1).
fn answered_why(id: i64, checkout: &str, waiting: &[i64]) -> String {
    let still = match waiting {
        [] => format!("no late payment of checkout {checkout} waits"),
        [one] => format!("#{one} is the one that still waits"),
        many => {
            let list: Vec<String> = many.iter().map(|n| format!("#{n}")).collect();
            format!("{} are the ones that still wait", list.join(", "))
        }
    };
    format!(
        "payment event {id} is answered already: a refund booked after it covers its money (one refund answers one payment's worth, in the order the payments were booked), so a decision on it would only move that refund onto another payment and close the page over one nobody decided on; {still}"
    )
}

/// `payments keep <id> [--note ..]`: a late payment the operator served by hand, or keeps on purpose, is decided: its
/// event no longer counts for the `late-payment` page, which resolves once none is left (X-DELTA-NODE6-9). No refund is
/// asked (that is the provider's). Only a late `paid` event that still WAITS takes it - the page's own reading
/// (`azlin_proto::payment_events::waiting_late_stmt`): one nobody decided on and no refund booked after it answers
/// (X-DELTA-NODE9-1) - and the statement says so again when it runs: a decision made meanwhile is a refusal, never an
/// overwrite. A second payment is decided too: its decision is written in its `reason`, beside the word the books read
/// (X-DELTA-NODE9-2).
pub async fn keep(
    ctl: &Ctl,
    id: i64,
    note: Option<&str>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let doc = show_doc(ctl, id).await?;
    let e = &doc.event;
    if !is_late(e) {
        let why = match &e.action {
            Some(a) if e.kind == "paid" => {
                format!("payment event {id} carries a decision already: {a}")
            }
            _ => format!(
                "payment event {id} is no late payment (a {}): `payments list --kind paid` shows the late ones",
                e.kind
            ),
        };
        return Err(out::err(out::REFUSED, why));
    }
    // only a payment the page counts takes a decision: one a refund booked after it answers does not (X-DELTA-NODE9-1)
    let waiting = waiting_late(ctl, &e.checkout_id).await?;
    if !waiting.contains(&id) {
        return Err(out::err(
            out::REFUSED,
            answered_why(id, &e.checkout_id, &waiting),
        ));
    }
    let action = azlin_proto::payment_events::keep_action(note);
    let amount = money(e.amount_cents, &e.currency);
    let summary = format!(
        "Keep the late payment #{id} ({amount}, checkout {}): served by hand or kept on purpose",
        e.checkout_id
    );
    let mut a = Action::new("payments keep", dry_run, summary);
    // a second payment's decision is written beside its word (the books read the word), the others' in its place
    let place = if late_of(e) == Some(Late::SecondPayment) {
        " in its reason, beside its word: the books read the word, so the refund of the extra payment still leaves the sale"
    } else {
        ""
    };
    a.steps.push(format!(
        "record on payment event #{id}: \"{action}\"{place}"
    ));
    a.steps.push(
        "no refund is asked (that is the provider's); the `late-payment` page stops counting this payment and resolves once none is left".into(),
    );
    a.details = json!({
        "id": id,
        "checkout_id": e.checkout_id,
        "amount_cents": e.amount_cents,
        "currency": e.currency,
        "action": action,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("keep the late payment #{id} ({amount}): no refund?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let stmt = azlin_proto::payment_events::keep_stmt(id, note);
    let n = ctl.client.execute(&stmt.sql, stmt.args).await?;
    if n == 0 {
        return Err(out::err(
            out::REFUSED,
            format!(
                "payment event {id} was decided or answered meanwhile: `payments show {id}` again"
            ),
        ));
    }
    let detail = format!("#{id} {}", e.checkout_id);
    ctl.log_done("ctl", "payments-keep", Some(&detail)).await;
    a.finish(json!({ "action": action }));
    Ok(a)
}

/// The event that carries a mandate's stop: the named one while it has no decision on it, else the
/// newest event of the mandate that has none. A stop written over "accepted; <note>" lost the
/// decision record (REVIEW28 C6-11); none free is a refusal, not an overwrite.
pub fn stop_carrier(named: &EventRow, newest_free: Option<i64>) -> Result<i64, String> {
    if named.action.as_deref().is_none_or(|a| a.trim().is_empty()) {
        return Ok(named.id);
    }
    newest_free.ok_or_else(|| {
        "every event of the mandate carries a decision already: there is no event left to hold the stop (`payments show` lists them)".to_string()
    })
}

/// The newest event of `mandate`'s checkouts that has no decision on it.
const FREE_EVENT_SQL: &str =
    "select pe.id from payment_events pe join checkouts c on c.id = pe.checkout_id \
    where c.mandate_ref = ? and (pe.action is null or pe.action = '') order by pe.id desc limit 1";

/// `payments stop-mandate <id>`: no more period tokens for the event's mandate (§18.2).
pub async fn stop_mandate(ctl: &Ctl, id: i64, yes: bool, dry_run: bool) -> anyhow::Result<Action> {
    let doc = show_doc(ctl, id).await?;
    let e = &doc.event;
    let Some(m) = doc.mandate.clone() else {
        return Err(out::err(
            out::REFUSED,
            format!(
                "the provider reported no mandate for checkout {}: nothing to stop; `payments accept {id}` records the loss",
                e.checkout_id
            ),
        ));
    };
    if m.stopped {
        if !dry_run {
            // a first run may have been cut before its note
            note_stop(ctl, &m.reference).await?;
        }
        let why = format!("mandate {} is stopped already", m.reference);
        return Err(out::err(out::REFUSED, why));
    }
    let tokens = doc.checkout.as_ref().map(|c| c.tokens_issued).unwrap_or(0);
    let free = ctl
        .client
        .query(FREE_EVENT_SQL, args![m.reference.clone()])
        .await?
        .first()
        .map(|r| r.i64("id"));
    let carrier = stop_carrier(e, free).map_err(|why| out::err(out::REFUSED, why))?;
    let summary = format!(
        "Stop period tokens for mandate {} ({} reversal(s), {} checkout(s))",
        m.reference, m.reversals, m.checkouts
    );
    let mut a = Action::destructive(
        "payments stop-mandate",
        dry_run,
        summary,
        Targets::one(Target::own(
            TargetKind::Database,
            format!(
                "mandate {} in the control database: no period token is issued for any checkout of it from now on",
                m.reference
            ),
        )),
    );
    a.steps.push(format!(
        "record \"{STOP_MANDATE}\" on payment event #{carrier}"
    ));
    if carrier != id {
        a.warnings.push(format!(
            "event #{id} carries a decision already (\"{}\"): the stop goes on the mandate's newest event without one, #{carrier}",
            e.action.as_deref().unwrap_or_default()
        ));
    }
    a.steps.push(format!(
        "the token server refuses period tokens for every checkout of mandate {} from now on (POST /v1/tokens/issue answers 409 mandate_stopped)",
        m.reference
    ));
    a.steps.push(
        "drives already paid for keep their periods (period tokens are unlinkable, §18.2); without new tokens they turn read-only after their grace period".into(),
    );
    if m.reversals < 2 {
        a.warnings.push(format!(
            "mandate {} has {} reversal(s): the plan stops a mandate on a repeat (§18.2)",
            m.reference, m.reversals
        ));
    }
    a.details = json!({
        "id": id,
        "carrier": carrier,
        "checkout_id": e.checkout_id,
        "mandate_ref": m.reference,
        "checkouts": m.checkouts,
        "tokens_issued": tokens,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("stop period tokens for mandate {}?", m.reference);
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    // only onto an event that still has no decision: one made meanwhile (a GUI accept) stays
    let n = ctl
        .client
        .execute(
            "update payment_events set action = ? where id = ? and (action is null or action = '')",
            args![STOP_MANDATE, carrier],
        )
        .await?;
    if n == 0 {
        return Err(out::err(
            out::REFUSED,
            format!("payment event {carrier} was handled meanwhile: `payments show {id}` again"),
        ));
    }
    note_stop(ctl, &m.reference).await?;
    let detail = format!("#{carrier} mandate {}", m.reference);
    ctl.log_done("ctl", "payments-stop-mandate", Some(&detail))
        .await;
    a.finish(json!({"action": STOP_MANDATE, "mandate_ref": m.reference, "carrier": carrier}));
    Ok(a)
}

/// The stop as a row of its own beside the accounts: it stays when the events that it came from are gone.
async fn note_stop(ctl: &Ctl, mandate: &str) -> anyhow::Result<()> {
    let note = azlin_token::money_seal::mandate_note(mandate, true);
    ctl.client.execute(&note.sql, note.args).await?;
    Ok(())
}

/// `payments restore <id> [--note ..]`: a reversal that did not stand is undone (MONEY2-1): a paid
/// checkout a failure event of an earlier attempt reversed before the token server stopped doing
/// that, a refund that failed at the provider, a dispute the merchant won. ONE transaction in the
/// token server's own function ([`azlin_token::payments::restore_reversal`], which the webhook of a
/// failed refund or a won dispute uses too): the books' correction (a `paid` event of the same
/// amount naming the reversal, booked by the next tax run as a sale after the reversal's entry),
/// the reversal marked handled, and the checkout approved again once no other reversal of it
/// stands. The stop a restored reversal carries goes with it - the mandate runs again unless a stop
/// that stands sits on another reversal, which the plan says (MONEY5-7). The command row is a `money`
/// one: live asks and writes its audit row first.
pub async fn restore(
    ctl: &Ctl,
    id: i64,
    note: Option<&str>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let doc = show_doc(ctl, id).await?;
    let e = &doc.event;
    if !REVERSALS.contains(&e.kind.as_str()) {
        let why = format!(
            "payment event {id} is a {}, not a reversal: only a reversal is restored",
            e.kind
        );
        return Err(out::err(out::REFUSED, why));
    }
    let corrections = ctl
        .client
        .query(
            "select id from payment_events where checkout_id = ? and kind = 'paid' and provider_ref = ?",
            args![e.checkout_id.clone(), restore_ref(id)],
        )
        .await?;
    if let Some(done) = corrections.first() {
        let why = format!(
            "payment event {id} was restored already: its correction is payment event #{}",
            done.i64("id")
        );
        return Err(out::err(out::REFUSED, why));
    }
    // what the restore will do to the checkout, by the expressions its own statement reads
    // (MONEY3-4, MONEY3-5): the plan and the server are one rule
    let approval = restore_approval(&ctl.client, id).await?;
    let standing: Vec<i64> = match &approval {
        Some(Approval::Stands { returns, refunds }) => {
            returns.iter().chain(refunds.iter()).copied().collect()
        }
        _ => Vec::new(),
    };
    let status = doc.checkout.as_ref().map(|c| c.status.clone());
    let amount = money(e.amount_cents, &e.currency);
    let summary = format!(
        "Restore {} #{id} ({amount}, checkout {}): it did not stand",
        e.kind, e.checkout_id
    );
    let mut a = Action::new("payments restore", dry_run, summary);
    a.steps.push(format!(
        "book the correction on checkout {}: a `paid` event of {amount} naming #{id} - the journal is append-only, so the reversal's entry stays and the next tax run books a sale of the same amount after it, on the day it is made",
        e.checkout_id
    ));
    if e.action.as_deref().is_none_or(|x| x.trim().is_empty()) {
        a.steps.push(format!(
            "mark payment event #{id} handled (restored): no `payment-reversal` page waits for it"
        ));
    }
    match &approval {
        Some(Approval::Yes) => a.steps.push(format!(
            "set checkout {} approved again (reversed -> approved): the months not issued yet are issued again. An app of a build with the revival that already got NotPaid for it asks again at its next look when its period is due, once a week for 90 days after the grant ended, and a Signed answer revives the grant and gets its months; an older build ended that grant for good, and so does an app whose grant ended longer than 90 days ago: it does not ask again. An app that has not claimed the drive yet keeps asking once a day, from the day it first saw the payment taken back, until the hand-over's life has passed: {} days, cash and claim-code pickups {}",
            e.checkout_id,
            HANDOFF_KEPT_DAYS.get(),
            CASH_HANDOFF_KEPT_DAYS.get()
        )),
        Some(Approval::NeverApproved) => a.warnings.push(format!(
            "checkout {} was never approved: its payment arrived after this reversal, so nothing was handed out and no issue key was made. The correction is booked (the money did not go back) and the checkout STAYS reversed - approving it would answer `approved` with nothing to open. Refund the payment at the provider",
            e.checkout_id
        )),
        Some(Approval::Ended) => a.warnings.push(format!(
            "checkout {} was ended for its customer: it STAYS reversed, and the money is due again (`azctl payments case`)",
            e.checkout_id
        )),
        Some(Approval::Stands { returns, refunds }) => {
            let list = |ids: &[i64]| {
                let list: Vec<String> = ids.iter().map(|n| format!("#{n}")).collect();
                list.join(", ")
            };
            let mut still = Vec::new();
            if !returns.is_empty() {
                still.push(format!(
                    "a chargeback or a return still stands ({})",
                    list(returns)
                ));
            }
            if !refunds.is_empty() {
                still.push(format!(
                    "the refunds that stand still reach what was paid ({})",
                    list(refunds)
                ));
            }
            a.warnings.push(format!(
                "checkout {} stays reversed: {}: restore those too",
                e.checkout_id,
                still.join("; ")
            ));
        }
        Some(Approval::NotReversed(now_is)) => a.steps.push(format!(
            "checkout {} is {now_is}: only the books' correction is written",
            e.checkout_id
        )),
        None => a.steps.push(format!(
            "checkout {} is not on record: only the books' correction is written",
            e.checkout_id
        )),
    }
    // a stop goes with the reversal it sits on (MONEY5-7): the mandate runs again unless a stop that
    // stands sits on another reversal - the token server's own reading (`stopping_sql`)
    if let Some(m) = doc.mandate.as_ref().filter(|m| m.stopped) {
        let others = ctl
            .client
            .query(
                &format!(
                    "select pe.id from payment_events pe join checkouts c on c.id = pe.checkout_id where c.mandate_ref = ? and pe.id != ? and {} order by pe.id",
                    stopping_sql("pe")
                ),
                args![m.reference.clone(), id],
            )
            .await?;
        let carriers: Vec<String> = others.iter().map(|r| format!("#{}", r.i64("id"))).collect();
        if carriers.is_empty() {
            a.steps.push(format!(
                "mandate {} runs again: its stop sat on this reversal, which did not stand - the token server issues period tokens for it and approves its payments again. An app of a build with the revival that was told `mandate_stopped` for a checkout of it asks again at its next look when its period is due, once a week for 90 days after the stop, and gets its months; an older build ended that grant for good",
                m.reference
            ));
        } else {
            let (these, verb) = if carriers.len() == 1 {
                ("that reversal", "stands")
            } else {
                ("those reversals", "stand")
            };
            a.warnings.push(format!(
                "mandate {} stays stopped: its stop sits on {}, which {verb}; a stop goes with the reversal it sits on (restore {these} too if it did not stand either)",
                m.reference,
                carriers.join(", ")
            ));
        }
    }
    a.details = json!({
        "id": id,
        "checkout_id": e.checkout_id,
        "kind": e.kind,
        "amount_cents": e.amount_cents,
        "currency": e.currency,
        "checkout_status": status,
        "standing": standing,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("restore {} #{id} ({amount}): it did not stand?", e.kind);
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    // dated by the control database's clock, read in the transaction: this computer's is not the
    // books' (MONEY3-6)
    let done = azlin_token::payments::restore_reversal(
        &ctl.client,
        id,
        azlin_token::payments::Dated::Database,
        None,
    )
    .await?;
    let Restored::Booked { approved } = done else {
        let why = format!("payment event {id} was restored meanwhile (or is no reversal)");
        return Err(out::err(out::REFUSED, why));
    };
    if approved {
        // the note beside the drives that this payment was taken back goes too (azlin_token::money_seal)
        let note = azlin_token::money_seal::stopped(&e.checkout_id, false);
        ctl.client.execute(&note.sql, note.args).await?;
    }
    azlin_token::payments::lift_stop(&ctl.client, &ctl.client, id).await?;
    let detail = match note.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => format!("#{id} {}: {n}", e.kind),
        None => format!("#{id} {}", e.kind),
    };
    ctl.log_done("ctl", "payments-restore", Some(&detail)).await;
    a.finish(json!({"booked": true, "approved": approved}));
    Ok(a)
}

/// The euro cents of an amount the operator typed from a provider's settlement report (`59.50`,
/// `59,50`): positive, at most two decimals.
pub fn settle_cents(text: &str) -> Result<i64, String> {
    let t = text.trim().replace(',', ".");
    let plain = !t.is_empty()
        && t.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && t.matches('.').count() <= 1
        && t.split_once('.').is_none_or(|(_, f)| f.len() <= 2);
    plain
        .then(|| parse_decimal(&t, "EUR"))
        .flatten()
        .filter(|c| *c > 0)
        .ok_or_else(|| format!("`{}` is not a euro amount like 59.50", text.trim()))
}

/// A warning when `eur` is under half or over twice what the reference rate makes of `charged`
/// minor units of `currency`: likely a typo, though the provider's rate and fee are its own.
pub fn settle_warning(
    conv: &CurrencyConverter,
    currency: &str,
    charged: i64,
    eur: i64,
) -> Option<String> {
    let expected = conv
        .convert(&Amount::new(currency, charged), "EUR")
        .ok()?
        .minor;
    if expected <= 0 {
        return None;
    }
    let far = eur.saturating_mul(2) < expected || eur > expected.saturating_mul(2);
    far.then(|| {
        format!(
            "{currency} {} is {} at the reference rate, not {}: check the settlement report",
            decimal_text(charged, currency),
            euros(expected),
            euros(eur)
        )
    })
}

/// A payment event in another currency whose euros are not known yet.
#[derive(Debug, Clone, Serialize)]
pub struct UnsettledRow {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub checkout_id: String,
    pub provider: Option<String>,
    pub currency: String,
    pub charged_cents: i64,
}

/// `payments unsettled`.
#[derive(Debug, Clone, Serialize)]
pub struct UnsettledDoc {
    pub events: Vec<UnsettledRow>,
    pub notes: Vec<String>,
    /// How many events wait for their euros: more than `events` when the list was cut.
    pub total: i64,
    /// More than [`LIST_MAX`] wait: the oldest are shown.
    pub truncated: bool,
}

/// The events waiting for their euros, the oldest first; one row more than shown.
const UNSETTLED_SQL: &str = "select e.id, e.at, e.kind, e.checkout_id, c.provider, f.currency, f.charged_cents \
    from payment_fx f join payment_events e on e.id = f.event_id left join checkouts c on c.id = e.checkout_id \
    where f.eur_cents is null order by e.id limit 501";

const UNSETTLED_COUNT_SQL: &str = "select count(*) as n from payment_fx where eur_cents is null";

/// `payments unsettled`: the payments and reversals in another currency still waiting for their
/// euros; the books post them when they are known.
pub async fn unsettled_doc(ctl: &Ctl) -> anyhow::Result<UnsettledDoc> {
    let rows = ctl.client.query(UNSETTLED_SQL, vec![]).await?;
    let all: Vec<UnsettledRow> = rows
        .iter()
        .map(|r| UnsettledRow {
            id: r.i64("id"),
            at: r.i64("at"),
            kind: r.str("kind"),
            checkout_id: r.str("checkout_id"),
            provider: r.opt_str("provider"),
            currency: r.str("currency"),
            charged_cents: r.i64("charged_cents"),
        })
        .collect();
    let (events, truncated) = cut(all, LIST_MAX);
    let total = if truncated {
        count(ctl, UNSETTLED_COUNT_SQL, vec![]).await?
    } else {
        events.len() as i64
    };
    let notes = vec![
        "Stripe and GoCardless tell the euros themselves (a balance transaction, a payout's exchange); dLocal and EBANX in their settlement reports: import a report with `azctl payments import-settlement <ebanx|dlocal> <file>`, or enter one with `azctl payments settle <id> --eur <amount>`.".into(),
        "The books post such a payment when its euros are known; one still unsettled after 14 days is reported by the tax run.".into(),
    ];
    Ok(UnsettledDoc {
        events,
        notes,
        total,
        truncated,
    })
}

pub fn unsettled_text(doc: &UnsettledDoc) -> String {
    let mut out = String::new();
    if doc.events.is_empty() {
        out.push_str("Every payment in another currency has its euros.\n");
    }
    if doc.truncated {
        out.push_str(&format!(
            "showing the oldest {} of {} waiting: settle these, then list again\n",
            doc.events.len(),
            doc.total
        ));
    }
    for e in &doc.events {
        out.push_str(&format!(
            "#{:<6} {}  {:<10} {} {:<14} {}\n",
            e.id,
            azlin_proto::time::ymd(e.at),
            e.kind,
            e.currency,
            decimal_text(e.charged_cents, &e.currency),
            e.provider.as_deref().unwrap_or("-")
        ));
    }
    for n in &doc.notes {
        out.push_str(&format!("  {n}\n"));
    }
    out
}

/// `payments settle <id> --eur <amount>`: the euros a payment (or reversal) in another currency
/// became, from the provider's settlement report, for a provider whose API does not say.
pub async fn settle(
    ctl: &Ctl,
    id: i64,
    eur_text: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let eur = settle_cents(eur_text).map_err(|why| out::err(out::REFUSED, why))?;
    let sql = "select f.currency, f.charged_cents, f.eur_cents, e.kind, e.checkout_id \
               from payment_fx f join payment_events e on e.id = f.event_id where f.event_id = ?";
    let rows = ctl.client.query(sql, args![id]).await?;
    let Some(r) = rows.first() else {
        let why =
            format!("payment event {id} was charged in euros or does not exist: nothing to settle");
        return Err(out::err(out::REFUSED, why));
    };
    let (currency, charged) = (r.str("currency"), r.i64("charged_cents"));
    if let Some(known) = r.opt_i64("eur_cents") {
        let why = format!("payment event {id} has its euros already: {}", euros(known));
        return Err(out::err(out::REFUSED, why));
    }
    let summary = format!(
        "{currency} {} of {} #{id} (checkout {}) became {}",
        decimal_text(charged, &currency),
        r.str("kind"),
        r.str("checkout_id"),
        euros(eur)
    );
    let mut a = Action::new("payments settle", dry_run, summary);
    a.steps.push(format!(
        "record {} on payment event #{id} (payment_fx), settled today",
        euros(eur)
    ));
    a.steps.push("the next tax run posts it to the journal with these euros; the returns use the ECB's rates (§ 16 (6) UStG)".into());
    if let Some(w) = settle_warning(&CurrencyConverter::default(), &currency, charged, eur) {
        a.warnings.push(w);
    }
    a.details = json!({"id": id, "currency": currency, "charged_cents": charged, "eur_cents": eur});
    if dry_run {
        return Ok(a);
    }
    let question = format!("record that payment event #{id} became {}?", euros(eur));
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let day = azlin_proto::time::day_start(now());
    let n = ctl
        .client
        .execute(
            "update payment_fx set eur_cents = ?, settled_day = ? where event_id = ? and eur_cents is null",
            args![eur, day, id],
        )
        .await?;
    if n == 0 {
        return Err(out::err(
            out::REFUSED,
            format!("payment event {id} was settled meanwhile"),
        ));
    }
    let detail = format!("#{id} {}", euros(eur));
    ctl.log_done("ctl", "payments-settle", Some(&detail)).await;
    a.finish(json!({ "eur_cents": eur }));
    Ok(a)
}

fn when(t: i64) -> String {
    azlin_proto::time::rfc3339(t)
}

pub fn list_text(doc: &ListDoc) -> String {
    let what = match (&doc.kind, doc.all) {
        (Some(k), _) => format!("{k} events"),
        (None, true) => "payment events".to_string(),
        (None, false) => "reversals".to_string(),
    };
    let s = &doc.summary;
    let reversed = if s.reversed.is_empty() {
        euros(0)
    } else {
        s.reversed
            .iter()
            .map(Money::text)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = format!(
        "{what} of the last {} days: {} open, {} reversal(s), {reversed}\n",
        doc.days.get(),
        s.open,
        s.reversals,
    );
    if doc.truncated {
        out.push_str(&format!(
            "showing the newest {} of {}: the counts above cover these only (narrow it with --days or --kind)\n",
            doc.events.len(),
            doc.total
        ));
    }
    for e in &doc.events {
        let state = if e.open {
            "OPEN".to_string()
        } else {
            e.action.clone().unwrap_or_else(|| "-".into())
        };
        out.push_str(&format!(
            "#{:<5} {} {:<11} {:>10} {:<6} {:<5} checkout {} mandate {}: {state}{}\n",
            e.id,
            when(e.at),
            e.kind,
            money(e.amount_cents, &e.currency),
            e.tier.clone().unwrap_or_else(|| "-".into()),
            e.vat_country.clone().unwrap_or_else(|| "-".into()),
            e.checkout_id,
            e.mandate_ref.clone().unwrap_or_else(|| "-".into()),
            declined_why(e),
        ));
    }
    out
}

/// What a `declined` event says of itself after its state: its reason, cut (a short payment, a debit
/// whose failure could not be read back, an attempt the provider declined) - the words the tick's
/// events point the operator to `payments list --kind declined` for (MONEY3-9). Nothing for any other
/// event.
fn declined_why(e: &EventRow) -> String {
    const SHOWN: usize = 160;
    match (
        e.kind.as_str(),
        e.reason.as_deref().filter(|r| !r.is_empty()),
    ) {
        ("declined", Some(reason)) => {
            let cut: String = reason.chars().take(SHOWN).collect();
            let more = if reason.chars().count() > SHOWN {
                "..."
            } else {
                ""
            };
            format!(" - {cut}{more}")
        }
        _ => String::new(),
    }
}

pub fn show_text(doc: &ShowDoc) -> String {
    let e = &doc.event;
    let mut out = format!(
        "payment event #{} at {}: {} {} (checkout {}, provider ref {})\n",
        e.id,
        when(e.at),
        e.kind,
        money(e.amount_cents, &e.currency),
        e.checkout_id,
        e.provider_ref.clone().unwrap_or_else(|| "-".into())
    );
    let handled = e.action.clone().unwrap_or_else(|| "OPEN".into());
    out.push_str(&format!("  action: {handled}\n"));
    if let Some(c) = &doc.checkout {
        out.push_str(&format!(
            "  checkout: {} {} {} month(s), {}, {}, {} token(s) issued, mandate {}\n",
            c.tier,
            c.method,
            c.months,
            money(c.amount_cents, &c.currency),
            c.status,
            c.tokens_issued,
            c.mandate_ref.clone().unwrap_or_else(|| "-".into())
        ));
    }
    if let Some(d) = &doc.dashboard {
        out.push_str(&format!("  at the provider: {d}\n"));
    }
    for o in &doc.checkout_events {
        let action = o.action.clone().unwrap_or_default();
        out.push_str(&format!(
            "  #{} {} {} {} {action}\n",
            o.id,
            when(o.at),
            o.kind,
            money(o.amount_cents, &e.currency)
        ));
    }
    if let Some(m) = &doc.mandate {
        out.push_str(&format!(
            "  mandate {}: {} checkout(s), {} reversal(s){}\n",
            m.reference,
            m.checkouts,
            m.reversals,
            if m.stopped { ", STOPPED" } else { "" }
        ));
    }
    let actions = if doc.actions.is_empty() {
        "none".to_string()
    } else {
        doc.actions.join(", ")
    };
    out.push_str(&format!("  actions: {actions}\n"));
    for n in &doc.notes {
        out.push_str(&format!("  note: {n}\n"));
    }
    out
}

// ---- refunds: the operator's decision, made at the provider; its webhook books it ----

/// The provider ids of the secrets repo's token-server file (`provider_<id>_secret_key`).
const REFUNDING: [&str; 5] = ["stripe", "gocardless", "dlocal", "ebanx", "komoju"];

/// One provider's settings as the token server of `env` has them: the local environment's
/// stand-ins from the payment sandbox, else the secrets repo's `<env>/token-server` keys (test
/// keys in trial, live keys in live).
fn provider_keys(
    cfg: &config::CtlConfig,
    env: &str,
    provider: &str,
) -> anyhow::Result<Vec<azlin_token::providers::Secrets>> {
    if super::env::Env::of(env).is_dev() {
        let sandbox = super::dev::load_dev()
            .ok()
            .and_then(|d| d.pay_sandbox)
            .unwrap_or_else(super::dev::sandbox_url);
        return Ok(super::dev::sandbox_provider_keys(&sandbox));
    }
    let id = provider.trim_start_matches("fake-");
    anyhow::ensure!(
        REFUNDING.contains(&id),
        "{provider}: no adapter refunds through it"
    );
    let get = |what: &str| {
        super::secrets::get(cfg, &format!("{env}/token-server.provider_{id}_{what}"))
            .ok()
            .filter(|v| !v.trim().is_empty())
    };
    secrets_of(env, id, get).map(|s| vec![s])
}

/// Provider `id`'s settings from the secrets repo's `<env>/token-server` keys, as `get` reads them
/// (`provider_<id>_<what>`): the ones the token server is given too.
pub(crate) fn secrets_of(
    env: &str,
    id: &str,
    get: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<azlin_token::providers::Secrets> {
    let secret_key = get("secret_key").ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!("no {env}/token-server.provider_{id}_secret_key in the secrets repo"),
        )
    })?;
    let mode = if super::env::Env::of(env).is_live() {
        azlin_token::providers::Mode::Live
    } else {
        azlin_token::providers::Mode::Test
    };
    Ok(azlin_token::providers::Secrets {
        id: id.to_string(),
        mode,
        secret_key: secret_key.into(),
        webhook_secrets: get("webhook_secret").into_iter().map(Into::into).collect(),
        public: None,
        api_base: None,
        fields_page: None,
        test_clocks: false,
        methods: Vec::new(),
        login: get("login").map(Into::into),
        trans_key: get("trans_key").map(Into::into),
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: get("jws_key").map(Into::into),
        jws_kid: get("jws_kid"),
        notify_key: None,
        notify_fingerprint: None,
    })
}

/// What a refund ends: the order, and its months where the customer has them ([`super::case`]).
pub(crate) struct Ends {
    pub at: super::case::Held,
    pub fill: azlin_proto::fill::Fill,
    pub settled: azlin_token::ending::Settled,
    /// What of the order's money was still here when the plan was made.
    left: i64,
}

impl Ends {
    /// What is said of a sum given by hand that is more than what the order gives back.
    pub(crate) fn more_than_due(&self, asked: Option<i64>, currency: &str) -> Option<String> {
        let (cents, due) = (asked?, self.settled.due_cents);
        (cents > due).then(|| {
            format!(
                "{} is more than what was not used of the order: that is {}",
                money(cents, currency),
                money(due, currency)
            )
        })
    }
}

/// What of the money of the order `checkout` is still here: what was paid, less what went back in any way, a refund that was
/// asked for and is not booked included. Below 0 when more went back than came; 0: there is no such order.
pub(crate) async fn money_left(ctl: &Ctl, checkout: &str) -> anyhow::Result<i64> {
    let order = azlin_token::ending::order(super::case::books(ctl), checkout).await?;
    Ok(order.map_or(0, |o| o.paid - o.back))
}

/// Whether a chargeback or a returned debit of the order stands. The books know it of the order, not of its payment.
async fn taken_by_the_bank(ctl: &Ctl, checkout: &str) -> anyhow::Result<bool> {
    let sql = format!(
        "select 1 as n from payment_events r where r.checkout_id = ? and r.kind != 'refund' and {} limit 1",
        azlin_proto::payment_events::standing_sql("r")
    );
    Ok(!ctl.client.query(&sql, args![checkout]).await?.is_empty())
}

/// Refuses a refund of `cents` of the order's money that is not here any more. `own`: what this refund itself has on record
/// as asked for, where it is asked again.
async fn still_here(ctl: &Ctl, ask: &Ask<'_>, currency: &str, own: i64) -> anyhow::Result<()> {
    let left = money_left(ctl, ask.checkout).await? + own;
    if ask.cents <= left {
        return Ok(());
    }
    Err(out::err(
        out::REFUSED,
        went_back(ask.checkout, ask.event, currency, left),
    ))
}

fn went_back(checkout: &str, event: i64, currency: &str, left: i64) -> String {
    format!(
        "of the money of checkout {checkout} only {currency} {} is still here: the rest went back already, or a refund of it was asked for and is not booked (`azctl payments show {event}`). `--amount` with `--retry` asks the same refund again, or says what to do with a request that never came through",
        decimal_text(left.max(0), currency)
    )
}

/// Ends the order as the plan showed it. `asked`: the sum given by hand. Without one the sum that was shown has to be the
/// one it comes to: a month that was handed out while the operator read the plan changes it.
///
/// # Errors
/// It came to another sum, or money of the order went back meanwhile (a chargeback): the order is ended, and the next run
/// shows what is due then.
pub(crate) async fn end_as_shown(
    ctl: &Ctl,
    checkout: &str,
    ends: &Ends,
    asked: Option<i64>,
    sent: impl Fn(i64) -> i64,
) -> anyhow::Result<()> {
    let settled = super::case::end(ctl, checkout, &ends.at, &ends.fill, asked).await?;
    if money_left(ctl, checkout).await? != ends.left {
        return Err(out::err(out::REFUSED, format!(
            "order {checkout} is ended, and money of it was booked since the plan was shown: no money was asked for. Run it again: it shows what is due now"
        )));
    }
    let (shown, now) = (sent(ends.settled.due_cents), sent(settled.due_cents));
    // the hour that began while the operator read is his
    let hours = settled.used_hours.abs_diff(ends.settled.used_hours);
    if asked.is_none() && shown != now && hours > 1 {
        return Err(out::err(out::REFUSED, format!(
            "order {checkout} is ended, and it comes to another sum than the plan showed ({now} instead of {shown} cents): no money was asked for. Run it again: it shows the new sum and sends it"
        )));
    }
    Ok(())
}

/// Whether a refund ends the order `checkout`, and how. It does when it takes back what the order was paid for: without
/// an amount, or with one that reaches all of `paid` cents. An order that runs and gave a month or a drive has to end
/// somewhere, so the operator has to have `said` where. `None`: a part goes back and the order runs on, or it does not run any more.
pub(crate) async fn ends(
    ctl: &Ctl,
    checkout: &str,
    whole: bool,
    said: Said<'_>,
) -> anyhow::Result<Option<Ends>> {
    let Some(order) = azlin_token::ending::order(super::case::books(ctl), checkout).await? else {
        return Ok(None);
    };
    let ended = azlin_token::ending::is_ended(&ctl.client, checkout).await?;
    if !ended && (order.status != "approved" || (said == Said::Nothing && !whole)) {
        return Ok(None);
    }
    let gave = order.issued > 0 || order.with_drive;
    let said = match said {
        Said::Nobody | Said::Key(_) | Said::Months(_) => said,
        // it is over, or it gave nothing that could be anywhere
        Said::Nothing if ended || !gave => Said::Nobody,
        Said::Nothing => {
            return Err(out::err(out::REFUSED, format!(
                "order {checkout} runs and gave {} month(s){}: say where they end, or they stay with whoever has them. `--month <number>` for each month that the customer's app has the number of, `--account <the customer's account key>` for a drive on the old servers, or `--account none` when nobody can say: then they count as used. `azctl payments case --month <number> --order {checkout}` shows what goes back",
                order.issued,
                if order.with_drive { " and a drive with a free month" } else { "" },
            )))
        }
    };
    let at = super::case::named(ctl, said).await?;
    let (fill, settled) = super::case::plan(ctl, checkout, &at).await?;
    Ok(Some(Ends {
        left: order.paid - order.back,
        at,
        fill,
        settled,
    }))
}

/// `payments refund <event>`: refunds the payment of a `paid` event (what was not used of its order, or
/// `--amount` in the checkout's currency) at its provider, once per payment; the provider's webhook then books
/// the refund as a reversal of its checkout. The months the order gave end first ([`ends`]). `payment` names the provider's payment where the
/// checkout has several. `retry` asks again for a refund whose answer was lost: its request is on
/// record, the provider gets the same key (REVIEW28 C6-5) - for the amount that was asked and on
/// the day it was asked, and not when that refund was booked since (REVIEW28-delta MONEY-APPS-4).
pub async fn refund(
    cfg: &config::CtlConfig,
    ctl: &Ctl,
    env: &str,
    id: i64,
    payment: Option<&str>,
    amount: Option<&str>,
    said: Said<'_>,
    retry: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let sql =
        "select pe.kind, pe.checkout_id, pe.amount_cents, pe.action, pe.provider_ref as period, c.provider, \
               c.provider_ref, c.currency, c.provider_session, c.mandate_ref, c.recurring \
               from payment_events pe join checkouts c on c.id = pe.checkout_id where pe.id = ?";
    let rows = ctl.client.query(sql, args![id]).await?;
    let r = rows
        .first()
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no payment event {id}")))?;
    let refuse = |why: String| out::err(out::REFUSED, why);
    if r.str("kind") != "paid" {
        return Err(refuse(format!(
            "payment event {id} is a {}: only a payment is refunded",
            r.str("kind")
        )));
    }
    let checkout = r.str("checkout_id");
    let provider = r
        .opt_str("provider")
        .filter(|p| p != "fake" && p != "cash")
        .ok_or_else(|| {
            // cash by post has its own command: the code on the customer's letter proves the
            // checkout, and the refund is a signed event like the activation (MONEY2-12)
            refuse(format!(
                "checkout {checkout} was not paid through a provider: give the money back yourself; for cash by post `azctl payments cash refund <the activation code>` books it"
            ))
        })?;
    let currency = r.opt_str("currency").unwrap_or_else(|| "EUR".into());
    let paid = r.i64("amount_cents");
    let asked = amount
        .map(|t| {
            parse_decimal(t.trim(), &currency)
                .ok_or_else(|| refuse(format!("--amount {t}: not an amount in {currency}")))
        })
        .transpose()?;
    // money that came when nothing was sold for it goes back as it came: no order ends with it
    let late = r
        .opt_str("action")
        .is_some_and(|a| Late::parse(&a).is_some());
    let ends = if late || asked.is_some_and(|c| c <= 0 || c > paid) {
        None
    } else {
        ends(ctl, &checkout, asked.is_none_or(|c| c >= paid), said).await?
    };
    // a chargeback or an earlier refund may have taken the money back already; a retry asks what is noted as asked for
    let left = if retry {
        paid
    } else {
        money_left(ctl, &checkout).await?
    };
    let cents = match (asked, &ends) {
        (Some(cents), _) => cents,
        (None, Some(e)) if e.settled.due_cents == 0 => {
            return Err(refuse(format!(
                "nothing of checkout {checkout} is due: its hours were used, or the money is back. `--amount` gives more by hand"
            )))
        }
        (None, Some(e)) => e.settled.due_cents.min(paid),
        (None, None) if left > 0 => paid.min(left),
        (None, None) => paid,
    };
    if cents <= 0 || cents > paid {
        return Err(refuse(format!(
            "a refund of payment event {id} is more than nothing and at most {currency} {}",
            decimal_text(paid, &currency)
        )));
    }
    if cents > left {
        return Err(refuse(went_back(&checkout, id, &currency, left)));
    }
    let keys = provider_keys(cfg, env, &provider)?;
    let providers = Providers::build(keys, super::env::Env::of(env).is_dev(), "http://127.0.0.1")
        .map_err(|e| {
            out::err(
                out::NOT_CONFIGURED,
                format!("the payment providers of {env}: {e}"),
            )
        })?
        .with_rsa(std::sync::Arc::new(super::acme::NativeRsa));
    let p = providers.get(&provider).ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!("{env} has no settings for {provider}"),
        )
    })?;
    let objects: Vec<String> = ctl
        .client
        .query(
            "select object_id from provider_objects where provider = ? and checkout_id = ?",
            args![provider.clone(), checkout.clone()],
        )
        .await?
        .iter()
        .map(|o| o.str("object_id"))
        .collect();
    let http = super::acme::LiveHttp(super::http::client(std::time::Duration::from_secs(130))?);
    let target = match payment {
        Some(p) => Some(p.trim().to_string()),
        None => p
            .adapter
            .refund_target(
                &http,
                &p.keys,
                r.opt_str("period").as_deref(),
                &objects,
                now(),
            )
            .await
            .map_err(|e| refuse(format!("which payment to refund: {e}")))?,
    };
    let target = target.ok_or_else(|| {
        refuse(format!(
            "checkout {checkout} names no {provider} payment yet: name it with --payment"
        ))
    })?;
    let summary = format!(
        "refund {currency} {} of {provider} payment {target} (checkout {checkout}, event #{id})",
        decimal_text(cents, &currency)
    );
    let ask = Ask {
        event: id,
        provider: &provider,
        checkout: &checkout,
        payment: &target,
        cents,
        today: now().div_euclid(86_400),
    };
    // a retry asks what was asked, and the plan says so: refused here, not after the prompt
    let mut own = 0;
    if retry {
        if let Some(note) = recorded(ctl, &ask).await? {
            judge_retry(ctl, &ask, &currency, &note).await?;
            own = note.cents;
        }
    }
    still_here(ctl, &ask, &currency, own).await?;
    let mut a = Action::new("payments refund", dry_run, summary.clone());
    if retry {
        a.steps.push(format!(
            "the request is on record (refund_requests): ask {provider} for the refund again, with the same key"
        ));
    } else {
        a.steps.push(format!(
            "note the request (refund_requests: once per payment), then ask {provider} for the refund; an answer that is lost leaves the request on record (`--retry` asks again)"
        ));
    }
    if taken_by_the_bank(ctl, &checkout).await? {
        a.warnings.push(format!(
            "a payment of checkout {checkout} was charged back or returned: look at {provider}'s page that it is not payment {target}"
        ));
    }
    a.steps.push(format!("{provider}'s webhook books it: a refund event on {checkout} and its reversal in the journal"));
    if let Some(e) = &ends {
        let first = super::case::steps(&checkout, &e.at, &e.settled);
        a.steps.splice(0..0, first);
        a.warnings
            .extend(e.more_than_due(asked.filter(|_| !retry), &currency));
    }
    a.details = json!({"event": id, "checkout": checkout, "provider": provider, "payment": target, "cents": cents, "currency": currency});
    if dry_run {
        return Ok(a);
    }
    anyhow::ensure!(config::confirm(&format!("{summary}?"), yes)?, "cancelled");
    let view = Checkout {
        provider_ref: r.str("provider_ref"),
        currency: currency.clone(),
        session_id: r.opt_str("provider_session"),
        mandate_ref: r.opt_str("mandate_ref"),
        objects,
        recurring: r.i64("recurring") == 1,
    };
    // the order first: a refund that is asked for while its months run on would be a month for nothing. What is cut
    // after it is run again: the order is ended once, and the amount is the one that was written
    if let Some(e) = &ends {
        end_as_shown(ctl, &checkout, e, asked, |due| due.min(paid)).await?;
    }
    // the bank may have taken it back while the operator read
    still_here(ctl, &ask, &currency, own).await?;
    ask_refund(ctl, p, &http, &view, &ask, retry).await?;
    ctl.log_done(
        "ctl",
        "payments-refund",
        Some(&format!(
            "#{id} {currency} {}",
            decimal_text(cents, &currency)
        )),
    )
    .await;
    a.finish(json!({"asked": true}));
    Ok(a)
}

/// The refund the operator decided on, as it is asked of the provider.
pub(crate) struct Ask<'a> {
    /// The `paid` payment event that is refunded (the words the operator reads name it).
    pub event: i64,
    pub provider: &'a str,
    pub checkout: &'a str,
    /// The provider's payment.
    pub payment: &'a str,
    pub cents: i64,
    /// The UTC day (unix seconds / 86400) the ask is made on: the day its note is written under and
    /// the day a retry is measured from. One reading of the clock per ask, so the note and the
    /// judgement of a retry never straddle midnight differently.
    pub today: i64,
}

/// How many days a provider is trusted to remember the idempotency key of a refund: Stripe keeps
/// one for at least 24 hours, and the request's note holds the day it was made on, not the second.
/// A retry is therefore made on that day only; later the key may be forgotten and the same key
/// would refund a second time if the first ask had applied (REVIEW28-delta MONEY-APPS-4).
const KEY_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(1);

/// The note of an earlier ask of a refund of this payment (`refund_requests`): what was asked and
/// the day it was asked on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Noted {
    pub cents: i64,
    pub day: i64,
}

/// The note of an earlier ask of `ask.payment`, if there is one. A read that fails is an error: it
/// is never "no note", which would let a retry through unjudged.
pub(crate) async fn recorded(ctl: &Ctl, ask: &Ask<'_>) -> anyhow::Result<Option<Noted>> {
    let rows = ctl
        .client
        .query(
            "select cents, day from refund_requests where checkout_id = ? and payment = ?",
            args![ask.checkout, ask.payment],
        )
        .await?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let (Some(cents), Some(day)) = (r.opt_i64("cents"), r.opt_i64("day")) else {
        anyhow::bail!(
            "the request of the refund of {} holds no amount or no day: read it in the control database (refund_requests)",
            ask.payment
        );
    };
    Ok(Some(Noted { cents, day }))
}

/// The command that asks again exactly what the note holds: the same payment and amount.
fn retry_command(ask: &Ask<'_>, currency: &str, noted_cents: i64) -> String {
    format!(
        "azctl payments refund {} --payment {} --amount {} --retry",
        ask.event,
        ask.payment,
        decimal_text(noted_cents, currency)
    )
}

/// Whether `--retry` may ask the provider again, given the `note` of the ask it repeats: only the
/// refund that was asked, and only while the provider surely remembers its key. Refused (with the
/// command that is right, or what to look at) when
/// - the amount is not the one asked before: the key names the amount, so another amount would be
///   a second refund of the payment under a new key;
/// - the note is from another day than today ([`KEY_DAYS`]): the first ask may have applied and its
///   key been forgotten;
/// - a refund of that amount was booked on the checkout since the ask: it applied.
pub(crate) async fn judge_retry(
    ctl: &Ctl,
    ask: &Ask<'_>,
    currency: &str,
    note: &Noted,
) -> anyhow::Result<()> {
    let refuse = |why: String| out::err(out::REFUSED, why);
    let shown = |cents: i64| decimal_text(cents, currency);
    if note.cents != ask.cents {
        return Err(refuse(format!(
            "the earlier ask of the refund of {} was for {currency} {}, this one is for {currency} {}: a retry asks the same refund, `{}`",
            ask.payment,
            shown(note.cents),
            shown(ask.cents),
            retry_command(ask, currency, note.cents)
        )));
    }
    let age = ask.today - note.day;
    if !(0..KEY_DAYS.to_i64()).contains(&age) {
        return Err(refuse(format!(
            "the earlier ask of the refund of {} is from day {} (today is day {}): {} no longer remembers its key, so asking again could refund twice. Look at {}'s dashboard (`azctl payments show {}`): a refund there is booked by its webhook; if there is none, the ask never applied - take the request off record in the control database (delete from refund_requests where checkout_id = '{}' and payment = '{}') and ask again",
            ask.payment, note.day, ask.today, ask.provider, ask.provider, ask.event, ask.checkout, ask.payment
        )));
    }
    // a refund a correction answers (it failed at the provider and was restored) did not apply:
    // the books name it, but it is no reason to refuse the ask again (MONEY3-4)
    let booked_sql = format!(
        "select r.id from payment_events r where r.checkout_id = ? and r.kind = 'refund' and r.amount_cents = ? and r.at >= ? and not {} order by r.id limit 1",
        answered_sql("r")
    );
    let booked = ctl
        .client
        .query(
            &booked_sql,
            args![ask.checkout, ask.cents, note.day * 86_400],
        )
        .await?;
    if let Some(event) = booked.first() {
        return Err(refuse(format!(
            "a refund of {currency} {} was booked on checkout {} since the earlier ask (payment event #{}): it applied, and asking again would refund twice",
            shown(ask.cents),
            ask.checkout,
            event.i64("id")
        )));
    }
    Ok(())
}

/// Notes the request (`refund_requests`, once per payment), asks the provider and settles the note
/// by what the call came to. The provider's webhook finds the note and books the refund as the
/// operator's own; a refund with no note is a reversal nobody asked for, and a mandate's other
/// drives lose their period tokens for it (REVIEW28 C6-5).
/// - done: the note stays.
/// - surely refused (a 4xx, a rate limit, a call the adapter does not make): the note THIS run
///   made is undone, the operator may try again.
/// - unknown (no answer, a 5xx, an answer that does not read): the refund may exist, so the note
///   STAYS and the operator is told to look at the provider and then `--retry`, which asks again
///   with the same key (the adapters derive it from the checkout, payment and amount). An ask
///   whose note is there already is refused unless `retry` says that is expected, and a retry is
///   judged against the note ([`judge_retry`]: its amount, its day, a refund booked since).
pub(crate) async fn ask_refund(
    ctl: &Ctl,
    p: &Provider,
    http: &dyn Http,
    view: &Checkout,
    ask: &Ask<'_>,
    retry: bool,
) -> anyhow::Result<()> {
    let refuse = |why: String| out::err(out::REFUSED, why);
    let day = ask.today;
    let noted = ctl
        .client
        .execute_many(&[
            Stmt::new(azlin_token::schema_table("refund_requests"), vec![]),
            Stmt::new(
                "insert or ignore into refund_requests(checkout_id, payment, cents, day) values(?,?,?,?)",
                args![ask.checkout, ask.payment, ask.cents, day],
            ),
        ])
        .await?;
    let inserted = noted
        .get(1)
        .map(|x| x.affected_rows)
        .ok_or_else(|| anyhow::anyhow!("the insert of the refund request answered nothing"))?;
    if inserted == 0 {
        // the note of an earlier ask stands: the amount it holds is the one that may be retried
        let note = recorded(ctl, ask).await?.ok_or_else(|| {
            refuse(format!(
                "the request of the refund of {} went meanwhile: ask again",
                ask.payment
            ))
        })?;
        if !retry {
            return Err(refuse(format!(
                "a refund of {} was asked for before ({} {}): its webhook books it (payments list --kind refund); if the answer never came, `{}` asks again with the same key",
                ask.payment,
                view.currency,
                decimal_text(note.cents, &view.currency),
                retry_command(ask, &view.currency, note.cents)
            )));
        }
        judge_retry(ctl, ask, &view.currency, &note).await?;
    }
    let asked = Outcome::of(
        p.adapter
            .refund(http, &p.keys, view, ask.payment, ask.cents, now())
            .await,
    );
    match &asked {
        Outcome::Done(()) => Ok(()),
        Outcome::Unknown(e) => {
            // the refund may exist: the request stays, or the webhook books it as a reversal
            // nobody asked for
            let detail = format!("#{} {} {}", ask.event, ask.provider, ask.payment);
            ctl.log_done("ctl", "payments-refund-unknown", Some(&detail))
                .await;
            Err(out::err(
                out::FAILED,
                format!(
                    "{}: the outcome of the refund is unknown ({e}); the request stays on record. Look at {}'s dashboard (`azctl payments show {}`): if the refund is there, nothing more is needed; if not, `{}` asks again with the same key - on this day only: a provider remembers a key for about a day, and after that asking again could refund twice",
                    ask.provider,
                    ask.provider,
                    ask.event,
                    retry_command(ask, &view.currency, ask.cents)
                ),
            ))
        }
        Outcome::Refused(e) => {
            let mut why = format!("{} did not refund: {e}", ask.provider);
            match asked.undoable() {
                // only the note this run made: the one of an earlier ask may stand for a refund
                Some(licence) if inserted > 0 => {
                    if let Err(u) = forget_request(ctl, licence, ask).await {
                        why.push_str(&format!(
                            " (the request stays on record: {u}; `--retry` asks again)"
                        ));
                    }
                }
                _ => why.push_str(
                    " (the request of an earlier ask stays on record: look at the provider's dashboard before asking again)",
                ),
            }
            Err(refuse(why))
        }
    }
}

/// Takes the note of a refund back, for a call that surely did nothing ([`Undoable`]).
async fn forget_request(ctl: &Ctl, _licence: Undoable, ask: &Ask<'_>) -> Result<u64, HranaError> {
    let undo = "delete from refund_requests where checkout_id = ? and payment = ?";
    ctl.client
        .execute(undo, args![ask.checkout, ask.payment])
        .await
}

/// A settlement report read, and the provider it is of (`ebanx` or `dlocal`, lower case).
fn read_report(
    provider: &str,
    file: &std::path::Path,
) -> anyhow::Result<(String, Vec<super::settlement::SettlementRow>)> {
    use super::settlement::{parse_dlocal, parse_ebanx};
    let text = std::fs::read_to_string(file)
        .map_err(|e| out::err(out::USAGE, format!("{}: {e}", file.display())))?;
    let id = provider.trim().to_ascii_lowercase();
    let rows = match id.as_str() {
        "ebanx" => parse_ebanx(&text),
        "dlocal" => parse_dlocal(&text),
        other => return Err(out::err(out::USAGE, format!("{other}: the reports read are ebanx and dlocal (Stripe and GoCardless tell the euros themselves)"))),
    }
    .map_err(|why| out::err(out::REFUSED, format!("{}: {why}", file.display())))?;
    Ok((id, rows))
}

/// What a payment event was charged: its currency and its minor units, by the event's id.
type Charged = std::collections::HashMap<i64, (String, i64)>;

/// The payment events of provider `id` (and of the local stand-in's) in another currency, as the
/// settlement plan sees them, and what each was charged ([`vet_settlement`] judges the report's
/// euros against it).
async fn settlement_events(
    ctl: &Ctl,
    id: &str,
) -> anyhow::Result<(Vec<super::settlement::EventFx>, Charged)> {
    use super::settlement::EventFx;
    // the provider's checkouts (and the local stand-in's) with their reference and objects
    let fake = format!("fake-{id}");
    let sql =
        "select e.id, e.kind, e.provider_ref as own, f.eur_cents, f.currency, f.charged_cents, c.id as checkout, c.provider_ref from payment_fx f \
               join payment_events e on e.id = f.event_id join checkouts c on c.id = e.checkout_id \
               where c.provider in (?, ?) order by e.id";
    let found = ctl.client.query(sql, args![id, fake.clone()]).await?;
    let objects = ctl
        .client
        .query(
            "select checkout_id, object_id from provider_objects where provider in (?, ?)",
            args![id, fake],
        )
        .await?;
    let charged: Charged = found
        .iter()
        .map(|r| (r.i64("id"), (r.str("currency"), r.i64("charged_cents"))))
        .collect();
    let events: Vec<EventFx> = found
        .iter()
        .map(|r| {
            let checkout = r.str("checkout");
            let mut names: Vec<String> = r.opt_str("provider_ref").into_iter().collect();
            names.extend(
                objects
                    .iter()
                    .filter(|o| o.str("checkout_id") == checkout)
                    .map(|o| o.str("object_id")),
            );
            EventFx {
                event_id: r.i64("id"),
                kind: r.str("kind"),
                names,
                own: r.opt_str("own"),
                eur_cents: r.opt_i64("eur_cents"),
            }
        })
        .collect();
    Ok((events, charged))
}

/// The rows of an import whose euros the reference rate bears out against what the event was
/// charged, and the rows it refuses with the reason (MONEY2-7): the same check `payments settle`
/// makes of a typed amount ([`settle_warning`]), made of EVERY row of a report - a layout change or
/// a row of another kind whose `amount_gross` is the payer's local amount would book a BRL 300 sale
/// as EUR 300 and `finance journal --verify` would stay green. A refused row is listed and never
/// written; so is one whose charge is not on record.
pub fn vet_settlement(
    settle: &[(i64, i64)],
    charged: &Charged,
    conv: &CurrencyConverter,
) -> (Vec<(i64, i64)>, Vec<String>) {
    let (mut ok, mut refused) = (Vec::new(), Vec::new());
    for (event, cents) in settle {
        match charged.get(event) {
            Some((currency, amount)) => match settle_warning(conv, currency, *amount, *cents) {
                Some(why) => refused.push(format!("payment event #{event}: {why}")),
                None => ok.push((*event, *cents)),
            },
            None => refused.push(format!(
                "payment event #{event}: its charge is not on record, so the report's {} cannot be checked",
                euros(*cents)
            )),
        }
    }
    (ok, refused)
}

/// `payments import-settlement <ebanx|dlocal> <file>`: the euros of the report's rows into the
/// books' `payment_fx`, each event once (super::settlement says how a report is read). A row whose
/// euros are not plausible against the event's charge is refused and listed, never written
/// ([`vet_settlement`]).
pub async fn import_settlement(
    ctl: &Ctl,
    provider: &str,
    file: &std::path::Path,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    use super::settlement::plan;
    let (id, rows) = read_report(provider, file)?;
    let (events, charged) = settlement_events(ctl, &id).await?;
    let p = plan(&rows, &events);
    let (settle, refused) = vet_settlement(&p.settle, &charged, &CurrencyConverter::default());
    let summary = format!(
        "{id}'s settlement report {}: {} event(s) get their euros, {} had them already, {} row(s) refused as implausible, {} row(s) name no event of ours",
        file.display(),
        settle.len(),
        p.already,
        refused.len(),
        p.unmatched.len()
    );
    let mut a = Action::new("payments import-settlement", dry_run, summary);
    for (event, cents) in &settle {
        a.steps
            .push(format!("payment event #{event}: {}", euros(*cents)));
    }
    a.warnings
        .extend(refused.iter().map(|r| format!("refused, not written: {r}")));
    a.warnings.extend(p.differing.iter().cloned());
    a.warnings.extend(
        p.unmatched
            .iter()
            .map(|u| format!("no payment event of ours: {u}")),
    );
    a.details = json!({"settle": settle, "refused": refused, "already": p.already, "unmatched": p.unmatched, "differing": p.differing});
    if dry_run || settle.is_empty() {
        return Ok(a);
    }
    anyhow::ensure!(
        config::confirm(
            &format!("record the euros of {} payment event(s)?", settle.len()),
            yes
        )?,
        "cancelled"
    );
    let day = azlin_proto::time::day_start(now());
    let mut recorded = 0;
    for (event, cents) in &settle {
        recorded += ctl
            .client
            .execute("update payment_fx set eur_cents = ?, settled_day = ? where event_id = ? and eur_cents is null", args![*cents, day, *event])
            .await?;
    }
    ctl.log_done(
        "ctl",
        "payments-import-settlement",
        Some(&format!("{id}: {recorded} event(s)")),
    )
    .await;
    a.finish(json!({"recorded": recorded, "refused": refused.len()}));
    Ok(a)
}

/// `payments reconcile <ebanx|dlocal> <file>`: what the provider's settlement report says against
/// what the books hold, offline like the import and writing nothing (MONEY2-7). A chargeback or a
/// refund whose webhook was stale or never mapped is in no `payment_events` row, and nothing else
/// compared a provider's payouts with the books: the rows the report lists that no event of ours
/// stands for are the ones to look at in the provider's dashboard.
#[derive(Debug, Clone, Serialize)]
pub struct ReconcileDoc {
    pub provider: String,
    pub file: String,
    /// The report's rows of a payment, a refund or a chargeback.
    pub rows: usize,
    /// Rows whose event has the report's euros already.
    pub settled: usize,
    /// Rows whose event waits for its euros (`import-settlement` books them).
    pub to_import: usize,
    /// Rows whose event has other euros already.
    pub differing: Vec<String>,
    /// Rows the provider reports and the books lack: no payment event of ours stands for them.
    pub missing: Vec<String>,
}

/// `payments reconcile`.
pub async fn reconcile_doc(
    ctl: &Ctl,
    provider: &str,
    file: &std::path::Path,
) -> anyhow::Result<ReconcileDoc> {
    use super::settlement::plan;
    let (id, rows) = read_report(provider, file)?;
    let (events, _) = settlement_events(ctl, &id).await?;
    let p = plan(&rows, &events);
    Ok(ReconcileDoc {
        provider: id,
        file: file.display().to_string(),
        rows: rows
            .iter()
            .filter(|r| r.kind.event_kind().is_some())
            .count(),
        settled: p.already,
        to_import: p.settle.len(),
        differing: p.differing,
        missing: p.unmatched,
    })
}

pub fn reconcile_text(d: &ReconcileDoc) -> String {
    let mut out = format!(
        "{}'s report {}: {} row(s) of payments, refunds and chargebacks - {} have their euros, {} wait for `import-settlement`, {} differ, {} are in no payment event of ours\n",
        d.provider,
        d.file,
        d.rows,
        d.settled,
        d.to_import,
        d.differing.len(),
        d.missing.len()
    );
    for m in &d.missing {
        out.push_str(&format!(
            "  the provider reports, the books lack: {m} (look at the provider's dashboard: a refund or a dispute whose webhook never booked)\n"
        ));
    }
    for w in &d.differing {
        out.push_str(&format!("  differs: {w}\n"));
    }
    out
}

#[cfg(test)]
#[path = "payments_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "payments_restore_tests.rs"]
mod restore_tests;
