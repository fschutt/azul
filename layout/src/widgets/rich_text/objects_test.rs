use alloc::{string::ToString, vec};

use azul_css::{AzString, StringVec};

use super::*;
use crate::widgets::rich_text::doc::{PastedBlock, RichImage, RichTable, RichTableRow, RichTableRowVec};

fn picture(name: &str) -> RichBlock {
    let image = RichImage { src: AzString::from(format!("media/{name}.png")), alt: AzString::from(name) };
    RichBlock::new(RichBlockKind::Image(image), Vec::new())
}

fn table() -> RichBlock {
    let row = |a: &str, b: &str| RichTableRow { cells: StringVec::from_vec(vec![AzString::from(a), AzString::from(b)]) };
    let rows = RichTableRowVec::from_vec(vec![row("Mon", "8"), row("Tue", "9")]);
    RichBlock::new(RichBlockKind::Table(RichTable::create(rows, false)), Vec::new())
}

fn doc() -> RichTextDoc {
    RichTextDoc::from_blocks(vec![
        RichBlock::paragraph("one"),
        picture("Harbour"),
        RichBlock::new(RichBlockKind::Rule, Vec::new()),
        table(),
        RichBlock::paragraph("two"),
    ])
}

/// What a paste of `html` brings into `doc`, whose history is `history`.
fn pasted(html: &str, doc: &RichTextDoc, history: &RichTextHistory) -> Vec<PastedBlock> {
    let doms = crate::paste_html::sanitize_html(html).expect("it parses").to_doms();
    html::blocks_with_objects(&doms, known(&doms, doc, history))
}

fn kinds(blocks: &[PastedBlock]) -> Vec<Option<RichBlockKind>> {
    blocks.iter().map(|block| block.kind.clone()).collect()
}

#[test]
fn a_selection_across_objects_brings_them_back() {
    let doc = doc();
    let html = selection_html(&doc, (0, 1), (4, 2)).expect("objects lie in between");
    let blocks = pasted(&html, &doc, &RichTextHistory::create());
    let objects: Vec<_> = doc.blocks()[1..4].iter().map(|block| Some(block.kind.clone())).collect();
    assert_eq!(kinds(&blocks)[1..4], objects[..]);
    assert_eq!((blocks[0].runs[0].as_str(), blocks[4].runs[0].as_str()), ("ne", "tw"));
    assert!(!html.contains("media/"), "the source of a picture goes to no other program: {html}");
}

#[test]
fn what_was_cut_is_found_in_the_history() {
    let before = doc();
    let html = selection_html(&before, (0, 3), (4, 0)).expect("objects lie in between");
    let mut after = before.clone();
    assert!(after.replace_blocks(0, 5, "onetwo"));
    let mut history = RichTextHistory::create();
    history.record(&before, crate::widgets::rich_text::history::RichEditGroup::None);
    assert!(kinds(&pasted(&html, &after, &history)).contains(&Some(before.blocks()[1].kind.clone())));
    // In a document that never held it, it is the name it has: no picture can be brought in from outside.
    let foreign = pasted(&html, &after, &RichTextHistory::create());
    assert!(kinds(&foreign).iter().flatten().all(|kind| !matches!(kind, RichBlockKind::Image(_) | RichBlockKind::Table(_))));
    assert!(foreign.iter().flat_map(|block| &block.runs).any(|run| run.as_str().contains("Harbour")));
}

#[test]
fn a_selection_without_an_object_is_left_to_the_engine() {
    let doc = RichTextDoc::from_blocks(vec![RichBlock::paragraph("one"), RichBlock::paragraph("two"), picture("Harbour")]);
    assert_eq!(selection_html(&doc, (0, 1), (1, 2)), None);
    assert_eq!(selection_html(&doc, (0, 0), (0, 3)), None);
    // An end that is no text.
    assert_eq!(selection_html(&doc, (0, 0), (2, 0)), None);
}

#[test]
fn an_object_that_is_pasted_keeps_its_place_between_the_text() {
    let mut doc = RichTextDoc::from_blocks(vec![RichBlock::paragraph("head tail")]);
    let text = |text: &str| PastedBlock {
        runs: vec![crate::widgets::rich_text::doc::RichRun::plain(text)],
        ..PastedBlock::default()
    };
    let object = PastedBlock { kind: Some(picture("Harbour").kind), ..PastedBlock::default() };
    assert!(doc.replace_with(0, 1, vec![text("head "), object, text("tail")]));
    let shown: Vec<_> = doc.blocks().iter().map(|block| (block.kind.has_text(), block.flat())).collect();
    assert_eq!(shown, [(true, "head ".to_string()), (false, String::new()), (true, "tail".to_string())]);
}
