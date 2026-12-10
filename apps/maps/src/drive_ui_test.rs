//! The limit of the GPS source's text field.

use super::*;

#[test]
fn a_source_text_is_capped_at_1024_characters_and_the_count_is_in_characters() {
    assert!(source_text_fits(""));
    assert!(source_text_fits("127.0.0.1:2947"));
    assert!(source_text_fits(&"a".repeat(MAX_SOURCE_CHARS)));
    assert!(!source_text_fits(&"a".repeat(MAX_SOURCE_CHARS + 1)));
    // characters, not bytes
    assert!(source_text_fits(&"\u{fc}".repeat(MAX_SOURCE_CHARS)));
    assert!(!source_text_fits(&"\u{fc}".repeat(MAX_SOURCE_CHARS + 1)));
    // a page-sized paste is refused without counting it all
    assert!(!source_text_fits(&"x".repeat(5_000_000)));
}
