//! The price that a buyer was shown, as his order names it, and the one question about it: is it what the order costs now?
//!
//! A buyer reads EUR 4.99 on the button and presses it. In the same minute the operator puts another price list on sale, in which
//! the drive costs EUR 5.99. The order therefore names the list, the amount and the currency that stood on the button, and the token
//! server makes no order when one of the three is another. It answers `price_changed` with the price now; the app shows that one, and
//! the buyer decides again.
//!
//! [`PriceNow::agreed`] reads no clock, no database and no network: whoever takes orders works out the price from the lists that he
//! checked himself, and asks here.

use serde::{Deserialize, Serialize};

use crate::{checkout::CheckoutRefusal, ids::Cents};

/// The field of an order (`POST /v1/checkout`) that carries a [`ShownPrice`].
pub const SHOWN_FIELD: &str = "shown";

/// The price that stood on the button when the buyer ordered. In JSON:
/// `{"of": "list", "list": 7, "price": {"amount": 499, "currency": "EUR"}}` or
/// `{"of": "at_most", "price": {"amount": 499, "currency": "EUR"}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "of", rename_all = "snake_case")]
pub enum ShownPrice {
    /// A new order, and months for a drive without a price lock: the price of the signed list with the number `list`.
    List { list: u64, price: Cents },
    /// A renewal under a price lock. It costs what the earlier order cost, or today's price when that is lower, so the buyer was
    /// shown the most that it may cost.
    AtMost { price: Cents },
}

impl ShownPrice {
    /// The amount that stood on the button.
    #[must_use]
    pub const fn price(&self) -> &Cents {
        match self {
            ShownPrice::List { price, .. } | ShownPrice::AtMost { price } => price,
        }
    }
}

/// What an order costs now, worked out by the one who takes it from his own checked price lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PriceNow {
    /// The price of the list on sale, whose number is `list`.
    List { list: u64, price: Cents },
    /// The price of a renewal under a price lock.
    Renewal { price: Cents },
}

impl PriceNow {
    /// Whether the buyer agreed to this price: he was `shown` the same list, the same amount and the same currency, or for a renewal
    /// at least this amount in the same currency.
    ///
    /// # Errors
    ///
    /// [`CheckoutRefusal::PriceChanged`] with the price now. That is also the answer to an order that names no price, and to one that
    /// names the wrong kind: a new order that says "at most EUR 10" was not shown a price.
    pub fn agreed(&self, shown: Option<&ShownPrice>) -> Result<(), CheckoutRefusal> {
        let (agreed, now) = match self {
            PriceNow::List { list, price } => {
                let agreed = match shown {
                    Some(ShownPrice::List {
                        list: seen,
                        price: read,
                    }) => seen == list && read == price,
                    Some(ShownPrice::AtMost { .. }) | None => false,
                };
                (agreed, price)
            }
            PriceNow::Renewal { price } => {
                let agreed = match shown {
                    Some(ShownPrice::AtMost { price: most }) => {
                        most.currency == price.currency && price.amount <= most.amount
                    }
                    Some(ShownPrice::List { .. }) | None => false,
                };
                (agreed, price)
            }
        };
        if agreed {
            Ok(())
        } else {
            Err(CheckoutRefusal::PriceChanged {
                now: Some(now.clone()),
            })
        }
    }
}

#[cfg(test)]
#[path = "shown_price_test.rs"]
mod shown_price_test;
