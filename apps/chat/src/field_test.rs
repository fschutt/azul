use super::*;

#[test]
fn the_mark_of_a_new_line_never_leaves_the_field() {
    let typed = format!("one{NEW_LINE}two{NEW_LINE}");
    assert_eq!(without_marks(&typed), "one\ntwo\n");
    assert_eq!(without_marks("plain"), "plain");
}
