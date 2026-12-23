//! `azctl payments cash` (CONTRACT cash v1): the operator's side of cash by post. A letter holds
//! the cash and the customer's activation code (`azlin_token::cash`); `show` reads and checks the
//! code (its MAC, its checkout, the amount, the status), `activate` marks the checkout paid through
//! the provider's path (a `paid` event signed with the webhook secret, posted to the token server:
//! `payment_events`, the tax journal and the sealed drive as for any payment), `reject` records why
//! not. The customer is never told: the app polls its checkout every day.

use azlin_proto::args;
use azlin_proto::hrana::{Row, Stmt, Tx, TxError};
use azlin_proto::outcome::Classified;
use azlin_token::cash as tcash;
use azlin_token::payments::RefundBooks;
use serde::Serialize;
use serde_json::{json, Value};

use super::config::{self, CtlConfig};
use super::control::Ctl;
use super::out::{self, Action};
use super::payments::euros;
use super::providers::Answered;
use super::target::{Target, TargetKind, Targets};
use super::{dev, secrets};
use azinit::util::now;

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

/// The status a cash checkout has at `now`: `expired` past its 60 days while still waiting.
pub fn status_now(facts: &CheckoutFacts, now: i64) -> String {
    let waiting = facts.method == tcash::METHOD && facts.status == tcash::AWAITING;
    if waiting && now >= facts.created_at + tcash::EXPIRES_SECS.to_i64() {
        return tcash::EXPIRED.to_string();
    }
    facts.status.clone()
}

/// What stands in the way of a checkout in `status`, if anything.
fn status_problem(status: &str, expires_at: &str) -> Option<String> {
    match status {
        tcash::AWAITING => None,
        "approved" => Some("approved already: the customer has the drive".into()),
        tcash::REJECTED => Some("rejected already".into()),
        tcash::EXPIRED => Some(format!(
            "expired on {expires_at}: the customer starts a new checkout"
        )),
        other => Some(format!("the checkout is {other}, not waiting for cash")),
    }
}

/// The document of `code`, checked with `key` (none: the MAC is not checked) against `checkout`
/// (the row the code names; none: no such checkout) at `now`.
pub fn cash_doc(
    code: &str,
    key: Option<&[u8]>,
    checkout: Option<CheckoutFacts>,
    now: i64,
) -> CashDoc {
    let mut d = CashDoc {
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
    };
    let a = match tcash::parse_code(code) {
        Ok(a) => a,
        Err(e) => {
            d.error = Some(e.to_string());
            d.problems.push(format!("the code does not read: {e}"));
            return d;
        }
    };
    d.reads = true;
    d.checkout_id = Some(a.checkout_id.clone());
    d.amount_cents = Some(a.amount_cents);
    d.currency = Some(a.currency.clone());
    d.mac = match key {
        None => "unchecked",
        Some(k) if a.mac_ok(k) => "ok",
        Some(_) => "wrong",
    }
    .to_string();
    match d.mac.as_str() {
        "unchecked" => d
            .problems
            .push("no cash key here to check the code with (`<env>/token-server.cash_key`)".into()),
        "wrong" => d
            .problems
            .push("the code's check does not match: a typo, or another server's code".into()),
        _ => {}
    }
    if a.currency != tcash::CURRENCY {
        let why = format!("the code is for {}; the prices are in EUR", a.currency);
        d.problems.push(why);
    }
    match &checkout {
        None => d
            .problems
            .push(format!("no checkout {} on this environment", a.checkout_id)),
        Some(f) => {
            let price = f.amount_cents;
            let matches = i64::from(a.amount_cents) == price;
            d.amount_matches = Some(matches);
            if !matches {
                d.problems.push(format!(
                    "the code says {}, the checkout's price is {}",
                    euros(i64::from(a.amount_cents)),
                    euros(price)
                ));
            }
            if f.method != tcash::METHOD {
                let why = format!("checkout {} is paid by {}, not cash", f.id, f.method);
                d.problems.push(why);
            }
            let expires = azlin_proto::time::rfc3339(f.created_at + tcash::EXPIRES_SECS.to_i64());
            let status = status_now(f, now);
            if let Some(why) = status_problem(&status, &expires) {
                d.problems.push(why);
            }
            d.expires_at = Some(expires);
            d.status = Some(status);
        }
    }
    d.checkout = checkout;
    d.can_activate = d.problems.is_empty();
    d
}

/// Why `activate --received <received>` must not run on `doc` (none: it may).
pub fn activation_refusal(doc: &CashDoc, received: i64, accept_short: bool) -> Option<String> {
    if !doc.can_activate {
        let why = doc.problems.join("; ");
        return Some(if why.is_empty() {
            "the code does not check out".into()
        } else {
            why
        });
    }
    if received <= 0 {
        return Some("nothing arrived: --received takes the cents that did".into());
    }
    let price = doc.amount_cents.map(i64::from).unwrap_or(0);
    if received < price && !accept_short {
        return Some(format!(
            "{} arrived, the price is {}: --accept-short activates it anyway",
            euros(received),
            euros(price)
        ));
    }
    None
}

/// The `paid` event `activate` signs and posts to the token server's webhook: the provider's
/// shape, `amount_cents` what arrived, `provider_ref` and `method` `cash`; `nonce` makes its
/// `event_id` new for every activation run.
pub fn paid_event(checkout_id: &str, received: i64, now: i64, nonce: &str) -> Value {
    json!({
        "event": "paid",
        "event_id": format!("cash-{checkout_id}-{nonce}"),
        "created_at": now,
        "checkout_id": checkout_id,
        "amount_cents": received,
        "provider_ref": tcash::METHOD,
        "method": tcash::METHOD,
    })
}

/// A rejection reason as the customer's app shows it: trimmed, 1 to 300 characters, one line.
pub fn reason_ok(reason: &str) -> Result<String, String> {
    let r = reason.trim();
    if r.is_empty() {
        return Err("a reason is required: the customer's app shows it".into());
    }
    if r.chars().count() > tcash::REASON_MAX_CHARS {
        return Err(format!(
            "the reason is longer than {} characters",
            tcash::REASON_MAX_CHARS
        ));
    }
    if r.chars().any(char::is_control) {
        return Err("the reason is one line, without control characters".into());
    }
    Ok(r.to_string())
}

/// The cash key of `env`: the dev state's `token-cash-key`, else the secrets repo's
/// `<env>/token-server.cash_key` (what `secrets push token-server` gives the Worker as `CASH_KEY`).
fn cash_key(cfg: &CtlConfig, env: &str) -> Option<String> {
    if super::env::Env::of(env).is_dev() {
        return dev::cash_key();
    }
    let v = secrets::get(cfg, &format!("{env}/token-server.cash_key")).ok()?;
    Some(v.trim().to_string()).filter(|v| !v.is_empty())
}

/// The webhook secret of `env` (the token server checks `x-provider-signature` with it).
fn webhook_secret(cfg: &CtlConfig, env: &str) -> Option<String> {
    if super::env::Env::of(env).is_dev() {
        return dev::webhook_secret();
    }
    let v = secrets::get(cfg, &format!("{env}/token-server.webhook_secret")).ok()?;
    Some(v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Where `env`'s token server answers: the dev one's address, else `envs.<env>.token_server`.
fn token_url(cfg: &CtlConfig, env: &str) -> Option<String> {
    if super::env::Env::of(env).is_dev() {
        return dev::load_dev().ok().map(|d| d.token_url);
    }
    cfg.env_config(env)
        .token_server
        .map(|u| u.trim().trim_end_matches('/').to_string())
        .filter(|u| !u.is_empty())
}

/// The newest cash checkouts still waiting for their money (the expired ones among them by
/// [`status_now`]), one more than is shown. The newest, because the oldest are the ones that
/// expired: a list cut from the old end hid the checkouts that can still arrive (REVIEW28 C6-12).
pub const CASH_LIST_SQL: &str = "select id, status, method, tier, months, amount_cents, created_at, vat_country from checkouts where method = 'cash' and status = 'awaiting_cash' order by created_at desc limit 501";

/// How many cash checkouts wait in all, and the sum of the prices of those that can still arrive
/// (not past their [`tcash::EXPIRES_SECS`]): what the cut list cannot add up itself.
pub const CASH_TOTAL_SQL: &str = "select count(*) as n, coalesce(sum(case when created_at + ? > ? then amount_cents else 0 end), 0) as waiting_cents from checkouts where method = 'cash' and status = 'awaiting_cash'";

/// `payments cash list`: what may still arrive by post, and what expired waiting.
#[derive(Debug, Clone, Serialize)]
pub struct CashListDoc {
    pub waiting: Vec<CashWaiting>,
    pub expired: Vec<CashWaiting>,
    /// The sum of the waiting ones' prices (all of them, also when the list was cut).
    pub waiting_cents: i64,
    /// How many cash checkouts wait for their money in all.
    pub total: i64,
    /// More than [`super::payments::LIST_MAX`] wait: the newest are shown.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct CashWaiting {
    pub checkout_id: String,
    pub tier: String,
    pub months: i64,
    pub amount_cents: i64,
    pub created_at: i64,
    pub expires_at: i64,
    /// `awaiting_cash` or `expired`.
    pub status: String,
}

/// The list of `facts` (cash checkouts awaiting their money) at `now`.
pub fn cash_list(facts: Vec<CheckoutFacts>, now: i64) -> CashListDoc {
    let mut doc = CashListDoc {
        waiting: Vec::new(),
        expired: Vec::new(),
        waiting_cents: 0,
        total: facts.len() as i64,
        truncated: false,
    };
    for f in facts {
        let status = status_now(&f, now);
        let row = CashWaiting {
            expires_at: f.created_at.saturating_add(tcash::EXPIRES_SECS.to_i64()),
            checkout_id: f.id,
            tier: f.tier,
            months: f.months,
            amount_cents: f.amount_cents,
            created_at: f.created_at,
            status: status.clone(),
        };
        if status == tcash::EXPIRED {
            doc.expired.push(row);
        } else {
            doc.waiting_cents = doc.waiting_cents.saturating_add(row.amount_cents);
            doc.waiting.push(row);
        }
    }
    doc
}

/// `azctl payments cash list`.
pub async fn list(ctl: &Ctl) -> anyhow::Result<CashListDoc> {
    let rows = ctl.client.query(CASH_LIST_SQL, vec![]).await?;
    let max = super::payments::LIST_MAX;
    let (mut found, truncated) = super::payments::cut(rows.iter().map(facts_of).collect(), max);
    // the newest window, shown the oldest first as before
    found.reverse();
    let t = now();
    let mut doc = cash_list(found, t);
    if truncated {
        let args = args![tcash::EXPIRES_SECS.to_i64(), t];
        let rows = ctl.client.query(CASH_TOTAL_SQL, args).await?;
        let r = rows.first().ok_or_else(|| {
            anyhow::anyhow!("the count of the waiting cash checkouts answered no row")
        })?;
        doc.total = r.i64("n");
        doc.waiting_cents = r.i64("waiting_cents");
        doc.truncated = true;
    }
    Ok(doc)
}

pub fn list_text(d: &CashListDoc) -> String {
    let mut out = format!(
        "{} cash checkout(s) waiting ({}), {} expired\n",
        d.waiting.len(),
        euros(d.waiting_cents),
        d.expired.len()
    );
    if d.truncated {
        out.push_str(&format!(
            "showing the newest {} of {}: the sum covers every checkout that can still arrive\n",
            d.waiting.len() + d.expired.len(),
            d.total
        ));
    }
    for w in d.waiting.iter().chain(d.expired.iter()) {
        out.push_str(&format!(
            "  {}  {} x {} months  {}  made {}  {}\n",
            w.checkout_id,
            w.tier,
            w.months,
            euros(w.amount_cents),
            azlin_proto::time::ymd(w.created_at),
            w.status
        ));
    }
    out
}

const FACTS_SQL: &str = "select id, status, method, tier, months, amount_cents, created_at, vat_country from checkouts where id = ?";

fn facts_of(r: Row<'_>) -> CheckoutFacts {
    CheckoutFacts {
        id: r.str("id"),
        status: r.str("status"),
        method: r.str("method"),
        tier: r.str("tier"),
        months: r.i64("months"),
        amount_cents: r.i64("amount_cents"),
        created_at: r.i64("created_at"),
        vat_country: r.opt_str("vat_country"),
    }
}

async fn facts(ctl: &Ctl, id: &str) -> anyhow::Result<Option<CheckoutFacts>> {
    let rows = ctl.client.query(FACTS_SQL, args![id]).await?;
    Ok(rows.first().map(facts_of))
}

/// `payments cash show <code>`.
pub async fn show(ctl: &Ctl, cfg: &CtlConfig, env: &str, code: &str) -> anyhow::Result<CashDoc> {
    let key = cash_key(cfg, env);
    let id = tcash::parse_code(code).ok().map(|a| a.checkout_id);
    let found = match &id {
        Some(id) => facts(ctl, id).await?,
        None => None,
    };
    Ok(cash_doc(
        code,
        key.as_deref().map(str::as_bytes),
        found,
        now(),
    ))
}

/// `payments cash activate <code> --received <cents> [--accept-short]`: the cash arrived; the
/// checkout is marked paid the way a provider does it (CONTRACT cash v1).
#[allow(clippy::too_many_arguments)]
pub async fn activate(
    ctl: &Ctl,
    cfg: &CtlConfig,
    env: &str,
    code: &str,
    received: i64,
    accept_short: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let doc = show(ctl, cfg, env, code).await?;
    if let Some(why) = activation_refusal(&doc, received, accept_short) {
        return Err(out::err(out::REFUSED, why));
    }
    let id = doc.checkout_id.clone().unwrap_or_default();
    let price = doc.amount_cents.map(i64::from).unwrap_or(0);
    let url = token_url(cfg, env).ok_or_else(|| {
        let why = format!(
            "no token server address for env {env}: `azctl config set envs.{env}.token_server <url>`"
        );
        out::err(out::NOT_CONFIGURED, why)
    })?;
    let secret = webhook_secret(cfg, env).ok_or_else(|| {
        let why = format!("no webhook secret for env {env} (`{env}/token-server.webhook_secret`)");
        out::err(out::NOT_CONFIGURED, why)
    })?;
    let endpoint = format!("{url}/v1/webhook/provider");
    let summary = format!(
        "Activate cash checkout {id}: {} arrived for {}",
        euros(received),
        euros(price)
    );
    let mut a = Action::new("payments cash activate", dry_run, summary);
    a.steps.push(format!(
        "post a `paid` event for checkout {id} ({}, provider_ref cash) to {endpoint}, signed with the webhook secret: the provider's path (payment_events, the tax journal, the drive sealed to the customer's claim key)",
        euros(received)
    ));
    a.steps.push(
        "the customer's app finds its drive at its next daily poll; nobody tells the customer (CONTRACT cash v1)".into(),
    );
    if received < price {
        a.warnings.push(format!(
            "short by {} (--accept-short): the books get what arrived",
            euros(price - received)
        ));
    }
    if received > price {
        a.warnings.push(format!(
            "{} more than the price arrived: the books get what arrived; send the rest back yourself",
            euros(received - price)
        ));
    }
    let checkout = doc.checkout.clone();
    a.details = json!({
        "checkout_id": id,
        "amount_cents": price,
        "received_cents": received,
        "tier": checkout.as_ref().map(|c| c.tier.clone()),
        "months": checkout.as_ref().map(|c| c.months),
        "token_url": url,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("activate checkout {id} ({} received)?", euros(received));
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let nonce = azlin_proto::random_id("");
    let body = paid_event(&id, received, now(), &nonce).to_string();
    post_event(&endpoint, &secret, body).await?;
    let after = facts(ctl, &id).await?.map(|f| status_now(&f, now()));
    let detail = format!("{id} {}", euros(received));
    ctl.log_done("ctl", "payments-cash-activate", Some(&detail))
        .await;
    if after.as_deref() != Some("approved") {
        let now_is = after.clone().unwrap_or_else(|| "gone".into());
        a.warnings.push(format!(
            "the checkout is {now_is} now, not approved: `azctl payments list --all` shows its events"
        ));
    }
    a.finish(json!({ "status": after }));
    Ok(a)
}

/// What a post that may have gone in says to the operator (MONEY3-2): no answer came back, or the
/// server's side failed after it may have written. The event is booked or it is not; running the
/// command again without looking can book it twice.
const MAY_BE_BOOKED: &str =
    "the event may be booked: look at `azctl payments list --all` before you run this again";

/// Signs `body` with the webhook secret and posts it to the token server's provider webhook
/// (`endpoint`); anything but a 2xx is a failure with the server's own words, and a failure that
/// may have been booked anyway says so ([`MAY_BE_BOOKED`]): a connection that never opened sent
/// nothing, but a timeout, a reset or a 5xx may be the answer to an event the server wrote.
async fn post_event(endpoint: &str, secret: &str, body: String) -> anyhow::Result<()> {
    let sig = azlin_token::payments::webhook_signature(secret, body.as_bytes());
    let http = azinit::util::http::build_client(std::time::Duration::from_secs(30));
    let r = http
        .post(endpoint)
        .header(azlin_token::payments::SIGNATURE_HEADER, sig)
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| {
            let may = !e.is_connect();
            let why = if may {
                format!("{endpoint}: {e} - {MAY_BE_BOOKED}")
            } else {
                format!("{endpoint}: {e}")
            };
            out::err(out::UNREACHABLE, why)
        })?;
    let status = r.status().as_u16();
    let text = azinit::util::http::text_capped(r, azinit::util::http::ANSWER_MAX)
        .await
        .unwrap_or_default();
    if !(200..300).contains(&status) {
        let shown: String = text.chars().take(300).collect();
        let mut why = format!("the token server answered {status}: {shown}");
        if Answered(status).failure().may_have_applied() {
            why.push_str(&format!(" - {MAY_BE_BOOKED}"));
        }
        return Err(out::err(out::FAILED, why));
    }
    Ok(())
}

/// The id (and `provider_ref`) of the `refund` event a decision is: the checkout, the cents of
/// refunds ever booked for it before (`refunded_before`, `RefundBooks::booked` - those that did not
/// stand included, so it only grows) and the cents that go back now.
/// The same decision on the same books is the same event, and the token server counts one event
/// once (`webhook_events`, and the unique `payment_events` row of a checkout's kind and
/// `provider_ref`): a run that is sent twice - the first request slow, or two runs at once, both
/// having read the same books - books one refund (MONEY3-2). Two partial refunds of one checkout
/// are two events because the books between them differ. (An id with a nonce in it, as this had,
/// made every run a new event.)
pub fn refund_ref(checkout_id: &str, refunded_before: i64, amount: i64) -> String {
    format!("cash-refund-{checkout_id}-{refunded_before}-{amount}")
}

/// The `refund` event `refund` signs and posts to the token server's webhook, the mirror of
/// [`paid_event`]: `amount_cents` what goes back, its `event_id` and `provider_ref` [`refund_ref`]
/// (what the books held before it, `refunded_before`).
pub fn refund_event(
    checkout_id: &str,
    refunded_before: i64,
    amount: i64,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
) -> Value {
    let id = refund_ref(checkout_id, refunded_before, amount);
    json!({
        "event": "refund",
        "event_id": id,
        "created_at": now.get(),
        "checkout_id": checkout_id,
        "amount_cents": amount,
        "provider_ref": id,
        "method": tcash::METHOD,
    })
}

/// Why `refund` of `amount` cents must not run on `doc` (none: it may): the code must read, check
/// out (its MAC) and name a cash checkout; cash must have been booked for it (`paid`, the cents
/// the operator counted, [`activate`]); and the refunds already booked plus this one may not pass
/// it.
pub fn refund_refusal(doc: &CashDoc, paid: i64, refunded: i64, amount: i64) -> Option<String> {
    if !doc.reads {
        return Some(doc.problems.join("; "));
    }
    if doc.mac != "ok" {
        let why = "the code does not check out (its MAC): a typo, or another server's code";
        return Some(why.into());
    }
    let Some(f) = &doc.checkout else {
        return Some("no such checkout on this environment".into());
    };
    if f.method != tcash::METHOD {
        return Some(format!("checkout {} is not a cash checkout", f.id));
    }
    if paid <= 0 {
        return Some(format!(
            "no cash was booked for checkout {} ({}): there is nothing to refund",
            f.id, f.status
        ));
    }
    if amount <= 0 {
        return Some("--amount takes the cents that go back, above 0".into());
    }
    let left = paid - refunded;
    if amount > left {
        return Some(format!(
            "{} of the {} booked for checkout {} is left to refund, not {}",
            euros(left.max(0)),
            euros(paid),
            f.id,
            euros(amount)
        ));
    }
    None
}

/// `payments cash refund <code> [--amount <cents>]`: cash that went back to the customer (an
/// order that ends, a drive that could not be handed over: MONEY2-2) is booked - the same
/// signed event `activate` posts its `paid` with, as a `refund`: `payment_events`, the tax journal's
/// reversal (the sale was in the sales journal and the VAT return until this), and the checkout
/// reversed once the refunds reach what was paid, so it issues no more months. The money itself
/// goes back by hand: nothing here sends it. `--amount` defaults to what was not used of the order,
/// whose months end first ([`super::payments::ends`]).
#[allow(clippy::too_many_arguments)]
pub async fn refund(
    ctl: &Ctl,
    cfg: &CtlConfig,
    env: &str,
    code: &str,
    amount: Option<i64>,
    account: Option<&str>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let doc = show(ctl, cfg, env, code).await?;
    // a code that does not read names no checkout: refused with what the document says is wrong
    let Some(id) = doc.checkout_id.clone() else {
        let why = doc.problems.join("; ");
        let why = if why.is_empty() {
            "the code does not read".to_string()
        } else {
            why
        };
        return Err(out::err(out::REFUSED, why));
    };
    // what the books say, read with the expressions the server's own transaction judges by: what
    // was paid, what was refunded, and what the refunds must reach to reverse the checkout
    // (MONEY3-2: the plan and the server are one rule)
    let found = azlin_token::payments::refund_books(&ctl.client, &id).await?;
    let Some(books) = found else {
        // no such checkout: the document's own refusal, in its own order (the code, its MAC)
        let why = refund_refusal(&doc, 0, 0, 1);
        let why = why.unwrap_or_else(|| "no such checkout on this environment".into());
        return Err(out::err(out::REFUSED, why));
    };
    if let Some(why) = amount.and_then(|c| refund_refusal(&doc, books.paid, books.refunded, c)) {
        return Err(out::err(out::REFUSED, why));
    }
    let whole = amount.is_none_or(|cents| cents >= books.left());
    let ends = super::payments::ends(ctl, &id, whole, account).await?;
    let asked = amount;
    let amount = match (amount, &ends) {
        (Some(cents), _) => cents,
        (None, Some(e)) => e.settled.due_cents.min(books.left()),
        (None, None) => books.left(),
    };
    if let Some(why) = refund_refusal(&doc, books.paid, books.refunded, amount) {
        return Err(out::err(out::REFUSED, why));
    }
    // the run just before this one, if the books show it: a refund of the same cents booked on top
    // of the refunds this one would sit on (a run whose answer was lost, and is run again)
    let repeat = repeat_of(ctl, &id, &books, amount).await?;
    let url = token_url(cfg, env).ok_or_else(|| {
        let why = format!(
            "no token server address for env {env}: `azctl config set envs.{env}.token_server <url>`"
        );
        out::err(out::NOT_CONFIGURED, why)
    })?;
    let secret = webhook_secret(cfg, env).ok_or_else(|| {
        let why = format!("no webhook secret for env {env} (`{env}/token-server.webhook_secret`)");
        out::err(out::NOT_CONFIGURED, why)
    })?;
    let endpoint = format!("{url}/v1/webhook/provider");
    let paid = books.paid;
    let summary = format!(
        "Refund cash checkout {id}: {} of the {} paid goes back",
        euros(amount),
        euros(paid)
    );
    let mut a = Action::new("payments cash refund", dry_run, summary);
    if let Some(e) = &ends {
        a.steps
            .extend(super::case::steps(&id, e.drive.as_deref(), &e.settled));
        a.warnings
            .extend(e.more_than_due(asked, azlin_token::cash::CURRENCY));
    }
    a.steps.push(format!(
        "post a `refund` event for checkout {id} ({}) to {endpoint}, signed with the webhook secret: a refund in payment_events and a reversal in the tax journal",
        euros(amount)
    ));
    // the server's own rule: its transaction reverses the checkout by the same expression
    if ends.is_some() {
        // ended by hand above
    } else if books.reversed_by(amount) {
        a.steps.push(format!(
            "the refunds then reach what was paid: checkout {id} is reversed and issues no more months"
        ));
    } else {
        a.steps.push(format!(
            "a part of it: checkout {id} stays paid ({} refunded of {})",
            euros(books.refunded + amount),
            euros(paid)
        ));
    }
    a.warnings
        .push("this books the refund, it sends no money: give the cash back yourself".into());
    if let Some(r) = &repeat {
        a.warnings.push(repeat_sentence(&id, amount, r));
    }
    a.details = json!({
        "checkout_id": id,
        "paid_cents": paid,
        "refunded_cents": books.refunded,
        "refund_cents": amount,
        "booked_cents": books.booked,
        "event_id": refund_ref(&id, books.booked, amount),
        "token_url": url,
    });
    if dry_run {
        return Ok(a);
    }
    // in doubt the answer of the earlier run decides, never `--yes`: a refund of the same cents
    // right after one is the one thing a run that lost its answer and a second refund look alike in
    if let (Some(r), true) = (&repeat, yes) {
        return Err(out::err(out::REFUSED, repeat_sentence(&id, amount, r)));
    }
    let question = match &repeat {
        Some(r) => format!(
            "book ANOTHER refund of {} on cash checkout {id} (the same cents as payment event #{}, booked {})?",
            euros(amount),
            r.event,
            azlin_proto::time::ymd(r.day.get())
        ),
        None => format!("book a refund of {} on cash checkout {id}?", euros(amount)),
    };
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let body = refund_event(
        &id,
        books.booked,
        amount,
        azlin_proto::units::UnixSecs::new(now()),
    )
    .to_string();
    if let Some(e) = &ends {
        super::payments::end_as_shown(ctl, &id, e, asked, |due| due.min(books.left())).await?;
    }
    post_event(&endpoint, &secret, body).await?;
    let after = facts(ctl, &id).await?.map(|f| f.status);
    let detail = format!("{id} {}", euros(amount));
    ctl.log_done("ctl", "payments-cash-refund", Some(&detail))
        .await;
    a.finish(json!({ "status": after }));
    Ok(a)
}

/// A refund the books hold that looks like the run just before the one being made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Repeat {
    /// Its payment event.
    event: i64,
    /// The day it was booked: the books' own day (`payment_events.at`, the Worker's stamp).
    day: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
}

/// The refund of the same cents the books hold on top of exactly the refunds this one would sit
/// on, if there is one: its id is the one a run before this would have made ([`refund_ref`]). A run
/// whose answer was lost and a second refund of the same cents are the same command line; only the
/// operator knows which this is, so the command asks and never books on `--yes` (MONEY3-2).
async fn repeat_of(
    ctl: &Ctl,
    checkout: &str,
    books: &RefundBooks,
    amount: i64,
) -> anyhow::Result<Option<Repeat>> {
    if books.booked < amount {
        return Ok(None);
    }
    let before = refund_ref(checkout, books.booked - amount, amount);
    let rows = ctl
        .client
        .query(
            "select id, at from payment_events where checkout_id = ? and kind = 'refund' and provider_ref = ? order by id limit 1",
            args![checkout, before],
        )
        .await?;
    Ok(rows.first().map(|r| Repeat {
        event: r.i64("id"),
        day: azlin_proto::units::UnixSecs::new(r.i64("at")),
    }))
}

/// What the operator reads when [`repeat_of`] found the refund before this one.
fn repeat_sentence(checkout: &str, amount: i64, r: &Repeat) -> String {
    format!(
        "a refund of {} was booked on checkout {checkout} as payment event #{} on {}, on the books this one would sit on: if the answer of that run was lost, that IS the refund, and booking it again would count the cash twice (`azctl payments list --all`). A second refund of the same cents: run this again in a terminal, without --yes, and confirm it",
        euros(amount),
        r.event,
        azlin_proto::time::ymd(r.day.get())
    )
}

/// Why `reject` must not run on `doc` (none: it may): a code that reads with its MAC and names a
/// cash checkout still waiting, or past its 60 days.
fn reject_refusal(doc: &CashDoc) -> Option<String> {
    if !doc.reads {
        return Some(doc.problems.join("; "));
    }
    if doc.mac != "ok" {
        let why = "the code does not check out (its MAC): a typo, or another server's code";
        return Some(why.into());
    }
    let Some(f) = &doc.checkout else {
        return Some("no such checkout on this environment".into());
    };
    if f.method != tcash::METHOD {
        return Some(format!("checkout {} is not a cash checkout", f.id));
    }
    match doc.status.as_deref() {
        Some(tcash::AWAITING) | Some(tcash::EXPIRED) => None,
        Some(other) => Some(format!("the checkout is {other} already")),
        None => Some("the checkout has no status".into()),
    }
}

/// `payments cash reject <code> --reason "..."`: the customer's app shows the reason at its next
/// poll (`rejected`); the books get nothing.
#[allow(clippy::too_many_arguments)]
pub async fn reject(
    ctl: &Ctl,
    cfg: &CtlConfig,
    env: &str,
    code: &str,
    reason: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let reason = reason_ok(reason).map_err(|e| out::err(out::USAGE, e))?;
    let doc = show(ctl, cfg, env, code).await?;
    if let Some(why) = reject_refusal(&doc) {
        return Err(out::err(out::REFUSED, why));
    }
    let id = doc.checkout_id.clone().unwrap_or_default();
    let summary = format!("Reject cash checkout {id}");
    let mut a = Action::destructive(
        "payments cash reject",
        dry_run,
        summary,
        Targets::one(Target::own(
            TargetKind::Database,
            format!("cash checkout {id} in the control database: rejected, nothing is booked"),
        )),
    );
    a.steps.push(format!(
        "mark checkout {id} rejected; the customer's app shows at its next poll: \"{reason}\""
    ));
    a.steps.push(format!(
        "record a `{}` payment event with the reason; the books get nothing",
        tcash::REJECTED_EVENT
    ));
    a.steps
        .push("send back whatever cash arrived yourself".into());
    a.details = json!({"checkout_id": id, "reason": reason, "status": doc.status});
    if dry_run {
        return Ok(a);
    }
    let question = format!("reject checkout {id}?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    mark_rejected(ctl, &id, &reason).await?;
    ctl.log_done("ctl", "payments-cash-reject", Some(&id)).await;
    a.finish(json!({ "status": tcash::REJECTED }));
    Ok(a)
}

/// Flips the checkout to `rejected` and writes the event that holds the reason as ONE transaction:
/// the status flip changes the one row the plan read (else nothing is written), and the event
/// follows it. Two statements left a rejected checkout with no reason on record when the second
/// failed, and the customer's app showed "rejected" with nothing the operator could find
/// (REVIEW28 C6-8).
async fn mark_rejected(ctl: &Ctl, id: &str, reason: &str) -> anyhow::Result<()> {
    let mark = "update checkouts set status = 'rejected' where id = ? and status in ('awaiting_cash', 'expired')";
    let day = azlin_proto::time::day_start(now());
    let mut tx = Tx::new();
    tx.cas(
        Stmt::new(mark, args![id]),
        format!("checkout {id} changed meanwhile: `azctl payments cash show` again"),
    );
    tx.push(azlin_proto::private::stmts::payment_without_money(
        day,
        id,
        tcash::REJECTED_EVENT,
        reason,
    ));
    match ctl.client.commit(&tx).await {
        Ok(_) => Ok(()),
        Err(TxError::Refused(why)) => Err(out::err(out::REFUSED, why)),
        Err(TxError::Failed(e)) => Err(e.into()),
    }
}

/// The text a person reads of [`CashDoc`].
pub fn show_text(d: &CashDoc) -> String {
    let mut t = String::new();
    if !d.reads {
        let why = d.error.clone().unwrap_or_default();
        t.push_str(&format!("{}: does not read ({why})\n", d.code));
        return t;
    }
    let amount = d.amount_cents.map(i64::from).map(euros).unwrap_or_default();
    t.push_str(&format!(
        "checkout {}  {amount}  MAC {}\n",
        d.checkout_id.clone().unwrap_or_default(),
        d.mac
    ));
    if let Some(f) = &d.checkout {
        t.push_str(&format!(
            "  {} {} months, price {}, {}, expires {}\n",
            f.tier,
            f.months,
            euros(f.amount_cents),
            d.status.clone().unwrap_or_default(),
            d.expires_at.clone().unwrap_or_default()
        ));
    }
    if d.can_activate {
        t.push_str(
            "  can be activated: `azctl payments cash activate <code> --received <cents>`\n",
        );
    }
    for p in &d.problems {
        t.push_str(&format!("  ! {p}\n"));
    }
    t
}

#[cfg(test)]
#[path = "cash_tests.rs"]
mod tests;
