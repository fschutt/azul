//! The widths the window needs, from what it is made of.

use super::*;

#[test]
fn a_desktop_pane_has_the_main_region_less_the_preview_and_the_hairlines() {
    // 1280 px window, the 240 px sidebar: 1040 px of main region
    assert_eq!(pane_width(1040.0, 0.0, 320.0), 1040.0 - 320.0 - 4.0);
}

#[test]
fn a_phone_pane_has_the_rail_beside_it() {
    assert_eq!(pane_width(411.0, 18.0, 0.0), 411.0 - 18.0 - 4.0);
}

#[test]
fn the_preview_is_docked_at_the_right_of_a_desktop_only() {
    assert_eq!(preview_width(0.0, true, false), PREVIEW_WIDTH, "the widget's default");
    assert_eq!(preview_width(400.0, true, false), 400.0, "as dragged");
    assert_eq!(preview_width(400.0, false, false), 0.0, "no Preview");
    assert_eq!(preview_width(400.0, true, true), 0.0, "a phone's pane lies under the table");
    for bad in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let width = preview_width(bad, true, false);
        assert!(width > 0.0 && width <= MAX_PX, "{bad}: {width}");
    }
}

#[test]
fn a_window_that_is_no_size_still_lays_a_pane_out() {
    for bad in [0.0, -5.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(pane_width(bad, bad, bad), MIN_WIDTH, "{bad}");
    }
}

#[test]
fn a_size_beyond_the_cap_is_held_to_it() {
    assert_eq!(clean(1.0e9), MAX_PX);
    assert_eq!(clean(f32::NAN), 0.0);
    assert_eq!(clean(-1.0), 0.0);
    assert_eq!(clean(12.5), 12.5);
    assert!(pane_width(1.0e12, 0.0, 0.0) <= MAX_PX);
}

#[test]
fn a_small_phone_keeps_a_pane_a_finger_can_use() {
    // 360 px wide: the rail beside the pane, the hairlines around it
    assert_eq!(pane_width(360.0, 18.0, 0.0), 338.0);
}

#[test]
fn the_text_scale_is_what_the_system_reported_within_the_engines_bounds() {
    assert_eq!(text_scale_of(None), 1.0);
    assert_eq!(text_scale_of(Some(1.0)), 1.0);
    assert_eq!(text_scale_of(Some(1.3)), 1.3);
    assert_eq!(text_scale_of(Some(2.0)), 2.0);
    assert_eq!(text_scale_of(Some(0.1)), SCALE_MIN);
    assert_eq!(text_scale_of(Some(9.0)), SCALE_MAX);
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(text_scale_of(Some(bad)), 1.0, "{bad}");
    }
}
