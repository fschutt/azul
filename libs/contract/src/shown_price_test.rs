use super::{PriceNow, ShownPrice};
use crate::{
    checkout::CheckoutRefusal,
    ids::{Cents, Currency},
};

fn cents(amount: u64, currency: &str) -> Cents {
    Cents {
        amount,
        currency: Currency::parse(currency).expect("a currency"),
    }
}

fn list(list: u64, amount: u64, currency: &str) -> ShownPrice {
    ShownPrice::List {
        list,
        price: cents(amount, currency),
    }
}

fn at_most(amount: u64, currency: &str) -> ShownPrice {
    ShownPrice::AtMost {
        price: cents(amount, currency),
    }
}

fn changed(amount: u64, currency: &str) -> Result<(), CheckoutRefusal> {
    Err(CheckoutRefusal::PriceChanged {
        now: Some(cents(amount, currency)),
    })
}

/// A new order costs EUR 4.99 by list 7. Only an order that names all three is taken; every other one is told what it costs.
#[test]
fn a_new_order_names_the_list_the_amount_and_the_currency() {
    let now = PriceNow::List {
        list: 7,
        price: cents(499, "EUR"),
    };
    assert_eq!(now.agreed(Some(&list(7, 499, "EUR"))), Ok(()));
    for (other, why) in [
        (
            Some(list(6, 499, "EUR")),
            "the list before, at the same price",
        ),
        (Some(list(8, 499, "EUR")), "a list that is not on sale yet"),
        (Some(list(7, 498, "EUR")), "a cent less"),
        (
            Some(list(7, 500, "EUR")),
            "a cent more: he pays less than he read, and still it is not what he read",
        ),
        (
            Some(list(7, 499, "PLN")),
            "the same number in another currency",
        ),
        (Some(at_most(499, "EUR")), "a new order has no price lock"),
        (
            Some(at_most(100_000, "EUR")),
            "a ceiling is no price of a list",
        ),
        (None, "no price at all"),
    ] {
        assert_eq!(now.agreed(other.as_ref()), changed(499, "EUR"), "{why}");
    }
}

/// A renewal costs EUR 4.49 under its lock. The buyer was shown the most it may cost.
#[test]
fn a_renewal_costs_no_more_than_the_buyer_was_shown() {
    let now = PriceNow::Renewal {
        price: cents(449, "EUR"),
    };
    assert_eq!(now.agreed(Some(&at_most(449, "EUR"))), Ok(()));
    assert_eq!(
        now.agreed(Some(&at_most(499, "EUR"))),
        Ok(()),
        "today's price is lower"
    );
    for (other, why) in [
        (Some(at_most(448, "EUR")), "a cent less than it costs"),
        (Some(at_most(100_000, "PLN")), "more, in another currency"),
        (
            Some(list(7, 449, "EUR")),
            "the price of a list, and the order names a lock",
        ),
        (None, "no price at all"),
    ] {
        assert_eq!(now.agreed(other.as_ref()), changed(449, "EUR"), "{why}");
    }
}

/// The two forms as they stand in an order, written by hand.
#[test]
fn a_shown_price_reads_and_is_written_as_in_an_order() {
    let forms = [
        (
            r#"{"of":"list","list":7,"price":{"amount":499,"currency":"EUR"}}"#,
            list(7, 499, "EUR"),
        ),
        (
            r#"{"of":"at_most","price":{"amount":449,"currency":"PLN"}}"#,
            at_most(449, "PLN"),
        ),
    ];
    for (text, value) in forms {
        assert_eq!(serde_json::from_str::<ShownPrice>(text).expect(text), value);
        assert_eq!(serde_json::to_string(&value).expect("writes"), text);
    }
    for text in [
        r#"{"of":"list","price":{"amount":499,"currency":"EUR"}}"#,
        r#"{"of":"list","list":7,"price":{"amount":499}}"#,
        r#"{"of":"list","list":7,"price":{"amount":-499,"currency":"EUR"}}"#,
        r#"{"of":"about","price":{"amount":499,"currency":"EUR"}}"#,
        r#"{"list":7,"price":{"amount":499,"currency":"EUR"}}"#,
    ] {
        assert!(serde_json::from_str::<ShownPrice>(text).is_err(), "{text}");
    }
}
