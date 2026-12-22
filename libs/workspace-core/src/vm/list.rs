//! The provider list of "Get a server": one line per provider with its two lights for the role of
//! the server, the way the app orders there, and the stock as a badge of its own.
//!
//! The list is data. The role is a parameter ([`Role`]): the same function serves the mail server,
//! the pages server and the runner, and the screens of the Email, Pages and Runner sections. The
//! lights come from [`super::lights`], the facts about port 25 from [`super::unblock`], the rows of
//! one provider's offers from [`super::picker::pick`]. No call is made here.
//!
//! A provider the app cannot order from ([`OrderWay::FactsOnly`]) is in the list on purpose: the
//! user sees what the network of that provider allows before choosing where to go.

use super::{
    lights::{lights, Lights, Probe, Role},
    model::{Offer, ProviderId, Stock, API_PROVIDERS, GUIDED_PROVIDERS},
    picker::approx_eur,
    unblock::{Unblock, TABLE},
};
use crate::registrar::Money;

/// How the app orders at a provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderWay {
    /// The app orders by the provider's API, after one confirmation.
    Api,
    /// The app opens the provider's order page and waits for the server to appear.
    Guided,
    /// The app does not order there. The lights and the facts are shown for comparison.
    FactsOnly,
}

impl OrderWay {
    /// The words key that names the way.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            OrderWay::Api => "azworkspace-vm-orderway-api",
            OrderWay::Guided => "azworkspace-vm-orderway-guided",
            OrderWay::FactsOnly => "azworkspace-vm-orderway-facts",
        }
    }

    const fn rank(self) -> u8 {
        match self {
            OrderWay::Api => 0,
            OrderWay::Guided => 1,
            OrderWay::FactsOnly => 2,
        }
    }
}

/// The stock of a provider, as a badge next to the lights and not a light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StockBadge {
    /// At least one offer is in stock.
    InStock,
    /// Every offer the provider lists is out of stock.
    OutOfStock,
    /// The provider does not say, or its list was not read yet.
    NotTold,
    /// The app does not order there.
    NotOrderable,
}

impl StockBadge {
    /// The words key of the badge.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            StockBadge::InStock => "azworkspace-vm-stock-in",
            StockBadge::OutOfStock => "azworkspace-vm-stock-out",
            StockBadge::NotTold => "azworkspace-vm-stock-unknown",
            StockBadge::NotOrderable => "azworkspace-vm-stock-none",
        }
    }
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub entry: &'static Unblock,
    /// The provider the app knows, when it orders there at all.
    pub provider: Option<ProviderId>,
    pub order: OrderWay,
    pub lights: Lights,
    pub stock: StockBadge,
    /// The lowest price of the offers read, in the provider's own currency.
    pub from: Option<(Money, String)>,
    /// How many offers were read for the provider.
    pub offers: usize,
}

impl Line {
    /// The name the user knows the provider by.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self.provider {
            Some(provider) => provider.display(),
            None => self.entry.name,
        }
    }

    /// Whether the user can go on to the offers of this provider.
    #[must_use]
    pub fn can_order(&self) -> bool {
        self.order != OrderWay::FactsOnly
    }
}

fn order_way(provider: Option<ProviderId>) -> OrderWay {
    match provider {
        Some(p) if API_PROVIDERS.contains(&p) => OrderWay::Api,
        Some(p) if GUIDED_PROVIDERS.contains(&p) => OrderWay::Guided,
        _ => OrderWay::FactsOnly,
    }
}

fn stock_of(order: OrderWay, offers: &[&Offer]) -> StockBadge {
    if order == OrderWay::FactsOnly {
        StockBadge::NotOrderable
    } else if offers.iter().any(|o| o.stock == Stock::InStock) {
        StockBadge::InStock
    } else if !offers.is_empty() && offers.iter().all(|o| o.stock == Stock::OutOfStock) {
        StockBadge::OutOfStock
    } else {
        StockBadge::NotTold
    }
}

/// The line of one provider. `probe` is what the app measured on a server there, if there is one.
#[must_use]
pub fn line(entry: &'static Unblock, role: Role, offers: &[Offer], probe: &Probe) -> Line {
    let provider = ProviderId::parse(entry.id);
    let order = order_way(provider);
    let theirs: Vec<&Offer> = offers.iter().filter(|o| Some(o.provider) == provider).collect();
    let from = theirs
        .iter()
        .filter(|o| o.stock != Stock::OutOfStock)
        .min_by_key(|o| approx_eur(o).unwrap_or(u64::MAX))
        .map(|o| (o.price.monthly, o.price.currency.clone()));
    Line { entry, provider, order, lights: lights(entry, role, probe), stock: stock_of(order, &theirs), from, offers: theirs.len() }
}

/// The list for `role`: the providers the app orders from by API first, then the guided one, then
/// the ones it only describes. Within each group the better lights come first (the outbound light
/// before the inbound one), then the name. The same input always gives the same list.
#[must_use]
pub fn lines(role: Role, offers: &[Offer]) -> Vec<Line> {
    lines_measured(role, offers, &|_| Probe::new())
}

/// The same with what was measured: `probe_of` gives it for the id of a provider.
#[must_use]
pub fn lines_measured(role: Role, offers: &[Offer], probe_of: &dyn Fn(&str) -> Probe) -> Vec<Line> {
    let mut all: Vec<Line> = TABLE.iter().map(|entry| line(entry, role, offers, &probe_of(entry.id))).collect();
    all.sort_by(|a, b| {
        a.order
            .rank()
            .cmp(&b.order.rank())
            .then_with(|| a.lights.outbound.light.severity().cmp(&b.lights.outbound.light.severity()))
            .then_with(|| a.lights.inbound.light.severity().cmp(&b.lights.inbound.light.severity()))
            .then_with(|| a.entry.name.cmp(b.entry.name))
    });
    all
}

#[cfg(test)]
#[path = "list_test.rs"]
mod list_test;
