//! What a virtual view may claim: the one limit on the sizes and places its callback reports.
//!
//! A virtual view's callback answers with two rects, the window of rows it built
//! (`materialized`) and the document it stands for (`virtual_rect`). Nothing on the way from
//! that answer to the pixels is made for `1e30`: the scroll bounds, the scrollbar thumb and the
//! compositor's move of the old pixels all do whole-pixel arithmetic on the numbers, and a
//! number that does not fit an `i32` overflows it (a dev build panics, a release build draws
//! the wrong rows).
//!
//! The answer is held to [`WindowSettings::max_virtual_view_extent`] before anything reads it.
//! An extent is held to `0..=limit`, a place to `-limit..=limit`, and a NaN is zero. The limit
//! is the settings' to move: `0` is no limit.
//!
//! [`WindowSettings::max_virtual_view_extent`]: crate::settings::WindowSettings::max_virtual_view_extent

use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};

/// An extent held to `0..=max`; NaN is an empty extent.
const fn hold_extent(value: f32, max: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, max)
    }
}

/// A place held to `-max..=max`; NaN is the origin.
const fn hold_place(value: f32, max: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(-max, max)
    }
}

/// The rect a callback reported, held to `limit` pixels, or `None` when it already lies
/// within the limit (and so there is nothing to say). `limit == 0` holds nothing.
#[must_use]
pub fn hold_rect(rect: LogicalRect, limit: u32) -> Option<LogicalRect> {
    if limit == 0 {
        return None;
    }
    let max = limit as f32;
    let held = LogicalRect::new(
        LogicalPosition::new(
            hold_place(rect.origin.x, max),
            hold_place(rect.origin.y, max),
        ),
        LogicalSize::new(
            hold_extent(rect.size.width, max),
            hold_extent(rect.size.height, max),
        ),
    );
    // Bitwise: a NaN that was held to zero is a change, `==` could not say so.
    let same = [
        (rect.origin.x, held.origin.x),
        (rect.origin.y, held.origin.y),
        (rect.size.width, held.size.width),
        (rect.size.height, held.size.height),
    ]
    .iter()
    .all(|(before, after)| before.to_bits() == after.to_bits());
    (!same).then_some(held)
}

/// What one held rect says in the diagnostic: what it was, what it reported, what it is now.
#[must_use]
pub fn held_phrase(what: &str, before: LogicalRect, after: LogicalRect) -> String {
    format!(
        "the {what} reported origin {:?},{:?} size {:?}x{:?} and is now origin {},{} size {}x{}",
        before.origin.x,
        before.origin.y,
        before.size.width,
        before.size.height,
        after.origin.x,
        after.origin.y,
        after.size.width,
        after.size.height,
    )
}

/// The diagnostic for a view whose answer was held: what each held rect said, the limit, and
/// where the limit is moved.
#[must_use]
pub fn held_message(limit: u32, phrases: &[String]) -> String {
    format!(
        "[azul][virtual view] the answer of a virtual view is held to {limit} px: {}; \
         AZ_MAX_VIRTUAL_VIEW_EXTENT moves the limit, 0 removes it",
        phrases.join("; ")
    )
}

#[cfg(test)]
#[path = "virtual_view_limits_test.rs"]
mod tests;
