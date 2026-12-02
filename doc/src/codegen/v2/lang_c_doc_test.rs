//! Doc text inside the C header's block comments: a `*/` of a code example must not end the comment.

use super::c_doc_escape;

#[test]
fn a_block_comment_of_a_doc_example_cannot_close_the_headers_comment() {
    let doc = "for event in stream.wait_events(100).as_slice() { /* Ready, Partial, Final, Quiet, Ended */ }";
    let escaped = c_doc_escape(doc);
    assert!(!escaped.contains("*/"), "{escaped}");
    assert!(!escaped.contains("/*"), "{escaped}");
    assert!(escaped.contains("Ready, Partial, Final, Quiet, Ended"));
}

#[test]
fn a_line_without_comment_markers_is_unchanged() {
    assert_eq!(c_doc_escape("Returns `true` if a * b / c holds."), "Returns `true` if a * b / c holds.");
}

#[test]
fn glob_patterns_with_stars_and_slashes_are_neutralised() {
    let escaped = c_doc_escape("matches src/**/*.rs and /* x */");
    assert!(!escaped.contains("*/") && !escaped.contains("/*"), "{escaped}");
}
