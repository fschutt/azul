//! The size class of the phone's chrome (plain Rust, tested without libazul): how much room the person's own settings leave a band. The
//! rules are one table so that no app derives them again. `crate::size_class` (feature `azul`) reads the settings and the window and asks
//! this module.
//!
//! Two things make the chrome tight. A larger text (Android's font size, iOS's content size category) makes every icon and line larger. A
//! narrower window (Android's Display size, iOS's Display Zoom: the same phone shows fewer logical dp) leaves less room for the same
//! chrome. The class is the worse of the two.
//!
//! | class  | text scale        | window width (dp)  | examples                                   |
//! |--------|-------------------|--------------------|--------------------------------------------|
//! | Normal | under 1.3         | 340 or wider       | default, Android "Large" (1.15), iOS XXL   |
//! | Large  | 1.3 to under 1.6  | 300 to under 340   | Android "Largest" (1.3), iOS XXXL (1.35)   |
//! | Huge   | 1.6 and up        | under 300          | iOS AX1 and up, Android 2.0                |

/// How tight the chrome is. The order is the order of the tightness: `Normal < Large < Huge`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SizeClass {
    /// The chrome at its drawn sizes.
    Normal,
    /// A larger text or a narrower window: the chrome is tight.
    Large,
    /// The text is about twice as large, or the window is very narrow: the chrome does not fit its drawn sizes.
    Huge,
}

/// The text scale from which the class is [`SizeClass::Large`]: Android's "Largest" font size is 1.3.
pub const LARGE_FROM_SCALE: f32 = 1.3;

/// The text scale from which the class is [`SizeClass::Huge`]: iOS AX1 (28 pt against 17 pt) is 1.65, Android's 2.0 is the largest.
pub const HUGE_FROM_SCALE: f32 = 1.6;

/// The window width, in dp, under which the class is [`SizeClass::Large`]: a phone at the smallest Display size / Display Zoom.
pub const LARGE_BELOW_WIDTH_DP: f32 = 340.0;

/// The window width, in dp, under which the class is [`SizeClass::Huge`].
pub const HUGE_BELOW_WIDTH_DP: f32 = 300.0;

/// The body size of iOS's default content size category (`Large`), in points: the factor of a category is its points over this.
pub const DEFAULT_CATEGORY_POINTS: f32 = 17.0;

/// The scale of the text: the larger of the system's text scale and the factor of the content size category (iOS reports the category,
/// Android the scale, the others derive one from the other). A value that is not a number, or is not positive, is ignored: nothing
/// reported is a scale of 1.0.
#[must_use]
pub fn effective_scale(text_scale: Option<f32>, category_points: Option<u8>) -> f32 {
    let scale = text_scale.filter(|s| s.is_finite() && *s > 0.0);
    let category = category_points.filter(|p| *p > 0).map(|p| f32::from(p) / DEFAULT_CATEGORY_POINTS);
    match (scale, category) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => 1.0,
    }
}

/// The class a text `scale` alone makes.
#[must_use]
pub fn class_of_scale(scale: f32) -> SizeClass {
    if scale >= HUGE_FROM_SCALE {
        SizeClass::Huge
    } else if scale >= LARGE_FROM_SCALE {
        SizeClass::Large
    } else {
        SizeClass::Normal
    }
}

/// The class a window makes that is `narrower_than_large` (under [`LARGE_BELOW_WIDTH_DP`]) and `narrower_than_huge` (under
/// [`HUGE_BELOW_WIDTH_DP`]). The layout callback asks these two as RECORDED queries (`LayoutCallbackInfo::window_width_less_than`), so that a
/// resize across a threshold builds the window again; reading the width itself would leave the DOM stale across exactly that resize.
#[must_use]
pub fn class_of_width_queries(narrower_than_large: bool, narrower_than_huge: bool) -> SizeClass {
    if narrower_than_huge {
        SizeClass::Huge
    } else if narrower_than_large {
        SizeClass::Large
    } else {
        SizeClass::Normal
    }
}

/// The class a window of `width_dp` alone makes. A width that is not a number makes no class; a window with no width is as narrow as can be.
#[must_use]
pub fn class_of_width(width_dp: f32) -> SizeClass {
    class_of_width_queries(width_dp < LARGE_BELOW_WIDTH_DP, width_dp < HUGE_BELOW_WIDTH_DP)
}

/// The class of the chrome from the two recorded queries of the window's width ([`class_of_width_queries`]) and the text: the worse of both.
#[must_use]
pub fn size_class_from_queries(
    text_scale: Option<f32>,
    category_points: Option<u8>,
    narrower_than_large: bool,
    narrower_than_huge: bool,
) -> SizeClass {
    class_of_scale(effective_scale(text_scale, category_points)).max(class_of_width_queries(narrower_than_large, narrower_than_huge))
}

/// The class of the chrome: the worse of what the text and the window make.
///
/// `text_scale` is `AccessibilityPreferences::text_scale`, `category_points` the body size of its `text_size_category` in points (None for
/// an unknown one), `width_dp` the logical width of the window.
#[must_use]
pub fn size_class(text_scale: Option<f32>, category_points: Option<u8>, width_dp: f32) -> SizeClass {
    size_class_from_queries(text_scale, category_points, width_dp < LARGE_BELOW_WIDTH_DP, width_dp < HUGE_BELOW_WIDTH_DP)
}

#[cfg(test)]
#[path = "size_class_rules_test.rs"]
mod size_class_rules_test;
