//! When what the drive says gives way to the window, and when the window may close. No window.

use std::collections::BTreeSet;

use super::{nothing_on_the_way, window_text_is_newer};

/// The folder is read at every window focus: a slow read put the older text over the one saved meanwhile.
#[test]
fn a_read_that_began_before_a_save_does_not_replace_the_saved_text() {
    let none = BTreeSet::new();
    let a = BTreeSet::from(["a".to_string()]);
    assert!(window_text_is_newer("a", &a, &none), "written since the read began");
    assert!(window_text_is_newer("a", &none, &a), "its save is under way");
    assert!(!window_text_is_newer("b", &a, &a), "another page is taken from the drive");
}

#[test]
fn the_window_waits_for_pages_and_for_a_notebook_that_moves() {
    assert!(nothing_on_the_way(0, 0));
    assert!(!nothing_on_the_way(1, 0));
    assert!(!nothing_on_the_way(0, 1), "a rename stopped half way leaves pages in two notebooks");
}
