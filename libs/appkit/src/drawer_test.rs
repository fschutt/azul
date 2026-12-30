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

/// The switch of the chart's drawer stood at the top of its line and touched the line above.
#[test]
fn a_control_that_starts_at_the_top_elsewhere_stands_on_the_middle_of_its_line() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = option_row("azul-close", Dom::create_div().with_css("align-self: start;"), false);
    let last = row.children.as_ref()[1].css.as_ref().last().map(|css| format!("{css:?}")).unwrap_or_default();
    assert!(last.contains("AlignSelf") && last.contains("Center"), "{last}");
}
