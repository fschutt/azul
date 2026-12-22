//! The settings dialog's narrow form: where a window starts to be narrow.

use super::*;

#[test]
fn a_window_under_600_px_is_narrow_and_one_from_600_is_not() {
    assert!(narrow(360.0));
    assert!(narrow(599.9));
    assert!(!narrow(600.0));
    assert!(!narrow(1280.0));
}

#[test]
fn a_width_that_is_no_number_is_narrow() {
    assert!(narrow(f32::NAN));
    assert!(narrow(f32::NEG_INFINITY));
    assert!(narrow(f32::INFINITY));
}

#[test]
fn the_media_condition_and_the_width_say_the_same_number() {
    // `NARROW` is a media query on the window's width, `NARROW_WIDTH` the same edge for the code: one below it, one at it
    let edge = NARROW_WIDTH as u32;
    assert!(NARROW.contains(&format!("max-width: {}px", edge - 1)), "{NARROW} vs {edge}");
}

#[test]
fn the_categories_are_one_row_that_wraps_and_the_chosen_one_has_the_accent() {
    let css = category_list_css();
    assert!(css.contains("flex-direction: row; flex-wrap: wrap;"), "{css}");
    // a fixed width cut the names at twice the text size
    let fixed = |css: &str| css.split(NARROW).next().unwrap_or(css).split(';').any(|d| d.trim().starts_with("width:"));
    assert!(!fixed(&css) && !fixed(&category_css(true)), "{css}");
    assert!(category_css(true).contains("border-bottom: 2px solid system:accent;"));
    assert!(category_css(false).contains("border-bottom: 2px solid transparent;"), "the names do not move when another is chosen");
}
