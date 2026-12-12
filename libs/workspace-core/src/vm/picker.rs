//! The rows of the "Get a server" page: the offers of the providers the user can order from,
//! filtered by what the user wants, sorted, and marked with what is worth knowing before the order.
//!
//! No call is made here. The page asks each provider for its catalog (in a worker), gives the
//! offers to [`pick`], and draws the rows. Each row carries the facts of its provider
//! ([`super::facts`]) so that port 25, the reverse name and the tax are in front of the user
//! before the confirmation sheet.
//!
//! Prices of different currencies are compared with the rough rates of [`APPROX_EUR`]. They are
//! used to sort and to mark the cheapest row, and for nothing else: a price on the screen and in
//! the confirmation is always the provider's own, in the provider's own currency.

use super::{
    facts::{facts_of, MailFit, ProviderFacts},
    model::{Offer, ProviderId, Stock},
};
use crate::registrar::Money;

/// The most rows the page draws. The rest is counted in [`Picked::hidden`] and the user narrows
/// the filter.
pub const MAX_ROWS: usize = 40;

/// What a currency is worth in euros, roughly, in millionths: for sorting only. A currency that is
/// not here sorts last and is never marked cheapest.
pub static APPROX_EUR: [(&str, u64); 3] = [("EUR", 1_000_000), ("USD", 900_000), ("GBP", 1_150_000)];

/// The countries of Europe the providers here have places in: the "Europe" preset of the filter.
pub static EUROPE: [&str; 24] = [
    "AT", "BE", "BG", "CH", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "GB", "GR", "HR", "HU", "IE", "IT", "LT", "NL", "NO", "PL", "RO", "SE", "SK",
];

/// How the rows are ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// The lowest price first (see [`APPROX_EUR`]).
    Cheapest,
    /// By provider in the order the app prefers them, then by price.
    Provider,
    /// By country and city, then by price.
    Place,
}

/// What the user wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wish {
    /// Only these providers; empty means all.
    pub providers: Vec<ProviderId>,
    /// Only these countries (two capital letters); empty means all. A place with no known country
    /// stays in the list.
    pub countries: Vec<String>,
    /// At least this much memory, in MB.
    pub min_memory_mb: u32,
    /// Leave out what is out of stock.
    pub hide_out_of_stock: bool,
    pub sort: Sort,
}

impl Default for Wish {
    fn default() -> Wish {
        Wish { providers: Vec::new(), countries: Vec::new(), min_memory_mb: 1024, hide_out_of_stock: false, sort: Sort::Cheapest }
    }
}

/// What a row is marked with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// The lowest price of all rows that can be ordered.
    Cheapest,
    /// The lowest price of the rows with at least 2 GB where port 25 can be opened.
    Recommended,
    /// The provider says it is out of stock here.
    OutOfStock,
    /// The server cannot send mail by itself at this provider.
    NoMail,
}

/// One row of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub offer: Offer,
    pub badges: Vec<Badge>,
    pub facts: &'static ProviderFacts,
    /// The price in euros, roughly: for sorting.
    pub approx_eur: Option<u64>,
}

/// What [`pick`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    pub rows: Vec<Row>,
    /// Rows that fit the wish and were cut off at [`MAX_ROWS`].
    pub hidden: usize,
    /// Offers the wish left out because they are out of stock.
    pub left_out_of_stock: usize,
}

/// The price of an offer in euros, roughly, in millionths.
#[must_use]
pub fn approx_eur(offer: &Offer) -> Option<u64> {
    let (_, rate) = APPROX_EUR.iter().find(|(c, _)| *c == offer.price.currency)?;
    Some(offer.price.monthly.micros().saturating_mul(*rate) / 1_000_000)
}

/// Where a provider stands in the order the app prefers: the API providers first, in their order.
fn rank(provider: ProviderId) -> usize {
    super::model::API_PROVIDERS.iter().position(|p| *p == provider).unwrap_or(super::model::API_PROVIDERS.len())
}

/// Whether an offer can be ordered from the picker: not known to be out of stock.
fn orderable(offer: &Offer) -> bool {
    offer.stock != Stock::OutOfStock
}

/// The rows for `offers` and `wish`. The input is never changed; the same offers and the same wish
/// always give the same rows.
#[must_use]
pub fn pick(offers: &[Offer], wish: &Wish) -> Picked {
    let mut left_out_of_stock = 0;
    let mut rows: Vec<Row> = Vec::new();
    for offer in offers {
        if !wish.providers.is_empty() && !wish.providers.contains(&offer.provider) {
            continue;
        }
        if !wish.countries.is_empty() && !offer.region.country.is_empty() && !wish.countries.iter().any(|c| c == &offer.region.country) {
            continue;
        }
        if offer.size.memory_mb < wish.min_memory_mb {
            continue;
        }
        if wish.hide_out_of_stock && !orderable(offer) {
            left_out_of_stock += 1;
            continue;
        }
        rows.push(Row { offer: offer.clone(), badges: Vec::new(), facts: facts_of(offer.provider), approx_eur: approx_eur(offer) });
    }
    let by_price = |a: &Row, b: &Row| match (a.approx_eur, b.approx_eur) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    };
    let tie = |a: &Row, b: &Row| a.offer.region.id.cmp(&b.offer.region.id).then_with(|| a.offer.size.id.cmp(&b.offer.size.id));
    match wish.sort {
        Sort::Cheapest => rows.sort_by(|a, b| by_price(a, b).then_with(|| rank(a.offer.provider).cmp(&rank(b.offer.provider))).then_with(|| tie(a, b))),
        Sort::Provider => rows.sort_by(|a, b| rank(a.offer.provider).cmp(&rank(b.offer.provider)).then_with(|| by_price(a, b)).then_with(|| tie(a, b))),
        Sort::Place => rows.sort_by(|a, b| a.offer.region.country.cmp(&b.offer.region.country).then_with(|| a.offer.region.city.cmp(&b.offer.region.city)).then_with(|| by_price(a, b)).then_with(|| rank(a.offer.provider).cmp(&rank(b.offer.provider))).then_with(|| tie(a, b))),
    }
    mark(&mut rows);
    let hidden = rows.len().saturating_sub(MAX_ROWS);
    rows.truncate(MAX_ROWS);
    Picked { rows, hidden, left_out_of_stock }
}

/// The badges: on all rows before the cut, so that "cheapest" does not depend on the cut.
fn mark(rows: &mut [Row]) {
    let cheapest = rows.iter().enumerate().filter(|(_, r)| orderable(&r.offer) && r.approx_eur.is_some()).min_by_key(|(_, r)| r.approx_eur).map(|(i, _)| i);
    let recommended = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| orderable(&r.offer) && r.approx_eur.is_some() && r.offer.size.memory_mb >= 2048 && r.facts.mail_fit() != MailFit::Cannot)
        .min_by_key(|(_, r)| r.approx_eur)
        .map(|(i, _)| i);
    for (at, row) in rows.iter_mut().enumerate() {
        if Some(at) == cheapest {
            row.badges.push(Badge::Cheapest);
        }
        if Some(at) == recommended {
            row.badges.push(Badge::Recommended);
        }
        if !orderable(&row.offer) {
            row.badges.push(Badge::OutOfStock);
        }
        if row.facts.mail_fit() == MailFit::Cannot {
            row.badges.push(Badge::NoMail);
        }
    }
}

/// The cheapest price of one provider's offers, as the user would read it, for the provider card.
#[must_use]
pub fn cheapest_of(offers: &[Offer], provider: ProviderId) -> Option<(Money, String)> {
    offers.iter().filter(|o| o.provider == provider && orderable(o)).min_by_key(|o| approx_eur(o).unwrap_or(u64::MAX)).map(|o| (o.price.monthly, o.price.currency.clone()))
}

#[cfg(test)]
#[path = "picker_test.rs"]
mod picker_test;
