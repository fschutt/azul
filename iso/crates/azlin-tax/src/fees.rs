//! What a payment costs at each provider, ours and the merchants of record (CHECKOUT-PLAN.md §1.2,
//! TAX-PLAN.md §14): list prices for a German merchant, rounded half up to the cent once.

use serde::{Deserialize, Serialize};

use crate::money::{self, Cents};

/// A way to take a payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// SEPA Direct Debit at GoCardless: 1 % + EUR 0.20, at most EUR 1.00.
    GocardlessSepa,
    /// An EEA card at Stripe: 1.5 % + EUR 0.25.
    StripeCard,
    /// SEPA Direct Debit at Stripe: EUR 0.35.
    StripeSepa,
    /// PayPal, the standard rate: 2.99 % + EUR 0.39.
    PaypalStandard,
    /// PayPal, the micropayment rate: 4.99 % + EUR 0.09.
    PaypalMicro,
    /// Stripe Managed Payments (a merchant of record): 3.5 % on top of the card's 1.5 % + 0.25.
    StripeManagedPayments,
    /// Paddle (a merchant of record): 5 % + 0.50.
    Paddle,
    /// Polar's Starter plan (a merchant of record): 5 % + 0.50, and 1.5 % for a non-US card.
    PolarStarter,
    /// Creem (a merchant of record): 3.9 % + 0.40.
    Creem,
    /// The app stores' small-business rate: 15 %.
    AppStore,
}

impl Route {
    pub const ALL: [Route; 10] = [
        Route::GocardlessSepa,
        Route::StripeCard,
        Route::StripeSepa,
        Route::PaypalStandard,
        Route::PaypalMicro,
        Route::StripeManagedPayments,
        Route::Paddle,
        Route::PolarStarter,
        Route::Creem,
        Route::AppStore,
    ];

    /// The merchants of record of TAX-PLAN.md §14.
    pub const MOR: [Route; 4] = [
        Route::StripeManagedPayments,
        Route::Paddle,
        Route::PolarStarter,
        Route::Creem,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Route::GocardlessSepa => "gocardless_sepa",
            Route::StripeCard => "stripe_card",
            Route::StripeSepa => "stripe_sepa",
            Route::PaypalStandard => "paypal_standard",
            Route::PaypalMicro => "paypal_micro",
            Route::StripeManagedPayments => "stripe_managed_payments",
            Route::Paddle => "paddle",
            Route::PolarStarter => "polar_starter",
            Route::Creem => "creem",
            Route::AppStore => "app_store",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Route> {
        Route::ALL.into_iter().find(|r| r.as_str() == s.trim())
    }

    /// The seller of record is the provider (it files the VAT, not us).
    #[must_use]
    pub fn is_mor(self) -> bool {
        Route::MOR.contains(&self)
    }

    /// `(basis points of the gross, fixed cents, cap in cents)`.
    #[must_use]
    pub fn formula(self) -> (i64, Cents, Option<Cents>) {
        match self {
            Route::GocardlessSepa => (100, 20, Some(100)),
            Route::StripeCard => (150, 25, None),
            Route::StripeSepa => (0, 35, None),
            Route::PaypalStandard => (299, 39, None),
            Route::PaypalMicro => (499, 9, None),
            // 3.5 % on top of the card's 1.5 % + 0.25
            Route::StripeManagedPayments => (500, 25, None),
            Route::Paddle => (500, 50, None),
            // 5 % + 0.50, and 1.5 % more for every EU card
            Route::PolarStarter => (650, 50, None),
            Route::Creem => (390, 40, None),
            Route::AppStore => (1500, 0, None),
        }
    }
}

/// The fee of one payment of `gross` by `route`.
#[must_use]
pub fn fee(route: Route, gross: Cents) -> Cents {
    let (bp, fixed, cap) = route.formula();
    let raw = i128::from(gross) * i128::from(bp) + i128::from(fixed) * 10_000;
    let fee = money::div_round(raw, 10_000) as Cents;
    cap.map_or(fee, |cap| fee.min(cap))
}

/// The gross revenue a month above which doing the VAT ourselves by `ours` costs less than
/// selling through `mor`, when doing it ourselves costs `yearly_cost` more a year (TAX-PLAN.md
/// §14): `yearly_cost x price / (12 x (fee(mor) - fee(ours)))`. `None` when the merchant of record
/// is not dearer per payment.
#[must_use]
pub fn break_even_monthly(
    price: Cents,
    ours: Route,
    mor: Route,
    yearly_cost: Cents,
) -> Option<Cents> {
    let saving = fee(mor, price) - fee(ours, price);
    if saving <= 0 {
        return None;
    }
    let num = i128::from(yearly_cost) * i128::from(price);
    Some(money::div_round(num, 12 * i128::from(saving)) as Cents)
}

#[cfg(test)]
#[path = "tests/fees_tests.rs"]
mod tests;
