//! The token server's part of Azlin's own VAT (iso/docs/PRICES.md §31, §30): the country
//! evidence of a checkout, the VAT the order screen shows, and the posting of payment events into
//! the append-only journal (`tick`). Payment side only, never joined with the drive side (D37):
//! country codes, amounts, rates, days and provider references.

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Row, Stmt, Value};
use azlin_tax::booking::{self, Context, SaleInput};
use azlin_tax::evidence::{Evidence, Rule};
use azlin_tax::foreign::{self, Policy};
use azlin_tax::journal::{self, Charged, Entry, Kind, Scheme, GENESIS};
use azlin_tax::threshold::YearTotals;
use azlin_tax::{Country, Day, Month, Quarter};
use serde_json::{json, Value as Json};

use crate::providers::Providers;
use crate::{db_err, log_err, Request, Response};

/// The tax tables (`iso/schema/tax.sql`), applied after `control.sql`.
pub const TAX_SQL: &str = include_str!("../../../schema/tax.sql");

/// The currency the books and the returns are kept in: a payment in another currency is booked
/// at the euros its provider settled it for (`payment_fx`).
pub const BOOKS_CURRENCY: &str = "EUR";

/// A payment in another currency whose euros its provider has not told after this many days is
/// logged: the books cannot book it before.
pub const WAIT_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(14);

/// The settings key of the day the OSS registration took effect (`YYYY-MM-DD`, PRICES.md §18).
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

/// A `tax_settings` value. A database without the table (or a column of it) is an error and no
/// "no such setting": the tables are `azctl schema apply`'s, and a checkout or a booking that read
/// "no setting" - no OSS date, no registration, no country policy - from a database that is not
/// whole would book and sell on the defaults. The one raw arm of this crate (a query that made the
/// tables when it found none: DDL in the payment's way, an error sorted by its text) is gone: the
/// read fails, the route answers 503 (`db_err`) and the tick pages the schema that is behind
/// (`Service::schema_problems`; X-AR3-N6).
pub async fn setting<H: HttpPost>(db: &Client<H>, key: &str) -> Result<Option<String>, HranaError> {
    let sql = "select value from tax_settings where key = ?";
    let rows = db.query(sql, args![key]).await?;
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
    let rows = db
        .query(TOTALS_SQL, args![previous_from, from, from, to])
        .await?;
    let row = rows.first();
    Ok(YearTotals {
        previous: row.map_or(0, |r| r.i64("previous")),
        current: row.map_or(0, |r| r.i64("current")),
    })
}

/// The jurisdictions outside the EU we are registered in, with their rates (`registered:<CC>`).
pub async fn registrations<H: HttpPost>(db: &Client<H>) -> Result<Vec<(Country, u32)>, HranaError> {
    let sql = "select key, value from tax_settings where key like 'registered:%'";
    let rows = db.query(sql, vec![]).await?;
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
/// booking it would get (PRICES.md §19, §20); 403 `blocked_country` for a country we don't sell
/// to (§8). `business_vat_id` is the checkout's VAT ID as the caller validated and normalized it
/// ([`booking::normalize_vat_id`], REVIEW28 T2-3): the one reader of that field.
pub async fn provisional<H: HttpPost>(
    db: &Client<H>,
    req: &Request,
    body: &Json,
    business_vat_id: Option<&str>,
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
        // VIES is not asked yet: a business ID is booked by reverse charge only once it is
        vat_id_confirmed: None,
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
/// provider adapters, PRICES.md §9.2). A failure is logged, never the webhook's.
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
    if let Err(e) = db.query(INSERT_EVIDENCE, row).await {
        // never the checkout: a log line naming it beside the payment's time ties the payer to
        // the drive (D37, ARCH27 K11-3)
        log_err(&format!(
            "tax evidence (the instrument's country) not kept: {e}"
        ));
    }
}

/// The most payment events one run books. A booking is about three subrequests (the Paid plan
/// allows 10,000 per invocation) and the run shares its invocation with the upkeep and the
/// renewals; the CPU budget of a cold batch (30 s on Paid) is what the cap protects (REVIEW28
/// T2-16). The rest is booked by the next tick. `EVENTS_SQL` carries the same number.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const EVENTS_PER_TICK: usize = 100;

/// The tax-relevant payment events after event `?` the journal has not booked, with their
/// checkout's facts and, for one in another currency, that currency and the euros it became; a
/// sale whose euros are not known yet is left for a later run.
pub(crate) const EVENTS_SQL: &str = "select pe.id, pe.at, pe.checkout_id, pe.kind, pe.amount_cents, \
    pe.provider_ref, c.tier, c.method, c.provider_method, c.months, c.business_vat_id, c.provider_ref as checkout_ref, \
    c.provider as checkout_provider, fx.currency as fx_currency, fx.eur_cents as fx_eur_cents \
    from payment_events pe left join checkouts c on c.id = pe.checkout_id \
    left join payment_fx fx on fx.event_id = pe.id \
    where pe.id > ? and pe.kind in ('paid', 'sepa_return', 'chargeback', 'refund') \
    and not (pe.kind = 'paid' and fx.currency is not null and fx.eur_cents is null) \
    and not exists (select 1 from tax_journal tj where tj.event_id = pe.id) \
    order by pe.id limit 100";

/// The oldest sale in another currency the journal has not booked, whether its euros are known
/// yet or not: a run starts before it. A sale whose euros arrive after a later event was booked
/// is below `max(event_id)`; only this keeps the cursor before it (and before its reversals,
/// which waited with it) until it is booked.
const WAITING_SQL: &str = "select min(fx.event_id) as n from payment_fx fx \
    join payment_events p on p.id = fx.event_id \
    where p.kind = 'paid' \
    and not exists (select 1 from tax_journal tj where tj.event_id = fx.event_id)";

/// The oldest reversal the journal has not booked whose checkout has a sale among the journal's
/// last entries (after seq `?`): the run that booked the sale failed before booking the reversal
/// recorded ahead of it ([`EARLIER_REVERSALS_SQL`]), and it sits below the cursor (REVIEW28 T2-4).
const STRANDED_SQL: &str = "select min(pe.id) as n from tax_journal tj \
    join payment_events pe on pe.checkout_id = tj.checkout_id \
    where tj.seq > ? and tj.kind != 'reversal' \
    and pe.kind in ('sepa_return', 'chargeback', 'refund') \
    and not exists (select 1 from tax_journal x where x.event_id = pe.id)";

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

/// How many payments in another currency have waited more than [`WAIT_DAYS`] for their euros.
async fn stuck_sales<H: HttpPost>(
    db: &Client<H>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Result<i64, HranaError> {
    let rows = db
        .query(STUCK_SQL, args![now.get() - WAIT_DAYS.secs().to_i64()])
        .await?;
    let Some(row) = rows.first() else {
        return Err(HranaError::Protocol(
            "the count of waiting sales answered no row".into(),
        ));
    };
    Ok(row.i64("n"))
}

/// `insert into tax_journal(...)` with [`JOURNAL_COLUMNS`].
fn insert_sql() -> String {
    let marks = ["?"; JOURNAL_COLUMNS.len()].join(", ");
    format!(
        "insert into tax_journal({}) values({marks})",
        JOURNAL_COLUMNS.join(", ")
    )
}

/// Posts every `paid` and reversal event not yet in the journal, in event order (PRICES.md
/// §11: the books at most a tick behind); the number of entries booked. Events are posted in
/// order and the first failure stops the run, so the journal never skips one; a concurrent run
/// fails on the gapless `seq` and the next tick goes on. A sale in another currency waits for the
/// euros its provider settled it for (and its reversals with it), and is booked in a later run.
pub async fn post<H: HttpPost>(db: &Client<H>, now: i64) -> Result<usize, HranaError> {
    run(db, azlin_proto::units::UnixSecs::new(now), None).await
}

/// [`post`] on the Worker's clock. `hold`: the run is an approval's ([`post_booked`]) and ENDS before the
/// first sale that still waits for the country of its payment instrument ([`waits_for_instrument`], which
/// asks the adapters of these providers); none: it posts everything, as the tick and `azctl finance post` do.
async fn run<H: HttpPost>(
    db: &Client<H>,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    hold: Option<&Providers>,
) -> Result<usize, HranaError> {
    // the table of payments in other currencies, on a database `schema apply` has not reached
    db.execute(&crate::schema_table("payment_fx"), vec![])
        .await?;
    let max_sql = "select coalesce(max(event_id), 0) as n from tax_journal";
    let max = db.query(max_sql, vec![]).await?;
    let mut after = max.first().map_or(0, |r| r.i64("n"));
    let waiting = db.query(WAITING_SQL, vec![]).await?;
    if let Some(first) = waiting.first().and_then(|r| r.opt_i64("n")) {
        after = after.min(first.saturating_sub(1));
    }
    // a reversal recorded ahead of its sale whose booking failed after the sale went in lies below
    // the cursor: the run goes back to it (REVIEW28 T2-4). The journal's tail is read here for it.
    let tail_sql = "select seq, hash from tax_journal order by seq desc limit 1";
    let tail = db.query(tail_sql, vec![]).await?;
    let (seq, prev) = tail
        .first()
        .map_or((0, GENESIS.to_string()), |r| (r.i64("seq"), r.str("hash")));
    let stranded = db
        .query(STRANDED_SQL, args![(seq - STRANDED_WINDOW).max(0)])
        .await?;
    if let Some(first) = stranded.first().and_then(|r| r.opt_i64("n")) {
        after = after.min(first.saturating_sub(1));
    }
    let stuck = stuck_sales(db, now).await?;
    if stuck > 0 {
        log_err(&format!(
            "tax journal: {stuck} payment(s) in another currency have waited more than {WAIT_DAYS} days for the euros their provider settled them for; the books book them only then", WAIT_DAYS = WAIT_DAYS.get()
        ));
    }
    let events = db.query(EVENTS_SQL, args![after]).await?;
    if events.is_empty() {
        return Ok(0);
    }
    let oss_since = setting(db, OSS_SINCE).await?.and_then(|v| Day::parse(&v));
    let registered = registrations(db).await?;
    let mut totals: BTreeMap<i64, YearTotals> = BTreeMap::new();
    let mut chain = (seq, prev, Day::from_unix(now.get()).0);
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
        let draft = match draft_of(db, ev, &mut totals, at, hold).await? {
            Draft::Entry(draft) => draft,
            Draft::Waits => continue,
            // the run ends here, and not one event past it is posted ([`Draft::Held`])
            Draft::Held => break,
        };
        let entry = append(db, &insert, draft, &mut chain, &mut totals).await?;
        posted += 1;
        if is_sale {
            // reversals recorded before their sale (a refund's webhook ahead of the payment's)
            // waited for it, below the cursor: booked right after it, taking it back (the
            // checkout's ledger holds it now)
            let id = ev.i64("id");
            let earlier = db
                .query(EARLIER_REVERSALS_SQL, args![entry.checkout_id.clone(), id])
                .await?;
            for r in earlier.iter() {
                if let Draft::Entry(draft) = draft_of(db, r, &mut totals, at, None).await? {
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
    pe.provider_ref, c.tier, c.method, c.provider_method, c.months, c.business_vat_id, c.provider_ref as checkout_ref, \
    c.provider as checkout_provider, fx.currency as fx_currency, fx.eur_cents as fx_eur_cents \
    from payment_events pe left join checkouts c on c.id = pe.checkout_id \
    left join payment_fx fx on fx.event_id = pe.id \
    where pe.checkout_id = ? and pe.id < ? and pe.kind in ('sepa_return', 'chargeback', 'refund') \
    and not exists (select 1 from tax_journal tj where tj.event_id = pe.id) \
    order by pe.id";

/// What [`draft_of`] made of one event.
enum Draft {
    /// Its entry, not sealed yet.
    Entry(Entry),
    /// It waits for euros a later run brings (a sale in another currency, and its reversals with it): the
    /// run goes on past it, and the next one starts below it ([`WAITING_SQL`]).
    Waits,
    /// A sale whose instrument's country can still arrive ([`waits_for_instrument`]), in an approval's run
    /// ([`post_booked`]): the run ENDS before it. The journal is in event order and the next run starts after
    /// the highest event booked, so an event posted past a sale left behind would never be booked; the
    /// tick posts the sale, and what came after it, later.
    Held,
}

/// Event `ev` as its journal entry, not sealed yet: [`Draft::Waits`] while it waits (a reversal whose sale
/// waits for its euros), [`Draft::Held`] for a sale a run with a `hold` must not post yet. `at`: the OSS
/// registration's day and the registrations. A reversal takes back the sale its checkout's [`Ledger`]
/// picks, at most what earlier reversals left of that sale.
async fn draft_of<H: HttpPost>(
    db: &Client<H>,
    ev: Row<'_>,
    totals: &mut BTreeMap<i64, YearTotals>,
    at: (Option<Day>, &[(Country, u32)]),
    hold: Option<&Providers>,
) -> Result<Draft, HranaError> {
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
        if hold.is_some_and(|providers| waits_for_instrument(&ev, &input.evidence, providers)) {
            return Ok(Draft::Held);
        }
        return Ok(Draft::Entry(booking::book_sale_with(
            &input, &ctx, registered,
        )));
    }
    let checkout = ev.str("checkout_id");
    let named = ev.opt_str("provider_ref");
    let (amount, event) = (ev.i64("amount_cents"), Some(ev.i64("id")));
    let ledger = Ledger::read(db, &checkout).await?;
    // the checkout's sales recorded before it that wait for their euros: the reversal's own month
    // may be one of them, and then it waits for it (TESTREVIEW27 report 5, tax.rs:794)
    let waiting: Vec<(i64, Option<String>)> = db
        .query(WAITING_SALES_SQL, args![checkout.clone(), ev.i64("id")])
        .await?
        .iter()
        .map(|r| (r.i64("id"), r.opt_str("provider_ref")))
        .collect();
    if ledger.waits_for(named.as_deref(), event, &waiting) {
        return Ok(Draft::Waits);
    }
    let picked = match ledger.pick_sure(named.as_deref(), event) {
        Some(i) => Some(i),
        None => {
            // no sale before it with anything left: its sale may wait for its euros, and the
            // reversal waits with it
            if !db
                .query(UNBOOKED_SALE_SQL, args![checkout.clone()])
                .await?
                .is_empty()
            {
                return Ok(Draft::Waits);
            }
            ledger.pick_rest(event)
        }
    };
    // never more back than the sale, whatever reversed it before (a refund, then a chargeback of
    // the same payment; an event recorded twice) - per sale, so a monthly plan's month reversed
    // twice is taken back once and its other months stay sold
    let (sale, before) = match picked {
        Some(i) => (ledger.sales[i].sale.clone(), ledger.sales[i].back),
        None => {
            // a sale from before the journal existed: reversed as it would have been booked
            let input = sale_input(db, ev, day).await?;
            let sale = booking::book_sale_with(&input, &ctx, registered);
            (sale, ledger.unbooked)
        }
    };
    Ok(Draft::Entry(booking::book_reversal_after(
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

/// How many of the journal's last entries a stranded reversal's sale is looked for among.
const STRANDED_WINDOW: i64 = 1000;

/// The payment events older than two days that the journal still does not hold and is not waiting
/// to hold for the euros of a sale in another currency (its reversals with it): the books are
/// behind, whatever the reason (REVIEW28 T2-4). The tick reports a count above 0 to the watcher.
/// Among the newest 2000 events only: a range of the primary key, so the question
/// the tick asks every five minutes reads a bounded number of rows however long the history is
/// (Turso bills the rows a query reads).
const UNBOOKED_OLD_SQL: &str = "select count(*) as n from payment_events pe \
    left join payment_fx fx on fx.event_id = pe.id \
    where pe.id > (select coalesce(max(id), 0) - 2000 from payment_events) \
    and pe.kind in ('paid', 'sepa_return', 'chargeback', 'refund') and pe.at < ? \
    and not (pe.kind = 'paid' and fx.currency is not null and fx.eur_cents is null) \
    and not (pe.kind != 'paid' and exists (select 1 from payment_events p2 \
        join payment_fx f2 on f2.event_id = p2.id \
        where p2.checkout_id = pe.checkout_id and p2.kind = 'paid' and f2.eur_cents is null \
        and not exists (select 1 from tax_journal t2 where t2.event_id = p2.id))) \
    and not exists (select 1 from tax_journal tj where tj.event_id = pe.id)";

/// How many payment events are older than two days and not in the journal ([`UNBOOKED_OLD_SQL`]).
async fn unbooked_old<H: HttpPost>(db: &Client<H>, now: i64) -> Result<i64, HranaError> {
    let before = now - 2 * 86_400;
    let rows = db.query(UNBOOKED_OLD_SQL, args![before]).await?;
    Ok(rows.first().map_or(0, |r| r.i64("n")))
}

/// [`post`] right after an approval booked its sale (MONEY2-3): the sale reaches the journal in the
/// approval's own request, so the receipt a poll answers ([`receipt`] reads the journal) is there
/// when the app's first poll sees `approved` - it polls every three seconds, claims the drive and
/// records its paid record from that one answer, while the tick that used to post the sale runs
/// every five minutes. It is the tick's own posting (one derivation: the same events, the same
/// order, the same chain); the tick finds nothing left to book, and an event is booked once
/// whoever posts it (`tax_journal_event` is unique, the `seq` gapless: two runs at once make the
/// loser fail on the key). A failure is logged and never the approval's: the tick posts it later,
/// and the approval stands.
///
/// It posts nothing at or past a sale whose country can still move ([`waits_for_instrument`], asked of the
/// adapters in `providers`): the entry is fixed by the evidence at its posting, and the guard that held for the
/// approval's own sale alone (MONEY3-3) let every other approval's run book such a sale too, on the
/// fallback country of the evidence it had (MONEY5-2). The run ENDS there and does not skip: the next
/// run starts after the highest event booked, so an event posted past a sale left behind would never
/// be booked. What it leaves, the tick posts ([`tick`]: every unbooked event, as before).
pub async fn post_booked<H: HttpPost>(
    db: &Client<H>,
    providers: &Providers,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) {
    if let Err(e) = run(db, now, Some(providers)).await {
        log_err(&format!(
            "tax journal: the sale of an approval was not posted at once (the tick posts it): {e}"
        ));
    }
}

/// Whether sale `ev` still waits for the country of its payment instrument (MONEY3-3, MONEY5-2). The
/// journal is append-only: an entry's country is fixed by the evidence at its posting. A card's or a
/// debit's evidence has a third item, the instrument's country, which the events that approve
/// (`checkout.session.completed`, `payment_intent.succeeded`) do not carry and `charge.succeeded` brings a
/// moment later, in no guaranteed order; posted before it, a buyer whose declared country and ip disagree
/// and whose card agrees with one of them was booked on the fallback ("needs review") - another country,
/// VAT rate and receipt than all the evidence gives. So a sale does not wait where there is nothing to wait
/// for: an instrument already on record (`evidence`), cash by post (no instrument), and every method whose
/// ADAPTER cannot send a country ([`crate::providers::ProviderAdapter::reports_instrument_country`]): it
/// waited on the method's family before, so a Stripe iDEAL or Klarna sale and every GoCardless, KOMOJU, EBANX
/// and dLocal sale held every other approval's posting back by a tick for a country that could never come
/// (X-DELTA-MONEY6-8). A checkout of a provider this server has no adapter for, or of no method, cannot
/// have an event that brings one: it does not wait. The one derivation of the approval's guard.
///
/// What stays open (X-MONEY5B-1): the TICK posts every unbooked event, so a card sale approved in the seconds before
/// its `charge.succeeded` is still booked on the fallback country when a tick runs inside that window. A grace
/// measured on the approving event's receipt would close it, but the payment side keeps no stamp finer than a day for
/// an approval (`payment_events.at`, `checkouts.approved_at` and `webhook_events.day` are days, D37) and control.sql is
/// pinned at its version: the follow-up for the next schema batch is a seconds-resolution receipt stamp on the
/// approving `payment_events` row (to be weighed against D37), or the approval reading the PaymentIntent's charge
/// itself so the country is on record before the posting.
fn waits_for_instrument(ev: &Row<'_>, evidence: &Evidence, providers: &Providers) -> bool {
    if evidence.instrument.is_some() || ev.opt_str("method").as_deref() == Some(crate::cash::METHOD)
    {
        return false;
    }
    let (Some(provider), Some(method)) = (
        ev.opt_str("checkout_provider"),
        ev.opt_str("provider_method"),
    ) else {
        return false;
    };
    providers
        .get(&provider)
        .is_some_and(|p| p.adapter.reports_instrument_country(&method))
}

/// The tick's part of the books: [`post`], and the check that nothing was left behind. What is
/// wrong, in words for the watcher (no checkout, no SQL: D37), is returned; the detail is logged.
/// A run that keeps failing stops the books, and the Worker keeps no log: before this the failure
/// was only logged and nobody heard of it (REVIEW28 T2-4).
pub async fn tick<H: HttpPost>(db: &Client<H>, now: i64) -> Vec<String> {
    let mut problems = Vec::new();
    if let Err(e) = post(db, now).await {
        log_err(&format!("tax journal: {e}"));
        // an approval posts its own sale ([`post_booked`]): a run that met its row or its `seq`
        // is not a stopped journal - the other run booked it, and this tick's next look finds
        // nothing behind
        if e.kind() != Some(azlin_proto::hrana::StmtKind::Unique) {
            problems.push("the tax journal could not post".to_string());
        }
    }
    match unbooked_old(db, now).await {
        Ok(0) => {}
        Ok(n) => problems.push(format!(
            "{n} payment event(s) are older than two days and not in the tax journal"
        )),
        Err(e) => log_err(&format!("tax journal: unbooked events not counted: {e}")),
    }
    // a sale in another currency whose euros never came is booked by nobody and `unbooked_old`
    // excludes it by design: it reaches the watcher here, not only the log (MONEY2-5)
    match stuck_sales(db, azlin_proto::units::UnixSecs::new(now)).await {
        Ok(0) => {}
        Ok(n) => problems.push(format!(
            "{n} payment(s) in another currency have waited more than {} days for the euros their provider settled them for: the books book them only then (`azctl payments unsettled`)",
            WAIT_DAYS.get()
        )),
        Err(e) => log_err(&format!("tax journal: waiting sales not counted: {e}")),
    }
    problems
}

/// A paid event as a sale: its checkout's facts and evidence.
async fn sale_input<H: HttpPost>(
    db: &Client<H>,
    ev: Row<'_>,
    day: Day,
) -> Result<SaleInput, HranaError> {
    let checkout_id = ev.str("checkout_id");
    let sql = "select item, country from tax_evidence where checkout_id = ?";
    let rows = db.query(sql, args![checkout_id.clone()]).await?;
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
        // the provider that took the money: the books' clearing account (DATEV) and the receipt's
        // source of the euros of a sale in another currency
        provider: ev.opt_str("checkout_provider"),
        method: ev.opt_str("method"),
        provider_ref: ev
            .opt_str("provider_ref")
            .or_else(|| ev.opt_str("checkout_ref")),
        gross,
        tier: ev.opt_str("tier").unwrap_or_default(),
        months: ev.i64("months"),
        evidence,
        business_vat_id: ev.opt_str("business_vat_id"),
        vat_id_confirmed: None,
        charged,
    })
}

/// Checkout `?`'s sales from an event before `?` that the journal has not booked: each waits for
/// the euros its provider settled it for.
const WAITING_SALES_SQL: &str = "select p.id, p.provider_ref from payment_events p \
    where p.checkout_id = ? and p.id < ? and p.kind = 'paid' \
    and not exists (select 1 from tax_journal tj where tj.event_id = p.id) order by p.id";

/// A checkout's journal in order, each entry with the provider reference its event named
/// (`payment_events.provider_ref`; a reversal's entry keeps the sale's when it named none): what
/// [`Ledger::read`] replays.
const CHECKOUT_JOURNAL_SQL: &str = "select tj.*, pe.provider_ref as named_ref from tax_journal tj \
    left join payment_events pe on pe.id = tj.event_id where tj.checkout_id = ? order by tj.seq";

/// A sale of a checkout's journal and what the reversals booked after it took back of it.
#[derive(Debug, Clone)]
struct Taken {
    sale: Entry,
    back: booking::Reversed,
}

impl Taken {
    /// Whether its reversals left something of it, in euros or in its charged currency.
    fn has_left(&self) -> bool {
        let charged = self.sale.charged.as_ref().map_or(0, |c| c.gross.abs());
        self.sale.gross.abs() > self.back.euros || charged > self.back.charged
    }
}

/// A checkout's sales in the journal, each with what its reversals took back, replayed in the
/// journal's order with the rule a reversal is booked by ([`Ledger::pick`]): the same reversal
/// always lands on the same sale, so each sale's reversals together take back at most the sale.
/// Before (TESTREVIEW27 tax_tests.rs:946) the cap was the checkout's reversals beyond its other
/// sales: a monthly plan's September reversed twice booked its 5.99 back twice while October,
/// still sold, absorbed the difference.
#[derive(Debug, Clone, Default)]
struct Ledger {
    sales: Vec<Taken>,
    /// What reversals of no sale in the journal took back (a sale from before the journal).
    unbooked: booking::Reversed,
}

impl Ledger {
    /// The ledger of `checkout` as the journal holds it. A journal row that does not read is an
    /// error: a cap from part of the journal could take back more than was sold.
    async fn read<H: HttpPost>(db: &Client<H>, checkout: &str) -> Result<Ledger, HranaError> {
        let rows = db.query(CHECKOUT_JOURNAL_SQL, args![checkout]).await?;
        let mut ledger = Ledger::default();
        for r in rows.iter() {
            let Some(e) = entry_of(r) else {
                let seq = r.i64("seq");
                return Err(HranaError::Protocol(format!(
                    "tax journal entry {seq} does not read: no reversal is booked against its checkout"
                )));
            };
            ledger.add(e, r.opt_str("named_ref").as_deref());
        }
        Ok(ledger)
    }

    /// Entry `e` (its event having named `named`) after the entries added before it.
    fn add(&mut self, e: Entry, named: Option<&str>) {
        if e.kind != Kind::Reversal {
            self.sales.push(Taken {
                sale: e,
                back: booking::Reversed::default(),
            });
            return;
        }
        let euros = e.gross.abs();
        let charged = e.charged.as_ref().map_or(0, |c| c.gross.abs());
        let back = match self.pick(named, e.event_id) {
            Some(i) => &mut self.sales[i].back,
            None => &mut self.unbooked,
        };
        back.euros += euros;
        back.charged += charged;
    }

    /// Whether a reversal of event `event`, naming `named`, waits for one of the checkout's sales
    /// still `waiting` for their euros (`(event, provider reference)`, each before it): the sale
    /// it names, when no booked sale has that name; else, by the rule it is booked by (the newest
    /// sale before it with something left), a waiting sale newer than the booked one that rule
    /// picks - the reversal's own month may be that one. Before, the booked earlier month was
    /// taken back at its euros in its quarter, and the waiting month stayed sold.
    fn waits_for(
        &self,
        named: Option<&str>,
        event: Option<i64>,
        waiting: &[(i64, Option<String>)],
    ) -> bool {
        if let Some(n) = named {
            if self
                .sales
                .iter()
                .any(|t| t.sale.provider_ref.as_deref() == Some(n))
            {
                return false;
            }
            if waiting.iter().any(|(_, r)| r.as_deref() == Some(n)) {
                return true;
            }
        }
        let Some(newest_waiting) = waiting.iter().map(|(id, _)| *id).max() else {
            return false;
        };
        match self.pick_sure(named, event) {
            Some(i) => self.sales[i]
                .sale
                .event_id
                .is_none_or(|booked| booked < newest_waiting),
            None => true,
        }
    }

    /// The sale a reversal of event `event`, naming `named`, takes back: [`Ledger::pick_sure`],
    /// else [`Ledger::pick_rest`]. [`draft_of`] books a reversal by it (waiting in between while
    /// the checkout has a sale not booked yet), and [`Ledger::add`] replays it.
    fn pick(&self, named: Option<&str>, event: Option<i64>) -> Option<usize> {
        self.pick_sure(named, event)
            .or_else(|| self.pick_rest(event))
    }

    /// The newest sale whose provider reference it names (a period's payment), whatever is left
    /// of it - a month reversed twice is taken back once; else the newest sale from an event
    /// before it with something left - a reversal naming no period (a card refund) takes back a
    /// month still sold, never one taken back already.
    fn pick_sure(&self, named: Option<&str>, event: Option<i64>) -> Option<usize> {
        if let Some(n) = named {
            let by_name = self
                .sales
                .iter()
                .rposition(|t| t.sale.provider_ref.as_deref() == Some(n));
            if by_name.is_some() {
                return by_name;
            }
        }
        self.older(event)
            .into_iter()
            .find(|&i| self.sales[i].has_left())
    }

    /// No sale before it has anything left: a sale recorded after it (its webhook came first)
    /// with something left; else, all taken back, the newest sale before it (booked at zero, so
    /// its event is booked once), else the newest sale; `None` when the checkout has no sale in
    /// the journal.
    fn pick_rest(&self, event: Option<i64>) -> Option<usize> {
        let older = self.older(event);
        (0..self.sales.len())
            .rev()
            .filter(|i| !older.contains(i))
            .find(|&i| self.sales[i].has_left())
            .or_else(|| older.first().copied())
            .or_else(|| self.sales.len().checked_sub(1))
    }

    /// The sales from an event before `event` (and those of no event), newest first: by event,
    /// then by their place in the journal.
    fn older(&self, event: Option<i64>) -> Vec<usize> {
        let before = |t: &Taken| match (t.sale.event_id, event) {
            (Some(sale), Some(reversal)) => sale < reversal,
            _ => true,
        };
        let mut older: Vec<usize> = (0..self.sales.len())
            .filter(|&i| before(&self.sales[i]))
            .collect();
        older.sort_by_key(|&i| {
            let s = &self.sales[i].sale;
            std::cmp::Reverse((s.event_id, s.seq))
        });
        older
    }
}

/// The newest sale entry of a checkout.
async fn last_sale<H: HttpPost>(
    db: &Client<H>,
    checkout_id: &str,
) -> Result<Option<Entry>, HranaError> {
    // not the correction of a reversal that did not stand (MONEY3-4): it is booked as a sale of the
    // reversal's amount, and after a partial refund was restored the receipt of the checkout is
    // still the sale, not the 5.00 that went back and came again
    let sql = format!(
        "select * from tax_journal where checkout_id = ? and kind != 'reversal' \
         and not exists (select 1 from payment_events pe where pe.id = tax_journal.event_id and {}) \
         order by seq desc limit 1",
        crate::payments::correction_sql("pe")
    );
    let rows = db.query(&sql, args![checkout_id]).await?;
    Ok(rows.first().and_then(entry_of))
}

/// The receipt's fields of an approved checkout (PRICES.md §23), once its sale is booked: the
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
                    let rows = db.query(sql, args![id]).await?;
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
