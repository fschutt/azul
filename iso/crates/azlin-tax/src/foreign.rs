//! Buyers outside the EU (TAX-PLAN.md §8): which countries we sell to at launch, and how close each
//! one's own registration threshold is.
//!
//! The thresholds are in the country's currency; `approx_eur_cents` is a rough euro equivalent
//! (October 2026) for warnings only, which start at half the threshold so that exchange-rate moves
//! don't matter. Countries without a threshold (registration from the first sale) and every country
//! not listed are blocked by default; the operator decides per country (`finance settings`).

use serde::Serialize;

use crate::country::{self, Country, VatArea};
use crate::day::Day;
use crate::money::Cents;

/// The window a threshold counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Window {
    /// The last 12 months.
    Rolling12Months,
    /// The calendar year so far.
    CalendarYear,
    /// The previous calendar year.
    PreviousCalendarYear,
}

/// What a threshold counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Our sales to consumers in that country.
    CountrySales,
    /// Our whole turnover, worldwide (Switzerland).
    WorldwideTurnover,
}

/// Sell or block at checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    Sell,
    Block,
}

/// A country's rule for foreign sellers of electronic services to consumers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ForeignRule {
    pub country: &'static str,
    pub currency: &'static str,
    /// The threshold in `currency`; 0 when registration starts with the first sale.
    pub amount: i64,
    /// A rough euro equivalent of `amount`, for warnings.
    pub approx_eur_cents: Cents,
    pub window: Window,
    pub scope: Scope,
    /// The country's standard rate on electronic services, per mille.
    pub rate_permille: u32,
    pub source: &'static str,
}

/// TAX-PLAN.md §8's table: `(country, currency, amount, approx. EUR cents, window, scope, rate,
/// source)`.
const RULES: &[Row] = &[
    ("AU", "AUD", 75_000, 4_250_000, W12, SALES, 100, "ato"),
    ("CA", "CAD", 30_000, 1_890_000, W12, SALES, 50, "cra"),
    ("CH", "CHF", 100_000, 10_700_000, W12, WORLD, 81, "estv"),
    ("GB", "GBP", 0, 0, W12, SALES, 200, "uk-digital uk-700-1"),
    ("IN", "INR", 0, 0, W12, SALES, 180, "search"),
    ("IS", "ISK", 2_000_000, 1_400_000, W12, SALES, 240, "search"),
    (
        "JP", "JPY", 10_000_000, 5_800_000, PREV, SALES, 100, "search",
    ),
    ("KR", "KRW", 0, 0, W12, SALES, 100, "search"),
    ("LI", "CHF", 100_000, 10_700_000, W12, WORLD, 81, "estv"),
    ("NO", "NOK", 50_000, 430_000, W12, SALES, 250, "voec"),
    ("NZ", "NZD", 60_000, 3_100_000, W12, SALES, 150, "ird"),
    ("RS", "RSD", 0, 0, W12, SALES, 200, "search"),
    ("SG", "SGD", 100_000, 6_600_000, YEAR, SALES, 90, "iras"),
    ("TR", "TRY", 0, 0, W12, SALES, 200, "search"),
    ("UA", "UAH", 1_000_000, 2_050_000, PREV, SALES, 200, "ua"),
];

type Row = (
    &'static str,
    &'static str,
    i64,
    Cents,
    Window,
    Scope,
    u32,
    &'static str,
);

const W12: Window = Window::Rolling12Months;
const YEAR: Window = Window::CalendarYear;
const PREV: Window = Window::PreviousCalendarYear;
const SALES: Scope = Scope::CountrySales;
const WORLD: Scope = Scope::WorldwideTurnover;

/// Every rule of the table.
#[must_use]
pub fn rules() -> Vec<ForeignRule> {
    RULES.iter().map(rule_of).collect()
}

fn rule_of(row: &Row) -> ForeignRule {
    let &(country, currency, amount, approx_eur_cents, window, scope, rate_permille, source) = row;
    ForeignRule {
        country,
        currency,
        amount,
        approx_eur_cents,
        window,
        scope,
        rate_permille,
        source,
    }
}

/// The rule of `country`, if the table has one.
#[must_use]
pub fn rule(country: Country) -> Option<ForeignRule> {
    rules().into_iter().find(|r| r.country == country.as_str())
}

/// The launch default (TAX-PLAN.md §8): sell where a threshold protects us, block where
/// registration starts with the first sale, block the US (per-state nexus we can't see) and every
/// country not in the table. EU member states are always sold (the OSS; blocking them is not
/// allowed, Regulation 2018/302).
#[must_use]
pub fn default_policy(country: Country) -> Policy {
    if let VatArea::Eu(_) = country::vat_area(country) {
        return Policy::Sell;
    }
    match rule(country) {
        Some(r) if r.amount > 0 => Policy::Sell,
        _ => Policy::Block,
    }
}

/// How close a country is to its threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Under half of it (or nothing sold).
    Ok,
    /// Half of it or more.
    Watch,
    /// 80 % or more: block, register or route to a merchant of record now.
    Act,
    /// Over it (or any sale where registration starts with the first one).
    Over,
}

/// A country's standing against its threshold.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ForeignStatus {
    pub country: Country,
    pub policy: Policy,
    /// What the threshold counts, in euro cents (the country's sales, or the worldwide turnover).
    pub counted_cents: Cents,
    pub approx_limit_cents: Option<Cents>,
    pub share: f64,
    pub level: Level,
}

/// `country`'s status: `sales` are our net sales to it in its window, `worldwide` our whole net
/// turnover in the same window.
#[must_use]
pub fn status(country: Country, sales: Cents, worldwide: Cents, policy: Policy) -> ForeignStatus {
    let r = rule(country);
    let counted = match r {
        Some(r) if r.scope == Scope::WorldwideTurnover => worldwide,
        _ => sales,
    };
    let limit = r.filter(|r| r.amount > 0).map(|r| r.approx_eur_cents);
    let share = match limit {
        Some(l) if l > 0 => counted as f64 / l as f64,
        _ => 0.0,
    };
    let level = match limit {
        // registration from the first sale, or no rule known
        None if sales > 0 => Level::Over,
        None => Level::Ok,
        Some(_) if share > 1.0 => Level::Over,
        Some(_) if share >= 0.8 => Level::Act,
        Some(_) if share >= 0.5 => Level::Watch,
        Some(_) => Level::Ok,
    };
    ForeignStatus {
        country,
        policy,
        counted_cents: counted,
        approx_limit_cents: limit,
        share,
        level,
    }
}

/// The first and last day `window` counts on `today`.
#[must_use]
pub fn window_days(window: Window, today: Day) -> (Day, Day) {
    let year = today.year();
    match window {
        Window::Rolling12Months => (today.plus(-364), today),
        Window::CalendarYear => (Day::from_ymd(year, 1, 1), today),
        Window::PreviousCalendarYear => {
            let first = Day::from_ymd(year - 1, 1, 1);
            (first, Day::from_ymd(year - 1, 12, 31))
        }
    }
}

#[cfg(test)]
#[path = "tests/foreign_tests.rs"]
mod tests;
