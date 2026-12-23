//! The number text and the note of the band: what a number looks like with its groups, and the sums the first line of the band says.

use super::*;

/// Grouping goes through azul's money formatter, whose amounts are whole cents in an i64:
/// a sum beyond that is written the way Excel writes it.
#[test]
fn a_number_beyond_whole_cents_is_written_in_scientific_notation() {
    assert_eq!(format_number(1e20, false), "1E+20");
    assert_eq!(format_number(-2.5e19, false), "-2.5E+19");
    assert_eq!(format_number(9e15, false), "9,000,000,000,000,000");
}

#[test]
fn numbers_are_grouped_and_trimmed() {
    assert_eq!(format_number(1234.5, false), "1,234.5");
    assert_eq!(format_number(1_000_000.0, false), "1,000,000");
    assert_eq!(format_number(-0.25, false), "-0.25");
    assert_eq!(format_number(0.004, false), "0");
    assert_eq!(format_number(f64::NAN, false), "#NUM!");
    assert_eq!(format_number(-1_234_567.891, false), "-1,234,567.89");
    for (value, text) in [(1234.5, "1.234,5"), (1_000_000.0, "1.000.000"), (-0.25, "-0,25"), (0.004, "0"), (-2.5e19, "-2,5E+19")] {
        assert_eq!(format_number(value, true), text, "a German sheet");
    }
}

#[test]
fn a_selection_says_its_numbers_as_the_segments_of_the_sidebar_section() {
    let stats = SelectionStats { count: 4, numbers: 3, sum: 15.0, min: Some(4.0), max: Some(6.0) };
    let _words = crate::l10n::in_english();
    assert_eq!(stats_segments(&stats, false), vec!["Average: 5", "Count: 4", "Sum: 15"]);
    let text_only = SelectionStats { count: 1, ..SelectionStats::default() };
    assert!(stats_segments(&text_only, false).is_empty(), "one text cell: no segment to show");
}
