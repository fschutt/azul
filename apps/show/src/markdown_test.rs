//! A deck written as Markdown and read back: the text it makes, and that reading it again gives the
//! same deck structure.

use super::*;
use crate::{
    limits::{MAX_SLIDES, MAX_TITLE_CHARS},
    md_import::FREE_TEXT_SIZE,
};
use crate::{
    model::{
        Anchor, Animation, AnimationEffect, ChartKind, Color, ElementKind, Frame, ObjectKind, PlaceholderRole, Run,
        ShapeKind, SlideSize, TextBody, Theme, Transition, TransitionKind,
    },
    structure::{insert_object, parts, Part},
};

fn deck_of(layout: LayoutKind) -> Deck {
    let mut deck = Deck::new("d", "Test", Theme::office(), SlideSize::Wide);
    deck.apply_layout(0, layout);
    deck
}

/// Sets the paragraphs of the placeholder of `role` on slide `at`: `-` starts a bullet, each `>` a
/// level deeper.
fn say_on(deck: &mut Deck, at: usize, role: PlaceholderRole, lines: &[&str]) {
    let body = deck.slides[at]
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

fn say(deck: &mut Deck, role: PlaceholderRole, lines: &[&str]) {
    say_on(deck, 0, role, lines);
}

fn options() -> ImportOptions {
    ImportOptions {
        id: String::from("d"),
        theme: Theme::office(),
        default_title: String::from("Untitled"),
    }
}

fn read(text: &str) -> Import {
    import(text, &options())
}

fn add(deck: &mut Deck, layout: LayoutKind) -> usize {
    let at = deck.slides.len();
    deck.add_slide(at, layout)
}

/// Puts a new object of `kind` at the anchor and gives it its payload.
fn put(deck: &mut Deck, at: usize, role: PlaceholderRole, after: usize, kind: ElementKind) -> u64 {
    let anchor = Anchor { role, after_paragraph: after };
    let id = insert_object(deck, at, anchor, ObjectKind::Image).expect("an object");
    deck.slides[at].element_mut(id).expect("the element").kind = kind;
    id
}

fn image(media: &str) -> ElementKind {
    ElementKind::Image { media: media.to_string(), fit: ImageFit::Contain }
}

fn table(rows: &[&[&str]], header: bool) -> ElementKind {
    ElementKind::Table {
        rows: rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect(),
        header,
    }
}

fn code(text: &str) -> ElementKind {
    let mut kind = ObjectKind::Code.empty();
    if let ElementKind::Text { body } = &mut kind {
        body.set_text(text);
    }
    kind
}

fn run(text: &str, bold: bool, italic: bool, underline: bool, strike: bool) -> Run {
    Run { text: text.to_string(), bold, italic, underline, strike }
}

fn scrub(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.remove("id");
            for v in map.values_mut() {
                scrub(v);
            }
        }
        serde_json::Value::Array(list) => list.iter_mut().for_each(scrub),
        _ => {}
    }
}

/// An element without its id; the frame only when the file says it.
fn element_line(element: &Element, frame: bool) -> String {
    let mut value = serde_json::to_value(element).expect("an element");
    scrub(&mut value);
    if !frame {
        if let Some(map) = value.as_object_mut() {
            map.remove("frame");
        }
    }
    value.to_string()
}

/// Everything about a deck that the file carries, without ids.
fn signature(deck: &Deck) -> Vec<String> {
    let mut out = vec![format!("{:?} {:?}", deck.size, deck.title)];
    for slide in &deck.slides {
        out.push(format!(
            "slide {:?} section {:?} hidden {} transition {:?} background {:?} picture {:?} notes {:?}",
            slide.layout, slide.section, slide.hidden, slide.transition, slide.background, slide.background_image, slide.notes
        ));
        for part in parts(slide) {
            out.push(part.outline());
            match &part {
                Part::Text(t) => out.push(format!("  {:?}", t.paragraph)),
                Part::Object(o) => {
                    let element = slide.element(o.element).expect("the element");
                    out.push(format!("  {}", element_line(element, o.pinned)));
                }
                Part::Free(f) => {
                    let element = slide.element(f.element).expect("the element");
                    out.push(format!("  {}", element_line(element, true)));
                }
            }
        }
    }
    out
}

/// Writes, reads and writes again: the text of the second trip is the first one's, nothing was cut,
/// and the structure of the deck is the same. Returns the text.
fn round_trip(deck: &Deck) -> String {
    let first = export(deck, &ExportOptions::default());
    let back = read(&first.markdown);
    assert_eq!(back.report.diagnostics, [], "cut on the way back:\n{}", first.markdown);
    assert_eq!(back.report.plain_parts, 0, "plain parts on the way back:\n{}", first.markdown);
    let (before, after) = (signature(deck), signature(&back.deck));
    if before != after {
        let at = before.iter().zip(&after).position(|(a, b)| a != b).unwrap_or(before.len().min(after.len()));
        panic!(
            "the structure after one trip, line {at}:\nbefore: {:?}\nafter:  {:?}\n{}",
            before.get(at),
            after.get(at),
            first.markdown
        );
    }
    let second = export(&back.deck, &ExportOptions::default());
    assert_eq!(first.markdown, second.markdown, "the text after two trips");
    assert_eq!(first.media, back.media, "the media of the text");
    first.markdown
}

/// The block of slide `at` of the text: what stands between the separators.
fn block(text: &str, at: usize) -> String {
    let after_front = text.splitn(3, "---\n").nth(2).expect("a front matter");
    after_front
        .split("\n---\n")
        .nth(at)
        .expect("a block")
        .trim_matches('\n')
        .to_string()
}

// ==== the text a deck makes ====

#[test]
fn a_deck_starts_with_its_title_and_size_and_a_slide_is_a_block() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Plan"]);
    say(&mut deck, PlaceholderRole::Body, &["Intro", "- one", "->two", "- three"]);
    let text = round_trip(&deck);
    assert_eq!(
        text,
        "---\ntitle: Test\nsize: 16:9\n---\n\n# Plan\n\nIntro\n\n- one\n  - two\n- three\n"
    );
}

#[test]
fn slides_are_separated_by_a_rule_and_an_empty_slide_keeps_its_layout() {
    let mut deck = deck_of(LayoutKind::TitleSlide);
    say(&mut deck, PlaceholderRole::Title, &["Hello"]);
    say(&mut deck, PlaceholderRole::Subtitle, &["World"]);
    let at = add(&mut deck, LayoutKind::TitleAndContent);
    say_on(&mut deck, at, PlaceholderRole::Title, &["Second"]);
    say_on(&mut deck, at, PlaceholderRole::Body, &["- a", "- b"]);
    add(&mut deck, LayoutKind::Blank);
    let text = round_trip(&deck);
    assert_eq!(block(&text, 0), "# Hello\n\nWorld");
    assert_eq!(block(&text, 1), "# Second\n\n- a\n- b");
    assert_eq!(block(&text, 2), "<!-- layout: blank -->");
}

#[test]
fn two_columns_are_a_columns_div_and_a_comparison_has_a_heading_in_each() {
    let mut deck = deck_of(LayoutKind::TwoContent);
    say(&mut deck, PlaceholderRole::Title, &["Two"]);
    say(&mut deck, PlaceholderRole::Body, &["- left one", "->left deeper"]);
    say(&mut deck, PlaceholderRole::Body2, &["- right one"]);
    let at = add(&mut deck, LayoutKind::Comparison);
    say_on(&mut deck, at, PlaceholderRole::Title, &["Compare"]);
    say_on(&mut deck, at, PlaceholderRole::Heading, &["Before"]);
    say_on(&mut deck, at, PlaceholderRole::Body, &["- slow"]);
    say_on(&mut deck, at, PlaceholderRole::Heading2, &["After"]);
    say_on(&mut deck, at, PlaceholderRole::Body2, &["- fast", "- cheap"]);
    let text = round_trip(&deck);
    assert_eq!(
        block(&text, 0),
        "# Two\n\n::: columns\n\n::: column\n\n- left one\n  - left deeper\n\n:::\n\n::: column\n\n- right one\n\n:::\n\n:::"
    );
    assert_eq!(
        block(&text, 1),
        "# Compare\n\n::: columns\n\n::: column\n\n## Before\n\n- slow\n\n:::\n\n::: column\n\n## After\n\n- fast\n- cheap\n\n:::\n\n:::"
    );
}

#[test]
fn every_kind_of_object_stands_where_its_anchor_says() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Objects"]);
    say(&mut deck, PlaceholderRole::Body, &["first", "second", "third"]);
    put(&mut deck, 0, PlaceholderRole::Body, 0, image("media/a.png"));
    put(&mut deck, 0, PlaceholderRole::Body, 1, table(&[&["Name", "Count"], &["a", "1"], &["b", "2"]], true));
    put(&mut deck, 0, PlaceholderRole::Body, 1, ElementKind::Chart { chart: ChartKind::Pie, title: String::from("Share") });
    put(&mut deck, 0, PlaceholderRole::Body, 2, ElementKind::Video { media: String::from("media/clip.mp4") });
    put(&mut deck, 0, PlaceholderRole::Body, 3, ElementKind::Embed { app: String::from("writer"), key: String::from("notes-1") });
    put(&mut deck, 0, PlaceholderRole::Body, 3, code("fn main() {\n    run();\n}"));
    let text = round_trip(&deck);
    assert_eq!(
        text,
        concat!(
            "---\ntitle: Test\nsize: 16:9\n---\n\n# Objects\n\n",
            "![](media/a.png)\n\nfirst\n\n",
            "| Name | Count |\n| --- | --- |\n| a | 1 |\n| b | 2 |\n\n",
            "```chart\nkind: pie\ntitle: Share\n```\n\nsecond\n\n",
            "![video](media/clip.mp4)\n\nthird\n\n",
            "[notes-1](azlin:writer/notes-1)\n\n",
            "```\nfn main() {\n    run();\n}\n```\n",
        )
    );
    let back = read(&text);
    assert_eq!(back.media, ["media/a.png", "media/clip.mp4"]);
    let export = export(&deck, &ExportOptions::default());
    assert_eq!(export.media, ["media/a.png", "media/clip.mp4"]);
}

#[test]
fn an_object_in_the_second_column_stays_in_it() {
    let mut deck = deck_of(LayoutKind::TwoContent);
    say(&mut deck, PlaceholderRole::Body, &["- left"]);
    say(&mut deck, PlaceholderRole::Body2, &["- right"]);
    put(&mut deck, 0, PlaceholderRole::Body2, 0, image("media/r.png"));
    put(&mut deck, 0, PlaceholderRole::Body, 1, table(&[&["a", "b"]], false));
    let text = round_trip(&deck);
    assert!(text.contains("::: column\n\n- left\n\n|  |  |\n| --- | --- |\n| a | b |"), "{text}");
    assert!(text.contains("::: column\n\n![](media/r.png)\n\n- right"), "{text}");
}

#[test]
fn a_slide_of_only_an_object_has_the_object_in_its_body() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    put(&mut deck, 0, PlaceholderRole::Body, 0, image("media/only.png"));
    let text = round_trip(&deck);
    assert_eq!(block(&text, 0), "![](media/only.png)");
}

#[test]
fn notes_are_one_comment_at_the_end_and_say_what_they_say() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["T"]);
    say(&mut deck, PlaceholderRole::Body, &["- x"]);
    deck.slides[0].notes = String::from("Say this first.\n\nThen this: with a colon.");
    let at = add(&mut deck, LayoutKind::TitleOnly);
    say_on(&mut deck, at, PlaceholderRole::Title, &["U"]);
    deck.slides[at].notes = String::from("layout: not a directive\nsecond line");
    let at = add(&mut deck, LayoutKind::TitleOnly);
    say_on(&mut deck, at, PlaceholderRole::Title, &["V"]);
    deck.slides[at].notes = String::from("a --> b <!-- c --> &gt; &amp; d");
    let text = round_trip(&deck);
    assert_eq!(block(&text, 0), "# T\n\n- x\n\n<!--\nSay this first.\n\nThen this: with a colon.\n-->");
    assert_eq!(block(&text, 1), "# U\n\n<!--\n\nlayout: not a directive\nsecond line\n-->");
}

#[test]
fn directives_of_a_slide_are_one_comment_line_each() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Directives"]);
    say(&mut deck, PlaceholderRole::Body, &["- x"]);
    deck.slides[0].section = Some(String::from("Part: one"));
    deck.slides[0].hidden = true;
    deck.slides[0].transition = Transition { kind: TransitionKind::Fade, duration_ms: 750 };
    deck.slides[0].background = Some(Background::Gradient { from: Color::rgb(0x11, 0x22, 0x33), to: Color::rgb(0x44, 0x55, 0x66) });
    let at = add(&mut deck, LayoutKind::TitleAndContent);
    say_on(&mut deck, at, PlaceholderRole::Title, &["Colour"]);
    say_on(&mut deck, at, PlaceholderRole::Body, &["- y"]);
    deck.slides[at].background = Some(Background::Solid { color: Color::rgb(0xff, 0xee, 0xdd) });
    deck.slides[at].transition = Transition { kind: TransitionKind::None, duration_ms: 300 };
    let at = add(&mut deck, LayoutKind::TitleAndContent);
    say_on(&mut deck, at, PlaceholderRole::Title, &["Picture"]);
    deck.slides[at].background_image = Some(crate::model::BackgroundImage { media: String::from("media/bg one.png"), fit: ImageFit::Cover });
    let text = round_trip(&deck);
    assert_eq!(
        block(&text, 0),
        "<!-- section: \"Part: one\" -->\n<!-- hidden: true -->\n<!-- transition: fade 750 -->\n<!-- background: #112233 #445566 -->\n\n# Directives\n\n- x"
    );
    assert!(block(&text, 1).starts_with("<!-- transition: none 300 -->\n<!-- background: #ffeedd -->\n"), "{text}");
    assert!(block(&text, 2).starts_with("<!-- layout: title-and-content -->\n<!-- background: media/bg%20one.png cover -->\n"), "{text}");
    assert_eq!(export(&deck, &ExportOptions::default()).media, ["media/bg one.png"]);
}

#[test]
fn text_formats_are_written_as_markdown_and_read_back_run_for_run() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    let body = deck.slides[0].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Body)).and_then(Element::body_mut).expect("body");
    body.paragraphs = vec![
        Paragraph { runs: vec![run("plain ", false, false, false, false), run("bold", true, false, false, false), run(" and ", false, false, false, false), run("italic", false, true, false, false)], align: Align::Left, bullet: true, level: 0 },
        Paragraph { runs: vec![run("both", true, true, false, false), run(" struck", false, false, false, true), run(" under", false, false, true, false)], align: Align::Left, bullet: true, level: 1 },
        Paragraph { runs: vec![run("1 * 2 _ 3 # 4 [x] <b> `t` \\ | ~~", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("# not a title", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("1. not a list", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("- not a bullet", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("Notes: not a note", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("layout: not a directive", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("---", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("::: not a div", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("<!-- not a comment -->", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("<div>tag</div>", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("![img](x.png)", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
        Paragraph { runs: vec![run("Umlaute: ae oe ue, quotes \"x\" 'y', tab\tend", false, false, false, false)], align: Align::Left, bullet: false, level: 0 },
    ];
    round_trip(&deck);
}

#[test]
fn a_paragraph_alignment_of_its_own_is_written_as_a_comment_and_read_back() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Centered"]);
    say(&mut deck, PlaceholderRole::Body, &["left", "middle", "right"]);
    let body = deck.slides[0].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Body)).and_then(Element::body_mut).expect("body");
    body.paragraphs[1].align = Align::Center;
    body.paragraphs[2].align = Align::Right;
    let title = deck.slides[0].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Title)).and_then(Element::body_mut).expect("title");
    title.paragraphs[0].align = Align::Center;
    let text = round_trip(&deck);
    assert_eq!(block(&text, 0), "<!-- align: center -->\n# Centered\n\nleft\n\n<!-- align: center -->\nmiddle\n\n<!-- align: right -->\nright");
}

fn frame(x: f32, y: f32, w: f32, h: f32) -> Frame {
    Frame { x, y, w, h, rotation: 0.0 }
}

fn fly(order: u32) -> Option<Animation> {
    Some(Animation { effect: AnimationEffect::FlyIn, order, duration_ms: 400 })
}

fn free(deck: &mut Deck, at: usize, frame: Frame, kind: ElementKind) -> u64 {
    let id = deck.mint();
    deck.slides[at].elements.push(Element::new(id, frame, kind));
    id
}

fn shape(kind: ShapeKind, fill: Option<Color>, stroke: Option<Color>, width: f32, text: &str) -> ElementKind {
    ElementKind::Shape {
        shape: kind,
        fill,
        stroke,
        stroke_width: width,
        body: TextBody::plain(text, FREE_TEXT_SIZE),
    }
}

#[test]
fn a_pinned_object_keeps_its_frame_and_an_animation_and_a_fit_make_a_wrapper() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Pins"]);
    say(&mut deck, PlaceholderRole::Body, &["one", "two"]);
    let a = put(&mut deck, 0, PlaceholderRole::Body, 1, image("media/a.png"));
    let b = put(&mut deck, 0, PlaceholderRole::Body, 2, image("media/b.png"));
    let c = put(&mut deck, 0, PlaceholderRole::Body, 2, table(&[&["h"], &["v"]], true));
    let element = deck.slides[0].element_mut(a).unwrap();
    element.pinned = true;
    element.frame = Frame { x: 120.0, y: 80.5, w: 400.0, h: 300.0, rotation: 15.0 };
    element.animation = fly(2);
    let element = deck.slides[0].element_mut(b).unwrap();
    if let ElementKind::Image { fit, .. } = &mut element.kind {
        *fit = ImageFit::Cover;
    }
    deck.slides[0].element_mut(c).unwrap().animation = Some(Animation { effect: AnimationEffect::Fade, order: 1, duration_ms: 250 });
    let text = round_trip(&deck);
    assert_eq!(
        block(&text, 0),
        concat!(
            "# Pins\n\none\n\n",
            "::: {.pinned x=120 y=80.5 w=400 h=300 rot=15 anim=fly_in,2,400}\n\n![](media/a.png)\n\n:::\n\ntwo\n\n",
            "::: {.object fit=cover}\n\n![](media/b.png)\n\n:::\n\n",
            "::: {.object anim=fade,1,250}\n\n| h |\n| --- |\n| v |\n\n:::"
        )
    );
}

#[test]
fn free_elements_stand_where_their_frame_says() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    say(&mut deck, PlaceholderRole::Title, &["Free"]);
    free(&mut deck, 0, frame(10.0, 20.0, 300.0, 200.0), shape(ShapeKind::Ellipse, Some(Color::rgb(255, 0, 0)), Some(Color::rgb(0, 0, 255)), 4.0, "inside"));
    free(&mut deck, 0, frame(400.0, 20.0, 300.0, 60.0), shape(ShapeKind::LineArrow, None, Some(Color::rgb(0, 0, 0)), 2.0, ""));
    let text_box = free(&mut deck, 0, frame(50.0, 700.0, 600.0, 100.0), ElementKind::Text { body: TextBody::plain("a caption\nsecond line", FREE_TEXT_SIZE) });
    deck.slides[0].element_mut(text_box).unwrap().animation = fly(1);
    free(&mut deck, 0, frame(700.0, 500.0, 320.0, 240.0), image("media/free.png"));
    free(&mut deck, 0, frame(700.0, 760.0, 320.0, 240.0), table(&[&["x", "y"], &["1", "2"]], true));
    let text = round_trip(&deck);
    assert!(text.contains("::: {.shape kind=ellipse x=10 y=20 w=300 h=200 fill=#ff0000 stroke=#0000ff sw=4}\n\ninside\n\n:::"), "{text}");
    assert!(text.contains("::: {.shape kind=line_arrow x=400 y=20 w=300 h=60 stroke=#000000 sw=2}\n:::"), "{text}");
    assert!(text.contains("::: {.textbox x=50 y=700 w=600 h=100 anim=fly_in,1,400}\n\na caption\n\nsecond line\n\n:::"), "{text}");
    assert!(text.contains("::: {.free x=700 y=500 w=320 h=240}\n\n![](media/free.png)\n\n:::"), "{text}");
    assert!(text.contains("::: {.free x=700 y=760 w=320 h=240}\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n\n:::"), "{text}");
}

#[test]
fn a_group_writes_its_children_and_reads_them_back_in_it() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    say(&mut deck, PlaceholderRole::Title, &["Group"]);
    let one = free(&mut deck, 0, frame(10.0, 10.0, 100.0, 100.0), shape(ShapeKind::Rect, Some(Color::rgb(1, 2, 3)), None, 0.0, "one"));
    let two = free(&mut deck, 0, frame(120.0, 10.0, 100.0, 100.0), ElementKind::Text { body: TextBody::plain("two", FREE_TEXT_SIZE) });
    let gid = deck.mint();
    let group = deck.slides[0].group(&[one, two], gid).expect("a group");
    deck.slides[0].element_mut(group).unwrap().animation = fly(3);
    let text = round_trip(&deck);
    assert!(text.contains("::: {.group x=10 y=10 w=210 h=100 anim=fly_in,3,400}"), "{text}");
    assert!(text.contains("::: {.shape kind=rect x=10 y=10 w=100 h=100 fill=#010203}"), "{text}");
    let back = read(&text);
    let list = parts(&back.deck.slides[0]);
    assert_eq!(list.last().map(Part::outline).as_deref(), Some("free group"));
}

#[test]
fn text_with_a_size_or_ink_of_its_own_stays_in_the_deck_file_and_is_counted() {
    let mut deck = deck_of(LayoutKind::TitleAndContent);
    say(&mut deck, PlaceholderRole::Title, &["Counted"]);
    say(&mut deck, PlaceholderRole::Body, &["- plain"]);
    assert_eq!(export(&deck, &ExportOptions::default()).report.text_overrides, 0);
    {
        let title = deck.slides[0].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Title)).and_then(Element::body_mut).unwrap();
        title.size += 4.0;
    }
    {
        let body = deck.slides[0].elements.iter_mut().find(|e| e.placeholder == Some(PlaceholderRole::Body)).and_then(Element::body_mut).unwrap();
        body.color = Some(Color::rgb(9, 9, 9));
    }
    free(&mut deck, 0, frame(0.0, 0.0, 100.0, 100.0), ElementKind::Text { body: TextBody::plain("big", 90.0) });
    free(&mut deck, 0, frame(0.0, 0.0, 100.0, 100.0), ElementKind::Text { body: TextBody::plain("normal", FREE_TEXT_SIZE) });
    assert_eq!(export(&deck, &ExportOptions::default()).report.text_overrides, 3);
    let empty = deck_of(LayoutKind::TitleAndContent);
    assert_eq!(export(&empty, &ExportOptions::default()).report.text_overrides, 0, "an empty placeholder says nothing");
}

#[test]
fn front_matter_carries_the_title_size_template_and_language() {
    let mut deck = deck_of(LayoutKind::TitleOnly);
    deck.title = String::from("Q3: \"Review\" # 2");
    deck.set_size(SlideSize::Standard);
    say(&mut deck, PlaceholderRole::Title, &["One"]);
    let options = ExportOptions { lang: Some(String::from("de")), template: Some(String::from("Dark: Blue")) };
    let out = export(&deck, &options);
    assert!(out.markdown.starts_with("---\ntitle: \"Q3: \\\"Review\\\" # 2\"\nsize: 4:3\ntemplate: \"Dark: Blue\"\nlang: de\n---\n"), "{}", out.markdown);
    let back = read(&out.markdown);
    assert_eq!(back.deck.title, "Q3: \"Review\" # 2");
    assert_eq!(back.deck.size, SlideSize::Standard);
    assert_eq!(back.template.as_deref(), Some("Dark: Blue"));
    assert_eq!(back.lang.as_deref(), Some("de"));
}

// ==== any text ====

/// What a deck made from any text must be: slides within the cap, an id for every element that
/// is the only one of its slide, and the elements of its anchors in the slide.
fn check_deck(deck: &Deck, what: &str) {
    assert!(!deck.slides.is_empty() && deck.slides.len() <= MAX_SLIDES, "{what}: {} slides", deck.slides.len());
    assert!(deck.title.chars().count() <= MAX_TITLE_CHARS, "{what}: the title");
    for slide in &deck.slides {
        let mut ids = Vec::new();
        for element in &slide.elements {
            let mut all = Vec::new();
            element.walk(&mut all);
            ids.extend(all.iter().map(|e| e.id));
        }
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count, "{what}: ids of a slide are their own");
        assert!(!ids.contains(&0), "{what}: an element without an id");
        let _ = parts(slide);
    }
    assert!(Deck::from_json(&deck.to_json()).is_ok(), "{what}: the deck file");
}

/// The text of a deck read from `text`, and again after another trip: the text of a trip is the text
/// of the one before it.
fn settles(text: &str, what: &str) {
    let first = read(text);
    check_deck(&first.deck, what);
    let one = export(&first.deck, &ExportOptions::default());
    let second = read(&one.markdown);
    check_deck(&second.deck, what);
    let two = export(&second.deck, &ExportOptions::default());
    if one.markdown != two.markdown {
        let at = one.markdown.chars().zip(two.markdown.chars()).position(|(a, b)| a != b).unwrap_or(0);
        let show = |t: &str| t.chars().skip(at.saturating_sub(60)).take(120).collect::<String>();
        let head: String = text.chars().take(3000).collect();
        panic!(
            "{what}: the text moved on the second trip at character {at}\nfrom: {head:?}\nfirst:  {:?}\nsecond: {:?}",
            show(&one.markdown),
            show(&two.markdown)
        );
    }
}

#[test]
fn texts_of_every_hostile_shape_make_a_deck_and_a_text_that_settles() {
    let shapes: Vec<(&str, String)> = vec![
        ("headings", "# h\n".repeat(20_000)),
        ("headings2", "## h\ntext\n\n".repeat(5_000)),
        ("rules", "x\n\n---\n\n".repeat(5_000)),
        ("rules only", "---\n".repeat(200_000)),
        ("paragraphs", "para text\n\n".repeat(10_000)),
        ("images", "![a](media/a.png)\n\n".repeat(5_000)),
        ("images on one line", "![a](media/a.png)".repeat(5_000)),
        ("comments", "<!-- a: b -->\n".repeat(10_000)),
        ("notes", "<!--\nnote\n-->\n\n".repeat(5_000)),
        ("divs", "::: column\n\ntext\n\n:::\n\n".repeat(5_000)),
        ("divs left open", "::: column\n".repeat(20_000)),
        ("fences left open", "```\n".repeat(20_000)),
        ("table", "| a | b |\n".repeat(10_000)),
        ("lists", "- a\n  - b\n    - c\n      - d\n        - e\n".repeat(2_000)),
        ("emphasis", "*a **b _c ".repeat(10_000)),
        ("brackets", "[a](".repeat(20_000)),
        ("one line", "x".repeat(200_000)),
        ("tags", "<b>a</b><i>b</i><u>c</u>".repeat(5_000)),
        ("front matter", format!("---\n{}---\n", "k: v\n".repeat(20_000))),
        ("yaml blocks", "---\nlayout: cover\n---\n\nx\n\n".repeat(3_000)),
        ("blank lines", "\n".repeat(200_000)),
        ("heading attributes", "# a {.x k=v}\n".repeat(10_000)),
        ("second column marks", "::right::\n".repeat(10_000)),
        ("note lines", "Note: a\n".repeat(10_000)),
    ];
    for (name, text) in &shapes {
        settles(text, name);
    }
}

#[test]
fn a_thousand_texts_made_of_markdown_pieces_make_a_deck_and_a_text_that_settles() {
    let pieces = [
        "# ", "## ", "### ", "- ", "  ", "    ", "\n", "\n\n", "---\n", "***\n", "::: column\n", "::: columns\n", ":::\n",
        "::: {.pinned x=1 y=2 w=3 h=4}\n", "::: {.shape kind=rect x=1}\n", "::: notes\n", "<!--", "-->", "<!-- layout: cover -->\n",
        "<!-- align: center -->\n", "```\n", "```chart\n", "![](a.png)", "![bg right](b.png)", "![bg](c.jpg)", "![](../x.png)",
        "![](https://e.com/a.png)", "| a | b |\n", "| - | - |\n", "|", "*", "_", "**", "~~", "[", "](", ")", "<b>", "</b>", "<u>", "`",
        "\\", "&amp;", "&", "Note: ", "Notes:\n", "::right::\n", "{.x y=1}", "layout: cover\n", "title: x\n", "text ", "word",
        "ae", "\u{e4}\u{f6}", "\u{0}", "\t", "\r\n", "1. ", "> ", "[k](azlin:writer/k)", "%", "% a\n", "\u{feff}", ": ", "#",
    ];
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for n in 0..1000 {
        let mut text = String::new();
        for _ in 0..(5 + next() % 60) {
            text.push_str(pieces[(next() % pieces.len() as u64) as usize]);
        }
        settles(&text, &format!("text {n}"));
    }
}


/// A small random generator, so that a failure comes again with the same texts.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, list: &[&'a str]) -> &'a str {
        list[self.below(list.len())]
    }
}

/// Words made of what Markdown reads as something.
const WORDS: [&str; 40] = [
    "word", "text", "a", "B2", "x*y", "_z_", "#tag", "1.", "-", "+", "=", ">", "|", "||", "[a]", "(b)", "[a](b)", "<i>", "</b>",
    "<!--", "-->", "`c`", "\\", "\\*", "&amp;", "&", "~~", "~", "**", "*", "_", "!", "![x](y)", ":::", "::right::", "Note:", "key:", "\u{e4}\u{f6}", "---", "{.x}",
];

/// One to `most` words.
fn words(dice: &mut Dice, most: usize) -> String {
    let count = 1 + dice.below(most);
    (0..count).map(|_| dice.pick(&WORDS)).collect::<Vec<_>>().join(" ")
}

/// A paragraph of one to four runs, no two next to each other in one format.
fn random_paragraph(dice: &mut Dice, bullet: bool, level: u8) -> Paragraph {
    let mut runs: Vec<Run> = Vec::new();
    for i in 0..1 + dice.below(4) {
        let flags = dice.below(16);
        let (bold, italic, underline, strike) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0, flags & 8 != 0);
        if runs.last().is_some_and(|r| (r.bold, r.italic, r.underline, r.strike) == (bold, italic, underline, strike)) {
            continue;
        }
        let mut text = words(dice, 3);
        if i > 0 && dice.below(2) == 0 {
            text.insert(0, ' ');
        }
        if dice.below(3) == 0 {
            text.push(' ');
        }
        runs.push(run(&text, bold, italic, underline, strike));
    }
    // the ends of a paragraph have no blank
    if let Some(first) = runs.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = runs.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    Paragraph { runs, align: Align::Left, bullet, level }
}

#[test]
fn a_thousand_random_decks_come_back_the_same_from_their_markdown() {
    let mut dice = Dice(0x2545_F491_4F6C_DD1D);
    for n in 0..1000 {
        let layout = [LayoutKind::TitleAndContent, LayoutKind::TwoContent, LayoutKind::Comparison][dice.below(3)];
        let mut deck = deck_of(layout);
        for at in 0..1 + dice.below(3) {
            if at > 0 {
                add(&mut deck, layout);
            }
            for role in [PlaceholderRole::Title, PlaceholderRole::Heading, PlaceholderRole::Heading2, PlaceholderRole::Body, PlaceholderRole::Body2] {
                let count = if matches!(role, PlaceholderRole::Title | PlaceholderRole::Heading | PlaceholderRole::Heading2) { dice.below(2) } else { dice.below(5) };
                let mut paragraphs: Vec<Paragraph> = Vec::new();
                let mut level = 0u8;
                for _ in 0..count {
                    let heading = matches!(role, PlaceholderRole::Title | PlaceholderRole::Heading | PlaceholderRole::Heading2);
                    let bullet = !heading && dice.below(3) > 0;
                    level = if bullet { (level + dice.below(2) as u8).min(3) } else { 0 };
                    paragraphs.push(random_paragraph(&mut dice, bullet, level));
                    if bullet && dice.below(4) == 0 {
                        level = 0;
                    }
                }
                if let Some(body) = deck.slides[at].elements.iter_mut().find(|e| e.placeholder == Some(role)).and_then(Element::body_mut) {
                    let align = body.paragraphs.first().map_or(Align::Left, |p| p.align);
                    for p in &mut paragraphs {
                        p.align = align;
                    }
                    body.paragraphs = paragraphs;
                }
            }
            if dice.below(2) == 0 {
                deck.slides[at].notes = words(&mut dice, 6);
            }
            if dice.below(3) == 0 {
                let width = 1 + dice.below(3);
                let cells: Vec<Vec<String>> = (0..1 + dice.below(3)).map(|_| (0..width).map(|_| words(&mut dice, 2)).collect()).collect();
                let rows = cells.iter().map(|r| r.iter().map(String::as_str).collect::<Vec<_>>()).collect::<Vec<_>>();
                let refs: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
                let role = if layout == LayoutKind::TitleAndContent { PlaceholderRole::Body } else { [PlaceholderRole::Body, PlaceholderRole::Body2][dice.below(2)] };
                let stand = deck.slides[at].placeholder(role).and_then(Element::body).map_or(0, |b| b.paragraphs.len());
                put(&mut deck, at, role, dice.below(stand + 1), table(&refs, dice.below(2) == 0));
            }
            // a list begins at its first level and goes one level deeper at a time; an object ends it
            let anchors: Vec<Anchor> = deck.slides[at].elements.iter().filter_map(|e| e.anchor).collect();
            for element in &mut deck.slides[at].elements {
                let role = element.placeholder;
                if let Some(body) = element.body_mut() {
                    let mut previous: Option<u8> = None;
                    for (index, p) in body.paragraphs.iter_mut().enumerate() {
                        if anchors.iter().any(|a| Some(a.role) == role && a.after_paragraph == index) {
                            previous = None;
                        }
                        if p.bullet {
                            p.level = previous.map_or(0, |l| p.level.min(l + 1));
                            previous = Some(p.level);
                        } else {
                            previous = None;
                        }
                    }
                }
            }
        }
        deck.title = words(&mut dice, 3);
        let first = export(&deck, &ExportOptions::default());
        let back = read(&first.markdown);
        assert_eq!(back.report.diagnostics, [], "deck {n}:\n{}", first.markdown);
        if signature(&deck) != signature(&back.deck) {
            let (a, b) = (signature(&deck), signature(&back.deck));
            let at = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(0);
            panic!("deck {n}: line {at} of the structure\nbefore: {:?}\nafter:  {:?}\nhead before: {:?}\nhead after: {:?}\ntext:\n{}", a.get(at), b.get(at), &a[..at + 1], &b[..at + 1], first.markdown);
        }
        let second = export(&back.deck, &ExportOptions::default());
        assert_eq!(first.markdown, second.markdown, "deck {n}: the text after two trips");
    }
}

#[test]
fn frames_come_back_exactly_to_three_decimals() {
    let r3 = |v: f32| ((f64::from(v) * 1000.0).round() / 1000.0) as f32 + 0.0;
    let mut dice = Dice(0x1234_5678_9ABC_DEF1);
    let mut values: Vec<f32> = vec![0.0, 0.1, 1.0 / 3.0, 123.79, 1e-5, 1e-7, -0.5, 19_999.998, -20_000.0, 20_000.0, 0.000_123_4, 7.0e-3];
    for _ in 0..2000 {
        let unit = (dice.next() >> 11) as f64 / (1u64 << 53) as f64;
        values.push(((unit - 0.5) * 40_000.0) as f32);
        values.push(((unit - 0.5) * 2.0) as f32);
    }
    for chunk in values.chunks(4) {
        let mut deck = deck_of(LayoutKind::TitleOnly);
        say(&mut deck, PlaceholderRole::Title, &["Numbers"]);
        for v in chunk {
            let frame = Frame { x: r3(*v), y: r3(*v / 3.0), w: r3(v.abs()), h: r3(v.abs() * 0.5), rotation: r3(*v / 100.0) };
            free(&mut deck, 0, frame, image("media/n.png"));
        }
        round_trip(&deck);
    }
}
