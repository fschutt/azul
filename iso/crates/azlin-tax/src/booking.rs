//! Booking a payment event (PRICES.md §18, §18, §21): a paid event with its checkout's facts and
//! evidence becomes a journal entry with its scheme, country, rate, split and periods; a reversal
//! becomes the mirrored entry.
//!
//! The entries come out unsealed (`seq` 0, no hashes); the caller seals them in order
//! ([`crate::journal::seal`]).

use serde::{Deserialize, Serialize};

use crate::country::{self, Country, VatArea};
use crate::day::Day;
use crate::evidence::{self, Evidence};
pub use crate::journal::Charged;
use crate::journal::{Entry, Kind, Scheme};
use crate::money::{self, Cents};
use crate::rates;
use crate::threshold::{self, YearTotals};

/// A paid event with its checkout's facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaleInput {
    pub day: Day,
    /// [`Kind::Sale`], or [`Kind::VoucherSale`] for a country-bound voucher.
    pub kind: Kind,
    pub checkout_id: String,
    pub event_id: Option<i64>,
    pub provider: Option<String>,
    pub method: Option<String>,
    pub provider_ref: Option<String>,
    /// The euros: the charged amount, or for a payment in another currency the euros its
    /// provider settled it for.
    pub gross: Cents,
    pub tier: String,
    pub months: i64,
    pub evidence: Evidence,
    /// A business buyer's VAT ID; `None` for consumers (everyone without one, PRICES.md §17).
    pub business_vat_id: Option<String>,
    /// The reference of the VIES check that confirmed `business_vat_id`. Reverse charge needs
    /// it: an ID nobody confirmed is booked as the consumer's sale it may be, with its VAT
    /// (TESTREVIEW27 booking_tests.rs:128: any string with an EU prefix was booked at 0 %).
    #[serde(default)]
    pub vat_id_confirmed: Option<String>,
    /// What the payer was charged, when that was not euros.
    #[serde(default)]
    pub charged: Option<Charged>,
}

/// What a booking depends on besides the sale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Context {
    /// The day the OSS registration took effect (PRICES.md §18); `None`: the EUR 10,000
    /// threshold applies.
    pub oss_since: Option<Day>,
    /// The cross-border EU B2C totals before this sale.
    pub totals: YearTotals,
}

/// Books a sale (PRICES.md §18 table): a German buyer or one under the threshold at German VAT,
/// another EU consumer at that member state's rate through the OSS, an EU business with a VAT ID
/// by reverse charge, everyone else outside German VAT.
#[must_use]
pub fn book_sale(s: &SaleInput, ctx: &Context) -> Entry {
    book_sale_with(s, ctx, &[])
}

/// [`book_sale`] for a seller registered in the jurisdictions outside the EU of `registered`
/// (`(country, rate per mille)`, `crate::jurisdictions`): a consumer there pays that VAT inside
/// the uniform price.
#[must_use]
pub fn book_sale_with(s: &SaleInput, ctx: &Context, registered: &[(Country, u32)]) -> Entry {
    let one_item = threshold::one_item_allowed(&ctx.totals);
    let resolution = evidence::resolve(&s.evidence, one_item);
    let de_rate = rates::standard_rate(Country::DE, s.day).unwrap_or(190);
    let business = s
        .business_vat_id
        .as_deref()
        .and_then(normalize_vat_id)
        .and_then(|id| {
            let country = vat_id_country(&id)?;
            Some((id, country))
        })
        // a business is booked as one only once VIES confirmed its ID, a German one included
        // (REVIEW28 T2-3: free text starting "de" was booked as a German business at 19 %, in a
        // journal that cannot be corrected); until then it is the consumer its evidence says
        // (the price is the same)
        .filter(|_| s.vat_id_confirmed.is_some());
    let mut entry = match &business {
        Some((_, c)) if *c == Country::DE => unsealed(s, *c, Scheme::Domestic, de_rate),
        Some((_, c)) => unsealed(s, *c, Scheme::ReverseCharge, 0),
        None => consumer(s, ctx, resolution.country, de_rate, registered),
    };
    entry.vat_id = business.map(|(id, _)| id);
    entry.rule = resolution.rule;
    entry.conflict = resolution.conflict;
    entry
}

/// A consumer's sale in `country` (PRICES.md §18): Germany, another member state (under the
/// threshold at German VAT, else through the OSS), or outside the EU VAT area. Without any
/// evidence it is booked in Germany, for review.
fn consumer(
    s: &SaleInput,
    ctx: &Context,
    country: Option<Country>,
    de_rate: u32,
    registered: &[(Country, u32)],
) -> Entry {
    let Some(country) = country else {
        return unsealed(s, Country::DE, Scheme::Domestic, de_rate);
    };
    match country::vat_area(country) {
        VatArea::Eu(ms) if ms == Country::DE => unsealed(s, ms, Scheme::Domestic, de_rate),
        VatArea::Eu(ms) => {
            let oss = ctx.oss_since.is_some_and(|since| since <= s.day);
            let home_net = money::split_gross(s.gross, de_rate).net;
            if threshold::home_taxed(&ctx.totals, home_net, oss) {
                unsealed(s, ms, Scheme::Domestic, de_rate)
            } else {
                let rate = rates::standard_rate(ms, s.day).unwrap_or(de_rate);
                unsealed(s, ms, Scheme::Oss, rate)
            }
        }
        VatArea::Outside => match registered.iter().find(|(c, _)| *c == country) {
            Some((_, rate)) => unsealed(s, country, Scheme::Registered, *rate),
            None => unsealed(s, country, Scheme::NonEu, 0),
        },
    }
}

/// Books the reversal of (part of) `sale` on `day`: `amount` is the reversed gross, at most the
/// sale's; the entry mirrors the sale's country, scheme and rate. A reversal of an OSS sale of an
/// earlier quarter names that quarter (`corrects_period`, OSS Part 3); a domestic one is corrected
/// in the period of the reversal (§ 17 UStG).
#[must_use]
pub fn book_reversal(
    sale: &Entry,
    day: Day,
    amount: Cents,
    event_id: Option<i64>,
    provider_ref: Option<String>,
) -> Entry {
    book_reversal_in(sale, day, amount, None, event_id, provider_ref)
}

/// [`book_reversal`] of a sale that may be in another currency: `amount` is in the sale's charged
/// currency, `eur` the euros the provider took back for it (a refund's balance transaction). Without
/// them the reversal takes the sale's own euros in proportion, so a full refund cancels its sale
/// exactly.
#[must_use]
pub fn book_reversal_in(
    sale: &Entry,
    day: Day,
    amount: Cents,
    eur: Option<Cents>,
    event_id: Option<i64>,
    provider_ref: Option<String>,
) -> Entry {
    let none = Reversed::default();
    book_reversal_after(sale, none, day, amount, eur, event_id, provider_ref)
}

/// What reversals took back of a sale already: euros, and cents of its charged currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reversed {
    pub euros: Cents,
    pub charged: Cents,
}

/// [`book_reversal_in`] of a sale of which `before` was reversed already (a refund, then a
/// chargeback of the same payment; an event recorded twice): all of a sale's reversals together
/// take back at most the sale, in euros and in its charged currency. A reversal of a sale that is
/// all reversed is booked at zero, so the journal still books its event once.
#[must_use]
pub fn book_reversal_after(
    sale: &Entry,
    before: Reversed,
    day: Day,
    amount: Cents,
    eur: Option<Cents>,
    event_id: Option<i64>,
    provider_ref: Option<String>,
) -> Entry {
    let left_euros = (sale.gross.abs() - before.euros.abs()).max(0);
    let (euros, charged) = match &sale.charged {
        Some(c) => {
            let left = (c.gross.abs() - before.charged.abs()).max(0);
            let reversed = amount.abs().min(left);
            let in_proportion = || {
                let num = i128::from(sale.gross.abs()) * i128::from(reversed);
                money::div_round(num, i128::from(c.gross.abs()).max(1)) as Cents
            };
            let euros = eur.map_or_else(in_proportion, Cents::abs).min(left_euros);
            let charged = Charged {
                currency: c.currency.clone(),
                gross: -reversed,
            };
            (euros, Some(charged))
        }
        None => (amount.abs().min(left_euros), None),
    };
    let split = money::split_gross(-euros, sale.rate_permille);
    let earlier = sale.scheme == Scheme::Oss && sale.quarter != day.quarter();
    Entry {
        seq: 0,
        day,
        kind: Kind::Reversal,
        checkout_id: sale.checkout_id.clone(),
        event_id,
        provider: sale.provider.clone(),
        method: sale.method.clone(),
        provider_ref: provider_ref.or_else(|| sale.provider_ref.clone()),
        country: sale.country,
        scheme: sale.scheme,
        rate_permille: sale.rate_permille,
        gross: split.gross,
        net: split.net,
        vat: split.vat,
        month: day.month(),
        quarter: day.quarter(),
        corrects_period: earlier.then_some(sale.quarter),
        evidence: sale.evidence,
        rule: sale.rule,
        conflict: sale.conflict,
        service: sale.service.clone(),
        vat_id: sale.vat_id.clone(),
        charged,
        prev_hash: String::new(),
        hash: String::new(),
    }
}

/// The receipt's line: `Azlin Storage 1TB, 12 months`; `Azlin credits` for a top-up (azlin-token's
/// tier `credits`).
#[must_use]
pub fn service_text(tier: &str, months: i64) -> String {
    if tier == "credits" {
        return "Azlin credits".to_string();
    }
    match months {
        n if n <= 0 => format!("Azlin Storage {tier}"),
        1 => format!("Azlin Storage {tier}, 1 month"),
        n => format!("Azlin Storage {tier}, {n} months"),
    }
}

/// What an entry adds to the cross-border EU B2C totals of the thresholds: its net, for a consumer
/// in another member state; nothing otherwise.
#[must_use]
pub fn cross_border_net(e: &Entry) -> Cents {
    let consumer = matches!(e.scheme, Scheme::Domestic | Scheme::Oss);
    if consumer && e.country != Country::DE && country::is_member_state(e.country) {
        e.net
    } else {
        0
    }
}

/// A VAT ID as the books keep it: whitespace, dots and hyphens out, upper case. `None` unless two
/// letters follow by 2 to 12 letters or digits (4 to 14 characters in all) with at least two
/// digits among them (every member state's number has digits, Romania's as few as two; a word like
/// "demo" is no ID): free text is no VAT ID (REVIEW28 T2-3). Whether the ID exists is VIES's to
/// say, not this.
#[must_use]
pub fn normalize_vat_id(raw: &str) -> Option<String> {
    if raw.len() > 64 {
        return None;
    }
    let id: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '.' | '-'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let b = id.as_bytes();
    ((4..=14).contains(&b.len())
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..].iter().all(u8::is_ascii_alphanumeric)
        && b[2..].iter().filter(|c| c.is_ascii_digit()).count() >= 2)
        .then_some(id)
}

/// The member state of an EU VAT ID: its two-letter prefix (`EL` is Greece); `None` when the
/// prefix is no member state. (Whether the ID is valid is the VIES check's, not this.)
#[must_use]
pub fn vat_id_country(vat_id: &str) -> Option<Country> {
    let c = Country::parse(vat_id.trim().get(0..2)?)?;
    country::is_member_state(c).then_some(c)
}

fn unsealed(s: &SaleInput, country: Country, scheme: Scheme, rate: u32) -> Entry {
    let split = money::split_gross(s.gross, rate);
    Entry {
        seq: 0,
        day: s.day,
        kind: s.kind,
        checkout_id: s.checkout_id.clone(),
        event_id: s.event_id,
        provider: s.provider.clone(),
        method: s.method.clone(),
        provider_ref: s.provider_ref.clone(),
        country,
        scheme,
        rate_permille: rate,
        gross: split.gross,
        net: split.net,
        vat: split.vat,
        month: s.day.month(),
        quarter: s.day.quarter(),
        corrects_period: None,
        evidence: s.evidence,
        rule: evidence::Rule::NoEvidence,
        conflict: false,
        service: service_text(&s.tier, s.months),
        vat_id: None,
        charged: s.charged.clone(),
        prev_hash: String::new(),
        hash: String::new(),
    }
}

#[cfg(test)]
#[path = "tests/booking_tests.rs"]
mod tests;
