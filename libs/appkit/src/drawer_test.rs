//! The parts of every drawer.

use super::*;

#[test]
fn the_cross_has_a_cell_for_a_pointer_and_a_bigger_one_for_a_finger() {
    assert_eq!(close_cell_px(false), 34);
    assert_eq!(close_cell_px(true), 48);
}

#[test]
fn a_line_of_an_option_has_the_name_left_and_the_control_at_the_right_end() {
    let css = option_row_css(false);
    assert!(css.contains("justify-content: space-between;"), "{css}");
    assert!(css.contains("min-height: 40px;"), "{css}");
    assert!(option_row_css(true).contains("min-height: 48px;"));
}
