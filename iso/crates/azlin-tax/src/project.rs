//! The revenue-vs-cost projection (TAX-PLAN.md §15, `azctl finance project`): subscribers by tier
//! from sign-ups, growth and churn; their payments (the first month free, then monthly, or a year
//! prepaid and renewed every 12 months); the VAT inside the gross; the providers' fees; the costs
//! (fixed, per stored TB, the compliance's yearly cost); and the same months sold through each
//! merchant of record instead (TAX-PLAN.md §14).
//!
//! A model for decisions, not a forecast: every number comes from the assumptions.

use serde::{Deserialize, Serialize};

use crate::fees::{self, Route};
use crate::money::{self, Cents};

/// A tier and its share of new subscribers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TierPlan {
    pub id: String,
    pub month_cents: Cents,
    pub year_cents: Cents,
    pub quota_tb: f64,
    /// Its share of new subscribers (the shares of all tiers are normalised).
    pub share: f64,
}

/// What the projection assumes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Assumptions {
    pub months: u32,
    /// Paying monthly subscribers at the start, spread over the tiers by share.
    pub start_subscribers: f64,
    /// New subscribers in the first month.
    pub new_per_month: f64,
    /// Monthly growth of the new subscribers (0.05: 5 % more each month).
    pub growth: f64,
    /// Monthly churn (0.02: 2 % leave each month; a yearly subscriber renews with the year's
    /// survival).
    pub churn: f64,
    /// The share of new subscribers who prepay a year.
    pub yearly_share: f64,
    /// The average VAT of the country mix, per mille.
    pub vat_permille: u32,
    /// The average share of the quota in use (what storage costs).
    pub fill: f64,
    pub tiers: Vec<TierPlan>,
    pub route_monthly: Route,
    pub route_yearly: Route,
}

/// What the business costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Costs {
    /// Servers, Cloudflare, Turso, B2, the domain, ... a month.
    pub fixed_monthly_cents: Cents,
    /// What a stored TB costs us a month.
    pub per_tb_month_cents: Cents,
    /// Doing the VAT ourselves: the advisor's OSS work and the rest of TAX-PLAN.md §14's F.
    pub compliance_yearly_cents: Cents,
}

/// One month.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MonthRow {
    pub month: u32,
    /// Active subscribers at the month's end.
    pub subscribers: f64,
    /// Payments in the month (monthly and yearly).
    pub payments: f64,
    pub gross_cents: Cents,
    pub vat_cents: Cents,
    pub fees_cents: Cents,
    /// Gross minus VAT minus fees.
    pub revenue_cents: Cents,
    pub costs_cents: Cents,
    pub margin_cents: Cents,
    pub stored_tb: f64,
}

/// The same months through a merchant of record.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MorRow {
    pub route: Route,
    pub fees_cents: Cents,
    /// Without our compliance cost (the MoR files), with its fees instead of ours.
    pub margin_cents: Cents,
    /// Our margin minus the MoR's: positive when doing it ourselves earns more.
    pub ours_minus_mor_cents: Cents,
}

/// The projection.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Projection {
    pub rows: Vec<MonthRow>,
    pub gross_cents: Cents,
    pub vat_cents: Cents,
    pub fees_cents: Cents,
    pub revenue_cents: Cents,
    pub costs_cents: Cents,
    pub margin_cents: Cents,
    /// The first month with a margin of zero or more.
    pub first_positive_month: Option<u32>,
    pub mor: Vec<MorRow>,
}

/// Projects `a` against `c`.
#[must_use]
pub fn project(a: &Assumptions, c: &Costs) -> Projection {
    let _ = (a, c, fees::fee(Route::Paddle, 0), money::vat_in_gross(0, 0));
    Projection {
        rows: Vec::new(),
        gross_cents: 0,
        vat_cents: 0,
        fees_cents: 0,
        revenue_cents: 0,
        costs_cents: 0,
        margin_cents: 0,
        first_positive_month: None,
        mor: Vec::new(),
    }
}

#[cfg(test)]
#[path = "tests/project_tests.rs"]
mod tests;
