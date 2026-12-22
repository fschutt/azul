//! The caret after an undo, a redo and a document put in as one step: behind what changed.

use super::changed_place;
use crate::widgets::rich_text::{RichBlock, RichBlockKind, RichFormat, RichTextDoc};

fn doc(texts: &[&str]) -> RichTextDoc {
    RichTextDoc::from_blocks(texts.iter().map(|text| RichBlock::paragraph(*text)).collect())
}

#[test]
fn the_caret_goes_behind_what_changed() {
    let far = (9, 9);
    for (before, after, wanted) in [
        // One line: letters that come, go, and take the place of others.
        (vec!["One", "Two"], vec!["Onexy", "Two"], (0, 5)),
        (vec!["Onexy", "Two"], vec!["One", "Two"], (0, 3)),
        (vec!["a b c"], vec!["a \u{4f60} c"], (0, 5)),
        // A line that is split, and the two together again.
        (vec!["Onetwo", "Last"], vec!["One", "two", "Last"], (1, 0)),
        (vec!["One", "two", "Last"], vec!["Onetwo", "Last"], (0, 3)),
        (vec!["One"], vec!["One", ""], (1, 0)),
        (vec!["One", ""], vec!["One"], (0, 3)),
        // All of it gone, and back.
        (vec!["x"], vec!["One", "Two"], (1, 3)),
        (vec!["One", "Two"], vec![""], (0, 0)),
        // A line that goes from the top: the start of the next one.
        (vec!["One", "Two"], vec!["Two"], (0, 0)),
    ] {
        assert_eq!(changed_place(&doc(&before), &doc(&after), far), wanted, "{before:?} -> {after:?}");
    }
}

#[test]
fn a_line_with_another_look_and_the_same_text_keeps_its_caret() {
    let plain = doc(&["One", "Two"]);
    let mut bold = plain.clone();
    assert!(bold.set_format(1, 0, 3, RichFormat::Bold, true));
    assert_eq!(changed_place(&plain, &bold, (1, 2)), (1, 2));
    assert_eq!(changed_place(&plain, &bold, (0, 2)), (1, 3), "from another line: to its end");
    assert_eq!(changed_place(&plain, &plain, (1, 2)), (1, 2));

    // Both lines were a list and are none any more (an undo).
    let items = RichTextDoc::from_blocks(["One", "Two"].map(|t| RichBlock::text(RichBlockKind::Bullet(0), t)).to_vec());
    assert_eq!(changed_place(&items, &plain, (0, 1)), (0, 1));
    assert_eq!(changed_place(&items, &plain, (9, 9)), (1, 3), "never in front of the last line");
}

#[test]
fn a_line_across_the_page_takes_no_caret() {
    let before = doc(&["One", "Two"]);
    let mut after = before.clone();
    let _ = after.insert_after(0, RichBlock::new(RichBlockKind::Rule, Vec::new()));
    assert_eq!(changed_place(&before, &after, (0, 0)), (0, 3), "the end of the text above it");
    let rule = RichTextDoc::from_blocks(vec![RichBlock::new(RichBlockKind::Rule, Vec::new())]);
    let _ = changed_place(&before, &rule, (1, 3));
}
