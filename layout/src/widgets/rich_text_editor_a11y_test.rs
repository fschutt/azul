//! What a screen reader is told about the editing host: editable text, with the name the app gave it.

use azul_core::a11y::AccessibilityRole;

use super::*;

fn editor() -> RichTextEditor {
    RichTextEditor::create(RichTextEditorState::create(RichTextDoc::from_blocks(vec![RichBlock::paragraph("Dear Ada,")])))
        .with_accessibility_name(AzString::from("Letter"))
}

#[test]
fn a_pages_host_is_editable_text_named_by_the_app() {
    let pages = editor().page_doms(azul_css::corety::U32Vec::from_vec(vec![0]), 0, 1);
    let host = &pages.as_slice()[0];
    let info = host.root.get_accessibility_info().expect("the host declares its accessibility info");
    assert_eq!(info.role, AccessibilityRole::Text, "a screen reader says edit field, not an unnamed kind of thing");
    assert_eq!(info.accessibility_name.as_ref().map(|name| name.as_str()), Some("Letter"));
}

#[test]
fn the_default_name_is_still_there_without_one_from_the_app() {
    let editor = RichTextEditor::create(RichTextEditorState::create(RichTextDoc::from_blocks(vec![RichBlock::paragraph("x")])));
    let pages = editor.page_doms(azul_css::corety::U32Vec::from_vec(vec![0]), 0, 1);
    let info = pages.as_slice()[0].root.get_accessibility_info().expect("the host declares its accessibility info");
    assert_eq!(info.role, AccessibilityRole::Text);
    assert_eq!(info.accessibility_name.as_ref().map(|name| name.as_str()), Some("Text"));
}
