//! Deletes whose cursor names a byte inside a character: a script, an input method or an app that counts bytes can give one.

use super::*;

/// "a", the family (man, woman, girl joined by two zero width joiners: the bytes 1..19), "b".
const FAMILY: &str = "a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}b";

fn run(text: &str) -> InlineContent {
    InlineContent::Text(crate::text3::cache::StyledRun {
        text: alloc::sync::Arc::from(text),
        style: alloc::sync::Arc::new(Default::default()),
        logical_start_byte: 0,
        source_node_id: None,
    })
}

fn at(byte: u32, affinity: CursorAffinity) -> TextCursor {
    TextCursor {
        cluster_id: GraphemeClusterId { source_run: 0, start_byte_in_run: byte },
        affinity,
    }
}

fn text_of(content: &[InlineContent]) -> &str {
    match &content[0] {
        InlineContent::Text(run) => &run.text,
        _ => panic!("the run stays a text run"),
    }
}

/// A caret inside the second person of the family (the byte 10 is in the woman, the bytes 8..12) is a caret in the family: a
/// delete forward or backward takes the whole family away and leaves the caret between the two letters. In a build with debug
/// assertions the cursor used to be a failed assertion ("not a char boundary") before the delete began.
#[test]
fn a_delete_from_a_byte_inside_a_joined_emoji_removes_the_whole_emoji() {
    let content = vec![run(FAMILY)];
    for byte in [5, 6, 10, 13, 18] {
        let (after, caret) = delete_backward(&content, &at(byte, CursorAffinity::Leading));
        assert_eq!(text_of(&after), "ab", "backward from {byte}");
        assert_eq!(caret.cluster_id.start_byte_in_run, 1, "backward from {byte}");

        let (after, caret) = delete_forward(&content, &at(byte, CursorAffinity::Leading));
        assert_eq!(text_of(&after), "ab", "forward from {byte}");
        assert_eq!(caret.cluster_id.start_byte_in_run, 1, "forward from {byte}");
    }
}

/// The cursor an edit leaves is a place the next edit can start from: on a character boundary, in the text it left.
#[test]
fn the_cursor_a_delete_leaves_lies_on_a_character_boundary() {
    let text = "\u{e9}\u{6f22}\u{1F642} hello";
    let content = vec![run(text)];
    for byte in 0..=text.len() as u32 {
        for affinity in [CursorAffinity::Leading, CursorAffinity::Trailing] {
            for forward in [false, true] {
                let cursor = at(byte, affinity);
                let (after, caret) =
                    if forward { delete_forward(&content, &cursor) } else { delete_backward(&content, &cursor) };
                let left = text_of(&after);
                assert!(
                    left.is_char_boundary(caret.cluster_id.start_byte_in_run as usize),
                    "{left:?}: the cursor {} after a delete from {byte}, {affinity:?}, forward {forward}",
                    caret.cluster_id.start_byte_in_run
                );
            }
        }
    }
}
