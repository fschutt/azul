//! Amounts as the window's language writes and reads them.

use azul_appkit::l10n::set_locale;

use super::*;

/// "2,50" typed by a German became 250.00: the comma was dropped.
#[test]
fn an_amount_is_read_as_the_language_writes_it() {
    let _words = crate::l10n::in_english();
    let mut d = DataSet::generate(1);
    d.edit(0, c::DISCOUNT, "0").expect("no discount");
    d.edit(0, c::QUANTITY, "1000").expect_err("too many");
    let _language = set_locale("de-DE");
    d.edit(0, c::UNIT_PRICE, "2,50").expect("two and a half");
    assert_eq!(d.orders[0].unit_price_cents, 250);
    assert_eq!(d.text(0, c::UNIT_PRICE), "2,50");
    d.edit(0, c::UNIT_PRICE, "1.234,50").expect("what the cell itself shows");
    assert_eq!(d.orders[0].unit_price_cents, 123_450);
    assert_eq!(d.text(0, c::UNIT_PRICE), "1.234,50");
    let _language = set_locale("en-US");
}

#[test]
fn a_group_mark_stands_before_three_digits() {
    assert_eq!(parse_cents_with("1.234,5", ',', '.'), Some(123_450));
    assert_eq!(parse_cents_with("1.234", ',', '.'), Some(123_400), "German groups with a point");
    assert_eq!(parse_cents_with("2.50", ',', '.'), Some(250), "English cents in a German window");
    assert_eq!(parse_cents_with("2,50", '.', ','), Some(250), "German cents in an English window");
    assert_eq!(parse_cents_with("1,234,567", '.', ','), Some(123_456_700));
    assert_eq!(parse_cents_with("12,34,5", '.', ','), None);
    assert_eq!(parse_cents_with("1,23.50", '.', ','), None);
    assert_eq!(parse_cents_with("", '.', ','), None);
}
