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
    assert_eq!(info.accessibility_name.as_ref().map(crate::engine_words::in_english).as_deref(), Some("Letter"));
}

#[test]
fn the_default_name_is_still_there_without_one_from_the_app() {
    let editor = RichTextEditor::create(RichTextEditorState::create(RichTextDoc::from_blocks(vec![RichBlock::paragraph("x")])));
    let pages = editor.page_doms(azul_css::corety::U32Vec::from_vec(vec![0]), 0, 1);
    let info = pages.as_slice()[0].root.get_accessibility_info().expect("the host declares its accessibility info");
    assert_eq!(info.role, AccessibilityRole::Text);
    assert_eq!(info.accessibility_name.as_ref().map(crate::engine_words::in_english).as_deref(), Some("Text"));
}

fn islands<'a>(dom: &'a Dom, out: &mut Vec<&'a Dom>) {
    if dom.root.has_class(rich_html::ISLAND_CLASS) {
        out.push(dom);
    }
    for child in dom.children.as_ref() {
        islands(child, out);
    }
}

#[test]
fn a_check_box_is_a_check_button_that_says_whether_it_is_ticked() {
    let check = |checked| RichBlockKind::Check(RichCheck { indent: 0, checked });
    let doc = RichTextDoc::from_blocks(vec![
        RichBlock::text(check(true), "Bread"),
        RichBlock::text(check(false), "Milk"),
    ]);
    let pages = RichTextEditor::create(RichTextEditorState::create(doc)).page_doms(azul_css::corety::U32Vec::from_vec(vec![0]), 0, 1);
    let mut boxes = Vec::new();
    islands(&pages.as_slice()[0], &mut boxes);
    assert_eq!(boxes.len(), 2, "one box per check item");
    let states = |dom: &Dom| {
        let info = dom.root.get_accessibility_info().expect("the box declares its accessibility info");
        assert_eq!(info.role, AccessibilityRole::CheckButton, "a screen reader says check box, not an unknown kind of thing");
        info.states.as_ref().to_vec()
    };
    assert_eq!(states(boxes[0]), vec![AccessibilityState::CheckedTrue]);
    assert_eq!(states(boxes[1]), vec![AccessibilityState::CheckedFalse]);
}
