//! When the window has a Preview, and the size a drag may leave it at: plain numbers.

use super::*;

#[test]
fn the_preview_shows_with_the_list_and_contacts_only() {
    assert!(shows(true, true, true));
    assert!(!shows(false, true, true), "a screen that replaces the list has the width to itself");
    assert!(!shows(true, false, true), "nothing is read yet");
    assert!(!shows(true, true, false), "no contact to show");
}

#[test]
fn a_dragged_size_is_held_to_what_the_app_keeps() {
    assert!((clamped_preview_size(320.0) - 320.0).abs() < f32::EPSILON);
    assert!(clamped_preview_size(0.0).abs() < f32::EPSILON);
    assert!(clamped_preview_size(-5.0).abs() < f32::EPSILON);
    assert!(clamped_preview_size(f32::NAN).abs() < f32::EPSILON);
    assert!(clamped_preview_size(f32::INFINITY).abs() < f32::EPSILON);
    assert!((clamped_preview_size(1.0e9) - PREVIEW_SIZE_MAX).abs() < f32::EPSILON);
}
