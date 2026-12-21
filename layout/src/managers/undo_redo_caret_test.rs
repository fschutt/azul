use super::end_of_change;

#[test]
fn the_caret_of_a_redo_goes_behind_what_it_changed() {
    assert_eq!(end_of_change("Dear", "Dear\n"), 5, "an Enter at the end");
    assert_eq!(end_of_change("Dear\n", "Dear"), 4, "a break taken away");
    assert_eq!(end_of_change("ad", "abcd"), 3, "letters in the middle");
    assert_eq!(end_of_change("abcd", "ad"), 1);
    assert_eq!(end_of_change("aa", "aaa"), 3, "one more of the same");
    assert_eq!(end_of_change("\u{e4}", "\u{e4}\u{e9}"), 4, "whole characters");
    assert_eq!(end_of_change("same", "same"), 4);
    assert_eq!(end_of_change("", ""), 0);
}
