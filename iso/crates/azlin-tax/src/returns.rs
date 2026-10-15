//! The returns, from the journal (TAX-PLAN.md §9): the UStVA's Kennzahlen, the OSS return and its
//! BZSt CSV, the ZM lines, the totals the thresholds count, and a summary by month and country.
//!
//! A return's VAT is computed from the period's summed gross per country and rate (the gross
//! method, § 63 (3) Nr. 1 UStDV; TAX-PLAN.md §5), not from the sum of the single splits; each line
//! also carries the booked VAT so the difference is visible.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::booking;
use crate::country::{self, Country};
use crate::day::{Day, Month, Period, Quarter};
use crate::journal::{Entry, Kind, Scheme};
use crate::money::{self, Cents};
use crate::purchases::PurchaseVat;
use crate::threshold::YearTotals;

/// The UStVA of a period (the 2026 form, BMF letter of 2025-12-29).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ustva {
    pub period: Period,
    /// Kz 81: sales at 19 %, the net in whole euros.
    pub kz81_euros: i64,
    /// The tax the form computes on Kz 81.
    pub kz81_tax_cents: Cents,
    /// German sales at another rate (none today): `(rate, net cents, tax cents)`, for the advisor.
    pub other_rates: Vec<(u32, Cents, Cents)>,
    /// Kz 45: not taxable here - OSS sales (their net) and sales outside the EU.
    pub kz45_euros: i64,
    /// Kz 21: services to EU businesses by reverse charge.
    pub kz21_euros: i64,
    /// Kz 46: services of EU businesses where we owe the VAT (§ 13b (1) UStG), net, whole euros.
    pub kz46_euros: i64,
    /// Kz 47: the VAT on Kz 46.
    pub kz47_cents: Cents,
    /// Kz 84: the other § 13b cases (services of businesses outside the EU), net, whole euros.
    pub kz84_euros: i64,
    /// Kz 85: the VAT on Kz 84.
    pub kz85_cents: Cents,
    /// Kz 89: goods bought from EU businesses at 19 % (§ 1a UStG), net, whole euros.
    pub kz89_euros: i64,
    /// The VAT the form computes on Kz 89.
    pub kz89_tax_cents: Cents,
    /// Kz 61: the input VAT on the goods of Kz 89.
    pub kz61_cents: Cents,
    /// Kz 66: input VAT from German invoices (from the purchase invoices, or given).
    pub kz66_cents: Cents,
    /// Kz 67: the input VAT on the § 13b services (Kz 47 and Kz 85).
    pub kz67_cents: Cents,
    /// Kz 39: the special prepayment credited (given; in the year's last return).
    pub kz39_cents: Cents,
    /// Kz 83: what remains to pay (negative: a refund).
    pub kz83_cents: Cents,
    /// The VAT the journal booked on the German sales, to compare with the form's.
    pub booked_vat_cents: Cents,
    pub entries: usize,
}

/// The UStVA of `period` from `entries` with only Kz 66 for the purchase side: `input_vat` and
/// `special_prepayment` (Kz 39) are given.
#[must_use]
pub fn ustva(
    entries: &[Entry],
    period: Period,
    input_vat: Cents,
    special_prepayment: Cents,
) -> Ustva {
    let purchases = PurchaseVat {
        kz66_cents: input_vat,
        ..PurchaseVat::default()
    };
    ustva_with(entries, period, &purchases, special_prepayment)
}

/// The UStVA of `period`: the sales from `entries`, the purchase side from the purchase invoices
/// (`purchases`, [`crate::purchases::purchase_vat`]), `special_prepayment` (Kz 39) given. A
/// § 13b service is owed (Kz 47, 85) and deducted (Kz 67) in the same return, and so is an
/// intra-EU acquisition (the form's tax on Kz 89, Kz 61), so only the German input VAT (Kz 66)
/// lowers what is paid.
#[must_use]
pub fn ustva_with(
    entries: &[Entry],
    period: Period,
    purchases: &PurchaseVat,
    special_prepayment: Cents,
) -> Ustva {
    let p = purchases;
    let (from, to) = (period.first_day(), period.last_day());
    let mine: Vec<&Entry> = entries.iter().filter(|e| within(e, from, to)).collect();
    // gross per German rate, and per member state / country and rate for Kz 45 (gross method)
    let mut domestic: BTreeMap<u32, Cents> = BTreeMap::new();
    let mut not_taxable: BTreeMap<(Country, u32), Cents> = BTreeMap::new();
    let (mut kz21_net, mut booked) = (0, 0);
    for e in &mine {
        match e.scheme {
            Scheme::Domestic => {
                *domestic.entry(e.rate_permille).or_default() += e.gross;
                booked += e.vat;
            }
            Scheme::Oss | Scheme::NonEu | Scheme::Registered => {
                let key = (e.country, e.rate_permille);
                *not_taxable.entry(key).or_default() += e.gross;
            }
            Scheme::ReverseCharge => kz21_net += e.net,
        }
    }
    let kz81_gross = domestic.get(&KZ81_RATE).copied().unwrap_or(0);
    let kz81_net = money::split_gross(kz81_gross, KZ81_RATE).net;
    let kz81_euros = money::whole_euros(kz81_net);
    // the form computes 19 % of the whole euros, in cents
    let kz81_tax = money::div_round(i128::from(kz81_euros) * 100 * 190, 1000) as Cents;
    let other_rates: Vec<(u32, Cents, Cents)> = domestic
        .iter()
        .filter(|(rate, _)| **rate != KZ81_RATE)
        .map(|(rate, gross)| {
            let s = money::split_gross(*gross, *rate);
            (*rate, s.net, s.vat)
        })
        .collect();
    let other_tax: Cents = other_rates.iter().map(|o| o.2).sum();
    let kz45_net: Cents = not_taxable
        .iter()
        .map(|((_, rate), gross)| money::split_gross(*gross, *rate).net)
        .sum();
    Ustva {
        period,
        kz81_euros,
        kz81_tax_cents: kz81_tax,
        other_rates,
        kz45_euros: money::whole_euros(kz45_net),
        kz21_euros: money::whole_euros(kz21_net),
        kz46_euros: p.kz46_euros,
        kz47_cents: p.kz47_cents,
        kz84_euros: p.kz84_euros,
        kz85_cents: p.kz85_cents,
        kz89_euros: p.kz89_euros,
        kz89_tax_cents: p.kz89_tax_cents,
        kz61_cents: p.kz61_cents,
        kz66_cents: p.kz66_cents,
        kz67_cents: p.kz67_cents,
        kz39_cents: special_prepayment,
        kz83_cents: kz81_tax + other_tax + p.kz47_cents + p.kz85_cents + p.kz89_tax_cents
            - p.kz66_cents
            - p.kz61_cents
            - p.kz67_cents
            - special_prepayment,
        booked_vat_cents: booked,
        entries: mine.len(),
    }
}

/// The rate of Kz 81 (19 %).
const KZ81_RATE: u32 = 190;

fn within(e: &Entry, from: Day, to: Day) -> bool {
    from <= e.day && e.day <= to
}

/// One line of the OSS return's Part 2: a member state and a rate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssLine {
    pub country: Country,
    pub rate_permille: u32,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    /// The sum of the entries' own VAT (the gross method's difference to it is rounding).
    pub booked_vat_cents: Cents,
    pub entries: usize,
}

/// A correction of an earlier quarter (Part 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssCorrection {
    pub country: Country,
    pub period: Quarter,
    /// The change of that quarter's VAT for that member state (negative for reversals).
    pub delta_vat_cents: Cents,
    /// What was declared for it so far (the CSV needs it); `None` when unknown.
    pub declared_before_cents: Option<Cents>,
    pub corrected_cents: Option<Cents>,
}

/// A member state's balance (Part 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssBalance {
    pub country: Country,
    pub vat_cents: Cents,
}

/// The OSS return of a quarter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OssReturn {
    pub quarter: Quarter,
    pub lines: Vec<OssLine>,
    pub corrections: Vec<OssCorrection>,
    pub balances: Vec<OssBalance>,
    /// Part 5: the sum of the positive balances, the amount to pay.
    pub total_vat_cents: Cents,
    /// Nothing sold and nothing corrected: a nil return is still due.
    pub nil: bool,
}

/// The VAT declared for a member state and quarter so far: the filed return's line plus every
/// correction filed for it since (`tax_filings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Declared {
    pub country: Country,
    pub quarter: Quarter,
    pub vat_cents: Cents,
}

/// The OSS return of `quarter` from `entries` and what was declared before.
#[must_use]
pub fn oss(entries: &[Entry], quarter: Quarter, declared: &[Declared]) -> OssReturn {
    // Part 2: (gross, booked VAT, entries) per member state and rate; Part 3: gross per member
    // state, corrected quarter and rate
    let mut part2: BTreeMap<(Country, u32), (Cents, Cents, usize)> = BTreeMap::new();
    let mut part3: BTreeMap<(Country, Quarter, u32), Cents> = BTreeMap::new();
    let ours = entries
        .iter()
        .filter(|e| e.scheme == Scheme::Oss && e.quarter == quarter);
    for e in ours {
        match e.corrects_period {
            None => {
                let x = part2.entry((e.country, e.rate_permille)).or_default();
                x.0 += e.gross;
                x.1 += e.vat;
                x.2 += 1;
            }
            Some(p) => *part3.entry((e.country, p, e.rate_permille)).or_default() += e.gross,
        }
    }
    let lines: Vec<OssLine> = part2
        .into_iter()
        .filter(|(_, (gross, _, _))| *gross != 0)
        .map(|((country, rate), (gross, booked, n))| {
            let s = money::split_gross(gross, rate);
            OssLine {
                country,
                rate_permille: rate,
                gross_cents: gross,
                net_cents: s.net,
                vat_cents: s.vat,
                booked_vat_cents: booked,
                entries: n,
            }
        })
        .collect();
    let mut deltas: BTreeMap<(Country, Quarter), Cents> = BTreeMap::new();
    for ((country, period, rate), gross) in part3 {
        *deltas.entry((country, period)).or_default() += money::vat_in_gross(gross, rate);
    }
    let corrections: Vec<OssCorrection> = deltas
        .into_iter()
        .filter(|(_, delta)| *delta != 0)
        .map(|(key, delta)| correction(key, delta, declared))
        .collect();
    let mut balance: BTreeMap<Country, Cents> = BTreeMap::new();
    for l in &lines {
        *balance.entry(l.country).or_default() += l.vat_cents;
    }
    for c in &corrections {
        *balance.entry(c.country).or_default() += c.delta_vat_cents;
    }
    let balances: Vec<OssBalance> = balance
        .into_iter()
        .map(|(country, vat_cents)| OssBalance { country, vat_cents })
        .collect();
    let total_vat_cents: Cents = balances.iter().map(|b| b.vat_cents.max(0)).sum();
    OssReturn {
        quarter,
        nil: lines.is_empty() && corrections.is_empty(),
        lines,
        corrections,
        balances,
        total_vat_cents,
    }
}

fn correction(
    (country, period): (Country, Quarter),
    delta: Cents,
    declared: &[Declared],
) -> OssCorrection {
    let known: Vec<Cents> = declared
        .iter()
        .filter(|x| x.country == country && x.quarter == period)
        .map(|x| x.vat_cents)
        .collect();
    let before = (!known.is_empty()).then(|| known.iter().sum::<Cents>());
    OssCorrection {
        country,
        period,
        delta_vat_cents: delta,
        declared_before_cents: before,
        corrected_cents: before.map(|b| b + delta),
    }
}

/// The BZSt portal's import file (CSV `#v2.0`, TAX-PLAN.md §9): `1,<country>` and its `2,...`
/// lines, then the `6,...` corrections. An error says why it can't be written (a correction
/// without the figures filed before, a negative line).
pub fn oss_csv(r: &OssReturn) -> Result<String, String> {
    let mut out = String::from("#v2.0\n");
    let mut last: Option<Country> = None;
    for l in &r.lines {
        let code = country::oss_code(l.country);
        if l.net_cents < 0 || l.vat_cents < 0 {
            let rate = money::rate_text(l.rate_permille);
            return Err(format!("the line {code} {rate} is negative"));
        }
        if last != Some(l.country) {
            out.push_str(&format!("1,{code}\n"));
            last = Some(l.country);
        }
        let rate = money::rate_text(l.rate_permille);
        let (net, vat) = (money::euros(l.net_cents), money::euros(l.vat_cents));
        out.push_str(&format!("2,{code},STANDARD,{rate},{net},{vat}\n"));
    }
    for c in &r.corrections {
        let (country, period) = (c.country, c.period);
        let (Some(before), Some(after)) = (c.declared_before_cents, c.corrected_cents) else {
            return Err(format!("no figures filed for {country} {period}"));
        };
        if after < 0 {
            return Err(format!("correction of {country} {period} below zero"));
        }
        let code = country::oss_code(c.country);
        let (year, q) = (c.period.year, c.period.q);
        let (before, after) = (money::euros(before), money::euros(after));
        out.push_str(&format!("6,{code},{year},{q},{before},{after}\n"));
    }
    Ok(out)
}

/// A ZM line: an EU business's VAT ID and our net services to it in the quarter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZmLine {
    pub vat_id: String,
    pub net_cents: Cents,
    pub entries: usize,
}

/// The ZM lines of `quarter`: reverse-charge entries by VAT ID.
#[must_use]
pub fn zm(entries: &[Entry], quarter: Quarter) -> Vec<ZmLine> {
    let mut by_id: BTreeMap<String, (Cents, usize)> = BTreeMap::new();
    let rc = Scheme::ReverseCharge;
    let ours = entries
        .iter()
        .filter(|e| e.scheme == rc && e.quarter == quarter);
    for e in ours {
        let id = e.vat_id.as_deref().unwrap_or_default();
        let id: String = id.chars().filter(|c| !c.is_whitespace()).collect();
        let x = by_id.entry(id.to_ascii_uppercase()).or_default();
        x.0 += e.net;
        x.1 += 1;
    }
    by_id
        .into_iter()
        .map(|(vat_id, (net_cents, entries))| ZmLine {
            vat_id,
            net_cents,
            entries,
        })
        .collect()
}

/// The cross-border EU B2C totals of `year` and the year before (the thresholds' count,
/// [`booking::cross_border_net`]).
#[must_use]
pub fn threshold_totals(entries: &[Entry], year: i64) -> YearTotals {
    let sum = |y: i64| -> Cents {
        entries
            .iter()
            .filter(|e| e.day.year() == y)
            .map(booking::cross_border_net)
            .sum()
    };
    YearTotals {
        previous: sum(year - 1),
        current: sum(year),
    }
}

/// The net sales per country outside the EU VAT area between `from` and `to` (for the non-EU
/// thresholds, [`crate::foreign`]), by country.
#[must_use]
pub fn non_eu_sales(entries: &[Entry], from: Day, to: Day) -> Vec<(Country, Cents)> {
    let mut by: BTreeMap<Country, Cents> = BTreeMap::new();
    let ours = entries
        .iter()
        .filter(|e| matches!(e.scheme, Scheme::NonEu | Scheme::Registered) && within(e, from, to));
    for e in ours {
        *by.entry(e.country).or_default() += e.net;
    }
    by.into_iter().collect()
}

/// Every booked net between `from` and `to` (Switzerland's worldwide turnover).
#[must_use]
pub fn turnover(entries: &[Entry], from: Day, to: Day) -> Cents {
    entries
        .iter()
        .filter(|e| within(e, from, to))
        .map(|e| e.net)
        .sum()
}

/// Sums by month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonthSum {
    pub month: Month,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub sales: usize,
    pub reversals: usize,
}

/// Sums by country and scheme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CountrySum {
    pub country: Country,
    pub scheme: Scheme,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub sales: usize,
    pub reversals: usize,
}

/// A period's bookings at a glance (`finance summary`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub from: Day,
    pub to: Day,
    pub months: Vec<MonthSum>,
    pub countries: Vec<CountrySum>,
    pub gross_cents: Cents,
    pub net_cents: Cents,
    pub vat_cents: Cents,
    pub sales: usize,
    pub reversals: usize,
    /// Entries whose evidence resolution needs the advisor's look (TAX-PLAN.md §3).
    pub review: usize,
    /// Entries with an item naming another country.
    pub conflicts: usize,
}

/// The bookings between `from` and `to`, by month and by country (the entries' own amounts).
#[must_use]
pub fn summary(entries: &[Entry], from: Day, to: Day) -> Summary {
    let mine: Vec<&Entry> = entries.iter().filter(|e| within(e, from, to)).collect();
    let mut months: BTreeMap<Month, Sums> = BTreeMap::new();
    let mut countries: BTreeMap<(Country, Scheme), Sums> = BTreeMap::new();
    let mut all = Sums::default();
    for e in &mine {
        months.entry(e.month).or_default().add(e);
        countries.entry((e.country, e.scheme)).or_default().add(e);
        all.add(e);
    }
    let sales_only = || mine.iter().filter(|e| e.kind != Kind::Reversal);
    Summary {
        from,
        to,
        months: months
            .into_iter()
            .map(|(month, s)| MonthSum {
                month,
                gross_cents: s.gross,
                net_cents: s.net,
                vat_cents: s.vat,
                sales: s.sales,
                reversals: s.reversals,
            })
            .collect(),
        countries: countries
            .into_iter()
            .map(|((country, scheme), s)| CountrySum {
                country,
                scheme,
                gross_cents: s.gross,
                net_cents: s.net,
                vat_cents: s.vat,
                sales: s.sales,
                reversals: s.reversals,
            })
            .collect(),
        gross_cents: all.gross,
        net_cents: all.net,
        vat_cents: all.vat,
        sales: all.sales,
        reversals: all.reversals,
        review: sales_only().filter(|e| e.rule.needs_review()).count(),
        conflicts: sales_only().filter(|e| e.conflict).count(),
    }
}

/// Running sums of entries.
#[derive(Default)]
struct Sums {
    gross: Cents,
    net: Cents,
    vat: Cents,
    sales: usize,
    reversals: usize,
}

impl Sums {
    fn add(&mut self, e: &Entry) {
        self.gross += e.gross;
        self.net += e.net;
        self.vat += e.vat;
        if e.kind == Kind::Reversal {
            self.reversals += 1;
        } else {
            self.sales += 1;
        }
    }
}

#[cfg(test)]
#[path = "tests/returns_tests.rs"]
mod tests;
