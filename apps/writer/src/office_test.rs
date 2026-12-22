use azul::{
    css::ColorU,
    option::{OptionColorU, OptionString},
    str::String as AzString,
    widgets::{RichAlign, RichBlock, RichBlockKind, RichCheck, RichFont, RichFormats, RichRun, RichTable, RichTableRow, RichTextDoc},
};

use super::*;

fn no_picture(_: &str) -> Option<Vec<u8>> {
    None
}

fn run(text: &str) -> RichRun {
    RichRun::plain(text)
}

/// A document with every kind of block and every format the model has.
fn everything() -> RichTextDoc {
    let bold = run("bold").with_formats(RichFormats { bold: true, ..RichFormats::create() });
    let loud = run("loud").with_formats(RichFormats { italic: true, underline: true, strike: true, ..RichFormats::create() }).with_font(RichFont {
        family: OptionString::Some(AzString::from("EB Garamond")),
        half_points: 28,
        color: OptionColorU::Some(ColorU { r: 204, g: 0, b: 0, a: 255 }),
        highlight: OptionColorU::Some(ColorU { r: 255, g: 255, b: 0, a: 255 }),
    });
    let linked = run("the wiki").with_link(AzString::from("https://example.org/wiki"));
    let code = run("x = 1").with_formats(RichFormats { code: true, ..RichFormats::create() });
    RichTextDoc::create_from_blocks(vec![
        RichBlock::create(RichBlockKind::Heading(1), vec![run("Title")]),
        RichBlock::create(RichBlockKind::Paragraph, vec![run("Some "), bold, run(", "), loud, run(", "), linked, run(" and "), code]).with_align(RichAlign::Justify),
        RichBlock::create(RichBlockKind::Heading(3), vec![run("Centered")]).with_align(RichAlign::Center),
        RichBlock::create(RichBlockKind::Bullet(0), vec![run("first")]),
        RichBlock::create(RichBlockKind::Bullet(1), vec![run("nested")]),
        RichBlock::create(RichBlockKind::Numbered(0), vec![run("one")]),
        RichBlock::create(RichBlockKind::Check(RichCheck { indent: 0, checked: true }), vec![run("done")]),
        RichBlock::create(RichBlockKind::Paragraph, vec![run("quoted")]).with_quote_depth(2).with_align(RichAlign::Right),
        RichBlock::create(RichBlockKind::Code(AzString::from("")), vec![run("let a = 1;\nlet b = 2;")]),
        RichBlock::create(RichBlockKind::Rule, Vec::<RichRun>::new()),
        RichBlock::create(RichBlockKind::PageBreak, Vec::<RichRun>::new()),
        RichBlock::create(
            RichBlockKind::Table(RichTable::create(
                vec![
                    RichTableRow::create(vec![AzString::from("Region"), AzString::from("Sales")]),
                    RichTableRow::create(vec![AzString::from("North"), AzString::from("10")]),
                ],
                true,
            )),
            Vec::<RichRun>::new(),
        ),
        RichBlock::create(RichBlockKind::Paragraph, vec![run("The end.")]),
    ])
}

#[test]
fn the_editors_document_maps_to_word_and_back_without_loss() {
    let doc = everything();
    let word = to_office(&doc, "A title", 0, &no_picture);
    assert_eq!(word.title, "A title");
    assert_eq!(word.blocks.len(), 13);
    let (back, pictures) = from_office(&word);
    assert!(pictures.is_empty());
    assert_eq!(back, doc);
}

#[test]
fn the_word_model_carries_the_formats_the_editor_has() {
    let word = to_office(&everything(), "t", 0, &no_picture);
    let para = &word.blocks[1];
    assert_eq!(para.align, w::Align::Justify);
    assert!(para.runs[1].bold);
    let loud = &para.runs[3];
    assert!(loud.italic && loud.underline && loud.strike);
    assert_eq!((loud.family.as_deref(), loud.half_points, loud.color, loud.highlight), (Some("EB Garamond"), 28, Some([204, 0, 0]), Some([255, 255, 0])));
    assert_eq!(para.runs[5].link.as_deref(), Some("https://example.org/wiki"));
    assert!(para.runs[7].code);
    assert_eq!(word.blocks[7].quote_depth, 2);
    assert!(matches!(word.blocks[6].kind, w::Kind::Check { indent: 0, checked: true }));
}

#[test]
fn a_picture_the_app_does_not_have_becomes_its_words() {
    let doc = RichTextDoc::create_from_blocks(vec![RichBlock::create(
        RichBlockKind::Image(azul::widgets::RichImage { src: AzString::from("media/x.png"), alt: AzString::from("A chart of sales") }),
        Vec::<RichRun>::new(),
    )]);
    let word = to_office(&doc, "t", 0, &no_picture);
    assert_eq!(word.blocks.len(), 1);
    assert_eq!(word.blocks[0].kind, w::Kind::Linked { src: "media/x.png".into(), alt: "A chart of sales".into() });
    assert!(word.images.is_empty());
    let file = w::write(&word).expect("a Word file");
    let read = azoffice::docx_read::read(&file, &azoffice::package::STANDARD).expect("it is read");
    assert_eq!(read.document.blocks[0].text(), "A chart of sales");
}

#[test]
fn an_empty_word_document_is_one_empty_paragraph() {
    let (doc, _) = from_office(&w::Document::default());
    assert_eq!(doc.blocks.as_slice().len(), 1);
    assert!(doc.is_blank());
}
