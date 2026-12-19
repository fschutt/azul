//! The File and settings pages inside the frame.

use super::*;

#[test]
fn the_selected_row_has_the_inactive_selection_and_the_others_none() {
    assert!(row_css(true, false).contains("background: system:selection-background-inactive;"));
    assert!(row_css(false, false).contains("background: transparent;"));
    assert!(row_css(false, false).contains("height: 40px;"));
    assert!(row_css(false, true).contains("margin: 16px 0px 0px 0px;"), "the last row stands apart");
}

#[test]
fn the_list_is_240_px_and_a_page_at_most_640_px() {
    assert_eq!((LIST_PX, ROW_PX, CONTENT_MAX_PX), (240, 40, 640));
}
