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
    /// The average share of the quota in use (what storage costs). The quota counts stored bytes
    /// (D28): this is what the fleet stores, no compression ratio on top.
    pub fill: f64,
    pub tiers: Vec<TierPlan>,
    pub route_monthly: Route,
    pub route_yearly: Route,
}

/// What the business costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Costs {
    /// Servers, Cloudflare, Turso, object storage, the domain, ... a month.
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
    let total_share: f64 = a.tiers.iter().map(|t| t.share.max(0.0)).sum();
    let share = |t: &TierPlan| {
        if total_share > 0.0 {
            t.share.max(0.0) / total_share
        } else {
            0.0
        }
    };
    let survive = 1.0 - a.churn.clamp(0.0, 1.0);
    let year_survival = survive.powi(12);
    // per tier: the monthly subscribers, and the yearly cohorts (the month they joined, size)
    let mut monthly: Vec<f64> = a
        .tiers
        .iter()
        .map(|t| a.start_subscribers * share(t))
        .collect();
    let mut yearly: Vec<Vec<(u32, f64)>> = vec![Vec::new(); a.tiers.len()];
    let mut rows = Vec::new();
    let mut mor_fees: Vec<Cents> = vec![0; Route::MOR.len()];
    let mut mor_margin: Vec<Cents> = vec![0; Route::MOR.len()];
    for month in 1..=a.months {
        let joined = a.new_per_month * (1.0 + a.growth).powi(month as i32 - 1);
        let mut m = Month::default();
        let mut mor_month = vec![0.0; Route::MOR.len()];
        for (i, t) in a.tiers.iter().enumerate() {
            let s = share(t);
            // monthly: who is still here pays; this month's newcomers pay after their free month
            let paying = monthly[i] * survive;
            monthly[i] = paying + joined * s * (1.0 - a.yearly_share);
            // yearly: a cohort pays a month after joining, then every 12 months
            yearly[i].push((month, joined * s * a.yearly_share));
            let (mut paying_yearly, mut active_yearly) = (0.0, 0.0);
            for &(joined_in, size) in &yearly[i] {
                let age = month - joined_in;
                let alive = size * year_survival.powi(age.saturating_sub(1) as i32 / 12);
                if age >= 1 && (age - 1) % 12 == 0 {
                    paying_yearly += alive;
                }
                active_yearly += alive;
            }
            let (pm, py) = (t.month_cents, t.year_cents);
            m.gross += paying * pm as f64 + paying_yearly * py as f64;
            m.fees += paying * fee_of(a.route_monthly, pm);
            m.fees += paying_yearly * fee_of(a.route_yearly, py);
            for (j, route) in Route::MOR.iter().enumerate() {
                mor_month[j] += paying * fee_of(*route, pm) + paying_yearly * fee_of(*route, py);
            }
            m.payments += paying + paying_yearly;
            let active = monthly[i] + active_yearly;
            m.subscribers += active;
            m.stored_tb += active * t.quota_tb * a.fill;
        }
        let gross = m.gross.round() as Cents;
        let vat = money::vat_in_gross(gross, a.vat_permille);
        let fees = m.fees.round() as Cents;
        let running = c.fixed_monthly_cents as f64 + c.per_tb_month_cents as f64 * m.stored_tb;
        let costs = (running + c.compliance_yearly_cents as f64 / 12.0).round() as Cents;
        let revenue = gross - vat - fees;
        for (j, f) in mor_month.iter().enumerate() {
            let f = f.round() as Cents;
            mor_fees[j] += f;
            mor_margin[j] += gross - vat - f - running.round() as Cents;
        }
        rows.push(MonthRow {
            month,
            subscribers: m.subscribers,
            payments: m.payments,
            gross_cents: gross,
            vat_cents: vat,
            fees_cents: fees,
            revenue_cents: revenue,
            costs_cents: costs,
            margin_cents: revenue - costs,
            stored_tb: m.stored_tb,
        });
    }
    let sum = |f: fn(&MonthRow) -> Cents| rows.iter().map(f).sum::<Cents>();
    let margin = sum(|r| r.margin_cents);
    let first_positive_month = rows.iter().find(|r| r.margin_cents >= 0).map(|r| r.month);
    let mor = Route::MOR
        .iter()
        .enumerate()
        .map(|(j, route)| MorRow {
            route: *route,
            fees_cents: mor_fees[j],
            margin_cents: mor_margin[j],
            ours_minus_mor_cents: margin - mor_margin[j],
        })
        .collect();
    Projection {
        gross_cents: sum(|r| r.gross_cents),
        vat_cents: sum(|r| r.vat_cents),
        fees_cents: sum(|r| r.fees_cents),
        revenue_cents: sum(|r| r.revenue_cents),
        costs_cents: sum(|r| r.costs_cents),
        margin_cents: margin,
        first_positive_month,
        mor,
        rows,
    }
}

/// A month's running sums, before rounding.
#[derive(Default)]
struct Month {
    gross: f64,
    fees: f64,
    payments: f64,
    subscribers: f64,
    stored_tb: f64,
}

fn fee_of(route: Route, price: Cents) -> f64 {
    fees::fee(route, price) as f64
}

#[cfg(test)]
#[path = "tests/project_tests.rs"]
mod tests;
