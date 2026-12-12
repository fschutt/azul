use super::*;

#[test]
fn the_lines_of_a_fenced_block_and_its_two_fences_are_not_prose() {
    let text = "a\n```rust\n## not a heading\n```\n## a heading\n  ```\nstill code\n  ```\nz";
    let flags: Vec<bool> = with_prose(text.lines()).map(|(_, prose)| prose).collect();
    assert_eq!(flags, [true, false, false, false, true, false, false, false, true]);
}

#[test]
fn the_lines_come_back_as_they_went_in() {
    let owned = vec!["one".to_string(), "```".to_string(), "two".to_string()];
    let back: Vec<(&String, bool)> = with_prose(&owned).collect();
    assert_eq!(back, [(&owned[0], true), (&owned[1], false), (&owned[2], false)]);
}

#[test]
fn a_fence_that_is_never_closed_leaves_the_rest_of_the_text_as_code() {
    let flags: Vec<bool> = with_prose(["a", "```", "b", "c"]).map(|(_, prose)| prose).collect();
    assert_eq!(flags, [true, false, false, false]);
}

#[test]
fn a_fence_line_is_a_fence_with_any_indent_and_a_tag() {
    assert!(is_fence("```"));
    assert!(is_fence("    ```rust,no_run"));
    assert!(!is_fence("`` `"));
    assert!(!is_fence("text ```"));
}
