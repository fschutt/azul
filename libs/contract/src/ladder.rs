//! The price ladder as the operator signed it, inside `GET /v1/tiers`
//! ([`crate::LadderRef::signed`]): an app reads the prices from the operator's own signature, not from the
//! word of the server that answers.
//!
//! The signature is over [`PriceLadder::canonical`], byte for byte what the operator's tool signs
//! (azlin-proto's `prices::canonical`; a test there holds the two to one another). Pure: whoever
//! checks a signature brings the primitive and the key.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The longest body of a signed ladder: 32 tiers in 48 currencies with their rates.
pub const MAX_LADDER_BODY: usize = 128 * 1024;

/// One signed row of the price ladder, as it is stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedLadderWire {
    /// The generation of the operator's key that signed it.
    pub key_gen: u32,
    /// The ladder as JSON ([`PriceLadder`]).
    pub body: String,
    /// The signatures of suite 3 (Ed25519 and ML-DSA-87) over [`PriceLadder::canonical`], base64. One of the two is none.
    pub sig: String,
}

/// A tier's prices in one currency, VAT included, in the currency's smallest unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LadderPrice {
    /// A month paid monthly; 0 for a tier sold only by the year.
    pub month_cents: i64,
    /// A year paid at once.
    pub year_cents: i64,
}

/// One tier of a signed ladder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LadderTier {
    /// Its size: `1TB`.
    pub id: String,
    pub quota_bytes: i64,
    /// By currency code.
    pub prices: BTreeMap<String, LadderPrice>,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub yearly_only: bool,
    #[serde(default)]
    pub watch_fill: bool,
}

/// The rate a currency's prices were frozen at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LadderRate {
    pub per_eur_micro: i64,
    pub date: String,
    pub source: String,
}

/// One signed version of an operator's prices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceLadder {
    pub version: u64,
    pub name: String,
    pub currency: String,
    /// When new customers start buying from it (seconds since 1970).
    #[serde(default)]
    pub active_from: Option<i64>,
    #[serde(default)]
    pub active_until: Option<i64>,
    pub tiers: Vec<LadderTier>,
    pub sell_limit_permille: u32,
    pub growth_alert_permille: u32,
    pub fill_alert_permille: u32,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub rates: BTreeMap<String, LadderRate>,
}

/// The bytes a row's signature covers: the table, then every field with its type and its length, so
/// no two field lists have the same bytes.
struct Row(Vec<u8>);

impl Row {
    fn of(table: &str) -> Row {
        let mut row = Row(b"azlin-row-v1".to_vec());
        row.string(table);
        row
    }

    fn string(&mut self, text: &str) {
        // A body is at most MAX_LADDER_BODY long, so every length fits.
        self.0
            .extend_from_slice(&u32::try_from(text.len()).unwrap_or(u32::MAX).to_be_bytes());
        self.0.extend_from_slice(text.as_bytes());
    }

    fn text(&mut self, text: &str) {
        self.0.push(b's');
        self.string(text);
    }

    fn int(&mut self, value: i64) {
        self.0.push(b'i');
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn count(&mut self, n: usize) {
        self.int(i64::try_from(n).unwrap_or(i64::MAX));
    }

    fn maybe(&mut self, value: Option<i64>) {
        match value {
            Some(value) => self.int(value),
            None => self.0.push(b'n'),
        }
    }
}

impl PriceLadder {
    /// The bytes its signature covers.
    #[must_use]
    pub fn canonical(&self) -> Vec<u8> {
        let mut row = Row::of("price_ladders");
        row.int(i64::try_from(self.version).unwrap_or(-1));
        row.text(&self.name);
        row.text(&self.currency);
        row.maybe(self.active_from);
        row.maybe(self.active_until);
        row.int(i64::from(self.sell_limit_permille));
        row.int(i64::from(self.growth_alert_permille));
        row.int(i64::from(self.fill_alert_permille));
        row.text(&self.note);
        row.count(self.tiers.len());
        for tier in &self.tiers {
            row.text(&tier.id);
            row.int(tier.quota_bytes);
            row.int(i64::from(tier.yearly_only));
            row.int(i64::from(tier.watch_fill));
            row.count(tier.methods.len());
            for method in &tier.methods {
                row.text(method);
            }
            row.count(tier.prices.len());
            for (currency, price) in &tier.prices {
                row.text(currency);
                row.int(price.month_cents);
                row.int(price.year_cents);
            }
        }
        // A ladder without frozen rates keeps the bytes it was always signed with.
        if !self.rates.is_empty() {
            row.count(self.rates.len());
            for (currency, rate) in &self.rates {
                row.text(currency);
                row.int(rate.per_eur_micro);
                row.text(&rate.date);
                row.text(&rate.source);
            }
        }
        row.0
    }

    /// Whether new customers buy from it at `now`, with a day for a clock that is off.
    #[must_use]
    pub fn is_active(&self, now: i64) -> bool {
        const DAY: i64 = 86_400;
        self.active_from
            .is_some_and(|from| from <= now.saturating_add(DAY))
            && self
                .active_until
                .is_none_or(|until| now.saturating_sub(DAY) < until)
    }

    /// What `months` months of the tier `id` cost in `currency`: the year's price for each twelve, the month's for the
    /// rest (azlin-proto's `amount_cents`). `None`: it is not sold like that.
    #[must_use]
    pub fn charge(&self, id: &str, months: u32, currency: &str) -> Option<u64> {
        let tier = self.tiers.iter().find(|tier| tier.id == id)?;
        let price = tier.prices.get(currency)?;
        let (years, rest) = (u64::from(months / 12), u64::from(months % 12));
        if months == 0 || (rest != 0 && tier.yearly_only) {
            return None;
        }
        let of = |n: u64, cents: i64| {
            u64::try_from(cents)
                .ok()
                .and_then(|cents| cents.checked_mul(n))
        };
        of(years, price.year_cents)?.checked_add(of(rest, price.month_cents)?)
    }

    /// Whether the prices `shown` for the tier `id` are this ladder's (`None`: the ladder has no such tier).
    #[must_use]
    pub fn moves_to(
        &self,
        id: &str,
        shown: Option<&BTreeMap<crate::Currency, crate::TierPriceWire>>,
    ) -> bool {
        match (self.tiers.iter().find(|tier| tier.id == id), shown) {
            (None, None) => true,
            (Some(tier), Some(shown)) => shown.iter().all(|(code, price)| {
                tier.prices.get(code.as_str()).is_some_and(|signed| {
                    u64::try_from(signed.month_cents) == Ok(price.month_cents)
                        && u64::try_from(signed.year_cents) == Ok(price.year_cents)
                })
            }),
            _ => false,
        }
    }

    /// Why `offer` is not what this ladder says; `None`: it is the ladder's own tier, at the ladder's own prices.
    #[must_use]
    pub fn differs(&self, offer: &crate::TierOffer) -> Option<&'static str> {
        let Some(tier) = self.tiers.iter().find(|tier| tier.id == offer.id.as_str()) else {
            return Some("a size that is not in the signed prices");
        };
        if u64::try_from(tier.quota_bytes) != Ok(offer.quota.0)
            || tier.yearly_only != offer.yearly_only
        {
            return Some("another size or period than the signed prices");
        }
        let cents = |signed: i64| u64::try_from(signed).ok();
        let shown = |code: &str, month: Option<u64>, year: Option<u64>| {
            tier.prices.get(code).is_some_and(|signed| {
                let month_ok = month.is_none_or(|month| cents(signed.month_cents) == Some(month));
                let year_ok = year.is_none_or(|year| cents(signed.year_cents) == Some(year));
                month_ok && year_ok
            })
        };
        // A price that is left out is a price nobody can compare: only a tier without a month's price has none.
        if offer.price_cents_year.is_none()
            || (offer.price_cents_month.is_none() && !tier.yearly_only)
        {
            return Some("a size without its price");
        }
        let main = shown(
            offer.currency.as_str(),
            offer.price_cents_month,
            offer.price_cents_year,
        );
        let listed = offer.prices.iter().all(|(code, price)| {
            shown(
                code.as_str(),
                Some(price.month_cents),
                Some(price.year_cents),
            )
        });
        (!main || !listed).then_some("a price that is not the signed one")
    }
}

#[cfg(test)]
#[path = "ladder_test.rs"]
mod ladder_test;
