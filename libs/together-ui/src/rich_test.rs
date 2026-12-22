use azlin_together::doc_sync::{Person, Replica};

use super::*;

fn block_of(kind: RichBlockKind, runs: Vec<RichRun>) -> RichBlock {
    RichBlock { kind, runs: RichRunVec::from_vec(runs), align: RichAlign::Left, quote_depth: 0 }
}

fn doc() -> RichTextDoc {
    let bold = RichRun { formats: RichFormats { bold: true, italic: false, underline: false, strike: false, code: false }, ..RichRun::plain("bold") };
    let link = RichRun { link: OptionString::Some(AzString::from("https://azul.rs")), ..RichRun::plain("a link") };
    let ink = RichFont {
        family: OptionString::Some(AzString::from("Georgia")),
        half_points: 28,
        color: OptionColorU::Some(ColorU { r: 1, g: 2, b: 3, a: 255 }),
        highlight: OptionColorU::Some(ColorU { r: 255, g: 230, b: 0, a: 128 }),
    };
    let large = RichRun { font: ink, ..RichRun::plain("large") };
    let row = |a: &str, b: &str| RichTableRow { cells: StringVec::from_vec(vec![AzString::from(a), AzString::from(b)]) };
    let table = RichTable {
        rows: RichTableRowVec::from_vec(vec![row("Name", "Zoë"), row("", "2")]),
        has_header: true,
        column_widths: U32Vec::from_vec(vec![100, 80]),
        row_heights: U32Vec::from_vec(vec![0, 30]),
    };
    let blocks = vec![
        block_of(RichBlockKind::Heading(2), vec![RichRun::plain("Größe")]),
        RichBlock { align: RichAlign::Center, ..block_of(RichBlockKind::Paragraph, vec![RichRun::plain("plain "), bold, RichRun::plain(" and "), link, large]) },
        block_of(RichBlockKind::Paragraph, vec![]),
        block_of(RichBlockKind::Bullet(1), vec![RichRun::plain("point")]),
        block_of(RichBlockKind::Numbered(0), vec![RichRun::plain("first")]),
        block_of(RichBlockKind::Check(RichCheck { indent: 0, checked: true }), vec![RichRun::plain("done")]),
        block_of(RichBlockKind::Code(AzString::from("rust")), vec![RichRun::plain("fn a() {}\nfn b() {}")]),
        block_of(RichBlockKind::Rule, vec![]),
        block_of(RichBlockKind::Image(RichImage { src: AzString::from("a.png"), alt: AzString::from("A") }), vec![]),
        block_of(RichBlockKind::Table(table), vec![]),
        block_of(RichBlockKind::PageBreak, vec![]),
        RichBlock { quote_depth: 2, ..block_of(RichBlockKind::Paragraph, vec![RichRun::plain("quoted")]) },
    ];
    let mut doc = RichTextDoc::create();
    doc.blocks = RichBlockVec::from_vec(blocks);
    doc
}

fn write(replica: &mut Replica, doc: &RichTextDoc) {
    replica
        .edit(1, false, |e| {
            e.knows_attributes(&ATTRIBUTES);
            e.become_node(Owner::Root, &to_node(doc))
        })
        .unwrap();
}

#[test]
fn a_document_with_everything_in_it_comes_back_as_it_was() {
    let mut replica = Replica::new(Person([1; 16]), 1);
    let doc = doc();
    write(&mut replica, &doc);
    let shown = from_node(&replica.read());
    for (is, was) in shown.doc.blocks.as_ref().iter().zip(doc.blocks.as_ref()) {
        assert_eq!(is, was);
    }
    assert_eq!(shown.doc, doc);
    // The same again is no change at all.
    let before = replica.saved_steps();
    write(&mut replica, &shown.doc);
    assert_eq!(replica.saved_steps(), before);
}

#[test]
fn a_letter_typed_in_the_editor_is_one_letter_in_the_merge_and_the_carets_stay() {
    let mut replica = Replica::new(Person([1; 16]), 1);
    let mut mine = doc();
    write(&mut replica, &mine);
    let shown = from_node(&replica.read());
    // Behind the "ö" of the heading, and at the end of the bold word.
    for (block, byte) in [(0u32, 4u32), (1, 10), (2, 0), (3, 5), (11, 6)] {
        let place = shown.place(block, byte);
        assert_eq!(shown.at(place), (block, byte));
        let spot = replica.spot(&body(), place, place);
        assert_eq!(replica.find(&spot), azlin_together::doc_sync::Cursor::Text { place: body(), caret: place, anchor: place });
    }
    let spot = replica.spot(&body(), shown.place(1, 10), shown.place(1, 10));
    let mut blocks = mine.blocks.as_ref().to_vec();
    blocks[0].runs = RichRunVec::from_vec(vec![RichRun::plain("Größen")]);
    mine.blocks = RichBlockVec::from_vec(blocks);
    write(&mut replica, &mine);
    let shown = from_node(&replica.read());
    assert_eq!(shown.doc, mine);
    let azlin_together::doc_sync::Cursor::Text { caret, .. } = replica.find(&spot) else { panic!() };
    assert_eq!(shown.at(caret), (1, 10), "a letter in the line above moves nothing here");
}

#[test]
fn text_in_a_block_that_shows_none_stands_behind_it_and_a_hostile_table_is_small() {
    let node = Node::default().with_text(
        BODY,
        vec![Block { pieces: vec![Piece { text: "typed here".into(), attrs: Attrs::default() }], ..Block::default() }
            .with("kind", Value::text("rule"))],
    );
    let shown = from_node(&node);
    assert_eq!(shown.doc.blocks.as_ref().len(), 2);
    assert_eq!(shown.doc.blocks.as_ref()[1].get_text().as_str(), "typed here");
    assert_eq!(shown.at(5), (1, 5));
    let mut block = Block::default().with("kind", Value::text("table")).with("level", Value::Int(-7)).with("widths", Value::text("x,,9999999999999"));
    block.node = block.node.with_grid(TABLE, Grid { rows: Some(u64::MAX), cols: Some(u64::MAX), cells: BTreeMap::new() });
    let shown = from_node(&Node::default().with_text(BODY, vec![block]));
    let RichBlockKind::Table(table) = &shown.doc.blocks.as_ref()[0].kind else { panic!() };
    assert!(table.rows.as_ref().len() <= 200 && table.column_widths.as_ref().is_empty());
    assert_eq!(from_node(&Node::default()).at(9), (0, 0));
}
