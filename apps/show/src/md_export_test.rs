//! What the writer makes of a deck: the exact text for each part of a slide.

use super::*;
use crate::{
    markdown::{import, ImportOptions},
    model::{Anchor, Animation, AnimationEffect, ChartKind, Color, Frame, ObjectKind, Run, ShapeKind, TextBody, Theme},
    structure::insert_object,
};

fn deck_of(layout: LayoutKind) -> Deck {
    let mut deck = Deck::new("d", "Test", Theme::office(), SlideSize::Wide);
    deck.apply_layout(0, layout);
    deck
}

/// Sets the paragraphs of the placeholder of `role`: `-` starts a bullet, each `>` a level deeper.
fn say(deck: &mut Deck, role: PlaceholderRole, lines: &[&str]) {
    let body = deck.slides[0]
        .elements
        .iter_mut()
        .find(|e| e.placeholder == Some(role))
        .and_then(Element::body_mut)
        .expect("the placeholder");
    let align = body.paragraphs.first().map_or(Align::Left, |p| p.align);
    body.paragraphs = lines
        .iter()
        .map(|line| {
            let (bullet, level, text) = match line.strip_prefix('-') {
                Some(rest) => {
                    let level = rest.chars().take_while(|c| *c == '>').count();
                    (true, level as u8, rest.trim_start_matches('>').trim())
                }
                None => (false, 0, *line),
            };
            Paragraph {
                runs: if text.is_empty() { Vec::new() } else { vec![Run::plain(text)] },
                align,
                bullet,
                level,
            }
        })
        .collect();
}

fn text_of(deck: &Deck) -> String {
    export(deck, &ExportOptions::default()).markdown
}

/// The block of the first slide.
fn block(deck: &Deck) -> String {
    let text = text_of(deck);
    let after_front = text.splitn(3, "---\n").nth(2).expect("a front matter");
    after_front.split("\n---\n").next().expect("a block").trim_matches('\n').to_string()
}

fn put(deck: &mut Deck, role: PlaceholderRole, after: usize, kind: ElementKind) -> u64 {
    let id = insert_object(deck, 0, Anchor { role, after_paragraph: after }, ObjectKind::Image).expect("an object");
    deck.slides[0].element_mut(id).expect("the element").kind = kind;
    id
}

#[test]
fn the_layout_is_written_only_when_the_content_does_not_say_it() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    say(&mut deck, PlaceholderRole::Body, &["- a"]);
    assert_eq!(block(&deck), "# T\n\n- a");
    deck.slides[0].layout = LayoutKind::SectionHeader;
    assert!(block(&deck).starts_with("<!-- layout: section-header -->\n\n# T"), "{}", block(&deck));
}

#[test]
fn a_title_alone_on_the_first_slide_is_a_title_only_slide_and_with_a_subtitle_a_title_slide() {
    let mut deck = deck_of(LayoutKind::TitleSlide);
    say(&mut deck, PlaceholderRole::Title, &["Deck"]);
    assert!(block(&deck).starts_with("<!-- layout: title-slide -->"), "{}", block(&deck));
    say(&mut deck, PlaceholderRole::Subtitle, &["By me"]);
    assert_eq!(block(&deck), "# Deck\n\nBy me");
}

#[test]
fn a_list_goes_one_level_deeper_at_a_time_and_starts_again_after_a_paragraph() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    say(&mut deck, PlaceholderRole::Body, &["->>deep first", "- one", "->>>too deep", "- back", "plain", "->>again deep"]);
    assert_eq!(
        block(&deck),
        "# T\n\n- deep first\n- one\n  - too deep\n- back\n\nplain\n\n- again deep"
    );
}

#[test]
fn empty_paragraphs_and_empty_headings_are_not_written() {
    let mut deck = deck_of(LayoutKind::Comparison);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    say(&mut deck, PlaceholderRole::Heading, &[""]);
    say(&mut deck, PlaceholderRole::Body, &["", "- a", "", "- "]);
    say(&mut deck, PlaceholderRole::Heading2, &["Right"]);
    assert_eq!(
        block(&deck),
        "# T\n\n::: columns\n\n::: column\n\n- a\n\n:::\n\n::: column\n\n## Right\n\n:::\n\n:::"
    );
}

#[test]
fn several_paragraphs_of_a_title_are_one_line_with_line_breaks() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    say(&mut deck, PlaceholderRole::Title, &["First line", "Second line"]);
    assert_eq!(block(&deck), "# First line<br>Second line");
}

#[test]
fn a_table_without_a_header_gets_a_row_of_empty_cells_and_a_cell_keeps_its_bar() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    put(&mut deck, PlaceholderRole::Body, 0, ElementKind::Table { rows: vec![vec![String::from("a|b"), String::from("c")]], header: false });
    assert_eq!(block(&deck), "# T\n\n|  |  |\n| --- | --- |\n| a\\|b | c |");
    deck.slides[0].elements.last_mut().map(|e| e.kind = ElementKind::Table { rows: Vec::new(), header: true });
    assert_eq!(block(&deck), "# T", "a table of no rows has no form");
}

#[test]
fn a_block_of_code_gets_a_fence_longer_than_any_run_of_backticks_in_it() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    let mut kind = ObjectKind::Code.empty();
    if let ElementKind::Text { body } = &mut kind {
        body.set_text("a ```` b\n```\nend");
    }
    put(&mut deck, PlaceholderRole::Body, 0, kind);
    assert_eq!(block(&deck), "# T\n\n`````\na ```` b\n```\nend\n`````");
}

#[test]
fn an_embed_a_chart_and_a_video_have_their_own_forms() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    put(&mut deck, PlaceholderRole::Body, 0, ElementKind::Embed { app: String::from("writer"), key: String::from("a b") });
    put(&mut deck, PlaceholderRole::Body, 0, ElementKind::Chart { chart: ChartKind::Line, title: String::from("Sales: 2026") });
    put(&mut deck, PlaceholderRole::Body, 0, ElementKind::Video { media: String::from("media/my clip.mp4") });
    assert_eq!(
        block(&deck),
        "# T\n\n[a b](<azlin:writer/a b>)\n\n```chart\nkind: line\ntitle: \"Sales: 2026\"\n```\n\n![video](<media/my clip.mp4>)"
    );
    let back = import(&text_of(&deck), &ImportOptions { id: String::from("d"), theme: Theme::office(), default_title: String::new() });
    let kinds: Vec<ElementKind> = back.deck.slides[0].elements.iter().filter(|e| e.object_kind().is_some()).map(|e| e.kind.clone()).collect();
    assert!(kinds.contains(&ElementKind::Embed { app: String::from("writer"), key: String::from("a b") }));
    assert!(kinds.contains(&ElementKind::Video { media: String::from("media/my clip.mp4") }));
}

#[test]
fn the_media_of_a_deck_are_listed_once_in_the_order_they_are_written() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    for media in ["media/b.png", "media/a.png", "media/b.png", ""] {
        put(&mut deck, PlaceholderRole::Body, 0, ElementKind::Image { media: media.to_string(), fit: ImageFit::Contain });
    }
    deck.slides[0].background_image = Some(crate::model::BackgroundImage { media: String::from("media/a.png"), fit: ImageFit::Cover });
    let out = export(&deck, &ExportOptions::default());
    // the background picture is a directive, written before the text
    assert_eq!(out.media, ["media/a.png", "media/b.png"]);
}

#[test]
fn a_section_name_with_the_end_of_a_comment_in_it_is_written_with_a_blank_inside_the_arrow() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    deck.slides[0].section = Some(String::from("A --> B"));
    let text = text_of(&deck);
    assert!(text.contains("<!-- section: A -- > B -->"), "{text}");
    assert!(!text.contains("--> B"), "{text}");
}

#[test]
fn a_slide_without_content_is_a_block_with_its_layout() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    assert_eq!(block(&deck), "<!-- layout: title-and-content -->");
    deck.slides[0].layout = LayoutKind::Blank;
    assert_eq!(block(&deck), "<!-- layout: blank -->");
}

#[test]
fn a_line_that_looks_like_a_note_or_a_directive_gets_its_colon_escaped() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    say(&mut deck, PlaceholderRole::Body, &["Note: a", "layout: b", "key: not a key", "http://x.y"]);
    assert_eq!(block(&deck), "# T\n\nNote\\: a\n\nlayout\\: b\n\nkey: not a key\n\nhttp://x.y");
}

#[test]
fn objects_free_or_pinned_keep_their_frames_and_a_pinned_object_is_a_div() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    let id = put(&mut deck, PlaceholderRole::Body, 0, ElementKind::Image { media: String::from("media/a.png"), fit: ImageFit::Cover });
    let element = deck.slides[0].element_mut(id).unwrap();
    element.pinned = true;
    element.frame = Frame { x: 1.5, y: 2.0, w: 300.0, h: 200.25, rotation: -10.0 };
    element.animation = Some(Animation { effect: AnimationEffect::Zoom, order: 4, duration_ms: 900 });
    assert_eq!(
        block(&deck),
        "# T\n\n::: {.pinned x=1.5 y=2 w=300 h=200.25 rot=-10 anim=zoom,4,900 fit=cover}\n\n![](media/a.png)\n\n:::"
    );
}

#[test]
fn a_shape_with_its_fill_stroke_and_text_is_a_div_of_its_own() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    let id = deck.mint();
    deck.slides[0].elements.push(Element::new(
        id,
        Frame { x: 10.0, y: 20.0, w: 30.0, h: 40.0, rotation: 0.0 },
        ElementKind::Shape {
            shape: ShapeKind::Diamond,
            fill: Some(Color::rgb(255, 0, 0)),
            stroke: None,
            stroke_width: 0.0,
            body: TextBody::plain("inside", crate::md_import::FREE_TEXT_SIZE),
        },
    ));
    assert_eq!(block(&deck), "# T\n\n::: {.shape kind=diamond x=10 y=20 w=30 h=40 fill=#ff0000}\n\ninside\n\n:::");
}

#[test]
fn the_rule_between_slides_stands_alone_and_the_file_ends_with_a_line_end() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    say(&mut deck, PlaceholderRole::Title, &["One"]);
    let at = deck.add_slide(1, LayoutKind::TitleOnly);
    if let Some(body) = deck.slides[at].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Title)).and_then(Element::body_mut) {
        body.set_text("Two");
    }
    let text = text_of(&deck);
    assert_eq!(text, "---\ntitle: Test\nsize: 16:9\n---\n\n# One\n\n---\n\n# Two\n");
}

#[test]
fn the_front_matter_keeps_a_template_and_a_language_when_given() {
    let deck = deck_of(LayoutKind::TitleOnly);
    let out = export(&deck, &ExportOptions { lang: Some(String::from("de")), template: Some(String::from("Dark")) });
    assert!(out.markdown.starts_with("---\ntitle: Test\nsize: 16:9\ntemplate: Dark\nlang: de\n---\n"), "{}", out.markdown);
    let out = export(&deck, &ExportOptions { lang: Some(String::from("  ")), template: Some(String::new()) });
    assert!(out.markdown.starts_with("---\ntitle: Test\nsize: 16:9\n---\n"), "{}", out.markdown);
}
