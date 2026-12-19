use super::*;

#[test]
fn whole_units_are_a_million_micros() {
    assert_eq!(Micros::units(5), Some(Micros(5_000_000)));
    assert_eq!(Micros::units(u64::MAX), None);
}

#[test]
fn cents_become_micros_and_back() {
    assert_eq!(Micros::from_minor(496, 2), Some(Micros(4_960_000)));
    assert_eq!(Micros::from_minor(7, 0), Some(Micros(7_000_000)));
    assert_eq!(Micros::from_minor(1, 7), None);
    assert_eq!(Micros(4_960_001).to_minor(2, Round::Down), 496);
    assert_eq!(Micros(4_960_001).to_minor(2, Round::Up), 497);
}

#[test]
fn a_cost_text_rounds_up_and_a_balance_text_rounds_down() {
    assert_eq!(Micros(12_300).text(4, Round::Up), "0.0123");
    assert_eq!(Micros(12_301).text(4, Round::Up), "0.0124");
    assert_eq!(Micros(17_429_999).text(2, Round::Down), "17.42");
    assert_eq!(Micros(5_000_000).text(0, Round::Down), "5");
    assert_eq!(Micros(1).to_string(), "0.000001");
}

#[test]
fn short_text_keeps_two_decimals_for_whole_cents() {
    assert_eq!(Micros(4_960_000).short(Round::Down), "4.96");
    assert_eq!(Micros(12_300).short(Round::Up), "0.0123");
    assert_eq!(Micros(250_000_001).short(Round::Up), "250.01");
}

#[test]
fn sums_and_differences_are_checked() {
    assert_eq!(Micros(u64::MAX).checked_add(Micros(1)), None);
    assert_eq!(Micros(1).checked_sub(Micros(2)), None);
    assert_eq!(Micros(1).saturating_sub(Micros(2)), Micros::ZERO);
}
