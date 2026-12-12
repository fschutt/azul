//! The header of the version history keeps clear of the window controls.

use super::*;

fn insets(left: f32, right: f32, height: f32) -> TitleInsets {
    TitleInsets { left, right, height }
}

#[test]
fn the_header_keeps_the_room_of_the_controls_at_the_right_on_linux_and_windows() {
    let css = header_css(insets(0.0, 138.0, 35.0));
    assert!(css.contains("padding: 6px 150px 6px 12px;"), "{css}");
}

#[test]
fn the_header_keeps_the_room_of_the_traffic_lights_at_the_left_on_macos() {
    let css = header_css(insets(78.0, 0.0, 28.0));
    assert!(css.contains("padding: 6px 12px 6px 90px;"), "{css}");
}

#[test]
fn a_window_with_no_controls_over_its_content_keeps_the_plain_padding() {
    let css = header_css(insets(0.0, 0.0, 0.0));
    assert!(css.contains("padding: 6px 12px 6px 12px;"), "{css}");
}

#[test]
fn the_header_is_as_tall_as_the_title_bar_and_a_negative_inset_is_none() {
    let css = header_css(insets(-5.0, -5.0, 35.0));
    assert!(css.contains("min-height: 35px;"), "{css}");
    assert!(css.contains("padding: 6px 12px 6px 12px;"), "{css}");
}
