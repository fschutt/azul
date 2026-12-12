//! The size a drag reports is held to what the app keeps.

use super::*;

#[test]
fn a_size_that_is_no_size_is_the_widgets_default_and_a_huge_one_is_the_limit() {
    assert_eq!(clamped_preview_size(320.0), 320.0);
    assert_eq!(clamped_preview_size(0.0), 0.0);
    assert_eq!(clamped_preview_size(-5.0), 0.0);
    assert_eq!(clamped_preview_size(f32::NAN), 0.0);
    assert_eq!(clamped_preview_size(f32::INFINITY), 0.0);
    assert_eq!(clamped_preview_size(1.0e9), PREVIEW_SIZE_MAX);
}
