//! What was typed is told apart from the same letters beside it by where the caret is.

use super::*;

#[test]
fn a_letter_in_front_of_the_same_letter_is_the_one_before_the_caret() {
    let at = |old: &str, new: &str, caret| text_diff_at(old, new, caret);
    // "0" typed behind the dash, in front of "0026".
    assert_eq!(at("x-0026", "x-00026", Some(3)), (2, 4));
    assert_eq!(at("x-0026", "x-00026", Some(5)), (4, 2));
    assert_eq!(at("x-0026", "x-00026", None), (4, 2));
    // One of them taken away.
    assert_eq!(at("x-0026", "x-026", Some(2)), (2, 3));
    // A caret that has nothing to do with it, or whole characters that only end alike.
    assert_eq!(at("abc", "abXc", Some(0)), text_diff("abc", "abXc"));
    assert_eq!(at("aéé", "aééé", Some(3)), (1, 4));
    assert_eq!(at("aéé", "aééé", Some(4)), text_diff("aéé", "aééé"));
}

#[test]
fn it_takes_the_look_of_what_is_on_its_left() {
    let bold = RichFormats { bold: true, ..RichFormats::create() };
    let mut dash = RichRun::plain("x-");
    dash.formats = bold;
    let typed = |caret| {
        let mut doc = RichTextDoc::from_blocks(vec![RichBlock::new(RichBlockKind::Paragraph, vec![dash.clone(), RichRun::plain("0026")])]);
        assert!(doc.sync_block_text_with(0, "x-00026", None, None, caret));
        doc.blocks()[0].runs.as_ref().iter().map(|run| (run.as_str().to_string(), run.formats.bold)).collect::<Vec<_>>()
    };
    assert_eq!(typed(Some(3)), [("x-0".to_string(), true), ("0026".to_string(), false)]);
    assert_eq!(typed(None), [("x-".to_string(), true), ("00026".to_string(), false)]);
}
