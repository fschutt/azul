//! The carets an app names are the carets the engine names: the end of a text is one place, and a place inside a grapheme
//! is the start of the grapheme.

use azul_core::selection::{CursorAffinity, GraphemeClusterId, TextCursor};

use super::BlockContent;
use crate::text3::cache::{InlineContent, StyledRun};

fn content(text: &str) -> BlockContent {
    BlockContent::new(
        vec![InlineContent::Text(StyledRun {
            text: alloc::sync::Arc::from(text),
            style: alloc::sync::Arc::new(Default::default()),
            logical_start_byte: 0,
            source_node_id: None,
        })],
        0,
    )
}

fn caret(byte: u32, affinity: CursorAffinity) -> TextCursor {
    TextCursor {
        cluster_id: GraphemeClusterId {
            source_run: 0,
            start_byte_in_run: byte,
        },
        affinity,
    }
}

#[test]
fn a_caret_at_the_end_of_the_text_is_trailing_on_its_last_grapheme() {
    let hello = content("hello world");
    let end = caret(10, CursorAffinity::Trailing);
    assert_eq!(hello.canonical_caret(&caret(11, CursorAffinity::Leading)), end);
    assert_eq!(hello.canonical_caret(&caret(11, CursorAffinity::Trailing)), end);
    assert_eq!(hello.canonical_caret(&caret(4000, CursorAffinity::Leading)), end, "past the end is the end");
    assert_eq!(hello.canonical_caret(&end), end, "the end the engine names is left as it is");
}

#[test]
fn a_caret_that_starts_a_grapheme_is_left_as_it_is() {
    let hello = content("hello world");
    for affinity in [CursorAffinity::Leading, CursorAffinity::Trailing] {
        let at = caret(4, affinity);
        assert_eq!(hello.canonical_caret(&at), at);
    }
}

#[test]
fn a_caret_inside_a_grapheme_is_the_start_of_it() {
    // "cafe" and an acute accent on the e: bytes 3..6 are one grapheme.
    let cafe = content("cafe\u{301} ok");
    assert_eq!(cafe.canonical_caret(&caret(4, CursorAffinity::Leading)), caret(3, CursorAffinity::Leading));
    // A family emoji joined by zero-width joiners is one grapheme of 18 bytes after "a".
    let family = content("a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}b");
    assert_eq!(family.canonical_caret(&caret(8, CursorAffinity::Leading)), caret(1, CursorAffinity::Leading));
    assert_eq!(family.canonical_caret(&caret(19, CursorAffinity::Leading)), caret(19, CursorAffinity::Leading));
}

#[test]
fn a_caret_on_an_empty_text_or_a_run_that_is_no_text_is_left_as_it_is() {
    let empty = content("");
    assert_eq!(empty.canonical_caret(&caret(0, CursorAffinity::Leading)), caret(0, CursorAffinity::Leading));
    let hello = content("hello");
    let other_run = TextCursor {
        cluster_id: GraphemeClusterId {
            source_run: 5,
            start_byte_in_run: 99,
        },
        affinity: CursorAffinity::Leading,
    };
    assert_eq!(hello.canonical_caret(&other_run), other_run);
}
