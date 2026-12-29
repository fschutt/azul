//! Tests of the limits themselves; the passes that ask them have their own.

use super::*;

/// A text is cut between two letters, never inside one.
#[test]
fn a_text_over_the_limit_is_cut_between_two_letters() {
    let mut limits = ContentLimits::standard();
    limits.input_bytes = 4;
    assert_eq!(
        limits.readable("aéé"),
        ("aé", Extent::Cut(Limit::InputBytes))
    );
    assert_eq!(limits.readable("aéa"), ("aéa", Extent::Whole));
}

/// The first thing left out is the one a reader is told about.
#[test]
fn the_first_cut_is_the_one_that_is_told() {
    let whole_then_cut = Extent::Whole.and(Extent::Cut(Limit::Nodes));
    assert_eq!(whole_then_cut, Extent::Cut(Limit::Nodes));
    let two_cuts = whole_then_cut.and(Extent::Cut(Limit::Attributes));
    assert_eq!(two_cuts, Extent::Cut(Limit::Nodes));
}
