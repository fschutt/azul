//! The free memory a screenshot run names for the On-device AI page.

use super::*;

#[test]
fn a_whole_number_above_zero_is_the_free_memory() {
    assert_eq!(free_ram_from_var(Some("3072")), Some(3072));
    assert_eq!(free_ram_from_var(Some(" 2048 ")), Some(2048));
}

#[test]
fn anything_else_leaves_the_question_to_the_system() {
    for value in [None, Some(""), Some("0"), Some("-5"), Some("3 GB"), Some("1.5")] {
        assert_eq!(free_ram_from_var(value), None, "{value:?}");
    }
}
