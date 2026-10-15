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

/// The table built into the crate: none yet. Once TAXWORLD23's `data/jurisdictions.toml` is in
/// the tree this becomes `Some(include_str!("../data/jurisdictions.toml"))`; until then azctl reads
/// the file `finance.toml` names.
pub const EMBEDDED: Option<&str> = None;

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
    /// `eur_cents` in `currency`'s major units, if the rate is known (EUR always is).
    #[must_use]
    pub fn convert(&self, eur_cents: Cents, currency: &str) -> Option<f64> {
        let eur = eur_cents as f64 / 100.0;
        if currency.eq_ignore_ascii_case("EUR") {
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

/// Our sales to `country` between `from` and `to`: the amount the basis sums, and how many.
fn count(entries: &[Entry], country: Country, from: Day, to: Day, basis: &str) -> (Cents, i64) {
    let mine = entries
        .iter()
        .filter(|e| e.country == country && from <= e.day && e.day <= to)
        .filter(|e| matches!(e.scheme, Scheme::NonEu | Scheme::Registered));
    let (mut amount, mut n) = (0, 0);
    for e in mine {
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
/// the exchange rates, `registered` the codes we are registered in.
#[must_use]
pub fn statuses(
    table: &Table,
    entries: &[Entry],
    worldwide: Cents,
    fx: &Fx,
    today: Day,
    registered: &[String],
) -> Vec<Status> {
    table
        .jurisdictions
        .iter()
        .filter(|j| j.regime != "eu_oss" && j.code != "DE")
        .map(|j| status(j, entries, worldwide, fx, today, registered))
        .collect()
}

fn status(
    j: &Jurisdiction,
    entries: &[Entry],
    worldwide: Cents,
    fx: &Fx,
    today: Day,
    registered: &[String],
) -> Status {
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
    let country = if j.parent.is_empty() {
        Country::parse(&j.code)
    } else {
        None
    };
    let Some(country) = country else {
        s.level = Level::Unknown;
        s.note = format!(
            "{} counts the sales into the state; the checkout records the buyer's country only, \
             not the state yet",
            j.name
        );
        return s;
    };
    // the window with the most counts (this or last year: either crossing counts)
    let counts: Vec<(Cents, i64, Day, Day)> = wins
        .iter()
        .map(|(f, t)| {
            let (a, n) = count(entries, country, *f, *t, &j.threshold_basis);
            (a, n, *f, *t)
        })
        .collect();
    let best = counts
        .iter()
        .copied()
        .max_by_key(|c| c.0)
        .unwrap_or((0, 0, from, to));
    s.sales_cents = best.0;
    s.transactions = best.1;
    s.from = best.2;
    s.to = best.3;
    if registered.iter().any(|r| r == &j.code) {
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
    let local = fx.convert(s.sales_cents, currency);
    let world = fx.convert(worldwide, currency);
    let (Some(local), Some(world)) = (local, world) else {
        s.level = Level::Unknown;
        s.note = format!("no exchange rate for {currency}");
        return s;
    };
    let by_turnover = |counted: f64| share(counted, j.threshold_amount as f64);
    let by_count = share(s.transactions as f64, j.threshold_transactions as f64);
    let (counted, sh) = match (j.threshold_scope.as_str(), j.threshold_measure.as_str()) {
        ("worldwide_turnover", _) if s.transactions > 0 => (world, by_turnover(world)),
        ("worldwide_turnover", _) => (world, 0.0),
        ("worldwide_and_local", _) => {
            let w = share(world, j.threshold_worldwide_amount as f64);
            (local, by_turnover(local).min(w))
        }
        (_, "transactions") => (s.transactions as f64, by_count),
        (_, "turnover_or_transactions") => (local, by_turnover(local).max(by_count)),
        (_, "turnover_and_transactions") => (local, by_turnover(local).min(by_count)),
        _ => (local, by_turnover(local)),
    };
    s.counted = counted;
    s.share = sh;
    s.level = if sh >= 1.0 {
        Level::Over
    } else if sh >= ACT_SHARE {
        Level::Act
    } else if sh >= WATCH_SHARE {
        Level::Watch
    } else {
        Level::Ok
    };
    s.note = format!(
        "{:.0} % of the threshold ({} {} {})",
        sh * 100.0,
        j.threshold_amount,
        currency,
        j.threshold_window.replace('_', " ")
    );
    s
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

/// The rate to charge at checkout once registered, per mille of the price: the rate on the
/// taxable share of it (local rates come on top where the row says so).
#[must_use]
pub fn checkout_rate_permille(j: &Jurisdiction) -> u32 {
    let r = j.rate_percent * f64::from(j.taxable_base_percent) / 100.0 * 10.0;
    r.round().max(0.0) as u32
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
