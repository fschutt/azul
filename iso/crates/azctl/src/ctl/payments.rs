//! `azctl payments` (PLAN.md §18.2, §18.10, D50): chargebacks, SEPA returns and refunds, as the
//! provider's webhook recorded them in `payment_events`, with their checkout. Payer and drive are
//! unlinkable (D37): nothing here names a drive, and nothing can lock one. The actions are the plan's:
//! accept the loss of one period, or stop issuing period tokens to the mandate after a repeat.

use azlin_proto::args;
use azlin_proto::hrana::Row;
use azlin_token::payments::{ACCEPTED, REVERSALS, STOP_MANDATE};
use azul_pay_methods::currency::{decimal_text, parse_decimal, CurrencyConverter};
use azul_pay_methods::Amount;
use serde::Serialize;
use serde_json::json;

use super::config;
use super::control::Ctl;
use super::out::{self, Action};
use azinit::util::now;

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
    let (count, cents) = reversals.fold((0, 0), |(n, c), e| (n + 1, c + e.amount_cents));
    Summary {
        open: events.iter().filter(|e| e.open).count() as i64,
        reversals: count,
        reversed_cents: cents,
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
    out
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
const EVENT_SQL: &str = "select pe.id, pe.at, pe.checkout_id, pe.kind, pe.amount_cents, pe.vat_country, pe.provider_ref, pe.reason, pe.action, c.tier, c.method, c.mandate_ref, c.status as checkout_status from payment_events pe left join checkouts c on c.id = pe.checkout_id";

fn event_of(r: Row<'_>) -> EventRow {
    let kind = r.str("kind");
    let action = r.opt_str("action").filter(|a| !a.is_empty());
    EventRow {
        id: r.i64("id"),
        at: r.i64("at"),
        checkout_id: r.str("checkout_id"),
        open: is_open(&kind, action.as_deref()),
        kind,
        amount_cents: r.i64("amount_cents"),
        vat_country: r.opt_str("vat_country"),
        provider_ref: r.opt_str("provider_ref"),
        reason: r.opt_str("reason"),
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
    days: i64,
) -> anyhow::Result<ListDoc> {
    // from the start of the window's first day: `at` is a day's start (D37)
    let since = azlin_proto::time::day_start(now() - days.max(1) * 86_400);
    let filter = match (kind, all) {
        (Some(_), _) => " and pe.kind = ?",
        (None, true) => "",
        (None, false) => " and pe.kind in ('sepa_return', 'chargeback', 'refund')",
    };
    // the id orders the events of one day
    let sql =
        format!("{EVENT_SQL} where pe.at >= ?{filter} order by pe.at desc, pe.id desc limit 500");
    let rows = match kind {
        Some(k) => ctl.client.query(&sql, args![since, k]).await?,
        None => ctl.client.query(&sql, args![since]).await?,
    };
    let mut events: Vec<EventRow> = rows.iter().map(event_of).collect();
    sort_events(&mut events);
    let summary = summary(&events);
    Ok(ListDoc {
        all,
        kind: kind.map(String::from),
        days,
        events,
        summary,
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
            "select id, at, kind, amount_cents, action from payment_events where checkout_id = ? order by at, id",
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
            action: r.opt_str("action").filter(|a| !a.is_empty()),
        })
        .collect();
    let mandate_ref = checkout.as_ref().and_then(|c| c.mandate_ref.clone());
    let mandate = match mandate_ref {
        Some(m) => Some(mandate_of(ctl, &m).await?),
        None => None,
    };
    let actions = actions_for(&event, mandate.as_ref());
    Ok(ShowDoc {
        event,
        checkout,
        checkout_events,
        mandate,
        actions,
        notes: notes(),
    })
}

/// A mandate across its checkouts: how many, how many reversals, stopped or not.
async fn mandate_of(ctl: &Ctl, reference: &str) -> anyhow::Result<MandateRow> {
    let checkouts = count(
        ctl,
        "select count(*) as n from checkouts where mandate_ref = ?",
        args![reference],
    )
    .await?;
    let reversals = count(
        ctl,
        "select count(*) as n from payment_events pe join checkouts c on c.id = pe.checkout_id where c.mandate_ref = ? and pe.kind in ('sepa_return', 'chargeback', 'refund')",
        args![reference],
    )
    .await?;
    let stops = count(
        ctl,
        "select count(*) as n from payment_events pe join checkouts c on c.id = pe.checkout_id where c.mandate_ref = ? and pe.action = ?",
        args![reference, STOP_MANDATE],
    )
    .await?;
    Ok(MandateRow {
        reference: reference.to_string(),
        checkouts,
        reversals,
        stopped: stops > 0,
    })
}

/// `EUR 4.99`.
pub(crate) fn euros(cents: i64) -> String {
    format!("EUR {}.{:02}", cents / 100, (cents % 100).abs())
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
    let amount = euros(e.amount_cents);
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
        let why = format!("mandate {} is stopped already", m.reference);
        return Err(out::err(out::REFUSED, why));
    }
    let tokens = doc.checkout.as_ref().map(|c| c.tokens_issued).unwrap_or(0);
    let summary = format!(
        "Stop period tokens for mandate {} ({} reversal(s), {} checkout(s))",
        m.reference, m.reversals, m.checkouts
    );
    let mut a = Action::new("payments stop-mandate", dry_run, summary);
    a.destructive = true;
    a.steps
        .push(format!("record \"{STOP_MANDATE}\" on payment event #{id}"));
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
    ctl.client
        .execute(
            "update payment_events set action = ? where id = ?",
            args![STOP_MANDATE, id],
        )
        .await?;
    let detail = format!("#{id} mandate {}", m.reference);
    ctl.log_done("ctl", "payments-stop-mandate", Some(&detail))
        .await;
    a.finish(json!({"action": STOP_MANDATE, "mandate_ref": m.reference}));
    Ok(a)
}

/// The euro cents of an amount the operator typed from a provider's settlement report (`59.50`,
/// `59,50`): positive, at most two decimals.
pub fn settle_cents(text: &str) -> Result<i64, String> {
    let t = text.trim().replace(',', ".");
    let plain = !t.is_empty()
        && t.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && t.matches('.').count() <= 1
        && t.split_once('.').map_or(true, |(_, f)| f.len() <= 2);
    plain
        .then(|| parse_decimal(&t, "EUR"))
        .flatten()
        .filter(|c| *c > 0)
        .ok_or_else(|| format!("`{}` is not a euro amount like 59.50", text.trim()))
}

/// A warning when `eur` is under half or over twice what the reference rate makes of `charged`
/// minor units of `currency`: likely a typo, though the provider's rate and fee are its own.
pub fn settle_warning(conv: &CurrencyConverter, currency: &str, charged: i64, eur: i64) -> Option<String> {
    let expected = conv.convert(&Amount::new(currency, charged), "EUR").ok()?.minor;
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
}

const UNSETTLED_SQL: &str = "select e.id, e.at, e.kind, e.checkout_id, c.provider, f.currency, f.charged_cents \
    from payment_fx f join payment_events e on e.id = f.event_id left join checkouts c on c.id = e.checkout_id \
    where f.eur_cents is null order by e.id limit 500";

/// `payments unsettled`: the payments and reversals in another currency still waiting for their
/// euros; the books post them when they are known.
pub async fn unsettled_doc(ctl: &Ctl) -> anyhow::Result<UnsettledDoc> {
    let rows = ctl.client.query(UNSETTLED_SQL, vec![]).await?;
    let events = rows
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
    let notes = vec![
        "Stripe and GoCardless tell the euros themselves (a balance transaction, a payout's exchange); dLocal and EBANX in their settlement reports: enter them with `azctl payments settle <id> --eur <amount>`.".into(),
        "The books post such a payment when its euros are known; one still unsettled after 14 days is reported by the tax run.".into(),
    ];
    Ok(UnsettledDoc { events, notes })
}

pub fn unsettled_text(doc: &UnsettledDoc) -> String {
    let mut out = String::new();
    if doc.events.is_empty() {
        out.push_str("Every payment in another currency has its euros.\n");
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
pub async fn settle(ctl: &Ctl, id: i64, eur_text: &str, yes: bool, dry_run: bool) -> anyhow::Result<Action> {
    let eur = settle_cents(eur_text).map_err(|why| out::err(out::REFUSED, why))?;
    let sql = "select f.currency, f.charged_cents, f.eur_cents, e.kind, e.checkout_id \
               from payment_fx f join payment_events e on e.id = f.event_id where f.event_id = ?";
    let rows = ctl.client.query(sql, args![id]).await?;
    let Some(r) = rows.first() else {
        let why = format!("payment event {id} was charged in euros or does not exist: nothing to settle");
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
    a.steps.push(format!("record {} on payment event #{id} (payment_fx), settled today", euros(eur)));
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
        return Err(out::err(out::REFUSED, format!("payment event {id} was settled meanwhile")));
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
    let mut out = format!(
        "{what} of the last {} days: {} open, {} reversal(s), {}\n",
        doc.days,
        s.open,
        s.reversals,
        euros(s.reversed_cents)
    );
    for e in &doc.events {
        let state = if e.open {
            "OPEN".to_string()
        } else {
            e.action.clone().unwrap_or_else(|| "-".into())
        };
        out.push_str(&format!(
            "#{:<5} {} {:<11} {:>10} {:<6} {:<5} checkout {} mandate {}: {state}\n",
            e.id,
            when(e.at),
            e.kind,
            euros(e.amount_cents),
            e.tier.clone().unwrap_or_else(|| "-".into()),
            e.vat_country.clone().unwrap_or_else(|| "-".into()),
            e.checkout_id,
            e.mandate_ref.clone().unwrap_or_else(|| "-".into()),
        ));
    }
    out
}

pub fn show_text(doc: &ShowDoc) -> String {
    let e = &doc.event;
    let mut out = format!(
        "payment event #{} at {}: {} {} (checkout {}, provider ref {})\n",
        e.id,
        when(e.at),
        e.kind,
        euros(e.amount_cents),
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
            euros(c.amount_cents),
            c.status,
            c.tokens_issued,
            c.mandate_ref.clone().unwrap_or_else(|| "-".into())
        ));
    }
    for o in &doc.checkout_events {
        let action = o.action.clone().unwrap_or_default();
        out.push_str(&format!(
            "  #{} {} {} {} {action}\n",
            o.id,
            when(o.at),
            o.kind,
            euros(o.amount_cents)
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
