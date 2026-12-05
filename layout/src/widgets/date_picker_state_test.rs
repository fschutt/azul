//! The constructor of `DatePickerState`.
//!
//! Not compiled by the author (house rule).

use super::*;

#[test]
fn a_state_keeps_the_year_month_and_day_it_is_given() {
    let state = DatePickerState::new(2026, 12, 5);
    assert_eq!((state.year, state.month, state.day), (2026, 12, 5));
}

#[test]
fn the_constructor_agrees_with_the_default() {
    assert_eq!(DatePickerState::new(2000, 1, 1), DatePickerState::default());
}
