//! The size class from the window the layout callback is asked for (feature `azul`): the rules are in [`crate::size_class_rules`].

use azul::{callbacks::LayoutCallbackInfo, css::TextSizeCategory};

pub use crate::size_class_rules::SizeClass;
use crate::size_class_rules::{size_class_from_queries, HUGE_BELOW_WIDTH_DP, LARGE_BELOW_WIDTH_DP};

/// The body size of a content size category in points, `None` for an unknown one (the same table as azul's `body_points`).
#[must_use]
pub const fn category_points(category: TextSizeCategory) -> Option<u8> {
    match category {
        TextSizeCategory::Unknown => None,
        TextSizeCategory::ExtraSmall => Some(14),
        TextSizeCategory::Small => Some(15),
        TextSizeCategory::Medium => Some(16),
        TextSizeCategory::Large => Some(17),
        TextSizeCategory::ExtraLarge => Some(19),
        TextSizeCategory::ExtraExtraLarge => Some(21),
        TextSizeCategory::ExtraExtraExtraLarge => Some(23),
        TextSizeCategory::AccessibilityMedium => Some(28),
        TextSizeCategory::AccessibilityLarge => Some(33),
        TextSizeCategory::AccessibilityExtraLarge => Some(40),
        TextSizeCategory::AccessibilityExtraExtraLarge => Some(47),
        TextSizeCategory::AccessibilityExtraExtraExtraLarge => Some(53),
    }
}

/// How tight the chrome is for this window and this person's text settings. One answer for every app: Normal, Large or Huge.
///
/// It asks the engine's recorded queries (the accessibility preferences, the two width thresholds), so the layout runs again when the
/// text size changes or a resize crosses a threshold.
#[must_use]
pub fn size_class(info: &LayoutCallbackInfo) -> SizeClass {
    let preferences = info.get_accessibility_preferences();
    // Both are asked every time, so both are recorded.
    let narrower_than_large = info.window_width_less_than(LARGE_BELOW_WIDTH_DP);
    let narrower_than_huge = info.window_width_less_than(HUGE_BELOW_WIDTH_DP);
    size_class_from_queries(
        preferences.text_scale.into_option(),
        category_points(preferences.text_size_category),
        narrower_than_large,
        narrower_than_huge,
    )
}

#[cfg(test)]
#[path = "size_class_test.rs"]
mod size_class_test;
