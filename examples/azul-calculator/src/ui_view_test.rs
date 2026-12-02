//! Which view a window shows and which mode tabs it offers, by its size. No window.

use super::*;

#[test]
fn a_phone_on_its_side_stays_on_the_standard_calculator() {
    // iPhone 16 Pro and Pixel 8 in landscape: wide, but far too short for the programmer's panel.
    assert_eq!(view_for_size(874.0, 402.0), View::Micro);
    assert_eq!(view_for_size(915.0, 412.0), View::Micro);
    // A window wide and tall enough is the programmer one; one pixel short of the height is not.
    assert_eq!(view_for_size(PROGRAMMER_MIN_WIDTH, PROGRAMMER_MIN_HEIGHT), View::Programmer);
    assert_eq!(view_for_size(PROGRAMMER_MIN_WIDTH, PROGRAMMER_MIN_HEIGHT - 1.0), View::Micro);
    assert_eq!(view_for_size(PROGRAMMER_MIN_WIDTH - 1.0, 900.0), View::Micro);
}

#[test]
fn the_programmer_and_graphing_tabs_are_only_for_a_window_that_can_hold_them() {
    // A phone (portrait or on its side) and the default window: the standard calculator, the
    // dates and the units.
    let small = [Pin::Standard, Pin::Date, Pin::Convert];
    assert_eq!(tab_pins(412.0, 915.0), small);
    assert_eq!(tab_pins(915.0, 412.0), small, "a phone on its side is too short for the programmer's panel");
    assert_eq!(tab_pins(340.0, 560.0), small);
    // Wide and tall enough for the panel beside the keys: the programmer one too.
    let medium = [Pin::Standard, Pin::Programmer, Pin::Date, Pin::Convert];
    assert_eq!(tab_pins(PROGRAMMER_MIN_WIDTH, PROGRAMMER_MIN_HEIGHT), medium);
    assert_eq!(tab_pins(800.0, 600.0), medium);
    // And for the graph (a tablet's 1024 x 768 holds it): the graphing one as well.
    let large = [Pin::Standard, Pin::Programmer, Pin::Graphing, Pin::Date, Pin::Convert];
    assert_eq!(tab_pins(GRAPH_MIN_WIDTH, GRAPH_MIN_HEIGHT), large);
    assert_eq!(tab_pins(1024.0, 768.0), large);
    assert_eq!(tab_pins(GRAPH_MIN_WIDTH, GRAPH_MIN_HEIGHT - 1.0), medium, "tall enough is part of it");
    assert!(!tab_pins(340.0, 560.0).contains(&Pin::Auto), "Auto is no tab: it is the window's size");
}

#[test]
fn the_tabs_follow_the_views_the_size_picks() {
    // Whatever view the size alone shows has its tab (the active one is found by its view).
    for (w, h) in [(340.0, 560.0), (412.0, 915.0), (915.0, 412.0), (720.0, 560.0), (1024.0, 768.0), (1400.0, 900.0)] {
        let shown = view_for_size(w, h);
        assert!(
            tab_pins(w, h).iter().any(|p| p.view() == Some(shown)),
            "{w} x {h} shows {shown:?}, which has no tab"
        );
    }
}

#[test]
fn a_pinned_view_a_window_cannot_hold_shows_what_the_size_would() {
    assert_eq!(view_of_pin(Pin::Graphing, 412.0, 915.0), View::Micro);
    assert_eq!(view_of_pin(Pin::Graphing, 800.0, 600.0), View::Programmer);
    assert_eq!(view_of_pin(Pin::Graphing, 1200.0, 800.0), View::Graph);
    assert_eq!(view_of_pin(Pin::Programmer, 412.0, 915.0), View::Micro, "a phone is too narrow for the panel");
    assert_eq!(view_of_pin(Pin::Programmer, 915.0, 412.0), View::Micro, "and a phone on its side too short");
    assert_eq!(view_of_pin(Pin::Programmer, 1200.0, 800.0), View::Programmer, "the user's pin beats the size where it fits");
    assert_eq!(view_of_pin(Pin::Programmer, 1500.0, 1000.0), View::Programmer);
    // The other pins are the user's whatever the window.
    assert_eq!(view_of_pin(Pin::Date, 360.0, 640.0), View::Date);
    assert_eq!(view_of_pin(Pin::Convert, 1920.0, 1080.0), View::Convert);
    assert_eq!(view_of_pin(Pin::Standard, 1920.0, 1080.0), View::Micro);
    assert_eq!(view_of_pin(Pin::Auto, 1920.0, 1080.0), View::Graph);
    assert_eq!(view_of_pin(Pin::Auto, 340.0, 560.0), View::Micro);
}

#[test]
fn every_tab_has_a_view_and_a_word() {
    for pin in tab_pins(2000.0, 1200.0) {
        assert!(pin.view().is_some(), "{}", pin.key());
        assert!(pin.label().contains("-mode-"), "{}", pin.label());
    }
}

/// The default desktop window is narrow: it stacks its tabs under the buttons; the views that need
/// more room (the programmer's) are wide enough to keep the tabs and the buttons in one row.
const _: () = assert!(DEFAULT_SIZE.0 < STACK_MODES_BELOW);
const _: () = assert!(PROGRAMMER_MIN_WIDTH >= STACK_MODES_BELOW);

#[test]
fn a_phone_is_on_its_side_when_it_is_wide_and_short() {
    // iPhone SE, Pixel 8 and iPhone 16 Pro turned: wide enough for a column of keys, shorter than 520.
    assert!(is_landscape_phone(true, false, true));
    // Portrait (narrow, tall), a tablet (wide, tall), a desktop window of the same size.
    assert!(!is_landscape_phone(true, true, false));
    assert!(!is_landscape_phone(true, false, false));
    assert!(!is_landscape_phone(false, false, true), "a desktop window is no phone");
    assert!(!is_landscape_phone(true, true, true), "too narrow to put the keys beside the display");
}

/// The wide-and-short window (a phone on its side) is narrower than the programmer's: it is the standard one.
const _: () = assert!(LANDSCAPE_MIN_WIDTH < PROGRAMMER_MIN_WIDTH);

#[test]
fn a_window_holds_the_programmer_and_the_graph_only_at_the_room_the_text_size_needs() {
    // 1280 x 800: the graph at the design's text size, the standard calculator at twice it
    assert_eq!(view_for_size_at(1280.0, 800.0, 1.0), View::Graph);
    assert_eq!(view_for_size_at(1280.0, 800.0, 1.3), View::Programmer, "900 x 1.3 = 1170 wide, 700 x 1.3 = 910 high");
    assert_eq!(view_for_size_at(1280.0, 800.0, 2.0), View::Micro);
    // the plain function is the design's text size
    for (w, h) in [(340.0, 560.0), (700.0, 600.0), (1280.0, 800.0), (899.0, 700.0)] {
        assert_eq!(view_for_size(w, h), view_for_size_at(w, h, 1.0), "{w} x {h}");
    }
}

#[test]
fn the_room_a_text_size_needs_is_never_under_one_and_never_over_four() {
    assert_eq!(room_scale(None), 1.0);
    assert_eq!(room_scale(Some(0.7)), 1.0, "a smaller text needs no less room than the design's");
    assert_eq!(room_scale(Some(1.3)), 1.3);
    assert_eq!(room_scale(Some(9.0)), 4.0);
    assert_eq!(room_scale(Some(f32::NAN)), 1.0);
    assert_eq!(room_scale(Some(f32::INFINITY)), 1.0);
}
