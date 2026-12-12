//! A list the person closed stays closed for a late answer of the same search.

use super::*;

#[test]
fn a_late_answer_for_the_text_of_a_closed_list_is_dropped() {
    let closed = Some((End::To, "Stuttgart".to_string()));
    assert!(is_answer_for_a_closed_list(closed.as_ref(), End::To, "Stuttgart"));
}

#[test]
fn an_answer_for_other_text_or_the_other_field_or_with_nothing_closed_is_kept() {
    let closed = Some((End::To, "Stuttgart".to_string()));
    assert!(!is_answer_for_a_closed_list(closed.as_ref(), End::To, "Stuttgart Hbf"), "typed on: another search");
    assert!(!is_answer_for_a_closed_list(closed.as_ref(), End::From, "Stuttgart"), "the other field");
    assert!(!is_answer_for_a_closed_list(None, End::To, "Stuttgart"), "nothing was closed");
}
