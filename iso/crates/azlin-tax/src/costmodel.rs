//! The cost model: what running Azlin costs, split by how each cost grows, with the break-even
//! and the runway it gives.
//!
//! Five kinds of cost, because they scale differently:
//! - **(a) one-time**: founding the UG (notary, register), hardware bought (the asset register
//!   writes it off over the years, but the cash leaves at once);
//! - **(b) yearly**: the Apple developer programme, a code-signing certificate, the domain,
//!   insurance, the IHK, the publication fees;
//! - **(c) monthly fixed**, whatever the size: Turso, Cloudflare, the bank;
//! - **(d) per server**: the rent (or the write-off and colocation of an owned server), power;
//! - **(e) per stored TB and per customer**: the off-site copy, traffic beyond the included,
//!   payment fees, support.
//!
//! The break-even counts (c), (d) and (e) only: what the business needs to pay each month to keep
//! running. (a) is the money needed up front, (b) the money needed each year; the runway spreads
//! (b) over its twelve months, because that cash leaves too.

use serde::{Deserialize, Serialize};

use crate::money::Cents;

/// The customer counts the report shows the plan at.
pub const MILESTONES: [u32; 5] = [10, 50, 100, 300, 1000];
/// Where the break-even search gives up: a model that needs more customers than this does not
/// break even in any useful sense.
pub const MAX_CUSTOMERS: u32 = 1_000_000;

/// One cost and where its number comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    /// The amount, net, in cents: once, a year, a month, a server-month, a TB-month or a
    /// customer-month, by the list it is in.
    pub cents: Cents,
    /// The source or the estimate behind the number (an offer, a price list, a guess to check).
    #[serde(default)]
    pub note: String,
}

/// The costs and the per-customer figures the model runs on (`finance.toml` `[model]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    /// (a) Paid once.
    pub one_time: Vec<Item>,
    /// (b) Paid once a year.
    pub yearly: Vec<Item>,
    /// (c) Paid every month, whatever the size.
    pub monthly_fixed: Vec<Item>,
    /// (d) Per server and month.
    pub per_server: Vec<Item>,
    /// (e) Per stored TB and month.
    pub per_tb: Vec<Item>,
    /// (e) Per customer and month.
    pub per_customer: Vec<Item>,
    /// A paying customer's average monthly revenue, net of VAT, before fees.
    pub revenue_per_customer_cents: Cents,
    /// The average stored bytes a customer brings, in TB (quota times fill).
    pub stored_tb_per_customer: f64,
    /// What one server may hold before the next is needed, in stored TB.
    pub tb_per_server: f64,
    /// The servers that run before the first customer.
    pub min_servers: u32,
}

impl Default for Model {
    /// Stage 0 of the storage plan: one rented Rack Rental T640 and the off-site copy, with the
    /// running costs of the UG. The prices are the offers and lists read on 2026-10-14; the rest
    /// are estimates the operator confirms in the calculator.
    fn default() -> Self {
        let item = |name: &str, cents: Cents, note: &str| Item {
            name: name.into(),
            cents,
            note: note.into(),
        };
        Model {
            one_time: vec![
                item(
                    "Notary (Musterprotokoll, deed and register application)",
                    25_000,
                    "estimate: GNotKG fees for a UG with the sample protocol",
                ),
                item(
                    "Handelsregister entry",
                    15_000,
                    "estimate: the register court's fee",
                ),
                item(
                    "Gewerbeanmeldung",
                    3_000,
                    "estimate: the municipality's fee",
                ),
                item(
                    "Hardware bought",
                    0,
                    "nothing at stage 0 (the server is rented); bought hardware goes into the asset register",
                ),
            ],
            yearly: vec![
                item(
                    "Apple Developer Program",
                    9_900,
                    "Apple's price list: 99 a year",
                ),
                item(
                    "Code-signing certificate",
                    30_000,
                    "estimate: an OV certificate for Windows builds",
                ),
                item("Domain azlin.io", 5_000, "estimate: a .io domain a year"),
                item(
                    "Insurance (liability, cyber)",
                    40_000,
                    "estimate: ask for quotes",
                ),
                item("IHK contribution", 10_000, "estimate: the chamber's base fee"),
                item(
                    "Publication fees (deposit of the annual statements)",
                    5_000,
                    "estimate: the Unternehmensregister's deposit fee",
                ),
            ],
            monthly_fixed: vec![
                item("Turso", 500, "estimate: the developer plan"),
                item("Cloudflare (Workers paid)", 500, "Cloudflare's price list: 5 a month"),
                item("Business bank account", 1_000, "estimate: a business account"),
            ],
            per_server: vec![item(
                "Rack Rental T640 (12 x 16 TB, 10 Gbit/s)",
                51_400,
                "an example price",
            )],
            per_tb: vec![
                item(
                    "The off-site copy (Hetzner Storage Box)",
                    203,
                    "2.03 a TB in 20 TB boxes (storage plan §10.5)",
                ),
                item(
                    "Traffic beyond the included 100 TB",
                    0,
                    "1 a TB above 100 TB a month: none at stage 0",
                ),
            ],
            per_customer: vec![
                item(
                    "Payment fees",
                    29,
                    "the average over the tier mix (storage plan §10.3)",
                ),
                item("Support", 15, "estimate (storage plan §10.3)"),
            ],
            revenue_per_customer_cents: 846,
            stored_tb_per_customer: 0.312,
            tb_per_server: 96.0,
            min_servers: 1,
        }
    }
}

/// The calculator's situation: today's customers and cash.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inputs {
    pub customers: u32,
    /// The cash at hand (bank and providers).
    pub cash_cents: Cents,
    /// How much of the one-time costs is paid already.
    pub one_time_paid_cents: Cents,
}

/// The month at one customer count.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Point {
    pub customers: u32,
    pub servers: u32,
    pub stored_tb: f64,
    pub revenue_cents: Cents,
    /// (c)
    pub fixed_cents: Cents,
    /// (d) for all the servers.
    pub servers_cents: Cents,
    /// (e) for all the customers and their TB.
    pub variable_cents: Cents,
    /// Revenue minus (c), (d) and (e).
    pub margin_cents: Cents,
}

/// What the model says.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    /// (a)
    pub one_time_cents: Cents,
    /// (b)
    pub yearly_cents: Cents,
    /// (c) a month.
    pub monthly_fixed_cents: Cents,
    /// (d) a server-month.
    pub per_server_cents: Cents,
    /// (e) a TB-month.
    pub per_tb_cents: Cents,
    /// (e) a customer-month.
    pub per_customer_cents: Cents,
    /// What a customer leaves after (e), a month (rounded).
    pub contribution_cents: Cents,
    /// The fewest customers whose margin covers (c), (d) and (e).
    pub break_even: Option<Point>,
    /// The same with (b) spread over twelve months.
    pub break_even_with_yearly: Option<Point>,
    /// Today.
    pub now: Point,
    /// At [`MILESTONES`].
    pub points: Vec<Point>,
    /// Today's monthly result with (b) spread: positive earns, negative burns.
    pub burn_cents: Cents,
    /// How many months the cash lasts at today's burn (after the unpaid one-time costs); none
    /// when nothing burns.
    pub runway_months: Option<u32>,
    /// The cash needed before the first month: the unpaid one-time costs and a year of (b).
    pub upfront_cents: Cents,
    pub notes: Vec<String>,
}

fn sum(items: &[Item]) -> Cents {
    items.iter().map(|i| i.cents).sum()
}

/// The servers `customers` need: enough for their stored TB, at least `min_servers`.
#[must_use]
pub fn servers_for(m: &Model, customers: u32) -> u32 {
    if m.tb_per_server <= 0.0 {
        return m.min_servers.max(1);
    }
    let tb = f64::from(customers) * m.stored_tb_per_customer;
    // a hair below the exact multiple, so 2 x 96.0 TB is two servers, not three
    let needed = (tb / m.tb_per_server - 1e-9).ceil().max(0.0) as u32;
    needed.max(m.min_servers)
}

/// The month at `customers`.
#[must_use]
pub fn point(m: &Model, customers: u32) -> Point {
    let servers = servers_for(m, customers);
    let n = f64::from(customers);
    let stored_tb = n * m.stored_tb_per_customer;
    let variable = n * sum(&m.per_customer) as f64 + stored_tb * sum(&m.per_tb) as f64;
    let revenue = i64::from(customers) * m.revenue_per_customer_cents;
    let fixed = sum(&m.monthly_fixed);
    let servers_cents = i64::from(servers) * sum(&m.per_server);
    let variable_cents = variable.round() as Cents;
    Point {
        customers,
        servers,
        stored_tb,
        revenue_cents: revenue,
        fixed_cents: fixed,
        servers_cents,
        variable_cents,
        margin_cents: revenue - fixed - servers_cents - variable_cents,
    }
}

/// What a customer leaves after the per-customer and per-TB costs, a month.
fn contribution(m: &Model) -> f64 {
    m.revenue_per_customer_cents as f64
        - sum(&m.per_customer) as f64
        - m.stored_tb_per_customer * sum(&m.per_tb) as f64
}

/// The fewest customers whose margin, less `extra` a month, is not negative.
fn first_covering(m: &Model, extra: Cents) -> Option<Point> {
    if contribution(m) <= 0.0 {
        return None;
    }
    (0..=MAX_CUSTOMERS)
        .map(|n| point(m, n))
        .find(|p| p.margin_cents - extra >= 0)
}

/// The model's report for today's `inputs`.
#[must_use]
pub fn report(m: &Model, inputs: &Inputs) -> Report {
    let yearly = sum(&m.yearly);
    let yearly_monthly = (yearly as f64 / 12.0).round() as Cents;
    let one_time = sum(&m.one_time);
    let unpaid = (one_time - inputs.one_time_paid_cents).max(0);
    let now = point(m, inputs.customers);
    let burn = now.margin_cents - yearly_monthly;
    let runway_months = (burn < 0).then(|| {
        let cash = (inputs.cash_cents - unpaid).max(0);
        u32::try_from(cash / -burn).unwrap_or(u32::MAX)
    });
    let break_even = first_covering(m, 0);
    let break_even_with_yearly = first_covering(m, yearly_monthly);
    let mut notes = Vec::new();
    if break_even.is_none() {
        notes.push(
            "a customer brings less than the per-customer and per-TB costs take: the model never \
             breaks even - raise the prices or lower (e)"
                .to_string(),
        );
    }
    notes.push(
        "Break-even counts the monthly fixed costs, the servers and the per-customer and per-TB \
         costs; the one-time and yearly costs are shown apart, and the runway spreads the yearly \
         ones over their months."
            .to_string(),
    );
    Report {
        one_time_cents: one_time,
        yearly_cents: yearly,
        monthly_fixed_cents: sum(&m.monthly_fixed),
        per_server_cents: sum(&m.per_server),
        per_tb_cents: sum(&m.per_tb),
        per_customer_cents: sum(&m.per_customer),
        contribution_cents: contribution(m).round() as Cents,
        break_even,
        break_even_with_yearly,
        now,
        points: MILESTONES.iter().map(|n| point(m, *n)).collect(),
        burn_cents: burn,
        runway_months,
        upfront_cents: unpaid + yearly,
        notes,
    }
}

#[cfg(test)]
#[path = "tests/costmodel_tests.rs"]
mod tests;
