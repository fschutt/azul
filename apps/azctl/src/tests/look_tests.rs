//! The look's rules a page relies on, tested as the CSS strings they are. No azul types.

use super::*;

#[test]
fn a_form_rows_button_stands_on_its_fields_baseline() {
    // The row aligns its items at the bottom; each item is a flex box of its own, so a widget's
    // own `align-self: start` (azul's Button) cannot lift it to the row's top beside a field.
    assert!(FORM_ROW.contains("align-items: flex-end;"), "{FORM_ROW}");
    assert!(FORM_ITEM.contains("display: flex;"), "{FORM_ITEM}");
}

#[test]
fn a_finding_is_a_wrapping_note_not_a_one_line_badge() {
    // azctl's findings and checks are sentences: a badge keeps one line and loses its end at
    // the card's edge (Finance / Books: "the managing director's duty to fi"); a note wraps.
    assert!(NOTE.contains("overflow-wrap: anywhere;"), "{NOTE}");
    assert!(!NOTE.contains("nowrap"), "{NOTE}");
}
