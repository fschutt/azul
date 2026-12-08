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
fn a_phones_band_button_is_44_by_30_and_a_desktops_36_by_28_at_the_normal_text_size() {
    assert_eq!(band_button_px(true), (44, 30));
    assert_eq!(band_button_px(false), (36, 28));
}

#[test]
fn the_grid_has_two_columns_that_follow_the_buttons_and_no_width_of_its_own() {
    let css = button_grid_css(false);
    assert!(css.contains("display: grid; grid-template-columns: auto auto;"), "{css}");
    let fixed = css.split(';').map(str::trim).any(|declaration| declaration.starts_with("width:") || declaration.starts_with("height:"));
    assert!(!fixed, "{css}");
}

#[test]
fn the_grid_of_a_band_has_the_id_of_the_band_and_buttons() {
    assert_eq!(button_grid_id("__azwriter_band"), "__azwriter_band_buttons");
}

#[test]
fn in_one_row_the_grid_has_four_columns_and_otherwise_two() {
    let one = button_grid_css(true);
    assert!(one.contains("grid-template-columns: auto auto auto auto;"), "{one}");
    let two = button_grid_css(false);
    assert!(two.contains("grid-template-columns: auto auto;"), "{two}");
}
