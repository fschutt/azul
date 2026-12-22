//! A new window is on a screen that is there and has room on it.

use super::*;

/// A MacBook's screen of 1440 x 900 points: the menu bar takes 25 at the top, the Dock 70 at the foot.
const LAPTOP: Usable = Usable { x: 0.0, y: 25.0, width: 1440.0, height: 805.0, scale: 1.0, primary: true };
/// A second screen at its right, at 200 % (its units are physical px).
const BESIDE: Usable = Usable { x: 1440.0, y: 0.0, width: 3840.0, height: 2080.0, scale: 2.0, primary: false };

#[test]
fn a_first_start_is_in_the_middle_of_the_usable_part_of_the_main_screen() {
    assert_eq!(opening((1100.0, 720.0), None, None, &[BESIDE, LAPTOP]), Some(((1100.0, 720.0), (170, 68))));
    // the app asks for a screen
    assert_eq!(opening((1100.0, 720.0), None, Some(0), &[BESIDE, LAPTOP]), Some(((1100.0, 720.0), (2260, 320))));
}

#[test]
fn a_first_start_is_never_larger_than_the_usable_part_and_still_a_window() {
    let (size, at) = opening((1500.0, 1000.0), None, None, &[LAPTOP]).expect("a place");
    assert!(size.0 < LAPTOP.width && size.1 + TITLE_BAR < LAPTOP.height, "{size:?}");
    assert!(at.0 > 0 && at.1 > 25, "{at:?}: below the menu bar");
    // only the direction without room is cut
    assert_eq!(opening((900.0, 1000.0), None, None, &[LAPTOP]).map(|(size, _)| size.0), Some(900.0));
    // the units of a screen are not the units of the size: 1500 x 900 has room at 200 %
    assert_eq!(opening((1500.0, 900.0), None, None, &[BESIDE]).map(|(size, _)| size), Some((1500.0, 900.0)));
}

#[test]
fn a_window_the_user_placed_stays_there_with_its_size() {
    let left = (1440.0, 805.0);
    assert_eq!(opening(left, Some((0, 25)), None, &[LAPTOP]), Some((left, (0, 25))), "as big as the usable part");
    assert_eq!(opening((900.0, 600.0), Some((-300, 400)), None, &[LAPTOP]), Some(((900.0, 600.0), (-300, 400))), "it hangs over the edge");
    assert_eq!(opening((900.0, 600.0), Some((2000, 100)), Some(0), &[LAPTOP, BESIDE]), Some(((900.0, 600.0), (2000, 100))));
}

#[test]
fn a_window_of_a_monitor_that_is_gone_comes_back_to_the_main_screen() {
    assert_eq!(opening((900.0, 600.0), Some((5400, 200)), None, &[LAPTOP]), Some(((900.0, 600.0), (270, 128))));
    let (size, at) = opening((2200.0, 1300.0), Some((1500, 100)), None, &[LAPTOP]).expect("a place");
    assert!(size.0 < LAPTOP.width && size.1 < LAPTOP.height && at.0 > 0 && at.1 > 25, "{size:?} {at:?}");
}

#[test]
fn without_a_screen_the_system_decides() {
    assert_eq!(opening((900.0, 600.0), None, None, &[]), None);
    assert_eq!(opening((900.0, 600.0), None, Some(3), &[Usable { width: 0.0, ..LAPTOP }]), None);
}
