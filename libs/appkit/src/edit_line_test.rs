//! The buttons of the Home band: a least size, no size of its own, so they stand apart at every text size.

use super::*;

#[test]
fn a_button_of_the_band_has_a_least_size_and_no_size_of_its_own() {
    for phone in [true, false] {
        let (w, h) = band_button_px(phone);
        let css = band_button_css(phone);
        assert!(css.contains(&format!("min-width: {w}px; min-height: {h}px;")), "{css}");
        // a fixed width or height was the box that the button grew out of at twice the text size
        let fixed = css.split(';').map(str::trim).any(|declaration| declaration.starts_with("width:") || declaration.starts_with("height:"));
        assert!(!fixed, "{css}");
    }
}

#[test]
fn a_phones_cell_is_the_48_dp_touch_area_and_a_desktops_36_by_28_at_the_normal_text_size() {
    assert_eq!(band_button_px(true), (48, 48));
    assert_eq!(band_button_px(false), (36, 28));
}

#[test]
fn the_grid_has_two_columns_that_follow_the_cells_and_no_width_of_its_own() {
    let css = button_grid_css();
    assert!(css.contains("display: grid; grid-template-columns: auto auto;"), "{css}");
    assert!(css.contains("margin-left: 8px;"), "{css}");
    let fixed = css.split(';').map(str::trim).any(|declaration| declaration.starts_with("width:") || declaration.starts_with("height:"));
    assert!(!fixed, "{css}");
}

#[test]
fn the_grid_of_a_band_has_the_id_of_the_band_and_buttons() {
    assert_eq!(button_grid_id("__azwriter_band"), "__azwriter_band_buttons");
}

#[test]
fn a_wrapped_title_takes_the_lines_it_is_given_and_ends_in_an_ellipsis_after_them() {
    let one = wrapped_headline_css(26, 1);
    let two = wrapped_headline_css(26, 2);
    assert!(one.contains("line-clamp: 1;") && two.contains("line-clamp: 2;"), "{one} / {two}");
    assert!(two.contains("white-space: normal;"), "it wraps: {two}");
    assert!(!two.contains("nowrap"), "{two}");
    assert!(two.contains("overflow: hidden;"), "{two}");
    assert!(two.contains("line-height: 115%;"), "{two}");
}
