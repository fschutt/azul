//! The table of content size categories: the same body sizes as azul's `TextSizeCategory::body_points`.

use super::*;
use crate::size_class_rules::DEFAULT_CATEGORY_POINTS;

const ALL: [TextSizeCategory; 12] = [
    TextSizeCategory::ExtraSmall,
    TextSizeCategory::Small,
    TextSizeCategory::Medium,
    TextSizeCategory::Large,
    TextSizeCategory::ExtraLarge,
    TextSizeCategory::ExtraExtraLarge,
    TextSizeCategory::ExtraExtraExtraLarge,
    TextSizeCategory::AccessibilityMedium,
    TextSizeCategory::AccessibilityLarge,
    TextSizeCategory::AccessibilityExtraLarge,
    TextSizeCategory::AccessibilityExtraExtraLarge,
    TextSizeCategory::AccessibilityExtraExtraExtraLarge,
];

#[test]
fn an_unknown_category_has_no_size_and_the_default_one_is_the_base_of_the_factor() {
    assert_eq!(category_points(TextSizeCategory::Unknown), None);
    assert_eq!(category_points(TextSizeCategory::Large), Some(DEFAULT_CATEGORY_POINTS as u8));
}

#[test]
fn a_larger_category_has_a_larger_body_size() {
    let points: Vec<u8> = ALL.iter().map(|c| category_points(*c).expect("a known category has a size")).collect();
    assert_eq!(points, [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53]);
    assert!(points.windows(2).all(|pair| pair[0] < pair[1]));
}
