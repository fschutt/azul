//! Selling outside the EU: every country's (and US state's) own consumption tax on our service,
//! from the jurisdictions table (`data/jurisdictions.toml`, researched by TAXWORLD23 with its
//! sources in iso/docs/TAX-COUNTRIES.md).
//!
//! The user's ruling of 2026-10-15: sell everywhere, block only sanctioned destinations, and
//! automate each country's bureaucracy. So for every jurisdiction this module:
//! - counts our sales there in its own measure (turnover in its currency, the number of sales, or
//!   both), over its own window, against its threshold (for Switzerland our worldwide turnover,
//!   for Singapore both);
//! - warns at half and at 80 % of a threshold, and says when to register (from the first sale
//!   where the law wants that, as in the UK);
//! - turns the table's row into a registration checklist;
//! - gives the rate to charge at checkout once registered;
//! - writes the return where the jurisdiction has an API for it (the UK's MTD VAT API first).
//!
//! The EU member states are not here: Germany is the UStVA, the others the OSS (`threshold`,
//! `returns`). A US state needs the buyer's state, which the books do not record yet (only the
//! country, D37): its counter says so until the checkout records the state.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::country::{self, Country, VatArea};
use crate::day::{Day, Quarter};
use crate::journal::{Entry, Scheme};
use crate::money::Cents;

/// The table built into the crate (`data/jurisdictions.toml`); azctl can read a newer file instead.
pub const EMBEDDED: Option<&str> = Some(include_str!("../data/jurisdictions.toml"));

/// The built-in table, parsed once; `None` if it does not parse (a test keeps it parsing).
#[must_use]
pub fn embedded() -> Option<&'static Table> {
    static TABLE: std::sync::OnceLock<Option<Table>> = std::sync::OnceLock::new();
    TABLE
        .get_or_init(|| EMBEDDED.and_then(|t| parse(t).ok()))
        .as_ref()
}

/// The destinations under EU sanctions for our service, should the built-in table ever fail to
/// parse: checkout must keep refusing them even then.
const SANCTIONED_FALLBACK: [&str; 5] = ["RU", "BY", "KP", "UA-43", "UA-40"];

/// Whether checkout must refuse `code` (`RU`, or a region such as `UA-43`, Crimea) because of
/// sanctions. Embargoes of other states that the EU does not share are not followed (the EU
/// Blocking Statute forbids it for some), so Iran, Syria and Cuba are sold to.
#[must_use]
pub fn sanctioned(code: &str) -> bool {
    let code = code.trim().to_ascii_uppercase();
    match embedded() {
        Some(t) => t.blocked(&code),
        None => SANCTIONED_FALLBACK.contains(&code.as_str()),
    }
}

/// A share of a threshold from which the operator is warned.
pub const WATCH_SHARE: f64 = 0.5;
/// From here the operator acts: registers, or decides otherwise.
pub const ACT_SHARE: f64 = 0.8;

/// One row of the table (its format: the table's header). Every key is present in the file;
/// `default` keeps a row readable if a later version adds keys at the end.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Jurisdiction {
    pub code: String,
    pub name: String,
    pub parent: String,
    pub regime: String,
    pub tax_type: String,
    pub taxable: String,
    pub rate_percent: f64,
    pub taxable_base_percent: u32,
    pub local_rates: bool,
    pub threshold_amount: i64,
    pub threshold_currency: String,
    pub threshold_transactions: i64,
    pub threshold_measure: String,
    pub threshold_scope: String,
    pub threshold_worldwide_amount: i64,
    pub threshold_basis: String,
    pub threshold_window: String,
    pub register_from_first_sale: bool,
    pub azlin_policy: String,
    pub representative_required: bool,
    pub registration: String,
    pub filing_frequency: String,
    pub filing_currency: String,
    pub filing_channel: String,
    pub api_name: String,
    pub payment: String,
    pub evidence: String,
    pub evidence_note: String,
    pub invoice_rule: String,
    pub blocked: bool,
    pub blocked_reason: String,
    pub sources: Vec<String>,
    pub verify: Vec<String>,
    pub read_on: String,
}

/// The whole table.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Table {
    pub schema_version: u32,
    #[serde(rename = "jurisdiction")]
    pub jurisdictions: Vec<Jurisdiction>,
}

/// The table in `text` (TOML).
pub fn parse(text: &str) -> Result<Table, String> {
    toml::from_str(text).map_err(|e| format!("the jurisdictions table does not parse: {e}"))
}

impl Table {
    /// The row of `code` (`GB`, `US-TX`).
    #[must_use]
    pub fn get(&self, code: &str) -> Option<&Jurisdiction> {
        self.jurisdictions.iter().find(|j| j.code == code)
    }

    /// Whether checkout refuses `code`: sanctions only.
    #[must_use]
    pub fn blocked(&self, code: &str) -> bool {
        self.get(code).is_some_and(|j| j.blocked)
    }
}

/// Euro exchange rates: how many units of each currency a euro buys (the ECB's reference rates).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Fx {
    pub per_eur: BTreeMap<String, f64>,
}

impl Fx {
    /// `eur_cents` in `currency`'s major units, if the rate is known (EUR always is, and nothing
    /// is nothing in every currency).
    #[must_use]
    pub fn convert(&self, eur_cents: Cents, currency: &str) -> Option<f64> {
        let eur = eur_cents as f64 / 100.0;
        if eur_cents == 0 || currency.eq_ignore_ascii_case("EUR") {
            return Some(eur);
        }
        self.per_eur.get(currency).map(|r| eur * r)
    }
}

/// Where a jurisdiction stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Our service is not taxed there.
    NotTaxable,
    /// Sanctions: checkout refuses it.
    Blocked,
    /// Under half the threshold, or nothing sold.
    Ok,
    /// Half of it or more.
    Watch,
    /// 80 % or more: register now (or decide).
    Act,
    /// Over it and not registered.
    Over,
    /// The law wants registration from the first sale, and there was one.
    Register,
    /// Registered: the tax is charged at checkout and filed.
    Registered,
    /// The counter cannot be computed (no exchange rate, no state recorded).
    Unknown,
}

/// A jurisdiction's standing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    pub code: String,
    pub name: String,
    pub level: Level,
    /// The share of the threshold reached (the higher or the lower leg, as the measure says).
    pub share: f64,
    /// Our sales there in the window: EUR cents, and how many.
    pub sales_cents: Cents,
    pub transactions: i64,
    /// What the threshold counts, in its currency, and the threshold.
    pub counted: f64,
    pub threshold: f64,
    pub currency: String,
    /// The window counted.
    pub from: Day,
    pub to: Day,
    /// The table's policy for it (`register_before_first_sale`, `register_at_threshold`, ...).
    pub policy: String,
    /// Why the level is what it is, in words.
    pub note: String,
}

/// Something the operator must do now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Alert {
    pub code: String,
    pub text: String,
}

/// The windows a threshold counts on `today` (two for "this or the last calendar year").
fn windows(window: &str, today: Day) -> Vec<(Day, Day)> {
    let year = today.year();
    let jan1 = |y: i64| Day::from_ymd(y, 1, 1);
    let dec31 = |y: i64| Day::from_ymd(y, 12, 31);
    match window {
        "rolling_12_months" | "past_or_next_12_months" => vec![(today.plus(-364), today)],
        "calendar_year" => vec![(jan1(year), today)],
        "current_or_previous_calendar_year" => {
            vec![(jan1(year), today), (jan1(year - 1), dec31(year - 1))]
        }
        "previous_calendar_year" => vec![(jan1(year - 1), dec31(year - 1))],
        "previous_4_quarters" => {
            let last = today.quarter().prev();
            let first = last.prev().prev().prev();
            vec![(first.first_day(), last.last_day())]
        }
        "12_months_ending_sep_30" => {
            let end_year = if today >= Day::from_ymd(year, 9, 30) {
                year
            } else {
                year - 1
            };
            vec![(
                Day::from_ymd(end_year - 1, 10, 1),
                Day::from_ymd(end_year, 9, 30),
            )]
        }
        "base_period_2y" => vec![(jan1(year - 2), dec31(year - 2))],
        // no window: everything so far
        _ => vec![(Day(i64::MIN), today)],
    }
}

/// Our sales outside the EU that `mine` picks, between `from` and `to`: the amount the basis sums,
/// and how many (a reversal takes one away).
fn count(
    entries: &[Entry],
    mine: impl Fn(&Entry) -> bool,
    from: Day,
    to: Day,
    basis: &str,
) -> (Cents, i64) {
    let picked = entries
        .iter()
        .filter(|e| from <= e.day && e.day <= to)
        .filter(|e| matches!(e.scheme, Scheme::NonEu | Scheme::Registered))
        .filter(|e| mine(e));
    let (mut amount, mut n) = (0, 0);
    for e in picked {
        amount += if basis == "gross_sales" {
            e.gross
        } else {
            e.net
        };
        n += if e.gross < 0 { -1 } else { 1 };
    }
    (amount, n)
}

/// The share of a threshold `counted` reaches (0 for no threshold).
fn share(counted: f64, threshold: f64) -> f64 {
    if threshold > 0.0 {
        counted / threshold
    } else {
        0.0
    }
}

/// The status of every jurisdiction outside the EU: `entries` the sales journal, `worldwide` our
/// whole net turnover in EUR cents over the last 12 months (for the worldwide thresholds), `fx`
/// the exchange rates, `registered` the codes we are registered in. No sale's region is known.
#[must_use]
pub fn statuses(
    table: &Table,
    entries: &[Entry],
    worldwide: Cents,
    fx: &Fx,
    today: Day,
    registered: &[String],
) -> Vec<Status> {
    let none = BTreeMap::new();
    statuses_with(table, entries, &none, worldwide, fx, today, registered)
}

/// [`statuses`] with the regions recorded for some sales: checkout id to the code of the US state,
/// Canadian province or city it was sold into (`US-TX`, `US-IL-CHI`). Only where the operator
/// decides to record them (see [`evidence_fields`]); a sale without one counts as "somewhere in
/// the country", so a region's counter is an upper bound until every sale has its region.
#[must_use]
pub fn statuses_with(
    table: &Table,
    entries: &[Entry],
    regions: &BTreeMap<String, String>,
    worldwide: Cents,
    fx: &Fx,
    today: Day,
    registered: &[String],
) -> Vec<Status> {
    let ctx = Counting {
        entries,
        regions,
        worldwide,
        fx,
        today,
        registered,
    };
    table
        .jurisdictions
        .iter()
        .filter(|j| j.regime != "eu_oss" && j.code != "DE")
        .map(|j| status(j, &ctx))
        .collect()
}

/// What every status is computed from.
struct Counting<'a> {
    entries: &'a [Entry],
    regions: &'a BTreeMap<String, String>,
    worldwide: Cents,
    fx: &'a Fx,
    today: Day,
    registered: &'a [String],
}

/// Whether `region` (`US-IL-CHI`) lies in `code` (`US-IL`, or itself).
fn within(region: &str, code: &str) -> bool {
    region == code
        || region
            .strip_prefix(code)
            .is_some_and(|rest| rest.starts_with('-'))
}

/// A jurisdiction's sales: those surely in it, and those of its country whose region nobody
/// recorded (for a country itself, all of them are sure).
struct Counted {
    sure: (Cents, i64),
    unknown: (Cents, i64),
    from: Day,
    to: Day,
}

fn status(j: &Jurisdiction, ctx: &Counting) -> Status {
    let today = ctx.today;
    let wins = windows(&j.threshold_window, today);
    let (from, to) = wins.first().copied().unwrap_or((today, today));
    let mut s = Status {
        code: j.code.clone(),
        name: j.name.clone(),
        level: Level::Ok,
        share: 0.0,
        sales_cents: 0,
        transactions: 0,
        counted: 0.0,
        threshold: j.threshold_amount as f64,
        currency: j.threshold_currency.clone(),
        from,
        to,
        policy: j.azlin_policy.clone(),
        note: String::new(),
    };
    if j.blocked {
        s.level = Level::Blocked;
        s.note = format!("sanctions: {}", j.blocked_reason);
        return s;
    }
    if j.taxable == "no" || j.regime == "none" {
        s.level = Level::NotTaxable;
        s.note = "our service is not taxed there".into();
        return s;
    }
    // a subdivision belongs to the country of its code's first part
    let Some(country) = j.code.get(..2).and_then(Country::parse) else {
        s.level = Level::Unknown;
        s.note = format!("{} is not a country code", j.code);
        return s;
    };
    let region = !j.parent.is_empty();
    let regions = ctx.regions;
    let recorded = |e: &Entry| regions.get(&e.checkout_id);
    let in_country = |e: &Entry| e.country == country;
    // the window with the most counts (this or last year: either crossing counts)
    let counted = wins
        .iter()
        .map(|&(f, t)| {
            let basis = j.threshold_basis.as_str();
            if region {
                let sure =
                    |e: &Entry| in_country(e) && recorded(e).is_some_and(|r| within(r, &j.code));
                let unknown = |e: &Entry| in_country(e) && recorded(e).is_none();
                Counted {
                    sure: count(ctx.entries, sure, f, t, basis),
                    unknown: count(ctx.entries, unknown, f, t, basis),
                    from: f,
                    to: t,
                }
            } else {
                Counted {
                    sure: count(ctx.entries, in_country, f, t, basis),
                    unknown: (0, 0),
                    from: f,
                    to: t,
                }
            }
        })
        .max_by_key(|c| (c.sure.0 + c.unknown.0, c.sure.1 + c.unknown.1));
    let Some(c) = counted else {
        return s;
    };
    s.sales_cents = c.sure.0;
    s.transactions = c.sure.1;
    s.from = c.from;
    s.to = c.to;
    let unknown_n = c.unknown.1;
    let where_in = if j.parent.starts_with("CA") {
        "province"
    } else if j.parent.starts_with("US") {
        "state"
    } else {
        "region"
    };
    if ctx.registered.iter().any(|r| r == &j.code) {
        s.level = Level::Registered;
        s.note = format!(
            "registered: charge {} at checkout and file {}",
            rate_text(j),
            j.filing_frequency
        );
        return s;
    }
    if j.register_from_first_sale {
        if s.transactions > 0 {
            s.level = Level::Register;
            s.note = format!(
                "the law wants registration from the first sale: {}",
                j.registration
            );
        } else if unknown_n > 0 {
            s.level = Level::Unknown;
            s.note = format!(
                "{unknown_n} sale(s) into {} may be in {}, which wants registration from the \
                 first sale: the checkout does not record the buyer's {where_in}",
                country.as_str(),
                j.name
            );
        } else {
            s.note = "registration from the first sale: none sold yet".into();
        }
        return s;
    }
    let currency = if j.threshold_currency.is_empty() {
        "EUR"
    } else {
        j.threshold_currency.as_str()
    };
    let Some(world) = ctx.fx.convert(ctx.worldwide, currency) else {
        s.level = Level::Unknown;
        s.note = format!("no exchange rate for {currency}");
        return s;
    };
    let measure = |cents: Cents, n: i64| -> Option<(f64, f64)> {
        let local = ctx.fx.convert(cents, currency)?;
        Some(threshold_share(j, local, n, world))
    };
    let upper = (c.sure.0 + c.unknown.0, c.sure.1 + unknown_n);
    let (Some((counted, sh)), Some((_, upper_share))) =
        (measure(c.sure.0, c.sure.1), measure(upper.0, upper.1))
    else {
        s.level = Level::Unknown;
        s.note = format!("no exchange rate for {currency}");
        return s;
    };
    s.counted = counted;
    s.share = sh;
    s.level = level_of(sh);
    s.note = format!(
        "{:.0} % of the threshold ({} {} {})",
        sh * 100.0,
        j.threshold_amount,
        currency,
        j.threshold_window.replace('_', " ")
    );
    if unknown_n > 0 {
        if level_of(upper_share) == Level::Ok {
            // even if every sale without a region were here, it stays under half
            s.share = upper_share;
            s.note = format!(
                "at most {:.0} % of the threshold: {unknown_n} sale(s) into {} without a recorded \
                 {where_in} counted as if here",
                upper_share * 100.0,
                country.as_str()
            );
        } else {
            s.level = Level::Unknown;
            s.share = upper_share;
            s.note = format!(
                "up to {:.0} % of the threshold if the {unknown_n} sale(s) into {} without a \
                 recorded {where_in} were here: the checkout records the buyer's country only, \
                 not the {where_in}",
                upper_share * 100.0,
                country.as_str()
            );
        }
    }
    s
}

/// The level of a share of a threshold.
fn level_of(share: f64) -> Level {
    if share >= 1.0 {
        Level::Over
    } else if share >= ACT_SHARE {
        Level::Act
    } else if share >= WATCH_SHARE {
        Level::Watch
    } else {
        Level::Ok
    }
}

/// What `j`'s threshold counts and the share of it reached, from our `local` sales there (in its
/// currency), their number `n` and our `world`wide turnover (in its currency).
fn threshold_share(j: &Jurisdiction, local: f64, n: i64, world: f64) -> (f64, f64) {
    let by_turnover = |counted: f64| share(counted, j.threshold_amount as f64);
    let by_count = share(n as f64, j.threshold_transactions as f64);
    match (j.threshold_scope.as_str(), j.threshold_measure.as_str()) {
        ("worldwide_turnover", _) if n > 0 => (world, by_turnover(world)),
        ("worldwide_turnover", _) => (world, 0.0),
        ("worldwide_and_local", _) => {
            let w = share(world, j.threshold_worldwide_amount as f64);
            (local, by_turnover(local).min(w))
        }
        (_, "transactions") => (n as f64, by_count),
        (_, "turnover_or_transactions") => (local, by_turnover(local).max(by_count)),
        (_, "turnover_and_transactions") => (local, by_turnover(local).min(by_count)),
        _ => (local, by_turnover(local)),
    }
}

/// What the operator must do now: register where the first sale or 80 % of a threshold says so.
#[must_use]
pub fn alerts(statuses: &[Status]) -> Vec<Alert> {
    statuses
        .iter()
        .filter_map(|s| {
            let text = match s.level {
                Level::Register => format!("{}: register now ({})", s.name, s.note),
                Level::Over => format!("{}: over the threshold - register now", s.name),
                Level::Act => format!(
                    "{}: {:.0} % of the threshold - register before it is crossed",
                    s.name,
                    s.share * 100.0
                ),
                _ => return None,
            };
            Some(Alert {
                code: s.code.clone(),
                text,
            })
        })
        .collect()
}

fn rate_text(j: &Jurisdiction) -> String {
    let base = if j.taxable_base_percent == 100 {
        String::new()
    } else {
        format!(" on {} % of the price", j.taxable_base_percent)
    };
    let local = if j.local_rates {
        ", local rates on top"
    } else {
        ""
    };
    format!("{} %{base}{local}", j.rate_percent)
}

/// The steps to register and file in `j`, from its row.
#[must_use]
pub fn checklist(j: &Jurisdiction) -> Vec<String> {
    let mut out = Vec::new();
    if !j.registration.is_empty() {
        out.push(format!("register: {}", j.registration));
    }
    if j.representative_required {
        out.push("a local tax representative is required".into());
    }
    out.push(format!(
        "charge {} {} at checkout once registered",
        j.tax_type,
        rate_text(j)
    ));
    if j.filing_channel == "api" {
        out.push(format!(
            "file {} in {} through the API: {}",
            j.filing_frequency, j.filing_currency, j.api_name
        ));
    } else {
        out.push(format!(
            "file {} in {} ({})",
            j.filing_frequency, j.filing_currency, j.filing_channel
        ));
    }
    if !j.payment.is_empty() {
        out.push(format!("pay: {}", j.payment));
    }
    if !j.evidence.is_empty() {
        out.push(
            format!(
                "evidence: {} {}",
                j.evidence.replace('_', " "),
                j.evidence_note
            )
            .trim()
            .to_string(),
        );
    }
    if !j.invoice_rule.is_empty() {
        out.push(format!("receipts: {}", j.invoice_rule));
    }
    out.extend(j.verify.iter().map(|v| format!("verify: {v}")));
    out
}

/// A piece of checkout evidence beyond the buyer's country that a jurisdiction would need.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EvidenceField {
    /// `region` (the US state, Canadian province or other region) | `postal_code`.
    pub field: &'static str,
    /// Why this jurisdiction needs it.
    pub why: String,
}

/// What the checkout would have to ask or derive, beyond the country, to count and tax `j`
/// exactly (or, for a sanctioned region, to refuse it). Every field is optional: the checkout
/// collects none of them until the operator decides to (it touches the rule to keep no names or
/// addresses); without them a region is counted as an upper bound ([`statuses_with`]).
#[must_use]
pub fn evidence_fields(j: &Jurisdiction) -> Vec<EvidenceField> {
    let taxed = j.taxable != "no" && j.regime != "none";
    if !j.blocked && !taxed {
        return Vec::new();
    }
    let mut out = Vec::new();
    if !j.parent.is_empty() {
        let what = if j.blocked {
            format!(
                "{} can only be refused when the buyer's region is known",
                j.name
            )
        } else {
            format!("{} counts and taxes the sales into it", j.name)
        };
        out.push(EvidenceField {
            field: "region",
            why: what,
        });
    }
    let city = j.code.split('-').count() > 2;
    if taxed && (j.local_rates || city) {
        out.push(EvidenceField {
            field: "postal_code",
            why: "the local (county, city) rates follow the buyer's postal code".into(),
        });
    }
    out
}

/// The rate to charge at checkout once registered: the rate on the taxable share of the price
/// (local rates come on top where the row says so), exact to a part per million.
#[must_use]
pub fn checkout_rate(j: &Jurisdiction) -> crate::money::Rate {
    crate::money::Rate::from_percent(j.rate_percent * f64::from(j.taxable_base_percent) / 100.0)
        .unwrap_or_default()
}

/// [`checkout_rate`] per mille, what a registration (`registered:<CC>`) and the checkout charge
/// in; none when the rate is not a whole per mille. It was rounded (ARCH27 K8-10): 7.25 % became
/// 73 per mille, 7.3 %, and Quebec's 9.975 % became 10 %.
#[must_use]
pub fn checkout_rate_permille(j: &Jurisdiction) -> Option<u32> {
    checkout_rate(j).as_per_mille()
}

/// Whether `country` is outside the EU VAT area (the jurisdictions this module counts).
#[must_use]
pub fn outside_eu(country: Country) -> bool {
    matches!(country::vat_area(country), VatArea::Outside)
}

/// The quarter a UK return of `day` belongs to (the standard quarters; HMRC's obligations
/// endpoint gives the real period keys).
#[must_use]
pub fn uk_quarter(day: Day) -> Quarter {
    day.quarter()
}

fn pounds(pence: Cents) -> String {
    crate::money::euros(pence)
}

/// The body of `POST /organisations/vat/{vrn}/returns` (HMRC VAT (MTD) API 1.0): the VAT on our
/// UK sales and the reclaimable UK input VAT, amounts in pence; the sales and purchases totals go
/// out in whole pounds as the API wants. `finalised` is the declaration the API requires.
#[must_use]
pub fn uk_mtd_return(
    period_key: &str,
    sales_net_pence: Cents,
    vat_due_pence: Cents,
    purchases_net_pence: Cents,
    reclaimed_pence: Cents,
) -> String {
    let total = vat_due_pence;
    let net = (total - reclaimed_pence).abs();
    format!(
        "{{\"periodKey\":\"{}\",\"vatDueSales\":{},\"vatDueAcquisitions\":0.00,\"totalVatDue\":{},\
         \"vatReclaimedCurrPeriod\":{},\"netVatDue\":{},\"totalValueSalesExVAT\":{},\
         \"totalValuePurchasesExVAT\":{},\"totalValueGoodsSuppliedExVAT\":0,\
         \"totalAcquisitionsExVAT\":0,\"finalised\":true}}",
        period_key.replace(['"', '\\'], ""),
        pounds(vat_due_pence),
        pounds(total),
        pounds(reclaimed_pence),
        pounds(net),
        sales_net_pence / 100,
        purchases_net_pence / 100,
    )
}

#[cfg(test)]
#[path = "tests/jurisdictions_tests.rs"]
mod tests;
