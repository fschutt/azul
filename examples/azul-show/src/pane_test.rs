//! The notes pane's state and the room the slide has.

use super::*;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn the_pane_is_closed_until_the_notes_are_asked_for_or_a_find_is_open() {
    assert!(!shown(false, false, false), "closed by default");
    assert!(shown(true, false, false), "the notes toggle opens it");
    assert!(shown(false, true, false), "a Find takes the pane");
    assert!(shown(true, true, false));
}

#[test]
fn on_the_notes_page_the_notes_toggle_opens_no_pane_but_a_find_still_does() {
    assert!(!shown(true, false, true), "the page holds the notes itself");
    assert!(shown(false, true, true));
    assert!(shown(true, true, true));
}

#[test]
fn the_notes_field_is_in_the_pane_only_while_asked_for_and_not_on_the_notes_page() {
    assert!(holds_notes(true, false));
    assert!(!holds_notes(false, false));
    assert!(!holds_notes(true, true), "one notes field per window: the page's");
    assert!(!holds_notes(false, true));
}

#[test]
fn a_size_the_preview_reports_is_kept_when_it_is_a_size_and_dropped_when_it_is_not() {
    assert!(near(kept_size(320.0), 320.0));
    assert!(near(kept_size(0.5), 0.5));
    assert_eq!(kept_size(0.0), 0.0);
    assert_eq!(kept_size(-12.0), 0.0);
    assert_eq!(kept_size(f32::NAN), 0.0);
    assert_eq!(kept_size(f32::INFINITY), 0.0);
}

#[test]
fn the_right_hand_pane_is_320_wide_until_dragged_and_held_between_its_floor_and_its_share() {
    assert!(near(pane_width(0.0, 1000.0), PANE_WIDTH_DEFAULT));
    assert!(near(pane_width(450.0, 1000.0), 450.0));
    assert!(near(pane_width(50.0, 1000.0), PANE_WIDTH_MIN), "not narrower than the floor");
    assert!(near(pane_width(900.0, 1000.0), 600.0), "not wider than 60 % of the room");
}

#[test]
fn a_tiny_or_broken_room_never_asks_for_a_pane_wider_than_the_floor_allows() {
    assert!(near(pane_width(0.0, 100.0), PANE_WIDTH_MIN));
    assert!(near(pane_width(500.0, 0.0), PANE_WIDTH_MIN));
    assert!(near(pane_width(500.0, f32::NAN), PANE_WIDTH_MIN));
}

#[test]
fn the_slide_fits_the_room_of_a_desktop_window_both_ways() {
    // 1280 x 800, the sidebar open (220 wide), the thumbnails beside the slide
    let room = canvas_room(1280.0 - 220.0, 800.0, THUMBS_WIDTH, false);
    assert!(near(room.width, 1060.0 - THUMBS_WIDTH - 2.0 * CANVAS_MARGIN));
    assert!(near(room.height, 800.0 - DESKTOP_CHROME - 2.0 * CANVAS_MARGIN));
    let scale = fit_scale(room, 1920.0, 1080.0, false);
    assert!(scale > 0.35 && scale < 0.5, "{scale}");
    assert!(scale <= room.width / 1920.0 + 0.0001);
    assert!(scale <= room.height / 1080.0 + 0.0001);
}

#[test]
fn an_open_pane_takes_width_from_the_slide_and_never_gives_it_back_a_bigger_scale() {
    let without = fit_scale(canvas_room(1060.0, 800.0, THUMBS_WIDTH, false), 1920.0, 1080.0, false);
    let with = fit_scale(
        canvas_room(1060.0, 800.0, THUMBS_WIDTH + pane_width(0.0, 1060.0), false),
        1920.0,
        1080.0,
        false,
    );
    assert!(with < without, "{with} against {without}");
}

#[test]
fn on_a_phone_the_slide_fits_the_width_and_the_height_scrolls() {
    let room = canvas_room(411.0 - 18.0, 914.0, 0.0, true);
    assert!(near(room.width, 411.0 - 18.0 - 2.0 * PHONE_CANVAS_MARGIN));
    let scale = fit_scale(room, 1920.0, 1080.0, true);
    assert!(near(scale, room.width / 1920.0));
    // a window as short as a keyboard leaves it: the same scale, the canvas scrolls
    let short = canvas_room(411.0 - 18.0, 200.0, 0.0, true);
    assert!(near(fit_scale(short, 1920.0, 1080.0, true), scale));
}

#[test]
fn the_scale_stays_between_five_percent_and_four_hundred() {
    let tiny = Room { width: 1.0, height: 1.0 };
    assert!(near(fit_scale(tiny, 1920.0, 1080.0, false), MIN_SCALE));
    let huge = Room { width: 100_000.0, height: 100_000.0 };
    assert!(near(fit_scale(huge, 1920.0, 1080.0, false), MAX_SCALE));
    assert!(near(scale_of(0.0), MIN_SCALE));
    assert!(near(scale_of(10_000.0), MAX_SCALE));
    assert!(near(scale_of(100.0), 1.0));
    assert!(near(scale_of(f32::NAN), 1.0), "a zoom that is no number is 100 %");
    assert!(near(scale_of(f32::INFINITY), 1.0));
}

#[test]
fn a_window_too_small_for_the_chrome_still_has_a_room_of_a_pixel() {
    let room = canvas_room(10.0, 10.0, 500.0, false);
    assert!(near(room.width, 1.0) && near(room.height, 1.0));
    assert!(fit_scale(room, 1920.0, 1080.0, false) >= MIN_SCALE);
}

#[test]
fn a_slide_of_no_size_does_not_divide_by_zero() {
    let room = Room { width: 800.0, height: 600.0 };
    assert!(fit_scale(room, 0.0, 0.0, false).is_finite());
    assert!(fit_scale(room, 0.0, 0.0, true).is_finite());
}

#[test]
fn the_zoom_says_whole_percent() {
    assert!(near(percent_of(0.4349), 43.0));
    assert!(near(percent_of(1.0), 100.0));
    assert!(near(percent_of(scale_of(250.0)), 250.0));
}

#[test]
fn the_status_bar_shows_the_language_only_where_the_main_view_has_room_for_it() {
    assert!(status_shows_language(1000.0), "a desktop window");
    assert!(status_shows_language(STATUS_ROOM_FOR_LANGUAGE));
    assert!(!status_shows_language(644.0), "a phone in landscape with the sidebar open");
}

