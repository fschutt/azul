//! When the window is a phone's, how wide its drawer is, when the key row shows.

use super::*;

#[test]
fn a_window_narrower_than_600_or_shorter_than_500_is_a_phones() {
    assert!(is_compact(411.0, 914.0), "a Pixel 8 upright");
    assert!(is_compact(402.0, 874.0), "an iPhone 16 Pro upright");
    assert!(is_compact(360.0, 640.0), "a small phone");
    assert!(is_compact(914.0, 411.0), "a phone on its side is short");
    assert!(is_compact(844.0, 390.0));
    assert!(!is_compact(1280.0, 800.0), "a desktop");
    assert!(!is_compact(1024.0, 768.0), "a tablet");
    assert!(!is_compact(600.0, 500.0), "the limits belong to the desktop");
    assert!(is_compact(599.9, 900.0) && is_compact(900.0, 499.9));
    assert!(is_compact(f32::NAN, 800.0) && is_compact(800.0, f32::INFINITY), "a size that is no number: the layout that fits every screen");
}

#[test]
fn the_drawer_is_most_of_the_width_between_its_limits_and_leaves_scrim_to_tap() {
    assert!((drawer_width(411.0) - 345.24).abs() < 0.1, "84 percent of a Pixel 8");
    assert_eq!(drawer_width(360.0), 302.4_f32.clamp(DRAWER_MIN, 320.0));
    assert_eq!(drawer_width(914.0), DRAWER_MAX, "never wider than the limit");
    assert_eq!(drawer_width(300.0), 260.0, "a window of 300 keeps 40 px of scrim: below the minimum, the scrim wins");
    assert_eq!(drawer_width(0.0), 0.0);
    assert_eq!(drawer_width(f32::NAN), 0.0);
    assert_eq!(drawer_width(-5.0), 0.0);
    for w in [200.0, 280.0, 320.0, 360.0, 411.0, 600.0] {
        assert!(drawer_width(w) <= (w - 40.0).max(0.0), "{w}: a strip of scrim stays");
    }
}

#[test]
fn the_key_row_shows_on_a_phone_with_a_file_once_the_editor_is_touched_or_the_keyboard_is_up() {
    assert!(key_row_visible(true, true, true, 0.0), "touched, no keyboard (a window of a phone's size on a desktop)");
    assert!(key_row_visible(true, true, false, 301.0), "the keyboard is up");
    assert!(!key_row_visible(true, true, false, 0.0), "neither");
    assert!(!key_row_visible(true, false, true, 301.0), "no file, nothing to type into");
    assert!(!key_row_visible(false, true, true, 301.0), "a desktop has its keyboard and no key row");
}

#[test]
fn opening_the_drawer_leaves_the_editor_and_closing_it_does_not_bring_the_row_back() {
    let mut p = PhoneState { editing: true, ..PhoneState::default() };
    p.toggle_drawer();
    assert!(p.drawer && !p.editing);
    p.toggle_drawer();
    assert!(!p.drawer && !p.editing);
}

#[test]
fn the_sheet_starts_at_half_and_the_numbers_are_finger_sized() {
    assert_eq!(PhoneState::default().sheet, Detent::Half);
    // numbers of the constants: checked when the crate is compiled
    const {
        assert!(TOUCH >= 48.0 && TOP_BAR >= TOUCH && KEY_ROW >= TOUCH);
        assert!(DRAWER_MIN < DRAWER_MAX && STATUS_BAR >= TOUCH);
    }
}

#[test]
fn a_keyboard_that_was_up_and_is_gone_ends_the_editing_and_one_never_seen_does_not() {
    // a window of a phone's size on a desktop: touched, no keyboard ever: the row stays
    let mut p = PhoneState { editing: true, ..PhoneState::default() };
    p.observe(0.0);
    assert!(p.editing, "no keyboard was up, so none went away");
    // a phone: the keyboard comes up, then the user puts it away
    p.observe(301.0);
    assert!(p.keyboard_seen && p.editing);
    p.observe(301.0);
    assert!(p.editing, "still up");
    p.observe(0.0);
    assert!(!p.editing && !p.keyboard_seen, "gone: the editor is no longer being typed into");
    // and a touch afterwards starts it again
    p.editing = true;
    p.observe(0.0);
    assert!(p.editing, "the keyboard is not up and was not seen since: the touch stands");
}

#[test]
fn the_editors_text_follows_the_system_text_size_between_the_default_and_twice_of_it() {
    assert_eq!(editor_scale(None), 1.0, "no preference known");
    assert_eq!(editor_scale(Some(1.0)), 1.0);
    assert_eq!(editor_scale(Some(1.3)), 1.3, "Android's largest step before 14");
    assert_eq!(editor_scale(Some(2.0)), 2.0, "Android's largest since 14");
    assert_eq!(editor_scale(Some(3.1)), EDITOR_SCALE_MAX, "iOS's largest accessibility size: the phone's width would be 14 columns");
    assert_eq!(editor_scale(Some(0.85)), 1.0, "smaller text: the code stays on its px rows");
    assert_eq!(editor_scale(Some(f32::NAN)), 1.0);
    assert_eq!(editor_scale(Some(f32::INFINITY)), 1.0, "a size that is not finite is not followed");
    // numbers of the constants: checked when the crate is compiled
    const {
        assert!(EDITOR_FONT > 0.0 && EDITOR_LINE >= EDITOR_FONT);
    }
}

/// The bars of the phone are boxes of fixed px: its chrome takes the system's text size up as far as the editor does (twice the default,
/// WCAG 1.4.4) and the window's root says so with the engine's cap, so the largest accessibility sizes of iOS (about 3.1) do not push the
/// icons and labels out of their bars.
#[test]
fn the_phones_chrome_follows_the_system_text_size_as_far_as_its_editor_and_no_further() {
    const {
        assert!(CHROME_SCALE_MAX >= 2.0);
        assert!(CHROME_SCALE_MAX <= EDITOR_SCALE_MAX);
    }
    assert_eq!(chrome_scale_css(), "--azul-text-scale-max: 2;", "the custom property the engine reads, and its value");
}
