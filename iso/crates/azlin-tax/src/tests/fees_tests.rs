use super::*;

/// TAX-PLAN §14's table: price, then the fee by our card route, our SEPA route, Stripe Managed
/// Payments, Paddle, Polar Starter (EU card) and Creem.
const TABLE: [(Cents, [Cents; 6]); 12] = [
    (99, [26, 21, 30, 55, 56, 44]),
    (299, [29, 23, 40, 65, 69, 52]),
    (499, [32, 25, 50, 75, 82, 59]),
    (899, [38, 29, 70, 95, 108, 75]),
    (1999, [55, 40, 125, 150, 180, 118]),
    (3499, [77, 55, 200, 225, 277, 176]),
    (990, [40, 30, 75, 100, 114, 79]),
    (2990, [70, 50, 175, 200, 244, 157]),
    (4990, [100, 70, 275, 300, 374, 235]),
    (8990, [160, 100, 475, 500, 634, 391]),
    (19990, [325, 100, 1025, 1050, 1349, 820]),
    (34990, [550, 100, 1775, 1800, 2324, 1405]),
];

const ROUTES: [Route; 6] = [
    Route::StripeCard,
    Route::GocardlessSepa,
    Route::StripeManagedPayments,
    Route::Paddle,
    Route::PolarStarter,
    Route::Creem,
];

#[test]
fn every_fee_matches_the_plans_table() {
    for (price, fees) in TABLE {
        for (route, want) in ROUTES.iter().zip(fees) {
            assert_eq!(fee(*route, price), want, "{} on {price}", route.as_str());
        }
    }
}

#[test]
fn the_other_routes_follow_their_formulas() {
    assert_eq!(fee(Route::StripeSepa, 99), 35);
    assert_eq!(fee(Route::StripeSepa, 34990), 35);
    // PayPal's micropayment rate wins on small amounts only (CHECKOUT-PLAN §1.2)
    assert_eq!(fee(Route::PaypalMicro, 99), 14);
    assert_eq!(fee(Route::PaypalStandard, 99), 42);
    assert_eq!(fee(Route::PaypalMicro, 2990), 158);
    assert_eq!(fee(Route::PaypalStandard, 2990), 128);
    assert_eq!(fee(Route::AppStore, 499), 75);
    assert_eq!(fee(Route::GocardlessSepa, 0), 20);
}

#[test]
fn only_the_merchants_of_record_are_merchants_of_record() {
    for route in Route::ALL {
        let name = route.as_str();
        assert_eq!(route.is_mor(), Route::MOR.contains(&route), "{name}");
        assert_eq!(Route::parse(name), Some(route));
    }
    let smp = Route::StripeManagedPayments.as_str();
    assert_eq!(smp, "stripe_managed_payments");
    assert_eq!(Route::GocardlessSepa.formula(), (100, 20, Some(100)));
}

#[test]
fn doing_it_ourselves_pays_off_above_the_break_even() {
    // EUR 1,000 a year more: 100000 x 4.99 / (12 x (0.75 - 0.32)) = EUR 967.05 a month
    let paddle = break_even_monthly(499, Route::StripeCard, Route::Paddle, 100_000);
    assert_eq!(paddle, Some(96_705));
    // against Stripe Managed Payments the gap is 3.5 % whatever the price: EUR 2,381 a month
    let smp_route = Route::StripeManagedPayments;
    let smp = break_even_monthly(4990, Route::StripeCard, smp_route, 100_000);
    assert_eq!(smp, Some(237_619));
    let cheaper = break_even_monthly(499, Route::Paddle, Route::StripeCard, 100_000);
    assert_eq!(cheaper, None, "the 'MoR' is cheaper per payment");
}
