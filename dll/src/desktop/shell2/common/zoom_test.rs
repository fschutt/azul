//! A window fills exactly the usable part of its screen and goes back to the frame it had.

use super::*;

/// A MacBook of 1440 x 900 points, counted from the bottom left: 70 of Dock at the foot, 25 of menu bar at the top.
const USABLE: ScreenFrame = ScreenFrame { x: 0.0, y: 70.0, width: 1440.0, height: 805.0 };
const WINDOW: ScreenFrame = ScreenFrame { x: 200.0, y: 150.0, width: 1100.0, height: 640.0 };

#[test]
fn a_maximized_window_covers_the_usable_part_and_goes_back_to_its_old_frame() {
    let mut zoom = Zoom::default();
    let full = zoom.fill(WINDOW, USABLE);
    assert_eq!(full, USABLE, "not a title bar's height less");
    assert!(full.fills(&USABLE));
    assert_eq!(zoom.go_back(USABLE), WINDOW);
}

#[test]
fn asking_twice_keeps_the_first_frame() {
    let mut zoom = Zoom::default();
    let full = zoom.fill(WINDOW, USABLE);
    let _ = zoom.fill(full, USABLE);
    assert_eq!(zoom.go_back(USABLE), WINDOW);
}

#[test]
fn the_green_button_and_the_program_share_one_memory() {
    let mut zoom = Zoom::default();
    let full = zoom.toggle(WINDOW, USABLE);
    assert_eq!(full, USABLE);
    assert_eq!(zoom.toggle(full, USABLE), WINDOW);
    let _ = zoom.fill(WINDOW, USABLE);
    assert_eq!(zoom.toggle(USABLE, USABLE), WINDOW, "the program filled it, the button takes it back");
}

#[test]
fn a_window_that_hung_over_the_edge_goes_back_there() {
    let mut zoom = Zoom::default();
    let over = ScreenFrame { x: 1000.0, y: -40.0, ..WINDOW };
    let _ = zoom.fill(over, USABLE);
    assert_eq!(zoom.go_back(USABLE), over);
}

#[test]
fn a_window_that_starts_filled_goes_back_to_a_size_that_has_room() {
    let mut zoom = Zoom::filled_at_start(WINDOW, USABLE);
    assert_eq!(zoom.go_back(USABLE), WINDOW);
    let too_large = ScreenFrame { width: 1920.0, height: 1080.0, ..WINDOW };
    let mut zoom = Zoom::filled_at_start(too_large, USABLE);
    let back = zoom.go_back(USABLE);
    assert!(back.width <= USABLE.width && back.height <= USABLE.height, "{back:?}");
}

#[test]
fn without_a_frame_to_go_back_to_it_is_a_smaller_window_in_the_middle() {
    let back = Zoom::default().go_back(USABLE);
    assert_eq!((back.width, back.height), (1080.0, 604.0));
    assert_eq!(back.x, 180.0);
    assert!(!back.fills(&USABLE));
    // a kept frame that fills the screen is none
    let mut zoom = Zoom::filled_at_start(USABLE, USABLE);
    assert!(!zoom.go_back(USABLE).fills(&USABLE));
}

#[test]
fn a_frame_of_a_screen_that_is_gone_comes_to_this_one() {
    let mut zoom = Zoom::default();
    let _ = zoom.fill(ScreenFrame { x: 3000.0, ..WINDOW }, USABLE);
    let back = zoom.go_back(USABLE);
    assert_eq!((back.width, back.height), (WINDOW.width, WINDOW.height));
    assert!(back.touches(&USABLE), "{back:?}");
}
