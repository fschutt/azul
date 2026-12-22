//! Sales in other currencies in the returns: the euros a return declares for
//! them at the rates § 16 (6) UStG names, while the books keep the euros the provider settled.
//!
//! - **OSS** (§ 16 (6) S. 4/5 UStG for §§ 18i-18k): the ECB's rate of the last day of the tax
//!   period, or of the next day the ECB published one. A correction of an earlier quarter is read
//!   at that quarter's rate, so a full refund cancels its sale in euros too.
//! - **UStVA** (§ 16 (6) S. 1/2): the BMF's monthly average of the month of the supply. The BMF
//!   publishes the mean of the ECB's daily reference rates of the month rounded to the ECB's own
//!   decimals (checked against its table for 2026), so it is computed from the ECB's days.
//! - **No published rate** (a currency neither the ECB nor the BMF quotes): the euros the
//!   provider settled, which is the day rate by bank notice of S. 3 and needs the tax office's
//!   permission; such entries are listed.
//!
//! The rates come in as data (`azctl finance` reads the ECB's files when a return is made);
//! nothing here reads a clock or the network.

use std::collections::BTreeMap;

use azul_pay_methods::currency::{convert_minor, EcbDay, EcbQuote, ECB_RATES, MICRO};
use serde::Serialize;

use crate::day::{Day, Month};
use crate::journal::{Entry, Scheme};
use crate::money;

/// The ECB's daily reference rates by day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EcbDays {
    pub days: BTreeMap<Day, BTreeMap<String, EcbQuote>>,
}

/// How far after a period's last day the next publication is looked for: past a week of
/// holidays nothing is the next publication.
const NEXT_PUBLICATION_DAYS: i64 = 10;

impl EcbDays {
    /// The days of parsed ECB files (`azul_pay_methods::currency::parse_ecb`).
    pub fn from_parsed(days: &[EcbDay]) -> Result<EcbDays, String> {
        let mut out = EcbDays::default();
        for d in days {
            let day = Day::parse(&d.date).ok_or_else(|| format!("the ECB day `{}`", d.date))?;
            out.days
                .entry(day)
                .or_default()
                .extend(d.rates.iter().map(|(c, q)| (c.clone(), *q)));
        }
        Ok(out)
    }

    /// The rate of `currency` on `day`, or on the next day the ECB published one.
    pub fn on_or_after(&self, day: Day, currency: &str) -> Option<(Day, EcbQuote)> {
        self.days
            .range(day..=day.plus(NEXT_PUBLICATION_DAYS))
            .find_map(|(d, rates)| rates.get(currency).map(|q| (*d, *q)))
    }

    /// The BMF's monthly average of `currency` for `month`: the mean of the ECB's rates of its
    /// days, rounded half up to the decimals the ECB gives that currency.
    pub fn monthly(&self, month: Month, currency: &str) -> Option<EcbQuote> {
        let quotes: Vec<EcbQuote> = self
            .days
            .range(month.first_day()..=month.last_day())
            .filter_map(|(_, rates)| rates.get(currency).copied())
            .collect();
        let decimals = quotes.first()?.decimals;
        let n = i128::try_from(quotes.len()).ok()?;
        let sum: i128 = quotes.iter().map(|q| i128::from(q.per_eur_micro)).sum();
        let step = 10_i128.checked_pow(6_u32.checked_sub(decimals)?)?;
        let mean = money::div_round(sum, n);
        let rounded = money::div_round(mean, step).checked_mul(step)?;
        Some(EcbQuote {
            per_eur_micro: i64::try_from(rounded).ok()?,
            decimals,
        })
    }
}

/// A rate a return was converted with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UsedRate {
    pub currency: String,
    /// `ecb_period_end` or `bmf_monthly_average`.
    pub rule: &'static str,
    /// The ECB day, or the month (`2026-10`).
    pub at: String,
    pub per_eur_micro: i64,
}

/// The journal as a return declares it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VatView {
    /// The entries with their euros at the law's rates; a euro entry as it is.
    pub entries: Vec<Entry>,
    /// What could not be converted and why: a return with any is not filed.
    pub missing: Vec<String>,
    /// The entries (by `seq`) declared at their provider's euros because no rate is published
    /// for their currency (§ 16 (6) S. 3 UStG: the tax office's permission).
    pub by_settlement: Vec<i64>,
    /// The rates used, once each.
    pub rates: Vec<UsedRate>,
}

/// `entries` with every entry charged in another currency converted at the rate its return names
/// (the module's rules); its `charged` amount stays.
#[must_use]
pub fn vat_view(entries: &[Entry], ecb: &EcbDays) -> VatView {
    let mut view = VatView::default();
    for e in entries {
        let Some(charged) = &e.charged else {
            view.entries.push(e.clone());
            continue;
        };
        let cur = charged.currency.as_str();
        let (rate, used) = if e.scheme == Scheme::Oss {
            let period = e.corrects_period.unwrap_or(e.quarter);
            let last = period.last_day();
            match ecb.on_or_after(last, cur) {
                Some((day, q)) => (
                    Some(q.per_eur_micro),
                    Some(("ecb_period_end", day.to_string(), q.per_eur_micro)),
                ),
                None => {
                    view.missing.push(format!(
                        "entry {}: no ECB rate for {cur} on {last} or the days after (OSS {period})",
                        e.seq
                    ));
                    view.entries.push(e.clone());
                    continue;
                }
            }
        } else {
            match ecb.monthly(e.month, cur) {
                Some(q) => (
                    Some(q.per_eur_micro),
                    Some(("bmf_monthly_average", e.month.to_string(), q.per_eur_micro)),
                ),
                None if published(ecb, cur) => {
                    view.missing.push(format!(
                        "entry {}: no ECB rates for {cur} in {}",
                        e.seq, e.month
                    ));
                    view.entries.push(e.clone());
                    continue;
                }
                // no official rate exists for it: the provider's euros stand
                None => (None, None),
            }
        };
        let Some(rate) = rate else {
            view.by_settlement.push(e.seq);
            view.entries.push(e.clone());
            continue;
        };
        let Some(gross) = convert_minor(charged.gross, cur, rate, "EUR", MICRO) else {
            view.missing.push(format!(
                "entry {}: {cur} {} does not convert",
                e.seq, charged.gross
            ));
            view.entries.push(e.clone());
            continue;
        };
        if let Some((rule, at, per_eur_micro)) = used {
            let seen = view
                .rates
                .iter()
                .any(|r| r.currency == cur && r.rule == rule && r.at == at);
            if !seen {
                view.rates.push(UsedRate {
                    currency: cur.to_string(),
                    rule,
                    at,
                    per_eur_micro,
                });
            }
        }
        let split = money::split_gross(gross, e.rate_permille);
        let mut converted = e.clone();
        converted.gross = split.gross;
        converted.net = split.net;
        converted.vat = split.vat;
        view.entries.push(converted);
    }
    view
}

/// Whether the ECB publishes `currency` (and so the BMF averages it): such a currency needs its
/// rates, one it never quotes has none to need.
fn published(ecb: &EcbDays, currency: &str) -> bool {
    ECB_RATES.iter().any(|(c, _)| *c == currency)
        || ecb.days.values().any(|rates| rates.contains_key(currency))
}
