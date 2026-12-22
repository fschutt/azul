//! One record of two versions, field by field.

use super::*;

#[test]
fn a_field_takes_the_side_that_changed_it() {
    assert_eq!(field(Some(&1), &1, &2, &0), (2, None));
    assert_eq!(field(Some(&1), &2, &1, &0), (2, None));
    assert_eq!(field(Some(&1), &3, &3, &0), (3, None), "the same change twice");
    assert_eq!(field(Some(&1), &0, &1, &0), (0, None), "emptied on one side");
}

#[test]
fn a_field_both_changed_is_a_conflict_the_first_wins_and_the_other_is_named() {
    assert_eq!(field(Some(&1), &2, &3, &0), (2, Some(3)));
    assert_eq!(field(None, &2, &3, &0), (2, Some(3)));
    assert_eq!(field(None, &0, &3, &0), (3, None), "without a base a filled field wins");
}

#[test]
fn a_list_keeps_what_either_side_added_and_drops_what_one_removed() {
    let base = ["a", "b", "c"];
    assert_eq!(set(Some(&base), &["a", "c", "x"], &["a", "b", "c", "y"]), ["a", "c", "x", "y"]);
    assert_eq!(set(None, &["a", "x"], &["a", "y"]), ["a", "x", "y"], "no base: nothing goes");
    assert_eq!(set(Some(&base), &[], &base), [""; 0]);
}

#[test]
fn a_thing_removed_on_one_side_and_changed_on_the_other_stays() {
    let base = [(1, "milk"), (2, "eggs")];
    let removed = [(2, "eggs")];
    let changed = [(1, "oat milk"), (2, "eggs")];
    let out = list(Some(&base), &removed, &changed, |x| x.0, |_, x, _| *x);
    assert_eq!(out, [(1, "oat milk"), (2, "eggs")]);
}

#[test]
fn the_order_is_the_one_that_was_changed() {
    let base = ["a", "b", "c"];
    assert_eq!(set(Some(&base), &["a", "b", "c", "d"], &["c", "a", "b"]), ["c", "a", "b", "d"]);
    assert_eq!(set(Some(&base), &["c", "a", "b"], &["a", "b", "c", "d"]), ["c", "a", "b", "d"]);
}

#[test]
fn two_things_of_one_key_on_a_side_are_both_kept() {
    let twice = [(1, "milk"), (1, "eggs")];
    let other = [(1, "milk"), (2, "bread")];
    let out = list(None, &twice, &other, |x| x.0, |_, x, _| *x);
    assert_eq!(out, [(1, "milk"), (2, "bread"), (1, "eggs")]);
}

#[test]
fn a_thing_that_stays_against_a_removal_keeps_its_place() {
    let base = [(1, "a"), (2, "b"), (3, "c")];
    let removed = [(1, "a"), (3, "c"), (4, "d")];
    let changed = [(1, "a"), (2, "B"), (3, "c"), (5, "e")];
    let one = list(Some(&base), &removed, &changed, |x| x.0, |_, x, _| *x);
    assert_eq!(one, [(1, "a"), (2, "B"), (3, "c"), (4, "d"), (5, "e")]);
}
