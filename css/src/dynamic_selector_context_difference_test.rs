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

/// The environment is what `env()` and the `system:` lengths read; a context with another environment is the same context
/// for any cascade that reads none of it.
#[test]
fn a_context_takes_the_environment_of_another_and_nothing_else() {
    let before = DynamicSelectorContext::default();
    let mut after = before.clone();
    after.safe_area_top = 128.0;
    after.safe_area_bottom = 126.0;
    after.keyboard_inset_height = 300.0;
    after.titlebar_area_height = 32.0;
    // Not the environment: the mode, the viewport, the focus.
    after.mode = DarkLightMode::Dark;
    after.viewport_height = 700.0;
    after.window_focused = false;

    let seen = after.with_environment_of(&before);
    assert_eq!(
        seen.differs_in(&before),
        vec!["mode", "viewport_height", "window_focused"],
        "the environment of `before` is back, the rest is `after`'s"
    );
    assert!(seen.safe_area_top.is_nan() && seen.keyboard_inset_height.is_nan());

    // The environment alone: nothing is left to tell the two apart.
    let mut moved = before.clone();
    moved.safe_area_top = 48.0;
    moved.keyboard_inset_height = 280.0;
    assert!(moved != before);
    assert!(moved.with_environment_of(&before) == before);
}

/// The user's accessibility preferences are no environment: a context that differs in them is another context for every
/// cascade (the conditions of `DynamicSelector::Accessibility` and the text scale read them), and the timeline names them.
#[test]
fn the_accessibility_preferences_are_a_field_of_their_own_and_no_environment() {
    let before = DynamicSelectorContext::default();
    let mut after = before.clone();
    after.preferences.reduced_motion = crate::accessibility::SettingState::On;

    assert_eq!(before.differs_in(&after), vec!["preferences"]);
    assert!(before != after);
    assert!(
        after.with_environment_of(&before) != before,
        "the environment of `before` does not undo a preference"
    );
}
