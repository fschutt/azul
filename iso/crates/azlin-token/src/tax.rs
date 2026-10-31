//! The token server's part of Azlin's own VAT (iso/docs/TAX-PLAN.md §13, §15): the country
//! evidence of a checkout, the VAT the order screen shows, and the posting of payment events into
//! the append-only journal (`tick`). Payment side only, never joined with the drive side (D37):
//! country codes, amounts, rates, days and provider references.

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Row, Rows, Stmt, Value};
use azlin_tax::booking::{self, Context, SaleInput};
use azlin_tax::evidence::{Evidence, Rule};
use azlin_tax::foreign::{self, Policy};
use azlin_tax::journal::{self, Charged, Entry, Kind, Scheme, GENESIS};
use azlin_tax::threshold::YearTotals;
use azlin_tax::{Country, Day, Month, Quarter};
use serde_json::{json, Value as Json};

use crate::{db_err, log_err, Request, Response};

/// The tax tables (`iso/schema/tax.sql`), applied after `control.sql`.
pub const TAX_SQL: &str = include_str!("../../../schema/tax.sql");

/// The currency the books and the returns are kept in: a payment in another currency is booked
/// at the euros its provider settled it for (`payment_fx`).
pub const BOOKS_CURRENCY: &str = "EUR";

/// A payment in another currency whose euros its provider has not told after this many days is
/// logged: the books cannot book it before.
pub const WAIT_DAYS: i64 = 14;

/// The settings key of the day the OSS registration took effect (`YYYY-MM-DD`, TAX-PLAN.md §2).
pub const OSS_SINCE: &str = "oss_since";

/// The settings key prefix of a country's checkout policy (`policy:CH` = `sell` | `block`).
pub const POLICY_PREFIX: &str = "policy:";
/// `tax_settings` key of the tax office's permission to declare a currency without an official
/// rate (neither the ECB nor the BMF quotes it) at the euros its provider settled, § 16 (6) S. 3
/// UStG (`s3_permission:ARS`, the value naming the office's letter); without one nothing is sold
/// in that currency.
pub const S3_PERMISSION_PREFIX: &str = "s3_permission:";

/// Whether a sale charged in `currency` has an official rate for its returns: the euro, or one of
/// the ECB's reference currencies (the BMF's monthly averages are their means). Anything else
/// needs the tax office's permission ([`S3_PERMISSION_PREFIX`]).
pub fn officially_quoted(currency: &str) -> bool {
    currency.eq_ignore_ascii_case(BOOKS_CURRENCY)
        || azul_pay_methods::currency::ECB_RATES
            .iter()
            .any(|(c, _)| c.eq_ignore_ascii_case(currency))
}
/// `registered:<CC>` = the rate per mille: a jurisdiction outside the EU we are registered in,
/// whose VAT the checkout charges inside the price (`azlin_tax::jurisdictions`).
pub const REGISTERED_PREFIX: &str = "registered:";

/// The journal's columns, in the order [`entry_args`] fills them.
pub const JOURNAL_COLUMNS: [&str; 27] = [
    "seq",
    "day",
    "kind",
    "checkout_id",
    "event_id",
    "provider",
    "method",
    "provider_ref",
    "country",
    "scheme",
    "rate_permille",
    "gross_cents",
    "net_cents",
    "vat_cents",
    "month",
    "quarter",
    "corrects_period",
    "evidence",
    "rule",
    "conflict",
    "service",
    "vat_id",
    "currency",
    "charged_cents",
    "prev_hash",
    "hash",
    "booked_day",
];

/// What `POST /v1/checkout` learns before it stores the checkout.
#[derive(Debug, Clone)]
pub struct Provisional {
    pub evidence: Evidence,
    /// The booking the sale gets if the payment confirms this evidence.
    pub entry: Entry,
}

/// The payer's declared country of residence: the app's `country`, else its `vat_country`. The
/// VAT evidence's first item, and the country whose payment methods a checkout is offered.
pub fn declared_country(body: &Json) -> Option<Country> {
    ["country", "vat_country"]
        .iter()
        .filter_map(|k| body.get(*k).and_then(Json::as_str))
        .find_map(Country::parse)
}

/// The declared country ([`declared_country`]) and the request's IP country (`CF-IPCountry`;
/// Cloudflare's `XX` and `T1` mean unknown and Tor).
pub fn checkout_evidence(req: &Request, body: &Json) -> Evidence {
    let declared = declared_country(body);
    let ip = req
        .header("cf-ipcountry")
        .map(str::trim)
        .filter(|c| !matches!(*c, "XX" | "T1" | ""))
        .and_then(Country::parse);
    Evidence {
        declared,
        ip,
        instrument: None,
    }
}

/// The fake provider's instrument country: the test IBAN's two letters (dev only).
pub fn mock_instrument(body: &Json) -> Option<Country> {
    let iban = body.get("iban").and_then(Json::as_str)?;
    let code: String = iban
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(2)
        .collect();
    Country::parse(&code)
}

/// The order screen's VAT: `POST /v1/checkout`'s `vat`.
pub fn vat_view(p: &Provisional) -> Json {
    let e = &p.entry;
    json!({
        "country": e.country.as_str(),
        "scheme": e.scheme.as_str(),
        "rate_permille": e.rate_permille,
        "gross_cents": e.gross,
        "net_cents": e.net,
        "vat_cents": e.vat,
        "rule": e.rule.as_str(),
    })
}

/// The values of a journal row, in [`JOURNAL_COLUMNS`] order.
pub fn entry_args(e: &Entry, booked_day: i64) -> Vec<Value> {
    args![
        e.seq,
        e.day.0,
        e.kind.as_str(),
        e.checkout_id.clone(),
        e.event_id,
        e.provider.clone(),
        e.method.clone(),
        e.provider_ref.clone(),
        e.country.as_str(),
        e.scheme.as_str(),
        e.rate_permille,
        e.gross,
        e.net,
        e.vat,
        e.month.to_string(),
        e.quarter.to_string(),
        e.corrects_period.map(|q| q.to_string()),
        e.evidence.encode(),
        e.rule.as_str(),
        e.conflict,
        e.service.clone(),
        e.vat_id.clone(),
        e.charged.as_ref().map(|c| c.currency.clone()),
        e.charged.as_ref().map(|c| c.gross),
        e.prev_hash.clone(),
        e.hash.clone(),
        booked_day,
    ]
}

/// A journal row as an entry; `None` when a column does not parse.
pub fn entry_of(r: Row<'_>) -> Option<Entry> {
    Some(Entry {
        seq: r.i64("seq"),
        day: Day(r.i64("day")),
        kind: Kind::parse(&r.str("kind"))?,
        checkout_id: r.str("checkout_id"),
        event_id: r.opt_i64("event_id"),
        provider: r.opt_str("provider"),
        method: r.opt_str("method"),
        provider_ref: r.opt_str("provider_ref"),
        country: Country::parse(&r.str("country"))?,
        scheme: Scheme::parse(&r.str("scheme"))?,
        rate_permille: u32::try_from(r.i64("rate_permille")).ok()?,
        gross: r.i64("gross_cents"),
        net: r.i64("net_cents"),
        vat: r.i64("vat_cents"),
        month: Month::parse(&r.str("month"))?,
        quarter: Quarter::parse(&r.str("quarter"))?,
        corrects_period: r
            .opt_str("corrects_period")
            .and_then(|q| Quarter::parse(&q)),
        evidence: Evidence::decode(&r.str("evidence"))?,
        rule: Rule::parse(&r.str("rule"))?,
        conflict: r.bool("conflict"),
        service: r.str("service"),
        vat_id: r.opt_str("vat_id"),
        charged: match (r.opt_str("currency"), r.opt_i64("charged_cents")) {
            (Some(currency), Some(gross)) => Some(Charged { currency, gross }),
            _ => None,
        },
        prev_hash: r.str("prev_hash"),
        hash: r.str("hash"),
    })
}

/// The first day of `year` and of the year after, as day numbers.
pub fn year_bounds(year: i64) -> (i64, i64) {
    (Day::from_ymd(year, 1, 1).0, Day::from_ymd(year + 1, 1, 1).0)
}

/// A country's checkout policy: blocked under sanctions whatever the setting, else the setting's
/// value (`sell` | `block`), else selling.
pub fn policy_from(setting: Option<&str>, country: Country) -> Policy {
    if azlin_tax::jurisdictions::sanctioned(country.as_str()) {
        return Policy::Block;
    }
    match setting.map(str::trim) {
        Some("sell") => Policy::Sell,
        Some("block") => Policy::Block,
        _ => foreign::default_policy(country),
    }
}

// ---- the database --------------------------------------------------------------------------

/// Creates the tax tables (`schema apply` does it too; this covers a database it has not reached).
pub async fn ensure_tables<H: HttpPost>(db: &Client<H>) -> Result<usize, HranaError> {
    db.apply_schema(TAX_SQL).await
}

/// `sql`, creating the tax tables first when the database has none yet.
async fn query<H: HttpPost>(
    db: &Client<H>,
    sql: &str,
    args: Vec<Value>,
) -> Result<Rows, HranaError> {
    match db.query(sql, args.clone()).await {
        Err(HranaError::Stmt(msg, _)) if msg.contains("no such table") => {
            ensure_tables(db).await?;
            db.query(sql, args).await
        }
        other => other,
    }
}

/// A `tax_settings` value.
pub async fn setting<H: HttpPost>(db: &Client<H>, key: &str) -> Result<Option<String>, HranaError> {
    let sql = "select value from tax_settings where key = ?";
    let rows = query(db, sql, args![key]).await?;
    Ok(rows.first().map(|r| r.str("value")))
}

/// The cross-border EU consumer sales (net) of the year before `year` and of `year`: what the
/// thresholds count ([`booking::cross_border_net`]; a German VAT sale abroad is one under the
/// threshold).
const TOTALS_SQL: &str = "select \
    coalesce(sum(case when day >= ? and day < ? then net_cents else 0 end), 0) as previous, \
    coalesce(sum(case when day >= ? and day < ? then net_cents else 0 end), 0) as current \
    from tax_journal where scheme in ('domestic', 'oss') and country != 'DE'";

async fn year_totals<H: HttpPost>(db: &Client<H>, year: i64) -> Result<YearTotals, HranaError> {
    let (previous_from, from) = year_bounds(year - 1);
    let to = year_bounds(year).1;
    let rows = query(db, TOTALS_SQL, args![previous_from, from, from, to]).await?;
    let row = rows.first();
    Ok(YearTotals {
        previous: row.map_or(0, |r| r.i64("previous")),
        current: row.map_or(0, |r| r.i64("current")),
    })
}

/// The jurisdictions outside the EU we are registered in, with their rates (`registered:<CC>`).
pub async fn registrations<H: HttpPost>(db: &Client<H>) -> Result<Vec<(Country, u32)>, HranaError> {
    let sql = "select key, value from tax_settings where key like 'registered:%'";
    let rows = query(db, sql, vec![]).await?;
    Ok(rows
        .iter()
        .filter_map(|r| {
            let key = r.str("key");
            let country = Country::parse(key.strip_prefix(REGISTERED_PREFIX)?)?;
            let rate = r.str("value").trim().parse::<u32>().ok()?;
            // a rate of 0 is how a registration ends
            (rate > 0).then_some((country, rate))
        })
        .collect())
}

/// What a booking on `day` depends on: the OSS's first day and the year's totals.
pub async fn context<H: HttpPost>(db: &Client<H>, day: Day) -> Result<Context, HranaError> {
    let oss_since = setting(db, OSS_SINCE).await?.and_then(|v| Day::parse(&v));
    let totals = year_totals(db, day.year()).await?;
    Ok(Context { oss_since, totals })
}

const INSERT_EVIDENCE: &str =
    "insert or ignore into tax_evidence(checkout_id, item, country, day) values(?, ?, ?, ?)";

const UPDATE_CHECKOUT: &str =
    "update checkouts set vat_country = ?, vat_rate_permille = ? where id = ?";

/// `POST /v1/checkout`, before the checkout is stored: the evidence of the request and the
/// booking it would get (TAX-PLAN.md §3, §5); 403 `blocked_country` for a country we don't sell
/// to (§8).
pub async fn provisional<H: HttpPost>(
    db: &Client<H>,
    req: &Request,
    body: &Json,
    tier: &str,
    months: i64,
    gross: i64,
    now: i64,
) -> Result<Provisional, Response> {
    let evidence = checkout_evidence(req, body);
    // sanctions bind whatever the booking says: a business's EU VAT ID (booked by its prefix's
    // country) or an EU item of evidence never sells to a payer who declares, or orders from, a
    // sanctioned country
    for c in [evidence.declared, evidence.ip].into_iter().flatten() {
        if azlin_tax::jurisdictions::sanctioned(c.as_str()) {
            refuse_country(db, c).await?;
        }
    }
    let day = Day::from_unix(now);
    let ctx = context(db, day).await.map_err(db_err)?;
    let business_vat_id = body.get("business_vat_id").and_then(Json::as_str);
    let input = SaleInput {
        day,
        kind: Kind::Sale,
        checkout_id: String::new(),
        event_id: None,
        provider: None,
        method: None,
        provider_ref: None,
        gross,
        tier: tier.to_string(),
        months,
        evidence,
        business_vat_id: business_vat_id.map(String::from),
        charged: None,
    };
    let registered = registrations(db).await.map_err(db_err)?;
    let entry = booking::book_sale_with(&input, &ctx, &registered);
    if matches!(entry.scheme, Scheme::NonEu | Scheme::Registered) {
        refuse_country(db, entry.country).await?;
    }
    Ok(Provisional { evidence, entry })
}

/// 403 `blocked_country` for a country Azlin does not sell to: sanctions,
/// whatever the operator set, and a country outside the EU VAT area the operator blocked. The
/// checkout reads it from the resolved evidence; the tiers and the options from the declared
/// country, so the app can say so before anything is ordered.
pub async fn refuse_country<H: HttpPost>(db: &Client<H>, country: Country) -> Result<(), Response> {
    let sanctioned = azlin_tax::jurisdictions::sanctioned(country.as_str());
    let outside = azlin_tax::country::vat_area(country) == azlin_tax::country::VatArea::Outside;
    if !sanctioned && !outside {
        return Ok(());
    }
    let set = if sanctioned {
        None
    } else {
        setting(db, &format!("{POLICY_PREFIX}{country}"))
            .await
            .map_err(db_err)?
    };
    if policy_from(set.as_deref(), country) != Policy::Block {
        return Ok(());
    }
    let why = if sanctioned {
        format!("Azlin Storage cannot be sold to {country} (EU sanctions)")
    } else {
        format!("Azlin Storage is not sold to {country} yet")
    };
    Err(Response::refused(
        azlin_contract::CheckoutRefusal::BlockedCountry,
        why,
    ))
}

/// `POST /v1/checkout`, after the checkout is stored: its evidence rows, and its provisional
/// country and rate in the checkout's `vat_country` / `vat_rate_permille`.
pub async fn record_checkout<H: HttpPost>(
    db: &Client<H>,
    checkout_id: &str,
    p: &Provisional,
    now: i64,
) -> Result<(), Response> {
    let day = Day::from_unix(now).0;
    let mut stmts = Vec::new();
    for (item, c) in [("declared", p.evidence.declared), ("ip", p.evidence.ip)] {
        if let Some(c) = c {
            let row = args![checkout_id, item, c.as_str(), day];
            stmts.push(Stmt::new(INSERT_EVIDENCE, row));
        }
    }
    let e = &p.entry;
    let update = args![e.country.as_str(), e.rate_permille, checkout_id];
    stmts.push(Stmt::new(UPDATE_CHECKOUT, update));
    db.execute_many(&stmts).await.map(|_| ()).map_err(db_err)
}

/// The provider's webhook: the instrument's country (`instrument_country`, the typed field of the
/// provider adapters, CHECKOUT-PLAN.md §3.9). A failure is logged, never the webhook's.
pub async fn on_webhook<H: HttpPost>(db: &Client<H>, checkout_id: &str, body: &Json, now: i64) {
    let country = body
        .get("instrument_country")
        .and_then(Json::as_str)
        .and_then(Country::parse);
    if let Some(c) = country {
        record_instrument(db, checkout_id, c, now).await;
    }
}

/// The fake provider's payment (dev): the test IBAN's country as the instrument.
pub async fn on_mock_payment<H: HttpPost>(
    db: &Client<H>,
    checkout_id: &str,
    body: &Json,
    now: i64,
) {
    if let Some(c) = mock_instrument(body) {
        record_instrument(db, checkout_id, c, now).await;
    }
}

async fn record_instrument<H: HttpPost>(db: &Client<H>, checkout_id: &str, c: Country, now: i64) {
    let day = Day::from_unix(now).0;
    let row = args![checkout_id, "instrument", c.as_str(), day];
    if let Err(e) = query(db, INSERT_EVIDENCE, row).await {
        // never the checkout: a log line naming it beside the payment's time ties the payer to
        // the drive (D37, ARCH27 K11-3)
        log_err(&format!(
            "tax evidence (the instrument's country) not kept: {e}"
        ));
    }
}

/// The tax-relevant payment events after event `?` the journal has not booked, with their
/// checkout's facts and, for one in another currency, that currency and the euros it became; a
/// sale whose euros are not known yet is left for a later run.
const EVENTS_SQL: &str = "select pe.id, pe.at, pe.checkout_id, pe.kind, pe.amount_cents, \
    pe.provider_ref, c.tier, c.method, c.months, c.business_vat_id, c.provider_ref as checkout_ref, \
    fx.currency as fx_currency, fx.eur_cents as fx_eur_cents \
    from payment_events pe left join checkouts c on c.id = pe.checkout_id \
    left join payment_fx fx on fx.event_id = pe.id \
    where pe.id > ? and pe.kind in ('paid', 'sepa_return', 'chargeback', 'refund') \
    and not (pe.kind = 'paid' and fx.currency is not null and fx.eur_cents is null) \
    and not exists (select 1 from tax_journal tj where tj.event_id = pe.id) \
    order by pe.id limit 500";

/// The oldest sale in another currency the journal has not booked, whether its euros are known
/// yet or not: a run starts before it. A sale whose euros arrive after a later event was booked
/// is below `max(event_id)`; only this keeps the cursor before it (and before its reversals,
/// which waited with it) until it is booked.
const WAITING_SQL: &str = "select min(fx.event_id) as n from payment_fx fx \
    join payment_events p on p.id = fx.event_id \
    where p.kind = 'paid' \
    and not exists (select 1 from tax_journal tj where tj.event_id = fx.event_id)";

/// How many of those wait since before `?`.
const STUCK_SQL: &str = "select count(*) as n from payment_fx fx \
    join payment_events p on p.id = fx.event_id \
    where p.kind = 'paid' and fx.eur_cents is null and p.at < ? \
    and not exists (select 1 from tax_journal tj where tj.event_id = fx.event_id)";

/// Whether checkout `?` has a sale the journal has not booked (it waits for its euros): its
/// reversal waits with it.
const UNBOOKED_SALE_SQL: &str = "select 1 as w from payment_events p \
    where p.checkout_id = ? and p.kind = 'paid' \
    and not exists (select 1 from tax_journal tj where tj.event_id = p.id) limit 1";

/// `insert into tax_journal(...)` with [`JOURNAL_COLUMNS`].
fn insert_sql() -> String {
    let marks = ["?"; JOURNAL_COLUMNS.len()].join(", ");
    format!(
        "insert into tax_journal({}) values({marks})",
        JOURNAL_COLUMNS.join(", ")
    )
}

/// Posts every `paid` and reversal event not yet in the journal, in event order (TAX-PLAN.md
/// §11: the books at most a tick behind); the number of entries booked. Events are posted in
/// order and the first failure stops the run, so the journal never skips one; a concurrent run
/// fails on the gapless `seq` and the next tick goes on. A sale in another currency waits for the
/// euros its provider settled it for (and its reversals with it), and is booked in a later run.
pub async fn post<H: HttpPost>(db: &Client<H>, now: i64) -> Result<usize, HranaError> {
    // the table of payments in other currencies, on a database `schema apply` has not reached
    db.execute(&crate::schema_table("payment_fx"), vec![])
        .await?;
    let max_sql = "select coalesce(max(event_id), 0) as n from tax_journal";
    let max = query(db, max_sql, vec![]).await?;
    let mut after = max.first().map_or(0, |r| r.i64("n"));
    let waiting = db.query(WAITING_SQL, vec![]).await?;
    if let Some(first) = waiting.first().and_then(|r| r.opt_i64("n")) {
        after = after.min(first.saturating_sub(1));
    }
    let stuck = db.query(STUCK_SQL, args![now - WAIT_DAYS * 86_400]).await?;
    let stuck = stuck.first().map_or(0, |r| r.i64("n"));
    if stuck > 0 {
        log_err(&format!(
            "tax journal: {stuck} payment(s) in another currency have waited more than {WAIT_DAYS} days for the euros their provider settled them for; the books book them only then"
        ));
    }
    let events = db.query(EVENTS_SQL, args![after]).await?;
    if events.is_empty() {
        return Ok(0);
    }
    let tail_sql = "select seq, hash from tax_journal order by seq desc limit 1";
    let tail = db.query(tail_sql, vec![]).await?;
    let (seq, prev) = tail
        .first()
        .map_or((0, GENESIS.to_string()), |r| (r.i64("seq"), r.str("hash")));
    let oss_since = setting(db, OSS_SINCE).await?.and_then(|v| Day::parse(&v));
    let registered = registrations(db).await?;
    let mut totals: BTreeMap<i64, YearTotals> = BTreeMap::new();
    let mut chain = (seq, prev, Day::from_unix(now).0);
    let insert = insert_sql();
    let mut posted = 0;
    for ev in events.iter() {
        let eur = ev.opt_i64("fx_eur_cents");
        let is_sale = ev.str("kind") == "paid";
        // a sale in another currency is booked at the euros it became: never before they are known
        if is_sale && ev.opt_str("fx_currency").is_some() && eur.is_none() {
            continue;
        }
        let at = (oss_since, &registered[..]);
        let Some(draft) = draft_of(db, ev, &mut totals, at, None).await? else {
            continue;
        };
        let entry = append(db, &insert, draft, &mut chain, &mut totals).await?;
        posted += 1;
        if is_sale {
            // reversals recorded before their sale (a refund's webhook ahead of the payment's)
            // waited for it, below the cursor: booked right after it, taking it back
            let id = ev.i64("id");
            let earlier = db
                .query(EARLIER_REVERSALS_SQL, args![entry.checkout_id.clone(), id])
                .await?;
            for r in earlier.iter() {
                if let Some(draft) = draft_of(db, r, &mut totals, at, Some(&entry)).await? {
                    append(db, &insert, draft, &mut chain, &mut totals).await?;
                    posted += 1;
                }
            }
        }
    }
    Ok(posted)
}

/// Reversals of checkout `?` recorded before its sale, event `?` (a refund's webhook ahead of the
/// payment's), that the journal has not booked: they waited for that sale.
const EARLIER_REVERSALS_SQL: &str = "select pe.id, pe.at, pe.checkout_id, pe.kind, pe.amount_cents, \
    pe.provider_ref, c.tier, c.method, c.months, c.business_vat_id, c.provider_ref as checkout_ref, \
    fx.currency as fx_currency, fx.eur_cents as fx_eur_cents \
    from payment_events pe left join checkouts c on c.id = pe.checkout_id \
    left join payment_fx fx on fx.event_id = pe.id \
    where pe.checkout_id = ? and pe.id < ? and pe.kind in ('sepa_return', 'chargeback', 'refund') \
    and not exists (select 1 from tax_journal tj where tj.event_id = pe.id) \
    order by pe.id";

/// Event `ev` as its journal entry, not sealed yet: `None` while it waits (a reversal whose sale
/// waits for its euros). `at`: the OSS registration's day and the registrations; `sale`: the sale
/// a reversal recorded before it takes back, booked just now.
async fn draft_of<H: HttpPost>(
    db: &Client<H>,
    ev: Row<'_>,
    totals: &mut BTreeMap<i64, YearTotals>,
    at: (Option<Day>, &[(Country, u32)]),
    sale: Option<&Entry>,
) -> Result<Option<Entry>, HranaError> {
    let (oss_since, registered) = at;
    let eur = ev.opt_i64("fx_eur_cents");
    let day = Day::from_unix(ev.i64("at"));
    let year = day.year();
    if let std::collections::btree_map::Entry::Vacant(e) = totals.entry(year) {
        e.insert(year_totals(db, year).await?);
    }
    let ctx = Context {
        oss_since,
        totals: totals[&year],
    };
    if ev.str("kind") == "paid" {
        let input = sale_input(db, ev, day).await?;
        return Ok(Some(booking::book_sale_with(&input, &ctx, registered)));
    }
    let checkout = ev.str("checkout_id");
    let reversed = reversed_sale(db, &checkout, ev.opt_str("provider_ref"), ev.i64("id"));
    let (sale, booked) = match (reversed.await?, sale) {
        (Some(found), _) => (found, true),
        (None, Some(sale)) => (sale.clone(), true),
        (None, None) => {
            // its sale waits for its euros: the reversal waits with it
            if !db
                .query(UNBOOKED_SALE_SQL, args![checkout.clone()])
                .await?
                .is_empty()
            {
                return Ok(None);
            }
            // a sale from before the journal existed: reversed as it would have been booked
            let input = sale_input(db, ev, day).await?;
            (booking::book_sale_with(&input, &ctx, registered), false)
        }
    };
    // never more back than the sale, whatever reversed it before (a refund, then a
    // chargeback; an event recorded twice)
    let before = reversed_before(db, &sale, booked).await?;
    let (amount, event) = (ev.i64("amount_cents"), Some(ev.i64("id")));
    let named = ev.opt_str("provider_ref");
    Ok(Some(booking::book_reversal_after(
        &sale, before, day, amount, eur, event, named,
    )))
}

/// Seals `draft` after the chain's `(seq, hash)` and appends it (`chain`'s third part: the day it
/// is booked); its year's cross-border totals count it.
async fn append<H: HttpPost>(
    db: &Client<H>,
    insert: &str,
    draft: Entry,
    chain: &mut (i64, String, i64),
    totals: &mut BTreeMap<i64, YearTotals>,
) -> Result<Entry, HranaError> {
    let year = draft.day.year();
    let entry = journal::seal(draft, chain.0 + 1, &chain.1);
    db.execute(insert, entry_args(&entry, chain.2)).await?;
    let added = booking::cross_border_net(&entry);
    if let Some(t) = totals.get_mut(&year) {
        t.current += added;
    }
    if let Some(t) = totals.get_mut(&(year + 1)) {
        t.previous += added;
    }
    chain.0 = entry.seq;
    chain.1 = entry.hash.clone();
    Ok(entry)
}

/// [`post`] for `tick`: errors are logged.
pub async fn post_logged<H: HttpPost>(db: &Client<H>, now: i64) {
    if let Err(e) = post(db, now).await {
        log_err(&format!("tax journal: {e}"));
    }
}

/// A paid event as a sale: its checkout's facts and evidence.
async fn sale_input<H: HttpPost>(
    db: &Client<H>,
    ev: Row<'_>,
    day: Day,
) -> Result<SaleInput, HranaError> {
    let checkout_id = ev.str("checkout_id");
    let sql = "select item, country from tax_evidence where checkout_id = ?";
    let rows = query(db, sql, args![checkout_id.clone()]).await?;
    let mut evidence = Evidence::default();
    for r in rows.iter() {
        let country = Country::parse(&r.str("country"));
        match r.str("item").as_str() {
            "declared" => evidence.declared = country,
            "ip" => evidence.ip = country,
            "instrument" => evidence.instrument = country,
            _ => {}
        }
    }
    // a payment in another currency: its euros are what its provider settled it for
    let charged = ev.opt_str("fx_currency").map(|currency| Charged {
        currency,
        gross: ev.i64("amount_cents"),
    });
    let gross = match &charged {
        Some(_) => ev.opt_i64("fx_eur_cents").unwrap_or(0),
        None => ev.i64("amount_cents"),
    };
    Ok(SaleInput {
        day,
        kind: Kind::Sale,
        checkout_id,
        event_id: Some(ev.i64("id")),
        provider: None,
        method: ev.opt_str("method"),
        provider_ref: ev
            .opt_str("provider_ref")
            .or_else(|| ev.opt_str("checkout_ref")),
        gross,
        tier: ev.opt_str("tier").unwrap_or_default(),
        months: ev.i64("months"),
        evidence,
        business_vat_id: ev.opt_str("business_vat_id"),
        charged,
    })
}

/// The sale entry a reversal (event `event_id`, naming `provider_ref`) takes back: the checkout's
/// sale whose provider reference it names (a renewal's period, the payment a SEPA return names),
/// else the newest sale booked from an event before it. A monthly plan books every month as a
/// sale under one checkout: a September return that arrives after October's sale mirrors
/// September's (its quarter, rate and country), never the newest.
async fn reversed_sale<H: HttpPost>(
    db: &Client<H>,
    checkout_id: &str,
    provider_ref: Option<String>,
    event_id: i64,
) -> Result<Option<Entry>, HranaError> {
    if let Some(named) = provider_ref {
        let sql = "select * from tax_journal where checkout_id = ? and kind != 'reversal' \
                   and provider_ref = ? order by seq desc limit 1";
        let rows = db.query(sql, args![checkout_id, named]).await?;
        if let Some(sale) = rows.first().and_then(entry_of) {
            return Ok(Some(sale));
        }
    }
    let sql = "select * from tax_journal where checkout_id = ? and kind != 'reversal' \
               and (event_id is null or event_id < ?) order by event_id desc, seq desc limit 1";
    let rows = db.query(sql, args![checkout_id, event_id]).await?;
    Ok(rows.first().and_then(entry_of))
}

/// A checkout's sales and reversals in the journal: euros, and cents of its charged currency.
const REVERSED_SQL: &str = "select \
    coalesce(sum(case when kind != 'reversal' then gross_cents else 0 end), 0) as sold, \
    coalesce(sum(case when kind = 'reversal' then -gross_cents else 0 end), 0) as reversed, \
    coalesce(sum(case when kind != 'reversal' then coalesce(charged_cents, 0) else 0 end), 0) \
    as sold_charged, \
    coalesce(sum(case when kind = 'reversal' then -coalesce(charged_cents, 0) else 0 end), 0) \
    as reversed_charged \
    from tax_journal where checkout_id = ?";

/// What the checkout's reversals in the journal took back of `sale` already: what they reversed
/// beyond the checkout's other sales (of a checkout with one sale, all of it). `booked`: `sale` is
/// in the journal; else it is a sale from before the journal, and every sale there is another.
async fn reversed_before<H: HttpPost>(
    db: &Client<H>,
    sale: &Entry,
    booked: bool,
) -> Result<booking::Reversed, HranaError> {
    let rows = db
        .query(REVERSED_SQL, args![sale.checkout_id.clone()])
        .await?;
    let row = rows.first();
    let sum = |column: &str| row.map_or(0, |r| r.i64(column));
    let others = |sold: i64, own: i64| if booked { (sold - own).max(0) } else { sold };
    let sold = others(sum("sold"), sale.gross.abs());
    let own_charged = sale.charged.as_ref().map_or(0, |c| c.gross.abs());
    let sold_charged = others(sum("sold_charged"), own_charged);
    Ok(booking::Reversed {
        euros: (sum("reversed") - sold).max(0),
        charged: (sum("reversed_charged") - sold_charged).max(0),
    })
}

/// The newest sale entry of a checkout.
async fn last_sale<H: HttpPost>(
    db: &Client<H>,
    checkout_id: &str,
) -> Result<Option<Entry>, HranaError> {
    let sql = "select * from tax_journal where checkout_id = ? and kind != 'reversal' \
               order by seq desc limit 1";
    let rows = query(db, sql, args![checkout_id]).await?;
    Ok(rows.first().and_then(entry_of))
}

/// The receipt's fields of an approved checkout (TAX-PLAN.md §7), once its sale is booked: the
/// small-amount invoice's content without a VAT amount, or a payment receipt above EUR 250. It
/// names what the payer was charged: a sale in another currency in that currency, with the euros
/// the books hold for it (`eur`: the booking's euro cents, where they came from - the provider
/// that settled it - and the day they did). A euro sale has no `eur`. A database error is an
/// error, never "no receipt".
pub async fn receipt<H: HttpPost>(
    db: &Client<H>,
    checkout_id: &str,
) -> Result<Option<Json>, HranaError> {
    let Some(e) = last_sale(db, checkout_id).await? else {
        return Ok(None);
    };
    let (gross, currency) = match &e.charged {
        Some(c) => (c.gross, c.currency.clone()),
        None => (e.gross, BOOKS_CURRENCY.to_string()),
    };
    // a sale in another currency: the euros of its booking, the same the books and returns read
    let eur = match (&e.charged, e.event_id) {
        (Some(_), event) => {
            let settled = match event {
                Some(id) => {
                    let sql = "select settled_day from payment_fx where event_id = ?";
                    let rows = query(db, sql, args![id]).await?;
                    rows.first().and_then(|r| r.opt_i64("settled_day"))
                }
                None => None,
            };
            let rate_day = settled.map_or_else(
                || e.day.to_string(),
                |d| azlin_proto::time::rfc3339(d).chars().take(10).collect(),
            );
            Some(json!({
                "cents": e.gross,
                "rate_source": e.provider.clone().unwrap_or_else(|| "provider".to_string()),
                "rate_day": rate_day,
            }))
        }
        (None, _) => None,
    };
    let mut out = json!({
        "issue_day": e.day.to_string(),
        "service": e.service,
        "gross_cents": gross,
        "currency": currency,
        "rate_permille": e.rate_permille,
        "country": e.country.as_str(),
        "scheme": e.scheme.as_str(),
        "checkout_id": e.checkout_id,
        // the small-amount threshold (§ 33 UStDV) is in euros
        "kind": if e.gross <= 25_000 { "small_amount_invoice" } else { "payment_receipt" },
    });
    if let Some(eur) = eur {
        out["eur"] = eur;
    }
    Ok(Some(out))
}

#[cfg(test)]
#[path = "tests/tax_tests.rs"]
mod tests;
