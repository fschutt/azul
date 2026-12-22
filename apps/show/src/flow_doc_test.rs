use super::*;
use crate::{
    flow::{flow_test, project, sync},
    model::Align,
};
use azul::widgets::{RichCheck, RichTable};

fn words(kind: Option<ObjectKind>) -> String {
    match kind {
        Some(ObjectKind::Image) => String::from("Picture"),
        Some(ObjectKind::Table) => String::from("Table"),
        Some(_) => String::from("Object"),
        None => String::from("Shape"),
    }
}

/// The blocks as the document gives them back: an object has no kind and no detail there.
fn without_details(blocks: &[FlowBlock]) -> Vec<FlowBlock> {
    blocks
        .iter()
        .map(|b| match b {
            FlowBlock::Object { element, free, .. } => FlowBlock::Object {
                element: *element,
                kind: None,
                free: *free,
                detail: String::new(),
            },
            other => other.clone(),
        })
        .collect()
}

fn doc_of(blocks: Vec<RichBlock>) -> RichTextDoc {
    RichTextDoc::create_from_blocks(blocks)
}

#[test]
fn the_src_of_an_object_names_its_element_and_nothing_else_is_one() {
    assert_eq!(object_src(12, false), "azshow:12");
    assert_eq!(object_src(12, true), "azshow:12:free");
    assert_eq!(parse_object_src("azshow:12"), Some((12, false)));
    assert_eq!(parse_object_src("azshow:12:free"), Some((12, true)));
    for src in ["media/x.png", "azshow:", "azshow:x", "azshow:5:other", "azshow:-3", "AZSHOW:5", "", "https://a.b/c.png"] {
        assert_eq!(parse_object_src(src), None, "{src}");
    }
    assert_eq!(object_alt("Picture", "logo.png"), "Picture: logo.png");
    assert_eq!(object_alt("Chart", ""), "Chart");
}

#[test]
fn the_deck_as_a_document_has_one_block_per_flow_block_and_comes_back_the_same() {
    let deck = flow_test::deck();
    let blocks = project(&deck);
    let doc = to_rich(&blocks, &words);
    assert_eq!(doc.blocks.as_ref().len(), blocks.len());
    assert_eq!(from_rich(&doc), without_details(&blocks));
    // what each block is for the editor
    let kinds: Vec<&RichBlockKind> = doc.blocks.as_ref().iter().map(|b| &b.kind).collect();
    assert!(matches!(kinds[0], RichBlockKind::Heading(1)));
    assert!(matches!(kinds[1], RichBlockKind::Paragraph));
    assert!(matches!(kinds[2], RichBlockKind::Rule));
    assert!(kinds.iter().any(|k| matches!(k, RichBlockKind::Bullet(0))));
    let image = doc.blocks.as_ref().iter().find_map(|b| match &b.kind {
        RichBlockKind::Image(i) => Some(i),
        _ => None,
    });
    let image = image.expect("an object block");
    let id = flow_test::object_id(&deck, 1, ObjectKind::Image);
    assert_eq!(image.src.as_str(), format!("azshow:{id}"));
    assert!(image.alt.as_str().starts_with("Picture"), "{}", image.alt.as_str());
}

#[test]
fn a_setting_and_the_column_marker_are_units_of_the_editor_that_read_back_as_what_they_are() {
    let blocks = vec![
        FlowBlock::Directive { key: String::from("layout"), value: String::from("two-content") },
        FlowBlock::Column,
    ];
    let doc = to_rich(&blocks, &words);
    for block in doc.blocks.as_ref() {
        assert!(matches!(block.kind, RichBlockKind::Image(_)), "one unit, which nobody types in");
        assert!(block.runs.as_ref().is_empty());
    }
    assert_eq!(mark_of(&doc.blocks.as_ref()[0]), Mark::Setting(String::from("layout"), String::from("two-content")));
    assert_eq!(mark_of(&doc.blocks.as_ref()[1]), Mark::Column);
    assert_eq!(from_rich(&doc), blocks);
    // a value may hold what the form uses
    let odd = vec![FlowBlock::Directive { key: String::from("section"), value: String::from("a = b: c") }];
    assert_eq!(from_rich(&to_rich(&odd, &words)), odd);
    // typed by hand, with other blanks
    let typed = doc_of(vec![
        paragraph_block(RichBlockKind::Paragraph, &Paragraph::plain("  <!--hidden:   true-->  ")),
        paragraph_block(RichBlockKind::Paragraph, &Paragraph::plain("<!-- not a directive -->")),
    ]);
    let back = from_rich(&typed);
    assert_eq!(back[0], FlowBlock::Directive { key: String::from("hidden"), value: String::from("true") });
    assert!(matches!(back[1], FlowBlock::Text(_)));
}

#[test]
fn a_paragraph_of_dashes_is_a_rule_and_other_dashes_are_text() {
    let doc = doc_of(
        ["---", "***", "___", "-----", "--", "- - -", "a ---"]
            .iter()
            .map(|t| paragraph_block(RichBlockKind::Paragraph, &Paragraph::plain(t)))
            .collect(),
    );
    let back = from_rich(&doc);
    assert_eq!(back[..4], [FlowBlock::Rule, FlowBlock::Rule, FlowBlock::Rule, FlowBlock::Rule]);
    assert!(back[4..].iter().all(|b| matches!(b, FlowBlock::Text(_))), "{back:?}");
}

#[test]
fn what_the_editor_makes_and_a_slide_has_no_place_for_comes_back_as_text_or_is_left_out() {
    let doc = doc_of(vec![
        paragraph_block(RichBlockKind::Numbered(1), &Paragraph::plain("numbered")),
        paragraph_block(RichBlockKind::Check(RichCheck { indent: 2, checked: true }), &Paragraph::plain("checked")),
        paragraph_block(RichBlockKind::Code(AzString::from("rust")), &Paragraph::plain("let x = 1;")),
        paragraph_block(RichBlockKind::Heading(3), &Paragraph::plain("third level")),
        paragraph_block(RichBlockKind::Heading(1), &Paragraph::plain("title")),
        RichBlock { kind: RichBlockKind::PageBreak, runs: Vec::<RichRun>::new().into(), align: RichAlign::Left, quote_depth: 0 },
        RichBlock { kind: RichBlockKind::Table(RichTable::default()), runs: Vec::<RichRun>::new().into(), align: RichAlign::Left, quote_depth: 0 },
        RichBlock {
            kind: RichBlockKind::Image(RichImage { src: AzString::from("media/x.png"), alt: AzString::from("x") }),
            runs: Vec::<RichRun>::new().into(),
            align: RichAlign::Left,
            quote_depth: 0,
        },
    ]);
    let back = from_rich(&doc);
    assert_eq!(back.len(), 5, "the page break, the table and the picture of another kind are left out: {back:?}");
    let bullet = |block: &FlowBlock| match block {
        FlowBlock::Text(p) => Some((p.bullet, p.level)),
        _ => None,
    };
    assert_eq!(bullet(&back[0]), Some((true, 1)));
    assert_eq!(bullet(&back[1]), Some((true, 2)));
    assert_eq!(bullet(&back[2]), Some((false, 0)));
    assert!(matches!(&back[3], FlowBlock::Heading { level: 2, .. }));
    assert!(matches!(&back[4], FlowBlock::Heading { level: 1, .. }));
}

#[test]
fn the_formats_and_the_alignment_of_a_paragraph_go_through_the_document() {
    let mut paragraph = Paragraph::plain("plain ");
    paragraph.runs.push(crate::model::Run { text: String::from("loud"), bold: true, italic: true, underline: false, strike: true });
    paragraph.align = Align::Right;
    paragraph.bullet = true;
    paragraph.level = 3;
    let blocks = vec![FlowBlock::Text(paragraph.clone())];
    let back = from_rich(&to_rich(&blocks, &words));
    assert_eq!(back, blocks);
    // a level the slide has no room for is held
    let deep = Paragraph { bullet: true, level: 99, ..Paragraph::plain("deep") };
    let back = from_rich(&to_rich(&[FlowBlock::Text(deep)], &words));
    assert!(matches!(&back[0], FlowBlock::Text(p) if p.level == MAX_LEVEL));
}

#[test]
fn an_edit_in_the_document_reaches_the_deck_through_the_blocks() {
    let mut deck = flow_test::deck();
    let before = deck.clone();
    let mut blocks = to_rich(&project(&deck), &words).blocks.as_ref().to_vec();
    // the person types in the first bullet of "Alpha"
    let at = blocks
        .iter()
        .position(|b| matches!(b.kind, RichBlockKind::Bullet(_)) && text_of(b) == "one")
        .expect("the bullet");
    blocks[at].runs = runs_to_rich(&Paragraph::plain("one, typed").runs).into();
    // and a rule in "Beta"
    let beta = blocks.iter().position(|b| text_of(b) == "three").expect("the bullet");
    blocks.insert(beta, paragraph_block(RichBlockKind::Paragraph, &Paragraph::plain("---")));
    let doc = doc_of(blocks);
    let report = sync(&mut deck, &from_rich(&doc));
    assert_eq!(report.slides, 4);
    assert_eq!(report.added, 1);
    assert_eq!(deck.slides[0], before.slides[0]);
    let alpha = crate::structure::outline(&deck.slides[1]).join("\n");
    assert!(alpha.contains("one, typed"), "{alpha}");
    let new = crate::structure::outline(&deck.slides[3]).join("\n");
    assert!(new.contains("three"), "{new}");
}

#[test]
fn a_setting_typed_as_text_becomes_the_unit_a_setting_is() {
    let typed = |text: &str| unit_of(&paragraph_block(RichBlockKind::Paragraph, &Paragraph::plain(text)));
    let unit = typed("<!-- section: Intro -->").expect("a setting");
    assert!(matches!(unit.kind, RichBlockKind::Image(_)));
    assert_eq!(mark_of(&unit), Mark::Setting("section".into(), "Intro".into()));
    assert_eq!(typed(COLUMN_TEXT).map(|b| mark_of(&b)), Some(Mark::Column));
    assert!(typed("---").is_none() && typed("<!-- a word -->").is_none() && typed("text").is_none());
    assert!(unit_of(&unit).is_none(), "it is one already");
}
