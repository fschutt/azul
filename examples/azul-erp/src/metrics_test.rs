//! The widths the window needs, from what it is made of.

use super::*;

fn desktop() -> Room {
    Room {
        root_width: 1280.0,
        phone: false,
        sidebar: 240.0,
        preview: 320.0,
    }
}

#[test]
fn a_desktop_pane_has_the_window_less_the_sidebar_the_preview_and_the_hairlines() {
    assert_eq!(pane_width(&desktop()), 1280.0 - 240.0 - 320.0 - 4.0);
}

#[test]
fn a_phone_pane_has_the_rail_beside_it() {
    let room = Room {
        root_width: 411.0,
        phone: true,
        sidebar: 0.0,
        preview: 0.0,
    };
    assert_eq!(pane_width(&room), 411.0 - RAIL - 4.0);
}

#[test]
fn without_a_preview_the_pane_has_the_room_it_would_have_taken() {
    let mut room = desktop();
    room.preview = 0.0;
    assert_eq!(pane_width(&room), 1280.0 - 240.0 - 4.0);
}

#[test]
fn a_window_that_is_no_size_still_lays_a_pane_out() {
    for bad in [0.0, -5.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let room = Room {
            root_width: bad,
            phone: false,
            sidebar: bad,
            preview: bad,
        };
        assert_eq!(pane_width(&room), MIN_WIDTH, "{bad}");
    }
}

#[test]
fn a_size_beyond_the_cap_is_held_to_it() {
    assert_eq!(clean(1.0e9), MAX_PX);
    assert_eq!(clean(f32::NAN), 0.0);
    assert_eq!(clean(-1.0), 0.0);
    assert_eq!(clean(12.5), 12.5);
    let room = Room {
        root_width: 1.0e12,
        phone: false,
        sidebar: 0.0,
        preview: 0.0,
    };
    assert!(pane_width(&room) <= MAX_PX, "{}", pane_width(&room));
}

#[test]
fn a_small_phone_keeps_a_pane_a_finger_can_use() {
    // 360 px wide: the rail beside the pane, the hairlines around it
    let room = Room {
        root_width: 360.0,
        phone: true,
        sidebar: 0.0,
        preview: 0.0,
    };
    assert_eq!(pane_width(&room), 338.0);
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
