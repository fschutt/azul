//! The phrase the phones say of the states their flags cannot carry.

use super::*;

/// Says each key as itself, so a test reads which keys were asked for.
fn as_key(key: &str) -> String {
    key.to_string()
}

#[test]
fn an_element_with_none_of_the_states_has_no_phrase() {
    let states = [AccessibilityState::Selected, AccessibilityState::Focusable, AccessibilityState::Unavailable];
    assert_eq!(state_phrase(&states, Some(A11yChecked::Checked), None, &as_key), None);
    assert_eq!(state_phrase(&[], None, None, &as_key), None);
}

#[test]
fn every_state_the_flags_cannot_carry_has_a_word_and_the_phrase_joins_them_in_one_order() {
    let all = [
        AccessibilityState::Multiselectable,
        AccessibilityState::SortedDescending,
        AccessibilityState::Protected,
        AccessibilityState::Busy,
        AccessibilityState::Readonly,
        AccessibilityState::Collapsed,
        AccessibilityState::Expanded,
        AccessibilityState::CheckedMixed,
    ];
    assert_eq!(
        state_phrase(&all, Some(A11yChecked::Mixed), None, &as_key).as_deref(),
        Some(
            "azul-a11y-checked-mixed, azul-a11y-expanded, azul-a11y-collapsed, azul-a11y-readonly, azul-a11y-busy, \
             azul-a11y-protected, azul-a11y-sorted-descending, azul-a11y-multiselectable"
        ),
        "the order of the table, not the order the widget declared them in"
    );
    for &(state, key) in &STATE_WORD_KEYS {
        let one = state_phrase(&[state], Some(A11yChecked::Mixed), None, &as_key).expect("a word");
        assert!(one.contains(key), "{state:?} says {key}, not {one}");
    }
}

#[test]
fn a_box_is_mixed_by_what_it_is_told_as_not_by_the_list() {
    let both = [AccessibilityState::CheckedTrue, AccessibilityState::CheckedMixed];
    assert_eq!(state_phrase(&both, Some(A11yChecked::Checked), None, &as_key), None, "told as ticked");
    assert_eq!(
        state_phrase(&both, Some(A11yChecked::Mixed), None, &as_key).as_deref(),
        Some("azul-a11y-checked-mixed"),
        "told as mixed"
    );
}

#[test]
fn the_words_are_the_ones_the_window_says() {
    let in_capitals = |key: &str| key.trim_start_matches("azul-a11y-").to_uppercase();
    let states = [AccessibilityState::Collapsed, AccessibilityState::SortedAscending];
    assert_eq!(state_phrase(&states, None, None, &in_capitals).as_deref(), Some("COLLAPSED, SORTED-ASCENDING"));
}

#[test]
fn the_engines_words_say_each_state_in_english_and_in_german() {
    for key in STATE_WORD_KEYS.iter().map(|(_, key)| *key).chain([POSITION_WORD_KEY]) {
        let english = crate::engine_words::engine_word(key, "en").unwrap_or_else(|| panic!("{key} has an English word"));
        let german = crate::engine_words::engine_word(key, "de").unwrap_or_else(|| panic!("{key} has a German word"));
        assert_ne!(english, german, "{key}");
    }
}

#[test]
fn the_place_of_an_item_in_its_list_is_the_last_word_and_alone_it_is_the_phrase() {
    let in_words = |key: &str| match key {
        POSITION_WORD_KEY => "{position} of {total}".to_string(),
        other => other.to_string(),
    };
    assert_eq!(state_phrase(&[], None, Some((7, 100_000)), &in_words).as_deref(), Some("7 of 100000"));
    assert_eq!(
        state_phrase(&[AccessibilityState::Expanded], None, Some((2, 9)), &in_words).as_deref(),
        Some("azul-a11y-expanded, 2 of 9")
    );
}

