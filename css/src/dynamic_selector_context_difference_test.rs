//! `DynamicSelectorContext::differs_in` names the fields in which two contexts differ (E78, 2026-11-28).
//!
//! `==` says one bit; the startup timeline prints the names for a rebuild that could not keep the cascade of the tree
//! before it ("the safe area moved" and "the theme moved" are not the same cost).

use super::*;

#[test]
fn equal_contexts_differ_in_nothing_and_the_nan_sentinels_are_equal() {
    let context = DynamicSelectorContext::default();
    assert!(context.differs_in(&context.clone()).is_empty());
    // The default holds NaN for the container and the safe area: still equal to itself, as `==` has it.
    assert!(context.safe_area_top.is_nan());
    assert!(context == context.clone());
}

#[test]
fn a_context_names_every_field_that_moved() {
    let before = DynamicSelectorContext::default();
    let mut after = before.clone();
    after.safe_area_top = 128.0;
    after.safe_area_bottom = 126.0;
    after.viewport_height = 700.0;
    after.window_focused = false;
    after.titlebar_area_height = 32.0;

    assert_eq!(
        before.differs_in(&after),
        vec![
            "viewport_height",
            "window_focused",
            "safe_area_top",
            "safe_area_bottom",
            "titlebar_area",
        ]
    );
    assert!(before != after, "the names are exactly what `==` is false for");
}
