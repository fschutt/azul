//! The IME's view of the text, in UTF-16 units. No device.

use super::*;

fn mirror(text: &str, caret: usize) -> ImeMirror {
    ImeMirror {
        active: true,
        text: text.to_string(),
        selection: (caret, caret),
        ..ImeMirror::default()
    }
}

/// Verifies `n` counts UTF-16 code units rather than UTF-8 bytes (10 Japanese chars = 30 bytes = 10 units).
#[test]
fn the_text_before_the_caret_counts_utf16_units_not_bytes() {
    let text = "こんにちは世界ですね";
    assert_eq!(text.len(), 30);
    assert_eq!(mirror(text, text.len()).text_before_cursor(10), text);
    assert_eq!(mirror(text, text.len()).text_before_cursor(3), "ですね");
    assert_eq!(mirror("abcdef", 6).text_before_cursor(2), "ef");
    assert_eq!(mirror("abcdef", 3).text_before_cursor(100), "abc");
    assert_eq!(mirror("abcdef", 0).text_before_cursor(5), "");
}

#[test]
fn the_text_after_the_caret_counts_utf16_units_not_bytes() {
    let text = "こんにちは世界";
    assert_eq!(mirror(text, 0).text_after_cursor(3), "こんに");
    assert_eq!(mirror("abcdef", 2).text_after_cursor(2), "cd");
    assert_eq!(mirror("abcdef", 6).text_after_cursor(4), "");
    assert_eq!(mirror("abcdef", 2).text_after_cursor(99), "cdef");
}

/// Ensures surrogate-pair emoji (2 UTF-16 units) are omitted rather than split into a lone surrogate.
#[test]
fn a_surrogate_pair_is_never_cut_in_half() {
    let text = "a😀b";
    assert_eq!(utf16_len(text), 4);
    assert_eq!(mirror(text, text.len()).text_before_cursor(1), "b");
    assert_eq!(mirror(text, text.len()).text_before_cursor(2), "b", "one unit of the emoji is none of it");
    assert_eq!(mirror(text, text.len()).text_before_cursor(3), "😀b");
    assert_eq!(mirror(text, 1).text_after_cursor(1), "", "half of the emoji is none of it");
    assert_eq!(mirror(text, 1).text_after_cursor(2), "😀");
    assert_eq!(mirror(text, 1).text_after_cursor(3), "😀b");
}

#[test]
fn a_negative_or_zero_count_is_an_empty_answer() {
    assert_eq!(mirror("abc", 3).text_before_cursor(-4), "");
    assert_eq!(mirror("abc", 1).text_after_cursor(0), "");
}

/// Returns an empty slice without panicking when the cached caret is out of bounds or inside a char.
#[test]
fn a_caret_off_the_text_answers_nothing_and_does_not_panic() {
    assert_eq!(mirror("héllo", 2).text_before_cursor(5), "", "byte 2 is inside the é");
    assert_eq!(mirror("héllo", 99).text_before_cursor(2), "lo", "past the end is the end");
    assert_eq!(mirror("héllo", 2).text_after_cursor(5), "");
}

/// `deleteSurroundingText(before, after)` counts units; the engine deletes chars.
///
/// Mutation: one char per unit (an emoji took the character before it along).
#[test]
fn deleting_around_the_caret_deletes_whole_chars_for_the_units_asked() {
    assert_eq!(chars_covering_units_at_end("abc", 1), 1);
    assert_eq!(chars_covering_units_at_end("abc", 2), 2);
    assert_eq!(chars_covering_units_at_end("abc", 9), 3, "no more than there is");
    assert_eq!(chars_covering_units_at_end("a😀", 2), 1, "the emoji is two units and one char");
    assert_eq!(chars_covering_units_at_end("a😀", 1), 1, "a request that ends inside it takes it whole");
    assert_eq!(chars_covering_units_at_end("a😀", 3), 2);
    assert_eq!(chars_covering_units_at_end("abc", 0), 0);
    assert_eq!(chars_covering_units_at_start("😀bc", 2), 1);
    assert_eq!(chars_covering_units_at_start("😀bc", 3), 2);
    assert_eq!(chars_covering_units_at_start("", 3), 0);
}

#[test]
fn no_selection_is_null_and_an_empty_one_is_no_selection() {
    let mut m = mirror("abc", 1);
    assert_eq!(m.selected_text(), None);
    m.selection = (1, 2);
    assert_eq!(m.selected_text().as_deref(), Some("b"));
    m.selection = (1, 9);
    assert_eq!(m.selected_text(), None, "a selection off the text");
}

/// Offsets go to the keyboard in UTF-16 units, the composition with them.
#[test]
fn the_places_of_the_selection_and_the_composition_are_units() {
    let mut m = mirror("ä😀Hallo", "ä😀Hallo".len());
    assert_eq!(m.units(), ImeSelection { start: 8, end: 8, composing_start: -1, composing_end: -1 });
    m.composing = Some(("ä😀".len(), m.text.len()));
    assert_eq!(m.units(), ImeSelection { start: 8, end: 8, composing_start: 3, composing_end: 8 });
}

#[test]
fn a_keyboard_hears_of_a_moved_caret_and_starts_anew_in_another_field() {
    let typed = mirror("Hallo", 5);
    let news = |now: &ImeMirror, believes: &str| ime_news(&typed, now, believes, false);
    assert_eq!(news(&typed, "Hallo"), ImeNews::Nothing);
    let moved = mirror("Hallo", 2);
    assert_eq!(news(&moved, "Hallo"), ImeNews::Selection(moved.units()));
    let longer = mirror("Hallo ", 6);
    assert_eq!(news(&longer, "Hallo "), ImeNews::Selection(longer.units()), "its own edit");
    assert_eq!(news(&longer, "Hallo"), ImeNews::Restart, "the app wrote that");
    assert_eq!(news(&typed, "Hallo1"), ImeNews::Restart, "the field did not take what it wrote");

    assert_eq!(news(&ImeMirror { field: 2, ..typed.clone() }, "Hallo"), ImeNews::Restart);
    assert_eq!(news(&ImeMirror { hints: 1, ..typed.clone() }, "Hallo"), ImeNews::Restart, "it needs other keys");
    assert_eq!(news(&ImeMirror::default(), "Hallo"), ImeNews::Nothing, "no field: the keyboard is told to go");
    assert_eq!(ime_news(&ImeMirror::default(), &typed, "Hallo", false), ImeNews::Restart);
    assert_eq!(ime_news(&typed, &typed, "Hallo", true), ImeNews::Restart, "Enter began an empty paragraph like the one before");
}

#[test]
fn a_deletion_around_the_caret_leaves_the_selection_and_the_composition() {
    let text = "one two three";
    let around = |selection, composing, counts| surrounding_ranges(text, selection, composing, counts, false);
    assert_eq!(around((7, 7), None, (3, 2)), ((4, 7), (7, 9)));
    assert_eq!(around((4, 7), None, (4, 1)), ((0, 4), (7, 8)), "the selected word stays");
    assert_eq!(around((7, 7), Some((4, 7)), (1, 0)), ((3, 4), (7, 7)), "before the word that is composed");
    assert_eq!(around((3, 3), None, (99, 99)), ((0, 3), (3, 13)), "no more than there is");
    assert_eq!(around((3, 3), None, (-1, 0)), ((3, 3), (3, 3)));
    let faces = "a😀😀";
    assert_eq!(surrounding_ranges(faces, (9, 9), None, (2, 0), false), ((5, 9), (9, 9)), "two units are one face");
    assert_eq!(surrounding_ranges(faces, (9, 9), None, (2, 0), true), ((1, 9), (9, 9)), "two code points are two");
}

/// The rect the floating toolbar is placed by: four 16-bit fields, and 0 for none.
#[test]
fn the_selection_rect_is_packed_into_four_16_bit_fields() {
    assert_eq!(pack_rect(None), 0);
    let packed = pack_rect(Some((10, 20, 30, 40)));
    assert_eq!((packed >> 48) & 0xFFFF, 10);
    assert_eq!((packed >> 32) & 0xFFFF, 20);
    assert_eq!((packed >> 16) & 0xFFFF, 30);
    assert_eq!(packed & 0xFFFF, 40);
    // Zero-sized rect expands to 1 px (distinguishing it from 0 = no selection); negative origins
    // clamp to 0 and coordinates clamp to 16 bits without wrapping into a neighbor.
    let packed = pack_rect(Some((-5, 70_000, 0, 0)));
    assert_eq!((packed >> 48) & 0xFFFF, 0);
    assert_eq!((packed >> 32) & 0xFFFF, 65_535);
    assert_eq!((packed >> 16) & 0xFFFF, 1);
    assert_eq!(packed & 0xFFFF, 1);
    assert_ne!(pack_rect(Some((0, 0, 0, 0))), 0);
}

/// Verifies delete-before maps to Backspace (`forward = false`, matching `CallbackChange::DeleteBackward`).
#[test]
fn deleting_before_the_caret_is_backspace_and_after_is_the_delete_key() {
    assert!(!DELETE_BACKWARD, "Backspace is `delete_selection(node, false)`");
    assert!(DELETE_FORWARD, "the Delete key is `delete_selection(node, true)`");
    assert_eq!(surrounding_delete_plan("abc", "def", 1, 0), (1, 0), "one char before, none after");
    assert_eq!(surrounding_delete_plan("abc", "def", 0, 2), (0, 2));
    assert_eq!(surrounding_delete_plan("abc", "def", 2, 1), (2, 1));
    // units, not chars, on each side
    assert_eq!(surrounding_delete_plan("a😀", "😀b", 2, 2), (1, 1));
    assert_eq!(surrounding_delete_plan("", "", 5, 5), (0, 0));
    assert_eq!(surrounding_delete_plan("abc", "def", -1, -1), (0, 0));
}
