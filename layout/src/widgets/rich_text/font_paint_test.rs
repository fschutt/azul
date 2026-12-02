//! The ink and the highlight of a run (`RichFont::color`, `RichFont::highlight`): written to a style attribute and
//! read back from it, set over a range of a block, kept through Markdown and HTML.

use super::*;

const RED: ColorU = ColorU { r: 204, g: 0, b: 0, a: 255 };
const YELLOW: ColorU = ColorU { r: 255, g: 255, b: 0, a: 255 };

fn some(color: ColorU) -> OptionColorU {
    OptionColorU::Some(color)
}

fn doc_of(text: &str) -> RichTextDoc {
    RichTextDoc::from_blocks(vec![RichBlock::paragraph(text)])
}

fn runs_of(doc: &RichTextDoc, block: usize) -> Vec<RichRun> {
    doc.blocks.as_slice()[block].runs_vec()
}

#[test]
fn a_font_with_an_ink_and_a_highlight_writes_them_as_hex_and_reads_them_back() {
    let font = RichFont::create().with_color(some(RED)).with_highlight(some(YELLOW));
    assert_eq!(font.style_attr(), "color: #cc0000; background-color: #ffff00");
    assert_eq!(RichFont::from_style_attr(&font.style_attr()), font);
}

#[test]
fn the_family_and_the_size_come_first_in_a_style_attribute_and_the_colours_after_them() {
    let font = RichFont::create()
        .with_family(OptionString::Some(AzString::from("Georgia")))
        .with_half_points(24)
        .with_color(some(RED));
    assert_eq!(font.style_attr(), "font-family: 'Georgia'; font-size: 12pt; color: #cc0000");
    assert_eq!(RichFont::from_style_attr(&font.style_attr()), font);
}

#[test]
fn a_translucent_colour_keeps_its_alpha_last() {
    let glass = ColorU { r: 0, g: 128, b: 255, a: 64 };
    let font = RichFont::create().with_highlight(some(glass));
    assert_eq!(font.style_attr(), "background-color: #0080ff40");
    assert_eq!(RichFont::from_style_attr(&font.style_attr()).highlight, some(glass));
}

#[test]
fn a_colour_that_is_not_hex_is_not_read_and_a_short_hex_is() {
    for value in ["red", "rgb(1, 2, 3)", "#12", "#gg0000", "transparent", "", "#12345"] {
        let font = RichFont::from_style_attr(&format!("color: {value}; background-color: {value}"));
        assert_eq!(font.color, OptionColorU::None, "{value:?}");
        assert_eq!(font.highlight, OptionColorU::None, "{value:?}");
    }
    let font = RichFont::from_style_attr("color: #F00");
    assert_eq!(font.color, some(ColorU { r: 255, g: 0, b: 0, a: 255 }), "#rgb, in either case");
}

#[test]
fn a_font_with_only_a_colour_is_no_default_font() {
    assert!(RichFont::create().is_default());
    assert!(!RichFont::create().with_color(some(RED)).is_default());
    assert!(!RichFont::create().with_highlight(some(YELLOW)).is_default());
    assert_eq!(RichFont::create().style_attr(), "", "the editor's own font writes nothing");
}

#[test]
fn a_range_takes_the_ink_and_the_highlight_and_the_rest_of_its_font_stays() {
    let mut doc = doc_of("Hello world");
    assert!(doc.set_font(0, 0, 11, None, Some(28)));
    assert!(doc.set_font_paint(0, 6, 11, Some(some(RED)), Some(some(YELLOW))));
    let runs = runs_of(&doc, 0);
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0].font, RichFont::create().with_half_points(28), "the bytes before the range are untouched");
    assert_eq!(
        runs[1].font,
        RichFont::create().with_half_points(28).with_color(some(RED)).with_highlight(some(YELLOW))
    );
    assert_eq!(doc.font_at(0, 8).color, some(RED));
    assert_eq!(doc.font_at(0, 3).color, OptionColorU::None);
}

#[test]
fn an_ink_alone_leaves_the_highlight_as_it_was() {
    let mut doc = doc_of("Hello world");
    assert!(doc.set_font_paint(0, 0, 5, None, Some(some(YELLOW))));
    assert!(doc.set_font_paint(0, 0, 5, Some(some(RED)), None));
    assert_eq!(doc.font_at(0, 2), RichFont::create().with_color(some(RED)).with_highlight(some(YELLOW)));
}

#[test]
fn the_same_paint_again_changes_nothing() {
    let mut doc = doc_of("Hello world");
    assert!(doc.set_font_paint(0, 6, 11, Some(some(RED)), None));
    let before = doc.clone();
    assert!(!doc.set_font_paint(0, 6, 11, Some(some(RED)), None));
    assert!(!doc.set_font_paint(0, 6, 11, None, None), "nothing asked");
    assert_eq!(doc, before);
}

#[test]
fn none_takes_a_paint_away_and_one_plain_run_is_left() {
    let mut doc = doc_of("Hello world");
    assert!(doc.set_font_paint(0, 6, 11, Some(some(RED)), Some(some(YELLOW))));
    assert_eq!(runs_of(&doc, 0).len(), 2);
    assert!(doc.set_font_paint(0, 0, 11, Some(OptionColorU::None), Some(OptionColorU::None)));
    let runs = runs_of(&doc, 0);
    assert_eq!(runs.len(), 1, "equal neighbours merge again");
    assert!(runs[0].font.is_default());
    assert!(runs[0].is_plain());
}

#[test]
fn painting_the_two_halves_of_a_block_in_one_colour_leaves_one_run() {
    let mut doc = doc_of("Hello world");
    assert!(doc.set_font_paint(0, 0, 5, Some(some(RED)), None));
    assert!(doc.set_font_paint(0, 5, 11, Some(some(RED)), None));
    assert_eq!(runs_of(&doc, 0).len(), 1);
}

#[test]
fn a_code_block_an_empty_range_and_a_block_that_is_not_there_take_no_paint() {
    let mut doc = RichTextDoc::from_blocks(vec![
        RichBlock::text(RichBlockKind::Code(AzString::from("")), "let x = 1;"),
        RichBlock::paragraph("plain"),
    ]);
    assert!(!doc.set_font_paint(0, 0, 3, Some(some(RED)), None), "a code block has no ink of its own");
    assert!(!doc.set_font_paint(1, 3, 3, Some(some(RED)), None), "an empty range");
    assert!(!doc.set_font_paint(1, 4, 2, Some(some(RED)), None), "a range backwards");
    assert!(!doc.set_font_paint(9, 0, 3, Some(some(RED)), None), "no such block");
}

#[test]
fn a_range_that_starts_inside_a_character_is_cut_at_its_boundary() {
    let mut doc = doc_of("a\u{e9}b");
    // byte 2 is the middle of the two-byte \u{e9}
    assert!(doc.set_font_paint(0, 2, 4, Some(some(RED)), None));
    let runs = runs_of(&doc, 0);
    assert_eq!(runs.iter().map(|r| r.text.as_str().to_string()).collect::<String>(), "a\u{e9}b");
    assert_eq!(doc.font_at(0, 4).color, some(RED));
}

#[test]
fn a_painted_run_survives_markdown_as_a_span_and_reads_back_the_same() {
    let mut doc = doc_of("plain red plain");
    assert!(doc.set_font_paint(0, 6, 9, Some(some(RED)), Some(some(YELLOW))));
    let markdown = doc.to_markdown().as_str().to_string();
    assert!(
        markdown.contains("<span style=\"color: #cc0000; background-color: #ffff00\">red</span>"),
        "{markdown}"
    );
    let back = RichTextDoc::create_from_markdown(markdown.as_str().into());
    assert_eq!(runs_of(&back, 0), runs_of(&doc, 0));
}

#[test]
fn a_span_inside_a_span_takes_the_inner_colour_and_keeps_the_outer_size() {
    let doc = RichTextDoc::create_from_markdown(
        "<span style=\"font-size: 14pt; color: #cc0000\">big <span style=\"color: #0000ff\">blue</span> red</span>\n".into(),
    );
    let runs = runs_of(&doc, 0);
    let blue = runs.iter().find(|r| r.text.as_str().contains("blue")).expect("the inner run");
    assert_eq!(blue.font.half_points, 28, "the outer size");
    assert_eq!(blue.font.color, some(ColorU { r: 0, g: 0, b: 255, a: 255 }), "the inner ink");
    let red = runs.iter().find(|r| r.text.as_str().contains("red")).expect("the run after it");
    assert_eq!(red.font.color, some(RED), "the outer ink again after the inner span");
}

#[test]
fn a_painted_run_is_written_to_html_with_its_colours_in_a_style_attribute() {
    let mut doc = doc_of("plain red plain");
    assert!(doc.set_font_paint(0, 6, 9, Some(some(RED)), None));
    let html = doc.to_html().as_str().to_string();
    assert!(html.contains("color: #cc0000"), "{html}");
}
