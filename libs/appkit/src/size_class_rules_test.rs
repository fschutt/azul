//! The thresholds of the size class, as one fixed table.

use super::*;

use SizeClass::{Huge, Large, Normal};

/// One row of [`TABLE`]: (what the row is, text scale, category points, window width, expected class).
type Row = (&'static str, Option<f32>, Option<u8>, f32, SizeClass);

static TABLE: &[Row] = &[
    ("nothing reported, a 412 dp phone", None, None, 412.0, Normal),
    ("the default scale", Some(1.0), None, 412.0, Normal),
    ("Android small font", Some(0.85), None, 412.0, Normal),
    ("Android Large font", Some(1.15), None, 412.0, Normal),
    ("just under Largest", Some(1.29), None, 412.0, Normal),
    ("Android Largest", Some(1.3), None, 412.0, Large),
    ("between Largest and 2.0", Some(1.5), None, 412.0, Large),
    ("just under Huge", Some(1.59), None, 412.0, Large),
    ("the first Huge scale", Some(1.6), None, 412.0, Huge),
    ("Android 2.0", Some(2.0), None, 412.0, Huge),
    ("a scale far past any setting", Some(9.0), None, 412.0, Huge),
    ("iOS default category (17 pt)", None, Some(17), 390.0, Normal),
    ("iOS extra small (14 pt)", None, Some(14), 390.0, Normal),
    ("iOS XL (19 pt)", None, Some(19), 390.0, Normal),
    ("iOS XXL (21 pt)", None, Some(21), 390.0, Normal),
    ("iOS XXXL (23 pt)", None, Some(23), 390.0, Large),
    ("iOS AX1 (28 pt)", None, Some(28), 390.0, Huge),
    ("iOS AX5 (53 pt)", None, Some(53), 390.0, Huge),
    ("the larger of scale and category wins", Some(1.0), Some(23), 390.0, Large),
    ("the larger of category and scale wins", Some(2.0), Some(17), 390.0, Huge),
    ("window 340 dp is wide enough", Some(1.0), None, 340.0, Normal),
    ("window just under 340 dp", Some(1.0), None, 339.9, Large),
    ("window 300 dp is Large", Some(1.0), None, 300.0, Large),
    ("window just under 300 dp", Some(1.0), None, 299.9, Huge),
    ("a narrow window and a large text: the worse of the two", Some(1.3), None, 290.0, Huge),
    ("a wide window and a large text: the text", Some(1.3), None, 800.0, Large),
    ("a narrow window and a default text: the window", Some(1.0), None, 320.0, Large),
    ("a window with no width is as narrow as can be", Some(1.0), None, 0.0, Huge),
    ("width not a number makes no class", Some(1.0), None, f32::NAN, Normal),
    ("scale not a number", Some(f32::NAN), None, 412.0, Normal),
    ("scale infinite", Some(f32::INFINITY), None, 412.0, Normal),
    ("scale zero", Some(0.0), None, 412.0, Normal),
    ("scale negative", Some(-2.0), None, 412.0, Normal),
    ("unknown category (0 points)", None, Some(0), 412.0, Normal),
];

#[test]
fn the_class_follows_the_table_of_thresholds() {
    for (what, scale, points, width, expected) in TABLE {
        assert_eq!(size_class(*scale, *points, *width), *expected, "{what}");
    }
}

#[test]
fn the_thresholds_are_the_numbers_of_the_picture() {
    assert_eq!(LARGE_FROM_SCALE, 1.3);
    assert_eq!(HUGE_FROM_SCALE, 1.6);
    assert_eq!(LARGE_BELOW_WIDTH_DP, 340.0);
    assert_eq!(HUGE_BELOW_WIDTH_DP, 300.0);
}

#[test]
fn a_worse_class_is_a_greater_one() {
    assert!(Normal < Large && Large < Huge);
    assert_eq!(Normal.max(Huge), Huge);
}

#[test]
fn a_category_is_its_body_size_over_the_default_one() {
    assert_eq!(effective_scale(None, Some(17)), 1.0);
    assert!((effective_scale(None, Some(28)) - 28.0 / 17.0).abs() < 1e-6);
    assert_eq!(effective_scale(None, None), 1.0);
    assert_eq!(effective_scale(Some(1.2), Some(17)), 1.2, "the larger of the two");
}

#[test]
fn every_scale_up_the_ladder_never_lowers_the_class() {
    let mut last = Normal;
    let mut scale = 0.5_f32;
    while scale < 4.0 {
        let class = size_class(Some(scale), None, 412.0);
        assert!(class >= last, "scale {scale}");
        last = class;
        scale += 0.01;
    }
    assert_eq!(last, Huge);
}

#[test]
fn the_two_recorded_queries_give_the_class_the_width_gives() {
    let mut width = 100.0_f32;
    while width < 900.0 {
        for (scale, points) in [(Some(1.0), None), (Some(1.4), None), (Some(2.0), None), (None, Some(23))] {
            let by_width = size_class(scale, points, width);
            let by_queries = size_class_from_queries(scale, points, width < LARGE_BELOW_WIDTH_DP, width < HUGE_BELOW_WIDTH_DP);
            assert_eq!(by_width, by_queries, "width {width}");
        }
        width += 0.5;
    }
}
