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
fn the_category_list_is_at_least_180_px_and_grows_with_its_names_up_to_45_percent_of_the_dialog() {
    let css = category_list_css();
    // a fixed width cut the names at twice the text size: the list has a least width, no width of its own
    assert!(css.contains("width: auto; min-width: 180px; max-width: 45%;"), "{css}");
    assert!(!css.split(';').any(|declaration| declaration.trim() == "width: 180px"), "{css}");
    // the stacked form is a row across the window: no least width, no cap
    let narrow = css.split(NARROW).nth(1).expect("the stacked form's block");
    assert!(narrow.contains("min-width: 0px; max-width: 100%;") && narrow.contains("flex-direction: row; flex-wrap: wrap;"), "{narrow}");
}
